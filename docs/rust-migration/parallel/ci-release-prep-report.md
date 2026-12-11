# Relatório — Preparação de CI, Scripts de Gate Local e Checklist de Release (`cargo-dist`)

> **Data:** 2026-12-10 · **Escopo isolado (onda paralela):** apenas CI Rust, scripts de verificação/smoke e documentação de release. Nenhum crate Rust, `Cargo.toml`, `Cargo.lock`, `.github/workflows/ci.yml` ou documento compartilhado (`MEMORY.md`, `README.md`, `ROADMAP.md`, `docs/adr/**`) foi alterado.

---

## 1. Arquivos criados e alterados

| Arquivo | Ação | Resumo |
|---|---|---|
| `.github/workflows/rust.yml` | Editado | Mantidos `cargo fmt --all --check`, `scripts/check-kit-independence.sh` e `cargo clippy --workspace --all-targets --locked -- -D warnings`; adicionados `permissions: contents: read`, checagem anti-vazamento de segredos em fixtures (`crates/kit/llm/tests/fixtures/` e `tests/golden/`), `cargo build --bins --locked` antes dos testes e `CHIEKO_GOLDEN_TARGET_DIR: target` em `cargo test --workspace --locked`. |
| `scripts/verify-workspace.sh` | Criado (`+x`) | Gate único local (`set -euo pipefail`, compatível com Bash 3.2 macOS e Bash 5 Linux) cobrindo `fmt`, independência `kit-*`, anti-segredo em fixtures, `clippy -D warnings`, `cargo build --bins`, smoke MCP opcional (`--with-mcp-smoke`) e `CHIEKO_GOLDEN_TARGET_DIR=target cargo test --workspace`. Flags documentadas em `--help`: `--locked`, `--skip-network-loopback`, `--with-mcp-smoke`, `--dry-run`. |
| `scripts/check-mcp-client-smoke.sh` | Criado (`+x`) | Smoke test stdio dual-era (`server/discover` `2026-07-28` → `initialize` `2025-11-25` → `notifications/initialized` → `tools/list`) para os **6 servidores MCP** (`chieko-knowledge-server`, `chieko-research-server`, `chieko-web-search-server`, `chieko-filesystem-server`, `chieko-obsidian-server`, `chieko-harness-server`). Usa `mktemp -d` isolado (limpo via `trap EXIT INT TERM`) para `CHIEKO_VAULT_PATH`, `CHIEKO_DB_PATH` e `CHIEKO_OBSIDIAN_VAULT_PATH`. Valida EOF limpo, stdout 100% JSON-RPC 2.0 (3 respostas exatas), `supportedVersions` dual-era, `serverInfo.name`, orçamento `1..=20` tools (`ADR-012` R6) e ausência de `$schema` em `inputSchema` (`ADR-012` R9). Aceita `--target-dir <dir>` (padrão `target/debug`) e `--help`. |
| `docs/rust-migration/dist-release-checklist.md` | Criado | Guia prático da Fase 7 para entrega única dos **8 binários** (`ADR-012` D3 × D6: 6 servidores MCP + `chieko` + `chieko-web`) via `cargo-dist`: matriz dos 8 binários, 4 targets (`aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`), notas de `rusqlite bundled`/`rustls`/profile release, checklist pré-release (MSRV, `cargo audit`/`cargo deny`, smoke stdio debug/release, clientes reais) e ordem segura de remoção de `crates/spikes/` e `.legacy-python/` somente após validação total. |

---

## 2. Decisões técnicas e cuidados aplicados

1. **Regex anti-segredo com borda de identificador (`rust.yml` e `verify-workspace.sh`):**
   - Padrão usado:
     ```text
     (^|[^A-Za-z0-9_])(sk-[A-Za-z0-9]|AIza[0-9A-Za-z_-]|nvapi-[A-Za-z0-9]|xai-[A-Za-z0-9])|\?key=|x-api-key"?[[:space:]]*:[[:space:]]*"?[A-Za-z0-9_-]{8,}
     ```
   - **Por que com borda `(^|[^A-Za-z0-9_])`:** sem borda, `sk-[A-Za-z0-9]` causaria falso positivo em palavras comuns como `task-1`, `disk-0` ou `flask-2`.
   - **Por que escopado a `crates/kit/llm/tests/fixtures/` e `tests/golden/` (e não `crates/kit/llm/tests/*.rs`):** os testes Rust `openai_wire.rs`, `anthropic_wire.rs`, `gemini_wire.rs`, `presets_wire.rs` e `models_wire.rs` contêm chaves sintéticas propositais (`sk-test-...`, `AIzaSyTEST...`, `"?key="`) para provar redação de segredos. Escopar para diretórios de fixtures evita falsos positivos e cobre o requisito de `ADR-016` § Verification.
