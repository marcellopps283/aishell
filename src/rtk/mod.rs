use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, thiserror::Error)]
pub enum RtkError {
    #[error("Sanitization error: {0}")]
    SanitizationFailed(String),
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SanitizedOutput {
    pub cleaned_text: String,
    pub original_tokens_est: usize,
    pub reduced_tokens_est: usize,
    pub reduction_percentage: f64,
    pub extracted_errors: Vec<String>,
}

static ANSI_REGEX: OnceLock<Regex> = OnceLock::new();
static OSC_REGEX: OnceLock<Regex> = OnceLock::new();

fn get_ansi_regex() -> &'static Regex {
    ANSI_REGEX.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[a-zA-Z]").unwrap())
}

fn get_osc_regex() -> &'static Regex {
    OSC_REGEX.get_or_init(|| Regex::new(r"\x1b\][^\x07]*\x07").unwrap())
}

/// Estimate token count using RTK heuristic (~4 chars per token or max word count)
pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let char_est = (text.len() as f64 / 4.0).ceil() as usize;
    let word_est = text.split_whitespace().count();
    std::cmp::max(char_est, word_est)
}

/// Strip ANSI escape sequences and OSC title codes
pub fn strip_ansi(raw: &str) -> String {
    let no_osc = get_osc_regex().replace_all(raw, "");
    let no_ansi = get_ansi_regex().replace_all(&no_osc, "");
    no_ansi.to_string()
}

/// Collapse carriage returns (\r)
pub fn collapse_carriage_returns(raw: &str) -> String {
    if !raw.contains('\r') {
        return raw.to_string();
    }

    let normalized = raw.replace("\r\n", "\n");
    if !normalized.contains('\r') {
        return normalized;
    }

    let mut result = String::new();
    let lines = normalized.split('\n');

    for (i, line) in lines.enumerate() {
        if i > 0 {
            result.push('\n');
        }
        if line.contains('\r') {
            let parts: Vec<&str> = line.split('\r').collect();
            let last_non_empty = parts.iter().rev().find(|p| !p.is_empty()).copied().unwrap_or("");
            result.push_str(last_non_empty);
        } else {
            result.push_str(line);
        }
    }
    result
}

/// Extract error markers and traceback lines
pub fn extract_errors(text: &str) -> Vec<String> {
    let mut errors = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.contains("AssertionError:")
            || trimmed.contains("FAILED")
            || trimmed.contains("error[E")
            || trimmed.starts_with("Error:")
            || trimmed.contains("Exception:")
            || trimmed.contains("panic")
            || trimmed.contains("traceback")
            || trimmed.contains("Traceback (most recent call last):")
        {
            errors.push(trimmed.to_string());
        }
    }
    errors
}

/// Sanitize raw output: strip ANSI, collapse \r, extract errors, apply head/tail truncation
pub fn sanitize_output(raw: &str, max_tokens: usize) -> SanitizedOutput {
    let stripped = strip_ansi(raw);
    let cleaned = collapse_carriage_returns(&stripped);
    let extracted_errors = extract_errors(&cleaned);

    let orig_tokens = estimate_tokens(raw);
    let mut current_tokens = estimate_tokens(&cleaned);

    let mut final_text = cleaned.clone();

    // Perform smart head/tail truncation if token limit exceeded
    if max_tokens > 0 && current_tokens > max_tokens {
        let lines: Vec<&str> = cleaned.lines().collect();
        if lines.len() > 10 {
            let target_lines = (max_tokens / 4).max(4);
            let keep_head = target_lines / 2;
            let keep_tail = target_lines / 2;
            if keep_head + keep_tail < lines.len() {
                let truncated_count = lines.len() - (keep_head + keep_tail);
                let head_part = lines[..keep_head].join("\n");
                let tail_part = lines[lines.len() - keep_tail..].join("\n");
                final_text = format!(
                    "{}\n[... truncated {} lines ...]\n{}",
                    head_part, truncated_count, tail_part
                );
                current_tokens = estimate_tokens(&final_text);
            }
        }
    }

    let reduction_pct = if orig_tokens > 0 && orig_tokens > current_tokens {
        ((orig_tokens as f64 - current_tokens as f64) / orig_tokens as f64) * 100.0
    } else {
        0.0
    };

    SanitizedOutput {
        cleaned_text: final_text,
        original_tokens_est: orig_tokens,
        reduced_tokens_est: current_tokens,
        reduction_percentage: reduction_pct,
        extracted_errors,
    }
}
