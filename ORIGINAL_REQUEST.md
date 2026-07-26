# Original User Request

## Initial Request — 2026-07-26T06:49:38Z

# Teamwork Project Prompt — aishell

O **`aishell`** é um shell de alto desempenho (escrito em Rust) de dupla interface (CLI Wrapper + Servidor MCP/JSON-RPC sobre Stdio) projetado especificamente para agentes de IA de código superarem o Bash tradicional em benchmarks (como SWE-bench e HumanEval). Ele integra nativamente o motor RTK (Rust Token Killer) para sanitização de logs, interceptador não-interativo contra travamentos por TUI/prompts, e sistema de snapshots transacionais (CoW/Git2) para rollback instantâneo de workspace.

Working directory: `C:\Users\marce\Documents\antigravity\valiant-fermi`
Integrity mode: `development`

## Contexto & Mapeamento de Pesquisa

Pesquisas profundas com 4 subagentes identificaram que:
1. **Perda de Tokens (40%+ a 90%)**: Logs brutos de build/teste e códigos ANSI invisíveis poluem a janela de contexto e causam loops de retries.
2. **Deadlocks por Prompts/TUI**: Paginadores (`less` via `git diff`) e editores (`vim`, `nano`) ou perguntas `[y/N]` travam agentes indefinidamente.
3. **Escaping e Parsing Brittle**: Agentes perdem ciclos gerando strings de shell complexas.

## Requirements

### R1. RTK (Rust Token Killer) Output Engine
- Implementar sanitização assíncrona de stdout/stderr: remoção de sequências de escape ANSI (`NO_COLOR=1`/regex), colapso de barras de progresso (`\r`) e truncamento inteligente Head/Tail com extração sintática de stack traces e erros.
- Redução comprovada de > 70% de tokens em outputs de testes e compilações (`pytest`, `cargo test`, `npm test`).

### R2. Non-Interactive Guard & PTY/Pipe Hybrid Executor
- Executor de processos em Rust (`tokio::process`) com `Stdio::piped()` para modo autônomo (evitando prompt injection via stderr e garantindo fechamento limpo de EOF com `2>&1 | cat`).
- Injeção automática de ambiente não-interativo (`CI=1`, `PAGER=cat`, `GIT_PAGER=cat`, `DEBIAN_FRONTEND=noninteractive`, `PIP_NO_INPUT=true`).
- Interceptador com timeout assíncrono que encerra ou responde graciosamente a solicitações de `stdin` sem travar a execução.

### R3. Snapshot & Rollback Transacional do Workspace
- Mecanismo de checkpoint de zero-custo usando Copy-on-Write (`reflink`) para pastas locais ou plumbing via Git (`git2-rs` / `git write-tree`).
- Comandos `aishell checkpoint` e `aishell rollback` capazes de restaurar o estado limpo do repositório em menos de 100ms sem perder histórico.

### R4. Servidor MCP / JSON-RPC sobre Stdio
- Servidor IPC nativo em conformidade com a especificação Model Context Protocol (MCP JSON-RPC 2.0).
- Permite que agentes (Claude Code, Cursor, Antigravity) invoquem comandos, edições de arquivos e verificações com argumentos tipados sem precisar montar shell strings.

### R5. Interface CLI Wrapper Drop-in
- Binário único e estático em Rust (`aishell`) que pode ser invocado transparentemente como substituto do `bash` ou `sh` em runners de benchmark (ex: `aishell exec -- "pytest"`).

## Acceptance Criteria

### Token Efficiency & Output Optimization
- [ ] O engine RTK remove 100% das sequências de cor/estilo ANSI e caracteres de retorno de carro (`\r`).
- [ ] Em um log de erro do pytest com 1000 linhas, o `aishell` retorna apenas o resumo informativo e o stack trace relevante, reduzindo o output em pelo menos 70% de tokens.

### Reliability & Deadlock Prevention
- [ ] Comandos conhecidos por travar (ex: `git diff` sem pager, `read -p "prompt"`, `git commit` sem `-m`) encerram imediatamente ou retornam erro não-bloqueante sem congelar o processo.
- [ ] Subprocessos autônomos encerram com timeout configurável (default 60s) se ficarem inativos.

### Transactionality & Rollback
- [ ] O comando `aishell checkpoint` cria uma foto do estado dos arquivos em < 50ms.
- [ ] Se arquivos forem modificados ou excluídos, o comando `aishell rollback` restaura a estrutura idêntica do repositório com 100% de precisão.

### Dual Interface & Interoperabilidade
- [ ] O servidor MCP aceita requisições JSON-RPC via `stdin`/`stdout` e retorna respostas estruturadas de execução.
- [ ] O binário compila limpo em Rust sem warnings ou dependências externas pesadas.
