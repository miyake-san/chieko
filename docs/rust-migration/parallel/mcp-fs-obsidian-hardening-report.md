# Relatório — Hardening e Testes Stdio Reais (`chieko-mcp-filesystem` e `chieko-mcp-obsidian`)

Data: 2026-12-10 · Escopo editado: `crates/mcp-filesystem/**`, `crates/mcp-obsidian/**` e este relatório. Sem `git commit`/`push`/`stash`/`reset`; `Cargo.toml` e `Cargo.lock` intocados.

## 1. Arquivos alterados e criados

| Arquivo | Ação | Descrição |
|---|---|---|
| `crates/mcp-obsidian/src/lib.rs` | Alterado | Escrita atômica em `write_vault_note` (`tmp` no mesmo diretório via `create_new(true)` + `write_all` + `sync_all` + `rename`, com remoção do temporário em falha — KB-12); `pub const MAX_READ_BYTES: u64 = 1_000_000` (MCP-10) em `read_vault_note` (recusa antes da leitura em memória) e filtro de tamanho em `search_vault`; `pub const MAX_WRITE_BYTES: usize = 5 * 1024 * 1024` (validado antes e após renderização do frontmatter); guarda explícita contra escrita sobre diretório/raiz; +4 testes unitários. |
| `crates/mcp-filesystem/src/lib.rs` | Alterado | Escrita atômica em `write_file` (`tmp` no mesmo diretório via `create_new(true)` + `write_all` + `sync_all` + `rename`, com remoção do temporário em falha — KB-12); `pub const MAX_WRITE_BYTES: usize = 5 * 1024 * 1024`; guarda explícita contra escrita sobre diretório/raiz; `delete_file` recusando diretórios (inclusive `.`, `""` e symlinks para diretórios) com `ToolError::Failed` claro e recusa defensiva de symlinks fora da raiz ou trocados pós-`safe_join`; +4 testes unitários. |
| `crates/mcp-filesystem/tests/stdio.rs` | Criado | Suíte de integração stdio real sobre `env!("CARGO_BIN_EXE_chieko-filesystem-server")` (5 testes). |
| `crates/mcp-obsidian/tests/stdio.rs` | Criado | Suíte de integração stdio real sobre `env!("CARGO_BIN_EXE_chieko-obsidian-server")` (5 testes). |
| `docs/rust-migration/parallel/mcp-fs-obsidian-hardening-report.md` | Criado | Este relatório. |

## 2. Hardening aplicado e contrato preservado

### `chieko-mcp-obsidian`
- **Escrita atômica (`write_vault_note`, KB-12):** grava em arquivo temporário oculto `.chieko-tmp-<pid>-<seq>.tmp` no mesmo diretório pai do destino usando `OpenOptions::new().write(true).create_new(true)` (evita colisão e não segue symlink no caminho temporário), faz `write_all` + `sync_all`, fecha o descritor e substitui via `fs::rename`. Em qualquer erro, remove o temporário. Caminhos que resolvem para a própria raiz ou para um diretório são recusados antes de criar qualquer temporário (evitando criar arquivo no diretório pai fora da raiz).
- **Limite de leitura (`MAX_READ_BYTES = 1_000_000`, MCP-10):**
  - `read_vault_note`: consulta `fs::metadata(&path)` antes de ler o arquivo para memória; arquivos acima do limite falham com `ToolError::Failed("note is ... bytes, above the 1000000-byte read limit")`. Notas ausentes ou não-arquivo mantêm a resposta em texto `"Note '<filename>' not found."`.
  - `search_vault`: checa `fs::metadata(p).map(|m| m.len() <= MAX_READ_BYTES)` antes de `fs::read(p)`, pulando arquivos acima do teto sem erro para evitar OOM.
- **Teto defensivo de escrita (`MAX_WRITE_BYTES = 5 * 1024 * 1024`):** validado em `a.content.len()` antes da renderização e em `rendered.len()` após montar o frontmatter YAML, antes de tocar o disco.
- **Paridade preservada:** `TOOLS` (4 tools, descrições, schemas e flags `mutating`), `INFO` e formatos de saída (`"Written '<filename>' to vault."`, JSON de `read_vault_note`/`list_vault_notes`/`search_vault`, caminhos relativos MCP-8) permaneceram inalterados.

### `chieko-mcp-filesystem`
- **Escrita atômica (`write_file`, KB-12) e `MAX_WRITE_BYTES = 5 * 1024 * 1024`:** mesmo mecanismo atômico (`create_new(true)` no mesmo diretório pai + `write_all` + `sync_all` + `rename` + limpeza em erro), teto defensivo de escrita antes de tocar o disco e recusa de escrita sobre a raiz/diretórios.
- **`delete_file` endurecido:**
  - Recusa a própria raiz (`"."`, `""`) e qualquer diretório (inclusive symlink interno apontando para diretório) com `ToolError::Failed("Cannot delete directory '<path>': delete_file only removes files.")` em vez do erro opaco do sistema operacional (`EPERM`/`EISDIR`).
  - Mantém confinamento por `safe_join` (recusando com `Permission denied` symlinks para arquivos/diretórios fora da raiz e symlinks quebrados) e inclui checagem defensiva caso `symlink_metadata` ainda observe um symlink após `safe_join`.
  - Preserva `"File '<path>' not found."` para `ErrorKind::NotFound` e `"Deleted '<path>'."` na remoção de arquivos.
