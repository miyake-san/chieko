# Relatório — `kit-mcp`: Limpeza pós-migração `rmcp` (`ADR-012` etapa 5.4)

Data: 2026-12-10 · Escopo editado: `crates/kit/mcp/**` e este relatório. Sem `git commit`/`push`/`stash`/`reset`.

## 1. Arquivos removidos e alterados

| Arquivo | Ação | Descrição |
|---|---|---|
| `crates/kit/mcp/src/legacy_engine.rs` | Removido | Motor legado (`--no-default-features`) removido ao fim da janela de transição. |
| `crates/kit/mcp/Cargo.toml` | Alterado | Removido o bloco `[features]` (`default = ["rmcp-engine"]`, `rmcp-engine`) e `optional = true` de `rmcp = "3.13"`; nenhuma dependência foi adicionada ou removida (mantendo o `Cargo.lock` intacto). Descrição atualizada. |
| `crates/kit/mcp/src/lib.rs` | Alterado | Removidos `#[cfg(... "rmcp-engine")]` em `mod`, `ToolOutput::into_string` e testes; removidas constantes internas `META_*` exclusivas do legado; documentação do crate atualizada; cobertura ampliada (`initialize_negotiates_protocol_version` cobrindo todas as 4 revisões em `SUPPORTED_PROTOCOLS`, novo teste `serve_legacy_and_modern_sessions_end_to_end` e novo teste `helpers_and_malformed_schema_validation`). |
| `crates/kit/mcp/src/rmcp_engine.rs` | Alterado | Docstring inicial ajustada para refletir `rmcp_engine` como motor único por trás da costura do `kit-mcp`. |

## 2. Resumo da limpeza e contrato preservado

- **API pública mantida 100% compatível**: `Server`, `ServerInfo`, `ToolSpec`, `ToolHandler`, `ToolError`, `ToolOutput`, `ToolTableError`, `blocking`, `parse_args`, `run_stdio_server`, `init_stderr_tracing`, `assert_tool_budget`, `validate_tools`, `SUPPORTED_PROTOCOLS`, `ALL_SUPPORTED_PROTOCOLS`, `MODERN_PROTOCOLS`, `UNSUPPORTED_PROTOCOL_VERSION`.
- **Cobertura consolidada diretamente sobre `rmcp_engine` (18 testes unitários + 1 doctest):**
  - Negociação `initialize` para todas as 4 revisões legacy (`2024-11-05`, `2025-03-26`, `2025-06-18`, `2025-11-25`) e fallback de versão desconhecida para `2025-11-25`, com `serverInfo` explícito e sem `resultType`.
  - Era moderna (`2026-07-28`): `server/discover` anunciando `ALL_SUPPORTED_PROTOCOLS`, `_meta` com `io.modelcontextprotocol/protocolVersion` + `clientCapabilities`, `resultType: "complete"`, e erro `-32022` (`data.supported` / `data.requested`).
  - Contrato do produto via `handle` **e** via transporte `serve(...)`: `tools/list` preservando schemas estáticos sem `$schema` e com `readOnlyHint`, `ToolError` mapeado para `isError: true`, tool desconhecida retornando `"Unknown tool: {name}"` com `isError: false`, bloqueio de tools `mutating` no modo `read_only`, `ping` em ambas as eras (em `rmcp` 3.13 responde `{}`), orçamento/validação de tabelas (`OverBudget`, `Duplicate`, `BadSchema` para JSON inválido e não-objeto) e helpers `ToolOutput::json` / `blocking`.

## 3. Comandos executados e saída resumida

Todos executados com `CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-kit-mcp-cleanup`:

- `cargo fmt -p kit-mcp -- --check` → saiu com código `0` (sem diffs).
- `cargo clippy -p kit-mcp --all-targets -- -D warnings` → `Finished` (`0` warnings de código).
- `cargo test -p kit-mcp --locked` → **18 passed, 0 failed** (lib unit/session) + **1 passed, 0 failed** (doctest `run_stdio_server`), confirmando também que `Cargo.lock` permaneceu inalterado.
- `bash scripts/check-kit-independence.sh` → `OK: nenhum kit-* depende de chieko-*.`
- `grep -rn -E "legacy_engine|rmcp-engine|no-default-features" crates/kit/mcp/` → nenhuma referência restante encontrada.

## 4. O que NÃO foi feito / verificado

- Reexecução dos 6 servidores MCP downstream (`chieko-mcp-*`), `chieko-spikes` ou `crates/parity-tests` (`--workspace` proibido durante execução paralela).
- Atualização de `MEMORY.md`, `crates/README.md` ou `docs/adr/ADR-012-binary-topology-and-mcp-transport.md` (menções históricas a `--no-default-features` / `legacy_engine` ficam fora do escopo permitido desta tarefa).
