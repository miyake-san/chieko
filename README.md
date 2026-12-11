# Chieko (知恵庫) — AI-powered Research Operating System

[![Rust CI](https://github.com/miyake-san/chieko/actions/workflows/rust.yml/badge.svg)](https://github.com/miyake-san/chieko/actions/workflows/rust.yml)
[![Legacy CI](https://github.com/miyake-san/chieko/actions/workflows/ci.yml/badge.svg)](https://github.com/miyake-san/chieko/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

> **Chieko** (知恵庫, *"Wisdom Vault"*) is an open-source, local-first, AI-powered Research Operating System built on the [Model Context Protocol (MCP)](https://modelcontextprotocol.io). It helps AI agents collect, organize, search, synthesize, and export knowledge across durable research sessions.

> [!NOTE]
> **Status da migração Python → Rust (2026-12-10 · pós-Onda 4B):**
> O Cargo workspace Rust em [`crates/`](crates/README.md) agora contém **26 crates** com **Fases 0–5 em paridade + Ondas 3, 4A e 4B concluídas** (e **6 ADRs `Accepted`**: 000, 007, 010, 011, 012, 013):
> - `kit-mcp` consolidado sobre **`rmcp` 3.13** como motor único (dual-era `2024-11-05`..`2026-07-28`, sem `legacy_engine`), com hardening atômico e testes stdio reais em `mcp-filesystem` e `mcp-obsidian`;
> - `kit-llm` com **`ModelLister`** (descoberta de modelos em OpenAI-compat/OpenRouter/NIM/xAI, Gemini e Anthropic) + guarda SSRF;
> - `chieko-settings` ([`crates/settings/`](crates/settings/), [`docs/settings.md`](docs/settings.md)): `settings.json` em camadas fail-closed, `KeyRef { env }`, escrita atômica de `llm.models` e cache SQLite `models.db`;
> - `kit-fsm-sqlite` **v2** (`fsm_snapshots`, compactação monotônica e guarda fail-closed de `user_version`);
> - `Effect::ExportMemory` na `ResearchMachine` + `BundleMemoryExporter` (`kit-memory-export`: OKF v0.3 / `SKILL.md` / Brief);
> - `chieko-knowledge-graph` (+ analytics `hubs`/`pagerank`/subgrafos) e `chieko-article-generator` já integrados na CLI (`chieko graph`, `chieko article`) e em `chieko-web` (`/api/v1/graph/*`);
> - Gate único local [`scripts/verify-workspace.sh`](scripts/verify-workspace.sh) e smoke stdio dos 6 servidores MCP em [`scripts/check-mcp-client-smoke.sh`](scripts/check-mcp-client-smoke.sh).
>
> O código Python legado permanece temporariamente em [`.legacy-python/`](.legacy-python/) apenas como **oráculo de paridade** até a Fase 7 (corte final após validação completa ponta a ponta). Veja [`MEMORY.md`](MEMORY.md) para o estado detalhado e as pendências finais da **Onda 4C**.

---

## ✨ What is Chieko?

Chieko is a **modular Rust knowledge & research platform** engineered for AI agents and local-first workflows:

- 📚 **Markdown-first knowledge vault** — Obsidian-compatible `.md` + deterministic YAML frontmatter (`kit-frontmatter`) + SQLite WAL/FTS5 (`chieko-store`)
- 🧪 **Durable sans-IO research engine** — pure state machine (`chieko-research` sobre `kit-fsm`) with SQLite event log v2 + snapshots (`kit-fsm-sqlite`), resumable across crashes
- 🤖 **6 MCP-native servers** — `knowledge`, `research`, `web-search`, `filesystem`, `obsidian`, and `harness` (`research_start`/`research_next`/`research_submit`), all on `kit-mcp` (`rmcp` 3.13)
- 🔌 **Vendor-agnostic LLM & router layer** — `kit-llm` (`OpenAiWireAdapter`, `GeminiAdapter`, `AnthropicAdapter`, `ModelLister`) + deterministic `kit-router` (`RoutePolicy`, `RubricJudge`) + `ByokRunner`
- 📦 **Exportable memory** — pure log projections to **OKF v0.3**, **Agent Skill (`SKILL.md`)**, and **SessionStart Brief** (`kit-memory-export`, `chieko memory export/verify/brief`, `Effect::ExportMemory`)
- 🕸️ **Knowledge graph & article generation** — `chieko-knowledge-graph` (`petgraph` + SQLite WAL + PageRank/Hubs) wired into `chieko graph` and `chieko-web` (`/api/v1/graph/*`), plus `chieko-article-generator` wired into `chieko article` (5 Markdown templates)
- ⚙️ **Layered BYOK settings** — `chieko-settings` (`~/.chieko/settings.json` + fail-closed `./.chieko/settings.json`, `KeyRef { env }`, offline `models.db` cache; see [`docs/settings.md`](docs/settings.md))
- 🔒 **Secure by default** — `safe_join`, atomic writes, `MAX_READ_BYTES`/`MAX_WRITE_BYTES`, SSRF guard with DNS pinning, `HostGuard`, mandatory `CHIEKO_WEB_TOKEN` off-loopback, `CHIEKO_READ_ONLY=1`

---

## 🏗️ Workspace Overview

Workspace em duas camadas verificadas em CI por [`scripts/check-kit-independence.sh`](scripts/check-kit-independence.sh): `kit-*` (genéricos, sem dependência de `chieko-*`) e `chieko-*` (domínio e 8 binários).

```text
chieko/
├── crates/
│   ├── kit/                 # 9 crates reutilizáveis: safe-path, frontmatter, web-fetch, mcp,
│   │                        #   fsm, fsm-sqlite, llm, router, memory-export
│   ├── core/                # Modelos, configuração por env (ChiekoConfig), erros
│   ├── store/               # Vault Markdown + SQLite WAL/FTS5 + sessões
│   ├── research/            # ResearchMachine (sans-IO), citações, relatório Markdown
│   ├── executor/            # HarnessDriver, ByokRunner, MemoryExportSink
│   ├── graph/               # chieko-knowledge-graph (petgraph + GraphStore + analytics)
│   ├── article-generator/   # chieko-article-generator (5 formatos em Rust puro)
│   ├── settings/            # chieko-settings (settings.json em camadas + cache models.db)
│   ├── mcp-{knowledge,research,web-search,filesystem,obsidian,harness}/  # 6 servidores MCP
│   ├── cli/                 # Binário `chieko`
│   ├── web/                 # Binário `chieko-web` (axum, 127.0.0.1:8080, + /api/v1/graph/*)
│   ├── parity-tests/        # Suíte de paridade contra o golden corpus
│   └── spikes/              # Spikes descartáveis (YAML/MCP)
├── scripts/                 # verify-workspace.sh · check-mcp-client-smoke.sh · check-kit-independence.sh
├── tests/golden/            # Corpus de paridade Python × Rust (48 casos)
├── docs/                    # settings.md · adr/ · research/ · rust-migration/
├── .legacy-python/          # Python legado (oráculo de paridade — remover na Fase 7)
└── MEMORY.md                # Estado atual, gates e próximos passos
```

- Arquitetura detalhada e diagramas Mermaid: **[ARCHITECTURE.md](ARCHITECTURE.md)**
- Catálogo completo dos crates: **[crates/README.md](crates/README.md)**
- Plano da migração e decisões D1–D8: **[docs/rust-migration/00-iniciar-migracao-rust.md](docs/rust-migration/00-iniciar-migracao-rust.md)**
- ADRs (000–016): **[docs/adr/README.md](docs/adr/README.md)**

---

## 🚀 Quick Start (Rust)

### Prerequisites

- Rust toolchain (Edition 2024; workspace testado em `rustc 1.100.1` / `cargo 1.100.1`, ver `rust-toolchain.toml`)

```bash
# Clone the repository
git clone https://github.com/miyake-san/chieko.git
cd chieko

# Build all 26 crates and 8 binaries
cargo build --workspace

# Inspect the CLI
cargo run -p chieko-cli -- --help
```

### First Steps (CLI)

```bash
# Add a knowledge item
cargo run -p chieko-cli -- knowledge add "MCP Overview" \
  "The Model Context Protocol enables AI agents to communicate." \
  --tags mcp ai --summary "MCP intro"

# Search and list the vault
cargo run -p chieko-cli -- knowledge search "Model Context Protocol"
cargo run -p chieko-cli -- knowledge list

# Rebuild SQLite index from Markdown vault
cargo run -p chieko-cli -- reindex

# Research sessions
cargo run -p chieko-cli -- research new "AI Research 2026" \
  --description "Exploring local-first AI workflows"
cargo run -p chieko-cli -- research list
cargo run -p chieko-cli -- research report <session-id>

# Exportable memory (ADR-015)
cargo run -p chieko-cli -- memory export --help
cargo run -p chieko-cli -- memory verify --help
cargo run -p chieko-cli -- memory brief --help

# Knowledge graph & article generation (ADR-003 / handoff-06)
cargo run -p chieko-cli -- graph stats
cargo run -p chieko-cli -- graph hubs --limit 10
cargo run -p chieko-cli -- article outline technical
cargo run -p chieko-cli -- article generate technical
```

> **Planejado para a Onda 4C:** subcomandos `chieko models …`, `chieko settings schema` e `chieko research … --byok` ([ADR-016](docs/adr/ADR-016-model-discovery-selection-and-settings.md) / [`docs/settings.md`](docs/settings.md)).

### Web API (`chieko-web`)

```bash
# Runs on 127.0.0.1:8080 by default (HostGuard enabled on loopback)
cargo run -p chieko-web

# Binding outside loopback requires CHIEKO_WEB_TOKEN (fails closed otherwise)
CHIEKO_WEB_HOST=0.0.0.0 CHIEKO_WEB_TOKEN="replace-with-strong-secret" cargo run -p chieko-web
```

---

## 🤖 MCP Integration

Compile the release binaries (`cargo build --workspace --release`) and point your MCP client to `target/release/chieko-*-server` (single zero-dependency bundle via `cargo-dist` planned for Phase 7 per [ADR-012](docs/adr/ADR-012-binary-topology-and-mcp-transport.md)).

### Example (Claude Desktop / Copilot / Cursor)

```json
{
  "mcpServers": {
    "chieko-knowledge": {
      "command": "/path/to/chieko/target/release/chieko-knowledge-server"
    },
    "chieko-research": {
      "command": "/path/to/chieko/target/release/chieko-research-server"
    },
    "chieko-harness": {
      "command": "/path/to/chieko/target/release/chieko-harness-server"
    }
  }
}
```

### Available MCP Servers & Tools

| Binary | Tools | Notes |
|---|---|---|
| `chieko-knowledge-server` | `add_knowledge`, `search_knowledge`, `list_knowledge`, `get_knowledge` | Vault Markdown + SQLite FTS5 |
| `chieko-research-server` | `create_research_session`, `add_research_note`, `collect_source`, `generate_research_report` | Sessões de pesquisa, fontes (SSRF guard), relatórios |
| `chieko-web-search-server` | `fetch_page` | Extração HTML segura com guarda SSRF |
| `chieko-filesystem-server` | `read_file`, `write_file`, `list_files` | `safe_join` + corte de leitura em 1 MiB (`MCP-10`) |
| `chieko-obsidian-server` | `list_vault_notes`, `read_vault_note`, `write_vault_note`, `search_vault` | `safe_join` + caminhos relativos (`MCP-8`) |
| `chieko-harness-server` | `research_start`, `research_next`, `research_submit` | FSM durável em `harness-runs.db` (`kit-fsm-sqlite` v2), sem API keys |

> Todos os 6 servidores suportam MCP **dual-era** sobre `rmcp` 3.13 (`initialize` até `2025-11-25` + `server/discover`/`_meta` `2026-07-28`) e modo somente-leitura via `CHIEKO_READ_ONLY=1`.

---

## 🗂️ Obsidian Integration

Chieko stores knowledge as Obsidian-compatible Markdown (`<uuid>.md` with deterministic YAML frontmatter `id`, `title`, `tags`, `sources`, `created_at` and `[[Wikilinks]]`):

```bash
export CHIEKO_VAULT_PATH=~/Documents/ObsidianVault
export CHIEKO_OBSIDIAN_VAULT_PATH=~/Documents/ObsidianVault
cargo run -p chieko-mcp-obsidian
```

---

## 🔧 Configuration

Runtime configuration currently uses `CHIEKO_*` environment variables (Chieko deliberately does **not** auto-load `.env` files; see `env.example` for the full reference):

| Variable | Default | Description |
|---|---|---|
| `CHIEKO_VAULT_PATH` | `~/.chieko/vault` | Knowledge vault directory (Markdown) |
| `CHIEKO_DB_PATH` | `~/.chieko/chieko.db` | SQLite index & sessions database path |
| `CHIEKO_OBSIDIAN_VAULT_PATH` | — | Path to Obsidian vault |
| `CHIEKO_READ_ONLY` | `0` | When `1`/`true`, mutating MCP tools are refused at call time (`MCP-6`) |
| `CHIEKO_ALLOW_PRIVATE_HOSTS` | `0` | Opt-in to allow loopback/private IPs in `kit-web-fetch` |
| `CHIEKO_WEB_HOST` / `CHIEKO_WEB_PORT` | `127.0.0.1` / `8080` | `chieko-web` bind address |
| `CHIEKO_WEB_TOKEN` | — | Mandatory Bearer token when binding `chieko-web` outside loopback (`WEB-1`) |
| `CHIEKO_WEB_ALLOWED_HOSTS` | loopback (`HostGuard`) | Allowed `Host`/`Origin` values for `chieko-web` (`WEB-5`) |

> **Configuração em camadas ([ADR-016](docs/adr/ADR-016-model-discovery-selection-and-settings.md) / [`docs/settings.md`](docs/settings.md)):** `chieko-settings` já implementa `~/.chieko/settings.json` (usuário) + `./.chieko/settings.json` (workspace, fail-closed para `llm.providers`), referências indiretas `KeyRef { env }` e cache local `~/.chieko/cache/models.db`; a exposição via CLI (`chieko models …` / `--byok`) entra na **Onda 4C**.

---

## 🧪 Development & Verification

### Rust Quality Gates (Principal)

```bash
# Gate completo local (fmt + kit independence + anti-segredo + clippy + bins + smoke MCP + testes)
./scripts/verify-workspace.sh --with-mcp-smoke

# Ou passo a passo:
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
bash scripts/check-kit-independence.sh
cargo build --bins
./scripts/check-mcp-client-smoke.sh
CHIEKO_GOLDEN_TARGET_DIR=target cargo test --workspace
```

### Legacy Python Oracle (`.legacy-python/`)

Apenas para manter/validar o oráculo de paridade até a Fase 7:

```bash
cd .legacy-python
uv sync --all-packages
uv run pytest
```

---

## 📚 Documentation

- **[MEMORY.md](MEMORY.md)** — Estado atual pós-Onda 4B, gates validados e próximos passos (Onda 4C)
- **[ARCHITECTURE.md](ARCHITECTURE.md)** — Arquitetura Rust atual (`crates/`), diagramas Mermaid e subsistemas
- **[crates/README.md](crates/README.md)** — Catálogo dos 26 crates (`kit-*`, domínio e binários)
- **[docs/settings.md](docs/settings.md)** — Referência de `settings.json` em camadas, `KeyRef { env }` e cache `models.db` (ADR-016)
- **[ROADMAP.md](ROADMAP.md)** — Roadmap de produto, Onda 4C local, gatilho Phase 6 Hosted e corte Fase 7
- **[docs/adr/README.md](docs/adr/README.md)** — Índice de Architecture Decision Records (ADR-000 a ADR-016)
- **[docs/rust-migration/00-iniciar-migracao-rust.md](docs/rust-migration/00-iniciar-migracao-rust.md)** — Arquitetura da migração, fases 0–7, tabela de ADRs e decisões D1–D8
- **[docs/rust-migration/CHANGELOG-vs-python.md](docs/rust-migration/CHANGELOG-vs-python.md)** — Mudanças deliberadas Rust vs. Python legado (`MCP-*`, `WEB-*`, `KB-*`, `RE-*`, `CLI-*`, `FMT-*`, `KG-*`, `AG-*`)
- **[docs/research/README.md](docs/research/README.md)** — Pesquisas técnicas e validação de fontes primárias
- **[CONTRIBUTING.md](CONTRIBUTING.md)** — Como contribuir
- **[examples/copilot/README.md](examples/copilot/README.md)** — Exemplo de integração com Copilot

---

## 🗺️ Roadmap Summary

| Phase | Status | Focus |
|---|---|---|
| Phase 1 | ✅ Core Rust implementado | Knowledge Vault, SQLite FTS5/WAL, CLI, `chieko-web`, 3 MCP servers |
| Phase 2 | ✅ Core Rust implementado | Research sessions, SSRF-safe fetching, sans-IO `ResearchMachine` + `chieko-harness-server` |
| Phase 3 | 🚧 Crate pronto / wiring Onda 4B | `chieko-knowledge-graph` (`petgraph` + SQLite + PageRank/Hubs) → CLI/Web/MCP wiring |
| Phase 4 | 🚧 Crate pronto / wiring Onda 4B | `chieko-article-generator` (5 templates) + `kit-llm`/`kit-router` → `chieko-settings` (ADR-016) & wiring |
| Phase 5 | 🚧 Fundações prontas / Onda 4B | `kit-memory-export` (`Effect::ExportMemory`, CLI `memory`) + `kit-fsm-sqlite` v2 → hooks & multi-agent |
| Phase 6 | 📋 Gatilho pós-app local | Hosted / Team Mode (`Streamable-HTTP` + OAuth2/OIDC sobre `rmcp` 3.13) |
| Phase 7 | 📋 Após validar tudo | Corte de `.legacy-python/`, CI Rust único, distribuição `cargo-dist` |

See **[ROADMAP.md](ROADMAP.md)** for the full milestone checklist.

---

## 🤝 Contributing & License

We welcome contributions! See [CONTRIBUTING.md](CONTRIBUTING.md) to get started.

MIT License — see [LICENSE](LICENSE) for details.
