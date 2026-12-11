# Checklist de Release e Empacotamento (`cargo-dist` — Fase 7)

> **Escopo:** preparação da entrega única dos **8 binários Rust** do Chieko na Fase 7 da migração,
> consolidando a reconciliação **D3 × D6** registrada na
> [ADR-012](../adr/ADR-012-binary-topology-and-mcp-transport.md) (`Accepted`).
>
> **Regra de corte (`MEMORY.md`):** a limpeza de `crates/spikes/` e `.legacy-python/` e a emissão
> da primeira release pública só acontecem **depois** de validar o app funcional local de ponta a
> ponta (Fases 1–5 + núcleo local Phase 6 + ADR-016 + clientes MCP reais + CI Rust verde).

---

## 1. Estratégia de distribuição (D3 × D6)

- **Topologia mantida (D3 / ADR-001 / ADR-012 R1):** **8 binários independentes por domínio**,
  preservando os nomes exatos dos entry points legados em Python (para que configurações de clientes
  MCP mudem apenas o executável) e evitando acoplar dependências de web/HTTP nos servidores MCP ou
  no CLI.
- **Entrega unificada (D6):** empacotamento em **bundle único zero-dependency via `cargo-dist`**
  (tarball/instalador único por plataforma contendo os 8 executáveis + checksums SHA-256).
- **Alternativa adiada:** um binário multicall (`chieko mcp <domínio>`) só será considerado como
  opção aditiva futura se o custo operacional dos 8 artefatos superar o benefício de R1.

---

## 2. Matriz dos 8 binários de release

Nomes conferidos nos `Cargo.toml` atuais do workspace (`crates/`):

| # | Crate | Binário | Papel / Transporte | Dependências nativas / Runtime |
|---|---|---|---|---|
| 1 | `chieko-mcp-knowledge` | `chieko-knowledge-server` | MCP stdio (`rmcp` 3.13 dual-era) — cofre Markdown + índice SQLite/FTS5 | `rusqlite` (`bundled`), sem libs externas |
| 2 | `chieko-mcp-research` | `chieko-research-server` | MCP stdio — sessões de pesquisa, fontes e relatórios | `rusqlite` (`bundled`), `reqwest` (`rustls`) |
| 3 | `chieko-mcp-web-search` | `chieko-web-search-server` | MCP stdio — busca/extração web com guarda SSRF (`kit-web-fetch`) | `reqwest` (`rustls`), sem OpenSSL do SO |
| 4 | `chieko-mcp-filesystem` | `chieko-filesystem-server` | MCP stdio — acesso a arquivos confinado ao vault (`kit-safe-path`) | Pure Rust |
| 5 | `chieko-mcp-obsidian` | `chieko-obsidian-server` | MCP stdio — leitura/escrita/busca em vault Obsidian | Pure Rust |
| 6 | `chieko-mcp-harness` | `chieko-harness-server` | MCP stdio — modo harness (FSM `ResearchMachine` + log SQLite WAL) | `rusqlite` (`bundled`), `reqwest` (`rustls`) |
| 7 | `chieko-cli` | `chieko` | CLI local (`knowledge`, `research`, `reindex`, `memory`, e comandos de `models`/`settings` da ADR-016) | `rusqlite` (`bundled`), `reqwest` (`rustls`) |
| 8 | `chieko-web` | `chieko-web` | API/UI web (`axum` 0.8, loopback padrão `127.0.0.1:8080`, guarda `Host`/`Origin`, `CHIEKO_WEB_TOKEN` fora de loopback) | `rusqlite` (`bundled`) |

> **Excluídos do bundle de release:**
> - `chieko-spikes` (`crates/spikes/`, `publish = false`): crate descartável dos spikes 0.5/0.6;
>   deve ser **removido antes** de cortar a release da Fase 7.
> - `parity-tests` (`crates/parity-tests/`): suíte de integração contra o corpus golden (sem binário).
> - `kit-*` (`crates/kit/*`): bibliotecas reutilizáveis internas (sem binários; validação de
>   independência mantida por `scripts/check-kit-independence.sh`).

---

## 3. Matriz de targets (`cargo-dist`)