- **Paridade preservada:** `TOOLS` (4 tools, descrições, schemas e flags `mutating`), `INFO`, `MAX_READ_BYTES = 1_000_000` e formatos de saída (`"Written <n> bytes."`, etc.) permaneceram inalterados.

### Testes de integração stdio reais (`tests/stdio.rs` em ambos os crates)
- Exercitam os binários compilados reais (`chieko-filesystem-server` e `chieko-obsidian-server`) com `RUST_LOG=debug` para garantir que logs vão apenas para `stderr` e `stdout` contém exclusivamente frames JSON-RPC `2.0` válidos.
- Cobertura em ambos os binários:
  1. **Era moderna (`2026-07-28`)**: `server/discover` (verificando `resultType: "complete"`, `supportedVersions`, `capabilities.tools` e `_meta["io.modelcontextprotocol/serverInfo"]["name"]`), `tools/list` (4 tools, `readOnlyHint`, ausência de `$schema`), ciclo completo de `tools/call` e erro `-32022` para versão não suportada (`2099-01-01`).
  2. **Era legacy (`2025-06-18`)**: `initialize`, `notifications/initialized` (sem frame de resposta), `tools/list` e `tools/call`, confirmando ausência de `resultType`.
  3. **`CHIEKO_READ_ONLY=1`**: bloqueia tools mutáveis (`write_file`/`delete_file` e `write_vault_note`) com `isError: true` sem alterar o disco, enquanto tools de leitura continuam funcionando.
  4. **Traversal bloqueado**: `../...` e `/etc/passwd` retornam `isError: true` com `"Permission denied"` e preservam arquivos fora da raiz (em `filesystem`, também verifica `delete_file` em diretório via stdio).
  5. **Saída limpa no EOF**: fechamento imediato de `stdin` (0 bytes, `stdout` vazio, exit `0`) e EOF logo após `server/discover` (1 frame válido, exit `0`), além de saída `0` e `stdout` sem bytes excedentes ao final de todas as sessões.
- **Nota de implementação:** o motor `rmcp` despacha requisições concorrentemente; durante a escrita dos testes, o envio em lote de `write_file` (com `sync_all`) + `list_files` evidenciou resposta fora de ordem (`id: 4` antes de `id: 3`). Os testes usam um cliente interativo requisição-a-requisição (`StdioClient`) para sequenciar operações dependentes de forma determinística.

## 3. Comandos executados e resultados observados

Todos executados com `CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-sub-mcp-fs-obs`:

- `cargo fmt -p chieko-mcp-filesystem -p chieko-mcp-obsidian -- --check` → exit `0` (sem diffs).
- `cargo clippy -p chieko-mcp-filesystem -p chieko-mcp-obsidian --all-targets -- -D warnings` → exit `0` (`0` warnings de código).
- `cargo test -p chieko-mcp-filesystem -p chieko-mcp-obsidian --locked` → exit `0`:
  - `chieko-mcp-filesystem` lib unit tests: **11 passed, 0 failed** (7 existentes + 4 novos: escrita atômica/cleanup, `MAX_WRITE_BYTES`, `delete_file` em diretório, `delete_file` com symlinks fora da raiz e para diretório).
  - `chieko-mcp-filesystem` `tests/stdio.rs`: **5 passed, 0 failed**.
  - `chieko-mcp-obsidian` lib unit tests: **11 passed, 0 failed** (7 existentes + 4 novos: escrita atômica/cleanup, `MAX_READ_BYTES` em `read_vault_note`, skip acima de `MAX_READ_BYTES` em `search_vault`, `MAX_WRITE_BYTES` em conteúdo e frontmatter).
  - `chieko-mcp-obsidian` `tests/stdio.rs`: **5 passed, 0 failed**.
  - Total: **32 passed, 0 failed, 0 ignored**.
  - (Observação: o compilador emitiu avisos de ambiente do sandbox macOS sobre cache do `xcrun`/`cc` em `/var/folders/...` durante a linkagem dos testes; nenhum warning de código Rust ou clippy foi emitido.)

## 4. O que NÃO foi verificado

- Reexecução de `crates/parity-tests` (`golden.rs`) ou `--workspace` (proibido pelas regras de isolamento durante o trabalho paralelo; a compatibilidade de `TOOLS`, `INFO`, esquemas e saídas foi conferida por leitura de `crates/parity-tests/tests/golden.rs` e `tests/golden/{mcp,stdio}/{filesystem,obsidian}.*.json`).
- Simulação real de disco cheio (`ENOSPC`), queda de energia durante `fsync`/`rename`, ou comportamento de `fs::rename` sobre arquivo existente no Windows (ambiente local macOS).
- Clientes MCP externos reais (Claude Desktop / Copilot / Cursor) conectando aos binários compilados.