2. **Compatibilidade Bash 3.2 (macOS) + Bash 5 (Ubuntu CI):**
   - `/bin/bash` no macOS é `3.2.57`, onde expansão de arrays vazios (`"${ARR[@]}"`) falha sob `set -u`. Ambos os scripts usam `${ARR[@]+"${ARR[@]}"}`, evitam features exclusivas de Bash 4+ e usam `while IFS= read -r line || [[ -n "$line" ]]` no smoke para não perder linhas sem `\n` final.
3. **Alinhamento do fluxo stdio dual-era (`check-mcp-client-smoke.sh`):**
   - O payload segue exatamente o cenário `U5` já validado em `crates/spikes/src/mcp.rs` contra `rmcp` 3.13 (`server/discover` com `_meta` `2026-07-28` + `clientCapabilities`, seguido de `initialize` `2025-11-25`, `notifications/initialized` e `tools/list`).
   - O script cria previamente `vault/` e `obsidian/` dentro do diretório `mktemp -d` de cada servidor, porque `ObsidianHandler::new` e `FsHandler::new` exigem que a raiz já exista ao canonicalizar.
4. **Mapeamento exato de `--skip-network-loopback` (`verify-workspace.sh`):**
   - Inspeção estática por `TcpListener::bind` / `127.0.0.1:0` identificou os 4 pontos que abrem socket TCP loopback em testes: `kit-llm`, `kit-web-fetch`, `chieko-web` e o teste `mcp_web_search_refuses_private_host_by_default_like_python_re7` em `parity-tests`. A flag exclui apenas esses alvos e imprime aviso explícito.

---

## 3. O que foi validado (estaticamente e com mocks)

| Verificação | Resultado | Detalhes |
|---|---|---|
| `bash -n scripts/verify-workspace.sh` | ✅ Passou | Sintaxe válida em Bash 3.2.57. |
| `bash -n scripts/check-mcp-client-smoke.sh` | ✅ Passou | Sintaxe válida em Bash 3.2.57 (`+x` aplicado em ambos). |
| `shellcheck` | ⚠️ Não instalado | `command -v shellcheck` ausente neste ambiente; revisão manual feita contra `set -euo pipefail` e quoting. |
| `scripts/verify-workspace.sh --help` e `--dry-run` (default e `--locked --skip-network-loopback --with-mcp-smoke` + flag inválida) | ✅ Passou | Imprime a sequência exata de comandos e rejeita opção desconhecida com código `2`. |
| `scripts/check-mcp-client-smoke.sh --help` | ✅ Passou | Ajuda impressa e saída `0`. |
| `scripts/check-mcp-client-smoke.sh` contra 6 mocks executáveis em `/tmp` | ✅ Passou (4/4 cenários) | (1) 6/6 mocks dual-era aprovados com vars isoladas e logs em stderr ignorados; (2) poluição não-JSON em stdout reprovada; (3) `$schema` em `inputSchema` reprovado; (4) binário ausente reprovado. |
| Regex anti-segredo em `crates/kit/llm/tests/fixtures/` e `tests/golden/` | ✅ 0 falsos positivos | Verificado também contra 7 casos positivos sintéticos (7/7 capturados) e 6 negativos incluindo `task-1`, `disk-0`, `x-ai/grok-4` e `"x-api-key": "<redacted>"` (0/6 falsos positivos). |
| Validação YAML via `python3` (`PyYAML`) | ⚠️ `PyYAML` ausente | `python3` do sistema não possui `yaml` instalado; estrutura de `.github/workflows/rust.yml` revisada manualmente linha a linha. |

---

## 4. O que NÃO foi validado agora (executar após o fim da onda paralela)

Por regra de isolamento da onda paralela, **nenhum comando `cargo build`/`cargo test` foi executado**. Após integrar todos os agentes paralelos, rodar na raiz do repositório (fora do sandbox para incluir sockets loopback):

1. **Gate completo local + smoke nos 6 binários reais:**
   ```bash
   scripts/verify-workspace.sh --locked --with-mcp-smoke
   ```
   *(Se o `Cargo.lock` tiver sido atualizado por outra frente da onda, rodar primeiro sem `--locked` ou sincronizar o lockfile antes.)*
2. **Validar `.github/workflows/rust.yml` no GitHub Actions** (ou via `actionlint` / parser YAML no ambiente com PyYAML) para confirmar que `cargo build --bins --locked` + `CHIEKO_GOLDEN_TARGET_DIR=target cargo test --workspace --locked` passam no runner `ubuntu-latest`.
3. **Smoke em modo release (na preparação da Fase 7):**
   ```bash
   cargo build --bins --release --locked
   scripts/check-mcp-client-smoke.sh --target-dir target/release
   ```
4. **Itens da Fase 7 (`docs/rust-migration/dist-release-checklist.md`):** medição de MSRV (`cargo msrv`), auditoria (`cargo audit` / `cargo deny`), validação em clientes MCP reais com binários `release`, inicialização do `cargo-dist` (`dist init` / `dist plan`) e remoção de `crates/spikes/` + `.legacy-python/` **somente após** todas as validações passarem.