| Target triple | Plataforma | Runner GitHub Actions sugerido | Observações de build |
|---|---|---|---|
| `aarch64-apple-darwin` | macOS Apple Silicon | `macos-14` / `macos-latest` | Compilação nativa; verificar notarização/ad-hoc signing se aplicável |
| `x86_64-apple-darwin` | macOS Intel | `macos-13` (ou cross em Apple Silicon com `x86_64-apple-darwin`) | Confirmar disponibilidade de runner Intel na data do corte |
| `x86_64-unknown-linux-gnu` | Linux x86_64 (glibc) | `ubuntu-22.04` (glibc antiga para compatibilidade ampla) | Evitar `ubuntu-latest` se introduzir glibc muito recente |
| `aarch64-unknown-linux-gnu` | Linux ARM64 (glibc) | `ubuntu-22.04-arm` (ou cross via `zigbuild`/`cross`) | SQLite já é `bundled`; requer compilador C para `aarch64` |

### Notas de perfil de compilação

O `Cargo.toml` da raiz já define:

```toml
[profile.release]
lto = "thin"
codegen-units = 1
strip = "symbols"
```

Ao inicializar o `cargo-dist` na Fase 7 (`dist init`), configurar:
- `[profile.dist]` herdando `inherits = "release"` com `lto = "thin"` (compatível com o workspace);
- lista explícita dos 8 pacotes/binários de release no manifesto do `cargo-dist` (ou garantir que
  `crates/spikes` já tenha sido removido para não vazar `kit_server`/`rmcp_server`/`yaml_depth`);
- geração de instalador shell (`curl | sh`), fórmula Homebrew (opcional) e arquivo `sha256.sum`;
- **não escrever manualmente** `dist-workspace.toml` nem workflow `.github/workflows/release.yml`
  com esquema adivinhado: gerar via `dist init` / `dist generate` com a versão instalada do
  `cargo-dist` e revisar o diff com `dist plan`.

---

## 4. Checklist pré-release (Fase 7)

### 4.1 Gate de workspace e paridade

- [ ] Executar o gate local completo **fora do sandbox** (para cobrir sockets loopback de
  `kit-llm`, `kit-web-fetch`, `chieko-web` e o teste RE-7 de `parity-tests`):
  ```bash
  scripts/verify-workspace.sh --locked --with-mcp-smoke
  ```
- [ ] Confirmar `.github/workflows/rust.yml` verde em `main` (incluindo `cargo fmt`,
  `scripts/check-kit-independence.sh`, checagem anti-segredo em fixtures, `clippy -D warnings`,
  `cargo build --bins --locked` e `CHIEKO_GOLDEN_TARGET_DIR=target cargo test --workspace --locked`).
- [ ] Validar os 6 servidores MCP em build **`--release`** via smoke stdio dual-era:
  ```bash
  cargo build --bins --release --locked
  scripts/check-mcp-client-smoke.sh --target-dir target/release
  ```
- [ ] Confirmar que `chieko-cli` (`chieko --help`) e `chieko-web` (`chieko-web --help`) sobem
  limpamente em `target/release`.
- [ ] Validar ponta a ponta com clientes MCP reais (Claude Code/Desktop, VS Code/Copilot e/ou
  Cursor) apontando para os binários `target/release/chieko-*-server` em um vault temporário.
- [ ] Validar fluxo BYOK real (`ADR-016`: `chieko models refresh`, `list`, `select`, `show`,
  `check` e `chieko research … --byok`) e fluxo harness com LLM real.
- [ ] Promover as ADRs implementadas e validadas (`ADR-008`..`011`, `013`..`016`, `003`) de
  `Proposed` para `Accepted`.

### 4.2 MSRV e Toolchain

- [ ] Medir a MSRV real do workspace com `cargo msrv` (hoje `rust-toolchain.toml` fixa
  `1.100.1` e comenta explicitamente que a MSRV real ainda não foi medida; piso conhecido:
  `rmcp` 3.13.0 exige `rust-version = 1.88` e `edition = 2024`).
- [ ] Declarar `rust-version = "<versão-medida>"` em `[workspace.package]` (e herdar nos crates)
  somente **após** comprovar compilação e testes nessa versão.
