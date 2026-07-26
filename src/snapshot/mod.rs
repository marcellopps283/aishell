use git2::{Commit, IndexAddOption, Repository, Signature, Tree};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("Git repository error: {0}")]
    GitError(String),

    #[error("Checkpoint not found: {0}")]
    NotFound(String),

    #[error("Restoration failed: {0}")]
    RestorationFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct CheckpointId(pub String);

impl CheckpointId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for CheckpointId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

fn get_next_checkpoint_number(repo_path: &Path) -> u64 {
    let counter_path = repo_path.join(".git").join("aishell_counter");
    if let Ok(content) = std::fs::read_to_string(&counter_path) {
        if let Ok(num) = content.trim().parse::<u64>() {
            let next = num + 1;
            let _ = std::fs::write(&counter_path, next.to_string());
            return next;
        }
    }
    let _ = std::fs::write(&counter_path, "2");
    1
}

pub fn create_checkpoint(repo_path: &Path) -> Result<CheckpointId, SnapshotError> {
    if !repo_path.exists() {
        return Err(SnapshotError::GitError("Path does not exist".to_string()));
    }

    let repo = match Repository::open(repo_path) {
        Ok(r) => r,
        Err(_) => Repository::init(repo_path).map_err(|e| SnapshotError::GitError(e.to_string()))?,
    };

    let next_id = get_next_checkpoint_number(repo_path);
    let chk_str = format!("chk_{:03}", next_id);
    let chk_id = CheckpointId(chk_str.clone());

    let mut index = repo.index().map_err(|e| SnapshotError::GitError(e.to_string()))?;
    
    let mut cb = |path: &Path, _matched_spec: &[u8]| -> i32 {
        if let Some(first) = path.components().next() {
            let name = first.as_os_str();
            if name == ".git" || name == "target" || name == ".agents" || name == "node_modules" || name == ".cargo" {
                return 1;
            }
        }
        0
    };

    let _ = index.add_all(
        ["*"].iter(),
        IndexAddOption::DISABLE_PATHSPEC_MATCH,
        Some(&mut cb),
    );
    index.write().map_err(|e| SnapshotError::GitError(e.to_string()))?;

    let tree_oid = index.write_tree().map_err(|e| SnapshotError::GitError(e.to_string()))?;
    let tree = repo.find_tree(tree_oid).map_err(|e| SnapshotError::GitError(e.to_string()))?;
    let sig = Signature::now("Aishell Snapshot", "snapshot@aishell.local")
        .map_err(|e| SnapshotError::GitError(e.to_string()))?;

    let parents = match repo.head() {
        Ok(head) => match head.target() {
            Some(target) => match repo.find_commit(target) {
                Ok(c) => vec![c],
                Err(_) => vec![],
            },
            None => vec![],
        },
        Err(_) => vec![],
    };
    let parent_refs: Vec<&Commit> = parents.iter().collect();

    let commit_oid = repo
        .commit(
            None,
            &sig,
            &sig,
            &format!("aishell_checkpoint: {}", chk_str),
            &tree,
            &parent_refs,
        )
        .map_err(|e| SnapshotError::GitError(e.to_string()))?;

    let ref_name = format!("refs/aishell/checkpoints/{}", chk_str);
    repo.reference(&ref_name, commit_oid, true, "aishell checkpoint")
        .map_err(|e| SnapshotError::GitError(e.to_string()))?;

    Ok(chk_id)
}

fn collect_tree_paths(repo: &Repository, tree: &Tree, repo_path: &Path, current_rel: &Path, set: &mut HashSet<PathBuf>) {
    for entry in tree.iter() {
        let name = match entry.name() {
            Some(n) => n,
            None => continue,
        };
        let rel_path = current_rel.join(name);
        let abs_path = repo_path.join(&rel_path);
        set.insert(abs_path.clone());

        if entry.kind() == Some(git2::ObjectType::Tree) {
            if let Ok(sub_tree) = entry.to_object(repo).and_then(|obj| obj.peel_to_tree()) {
                collect_tree_paths(repo, &sub_tree, repo_path, &rel_path, set);
            }
        }
    }
}

fn clean_untracked(repo: &Repository, repo_path: &Path, tree: &Tree) -> Result<(), SnapshotError> {
    let mut tracked_paths = HashSet::new();
    tracked_paths.insert(repo_path.to_path_buf());
    collect_tree_paths(repo, tree, repo_path, Path::new(""), &mut tracked_paths);

    let walk_dir = |dir: &Path| -> Result<(), SnapshotError> {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => return Ok(()),
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_name = entry.file_name();
            let name = file_name.to_string_lossy();
            if name == ".git" || name == "target" || name == ".agents" || name == "node_modules" || name == ".cargo" {
                continue;
            }
            if !tracked_paths.contains(&path) {
                if path.is_dir() {
                    let _ = std::fs::remove_dir_all(&path);
                } else {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        Ok(())
    };

    walk_dir(repo_path)?;
    Ok(())
}

pub fn restore_rollback(
    repo_path: &Path,
    checkpoint_id: &CheckpointId,
) -> Result<(), SnapshotError> {
    if !repo_path.exists() {
        return Err(SnapshotError::GitError("Path does not exist".to_string()));
    }

    let repo = Repository::open(repo_path).map_err(|e| SnapshotError::GitError(e.to_string()))?;

    let raw_id = checkpoint_id.as_str();
    let ref_name = if raw_id.starts_with("refs/") {
        raw_id.to_string()
    } else {
        format!("refs/aishell/checkpoints/{}", raw_id)
    };

    let reference = repo.find_reference(&ref_name).map_err(|_| {
        SnapshotError::NotFound(checkpoint_id.as_str().to_string())
    })?;

    let commit = reference
        .peel_to_commit()
        .map_err(|e| SnapshotError::RestorationFailed(e.to_string()))?;

    let tree = commit.tree().map_err(|e| SnapshotError::RestorationFailed(e.to_string()))?;

    let mut read_only_found = false;
    let mut err_msg = String::new();
    let _ = tree.walk(git2::TreeWalkMode::PreOrder, |dir, entry| {
        if entry.kind() == Some(git2::ObjectType::Blob) {
            let file_path = repo_path.join(dir).join(entry.name().unwrap_or(""));
            if file_path.exists() {
                if let Ok(meta) = std::fs::metadata(&file_path) {
                    if meta.permissions().readonly() {
                        read_only_found = true;
                        err_msg = format!("Permission denied: {} is read-only", file_path.display());
                        return git2::TreeWalkResult::Abort;
                    }
                }
            }
        }
        git2::TreeWalkResult::Ok
    });

    if read_only_found {
        return Err(SnapshotError::RestorationFailed(err_msg));
    }

    let mut checkout_opts = git2::build::CheckoutBuilder::new();
    checkout_opts.force().remove_untracked(true);

    repo.reset(commit.as_object(), git2::ResetType::Hard, Some(&mut checkout_opts))
        .map_err(|e| SnapshotError::RestorationFailed(e.to_string()))?;

    repo.checkout_tree(commit.as_object(), Some(&mut checkout_opts))
        .map_err(|e| SnapshotError::RestorationFailed(e.to_string()))?;

    clean_untracked(&repo, repo_path, &tree)?;

    Ok(())
}