- [ ] Confirmar compatibilidade entre `rust-toolchain.toml` e o toolchain usado nos runners do
  `cargo-dist`.

### 4.3 Segurança e Supply Chain (`cargo audit` / `cargo deny`)

- [ ] Executar `cargo audit` contra o `Cargo.lock` atual e confirmar 0 vulnerabilidades abertas
  (em particular, manter `rmcp` com `default-features = false` sem `chrono` para evitar
  `RUSTSEC-2026-0543`, conforme `ADR-012` C7).
- [ ] Configurar `deny.toml` e executar `cargo deny check` (advisories, licenças compatíveis com
  MIT, bans e sources).
- [ ] Confirmar que a checagem anti-segredo em fixtures (`crates/kit/llm/tests/fixtures/` e
  `tests/golden/`) retorna 0 ocorrências e que nenhum arquivo `.env`, chave privada ou token real
  foi rastreado no Git.
- [ ] Conferir as guardas fail-closed antes de publicar:
  - `chieko-web`: recusa bind fora de loopback sem `CHIEKO_WEB_TOKEN`;
  - `kit-web-fetch` / `kit-llm`: bloqueio SSRF ativo por padrão (IP privado/metadata + DNS);
  - `chieko-settings` (`ADR-016` R5): rejeita `llm.providers` em `./.chieko/settings.json`;
  - `kit-mcp` (`ADR-012` R6): orçamento ≤ 20 tools por servidor e modo `CHIEKO_READ_ONLY=1`.

### 4.4 Ordem segura de limpeza (NÃO inverter)

> ⚠️ **Regra estrita:** só executar os passos de remoção abaixo **depois** de todos os itens das
> seções 4.1–4.3 estarem marcados e validados.

1. **Remover `crates/spikes/`** (crate descartável dos spikes 0.5/0.6):
   - Confirmar que nenhum outro crate importa `chieko-spikes`.
   - Remover `crates/spikes/`, atualizar `Cargo.lock` (`cargo update --workspace` ou `cargo check`)
     e re-executar `scripts/verify-workspace.sh --with-mcp-smoke`.
2. **Remover `.legacy-python/` e aposentar CI Python** (somente após validar tudo em Rust):
   - Executar `git rm -r .legacy-python`.
   - Remover/arquivar `.github/workflows/ci.yml` (que roda `pytest`/`ruff`/`mypy` em
     `.legacy-python/`), deixando `.github/workflows/rust.yml` como CI principal.
   - Atualizar `README.md`, `CONTRIBUTING.md`, `.pre-commit-config.yaml` e `MEMORY.md` removendo
     referências operacionais ao código Python.
   - Re-executar `scripts/verify-workspace.sh --locked --with-mcp-smoke` e confirmar que nenhum
     teste ou script depende de `.legacy-python/`.
3. **Configurar e validar `cargo-dist`**:
   - Instalar `cargo-dist` e inicializar com `dist init` selecionando os 4 targets da §3.
   - Rodar `dist plan` e `dist build --artifacts=local` localmente para inspecionar o conteúdo do
     arquivo gerado.
   - Validar o PR de release com o workflow gerado em modo dry-run antes de criar a tag `vX.Y.Z`.

### 4.5 Smoke pós-empacotamento (no artefato extraído)

Antes de anunciar a release, baixar/extrair o tarball gerado pelo `cargo-dist` em um diretório
temporário limpo (`DIST_DIR`) e validar os 8 binários diretamente:

```bash
# 1. Conferir presença dos 8 executáveis
ls -1 "$DIST_DIR"

# 2. Conferir CLI e Web
"$DIST_DIR/chieko" --help >/dev/null
"$DIST_DIR/chieko-web" --help >/dev/null

# 3. Rodar smoke stdio dual-era nos 6 servidores MCP do pacote extraído
scripts/check-mcp-client-smoke.sh --target-dir "$DIST_DIR"
```

- [ ] Todos os 8 binários presentes, executáveis e com checksum SHA-256 verificado.
- [ ] Smoke stdio dual-era (`server/discover` 2026-07-28 + `initialize` 2025-11-25 + `tools/list`)
  verde nos 6 servidores MCP extraídos do pacote final.
