# Architecture — Chieko (知恵庫)

> **Estado atual (2026-12-10):** A arquitetura principal do Chieko é o **Cargo workspace Rust** em [`crates/`](crates/README.md) (26 crates após a **Onda 4B**, Fases 0–5 em paridade + núcleo local da Fase 6 em fase final de integração na Onda 4C). O código Python anterior permanece temporariamente em [`.legacy-python/`](.legacy-python/) como **oráculo de paridade** até a Fase 7 (ver [§ Legado Python](#legado-python-legacy-python)).
>
> Para o histórico de progresso e pendências exatas da Onda 4C em diante, veja [`MEMORY.md`](MEMORY.md) e [`ROADMAP.md`](ROADMAP.md).

---

## Overview

Chieko (知恵庫, *"Wisdom Vault"*) is a **local-first, AI-first Research Operating System** built on the [Model Context Protocol (MCP)](https://modelcontextprotocol.io). Its Rust architecture enforces three core structural boundaries:

1. **Generic `kit-*` vs. domain `chieko-*`**: reusable infrastructure crates (`kit-*`) never depend on domain crates (`chieko-*`), enforced in CI by [`scripts/check-kit-independence.sh`](scripts/check-kit-independence.sh).
2. **Sans-IO research core**: `ResearchMachine` is a pure state machine (`reduce(state, event) -> (state, Vec<Effect>)`) with zero I/O or wall-clock calls; an executor (`chieko-executor`) executes side effects and persists every event in an append-only SQLite event log (`kit-fsm-sqlite`), enabling deterministic replay and crash recovery.
3. **Markdown-first truth + secure-by-default boundaries**: user knowledge lives as Obsidian-compatible Markdown files with SQLite WAL/FTS5 as a rebuildable index, while filesystem access, HTTP fetching, LLM transport, MCP tools, and the web API enforce fail-closed security defaults.

---

## Design Principles

| Principle | Implementation in Rust (`crates/`) |
|---|---|
| **AI-first & MCP-native** | 6 standalone MCP servers over `kit-mcp` (`rmcp` 3.13, dual-era stdio) |
| **Local-first & Markdown-first** | Vault stored as `.md` + YAML frontmatter (`kit-frontmatter`); SQLite WAL + FTS5 index rebuildable via `chieko reindex` |
| **Sans-IO & Durable** | Pure FSM (`kit-fsm` + `chieko-research`) backed by SQLite event log v2 with snapshots/compaction (`kit-fsm-sqlite`) |
| **Secure by default** | `safe_join`, SSRF guard with DNS pinning, `HostGuard`, mandatory `CHIEKO_WEB_TOKEN` off-loopback, `CHIEKO_READ_ONLY=1` |
| **Vendor agnostic** | `kit-llm` provider contract + `ModelLister` (OpenAI-compat, Gemini, Anthropic) and pure `kit-router` + `RubricJudge` |
| **Tool-first, BYOK opt-in** | Harness mode (`chieko-harness-server`) delegates LLM work to the caller agent without API keys; `ByokRunner` provides opt-in direct LLM execution |
| **Zero-dependency distribution** | 8 domain binaries packaged via `cargo-dist` ([ADR-012](docs/adr/ADR-012-binary-topology-and-mcp-transport.md)) |

---

## Architecture Decision Records

Foundational decisions are recorded under [`docs/adr/`](docs/adr/README.md) using Specification-Driven Development and skeptical (*Grill Me*) review:

- **Accepted**: [ADR-000](docs/adr/ADR-000-adopt-architecture-decision-records.md) (ADR process), [ADR-007](docs/adr/ADR-007-rewrite-platform-in-rust.md) (strangler Rust rewrite in `crates/`), [ADR-010](docs/adr/ADR-010-durable-execution-and-event-log.md) (SQLite event log v2 + snapshots), [ADR-011](docs/adr/ADR-011-storage-data-contract-markdown-sqlite.md) (Markdown + SQLite data contract), [ADR-012](docs/adr/ADR-012-binary-topology-and-mcp-transport.md) (8 domain binaries + `cargo-dist` bundle + `kit-mcp` over `rmcp` 3.13), [ADR-013](docs/adr/ADR-013-secure-by-default.md) (secure-by-default servers, web API and fetcher).
- **Proposed (core implemented; final Wave 4C wiring/e2e pending)**: [ADR-001](docs/adr/ADR-001-modular-platform-architecture.md)–[ADR-006](docs/adr/ADR-006-source-provenance-and-ingestion.md), [ADR-008](docs/adr/ADR-008-sans-io-research-core-fsm.md), [ADR-009](docs/adr/ADR-009-llm-operating-mode-tool-first-and-byok.md), [ADR-014](docs/adr/ADR-014-llm-providers-router-and-judge.md)–[ADR-016](docs/adr/ADR-016-model-discovery-selection-and-settings.md).

---

## Layered Architecture (`crates/`)

The Cargo workspace contains **26 crates**: **9 `kit-*` crates**, **7 domain crates**, **8 binary crates** (6 MCP servers + `chieko` CLI + `chieko-web`), plus `parity-tests` (golden corpus) and `chieko-spikes` (disposable protocol/YAML verification).

> **CI invariant ([`scripts/check-kit-independence.sh`](scripts/check-kit-independence.sh)):** No crate in `crates/kit/*` may depend on any `chieko-*` crate. All dependencies flow downward from binaries → domain → `kit-*`.

```mermaid
flowchart TB
    subgraph Clients["Clientes & Superfícies"]
        MCP_CLIENTS["Clientes MCP<br/>Claude / Copilot / Cursor"]
        TERM["Terminal (usuário / scripts)"]
        HTTP_CLIENT["Browser / Cliente HTTP"]
    end

    subgraph Bins["Camada de Binários (8 binários separados por domínio — ADR-012)"]
        direction LR
        B_KNOW["chieko-knowledge-server"]
        B_RES["chieko-research-server"]
        B_WEB_MCP["chieko-web-search-server"]
        B_FS["chieko-filesystem-server"]
        B_OBS["chieko-obsidian-server"]
        B_HARN["chieko-harness-server"]
        B_CLI["chieko (CLI)"]
        B_WEB["chieko-web (axum)"]
    end

    subgraph Domain["Camada de Domínio (chieko-*)"]
        direction LR
        D_CORE["chieko-core<br/>modelos, ChiekoConfig"]
        D_STORE["chieko-store<br/>Vault .md + SQLite FTS5/WAL"]
        D_RES["chieko-research<br/>ResearchMachine, citações, relatório"]
        D_EXEC["chieko-executor<br/>HarnessDriver, ByokRunner, ExportSink"]
        D_KG["chieko-knowledge-graph<br/>petgraph + GraphStore + PageRank/Hubs"]
        D_ART["chieko-article-generator<br/>5 templates determinísticos"]
        D_SET["chieko-settings (ADR-016)<br/>settings.json em camadas + cache models.db"]
    end

    subgraph Kit["Camada Kit Genérica (kit-* · sem dependência de chieko-* · CI gate)"]
        direction LR
        K_PATH["kit-safe-path<br/>safe_join"]
        K_FM["kit-frontmatter<br/>YAML/MD determinístico"]
        K_FETCH["kit-web-fetch<br/>SSRF guard + HTML"]
        K_MCP["kit-mcp<br/>rmcp 3.13 dual-era"]
        K_FSM["kit-fsm<br/>Machine sans-IO"]
        K_FSMSQL["kit-fsm-sqlite<br/>event log v2 + snapshots"]
        K_LLM["kit-llm<br/>LlmProvider + ModelLister + SSE"]
        K_ROUTER["kit-router<br/>RoutePolicy + RubricJudge"]
        K_MEM["kit-memory-export<br/>OKF v0.3 / SKILL.md / Brief"]
    end

    subgraph Storage["Persistência Local"]
        VAULT[("Vault Markdown<br/>~/.chieko/vault/*.md")]
        CHIEKODB[("chieko.db<br/>SQLite WAL + FTS5 + sessões/grafo")]
        RUNSDB[("harness-runs.db<br/>SQLite WAL v2: fsm_events + fsm_snapshots")]
        MODELSDB[("models.db<br/>cache de catálogo ADR-016")]
        EXPORT_OUT[("Bundle Exportado<br/>OKF / SKILL.md / Brief")]
    end

    MCP_CLIENTS -->|"stdio JSON-RPC"| B_KNOW & B_RES & B_WEB_MCP & B_FS & B_OBS & B_HARN
    TERM --> B_CLI
    HTTP_CLIENT -->|"HTTP 127.0.0.1:8080"| B_WEB

    B_KNOW & B_RES & B_WEB_MCP & B_FS & B_OBS & B_HARN --> K_MCP
    B_KNOW --> D_STORE
    B_RES --> D_RES & D_STORE
    B_WEB_MCP --> K_FETCH
    B_FS & B_OBS --> K_PATH
    B_HARN --> D_EXEC & K_FSMSQL
    B_CLI --> D_STORE & D_RES & D_KG & D_ART & K_MEM
    B_CLI -.->|"Onda 4C"| D_SET
    B_WEB --> D_STORE & D_KG

    D_EXEC --> D_RES & D_STORE & K_FSMSQL & K_LLM & K_ROUTER & K_MEM
    D_RES --> D_CORE & K_FSM & K_FETCH
    D_STORE --> D_CORE & K_FM & K_PATH
    D_ART --> D_CORE
    D_SET --> K_LLM & K_ROUTER

    D_STORE --> VAULT & CHIEKODB
    D_KG --> CHIEKODB
    K_FSMSQL --> RUNSDB
    D_SET --> MODELSDB
    K_MEM --> EXPORT_OUT
```

> **Wiring restante (Onda 4C):** `chieko-settings`, `chieko graph`/`article` (CLI) e `/api/v1/graph/*` (`chieko-web`) já estão implementados e testados no workspace. Faltam na **Onda 4C**: subcomandos `chieko models …` / `chieko settings schema` / `--byok` no `chieko-cli`, leitura de `CHIEKO_MEMORY_EXPORT_DIR` em `chieko-mcp-harness`, `thought_signature`/`thinking` no `kit-llm` e eventuais tools MCP de grafo.

---

## Sans-IO Research Execution Flow

The research engine separates pure state transitions from side-effect execution ([ADR-008](docs/adr/ADR-008-sans-io-research-core-fsm.md), [ADR-009](docs/adr/ADR-009-llm-operating-mode-tool-first-and-byok.md), [ADR-010](docs/adr/ADR-010-durable-execution-and-event-log.md), [ADR-015](docs/adr/ADR-015-exportable-memory-and-componentization.md)).

### State Machine & Effects (`ResearchMachine`)

`ResearchMachine` (`crates/research/src/machine.rs`, built on `kit-fsm`) transitions through:

`Idle → Searching → Fetching → Assessing → (Searching | Synthesizing) → Persisting → Done | Failed`

- **Pure reducer**: never touches the network, filesystem, or system clock (`Started { at }` and `Persisted { at }` inject timestamps through events). Duplicate or out-of-order events are rejected without writing to the log.
- **Deterministic replay & snapshots**: `ResearchState::outstanding()` reconstructs open work across crashes; `kit-fsm-sqlite` v2 stores events in `fsm_events` and supports atomic snapshots and compaction via `fsm_snapshots` (`save_snapshot`, `load_snapshot`, `compact_upto_seq`) while keeping `seq` strictly monotonic and refusing future schemas fail-closed (`user_version > 2`).
- **Non-fatal memory export**: after `Event::Persisted { at }`, the reducer emits `Effect::ExportMemory(ExportOp)` before transitioning to `Done`. After exhausting retries, export failures record `export_error` and still reach `Done` so the already-persisted research report is preserved.

### Harness Mode vs. BYOK Mode

```mermaid
flowchart LR
    subgraph HarnessMode["Modo Harness (Tool-First · sem API keys)"]
        AGENT["Agente Chamador<br/>(Claude / Copilot / Cursor)"]
        HMCP["chieko-harness-server<br/>research_start / research_next / research_submit"]
        AGENT -->|"Search & CallLlm"| HMCP
    end

    subgraph ByokMode["Modo BYOK (Opt-in · direto via API)"]
        BYOK["ByokRunner<br/>(chieko-executor)"]
        ROUTER["kit-router<br/>RoutePolicy + RubricJudge"]
        LLM["kit-llm<br/>OpenAI-compat / Gemini / Anthropic<br/>+ ModelLister"]
        BYOK --> ROUTER --> LLM
    end

    subgraph CoreExec["Núcleo Durável & Efeitos"]
        DRV["HarnessDriver<br/>(chieko-executor)"]
        FSM["ResearchMachine<br/>(chieko-research / kit-fsm)"]
        LOG[("kit-fsm-sqlite v2<br/>fsm_events + fsm_snapshots")]
        FETCH["Fetcher<br/>(kit-web-fetch · SSRF guard)"]
        PERSIST["VaultPersister<br/>(chieko-store · UUIDv5)"]
        EXPORT["MemoryExportSink<br/>Noop (default) / BundleMemoryExporter<br/>(kit-memory-export)"]
    end

    HMCP --> DRV
    BYOK --> DRV
    DRV <-->|"reduce(state, event)"| FSM
    DRV <-->|"append / replay / snapshot"| LOG
    DRV -->|"Effect::Fetch"| FETCH
    DRV -->|"Effect::Persist"| PERSIST
    DRV -->|"Effect::ExportMemory"| EXPORT
    EXPORT -->|"OKF v0.3 / SKILL.md / Brief"| BUNDLE[("Bundle atômico por hash")]
```

---

## Implemented Subsystems (Post-Wave 4A)

### 1. Storage: Markdown-First Vault + SQLite WAL/FTS5 (`chieko-store`, `kit-frontmatter`, `kit-safe-path`)

- **Source of truth**: `<uuid>.md` files in `CHIEKO_VAULT_PATH` (`~/.chieko/vault`) with deterministic YAML frontmatter written atomically (`tmp + fsync + rename`, `KB-12`) by `kit-frontmatter` (`serde_yaml_ng` isolated in `yaml.rs`, escaping control chars `\u{007f}`, `\u{0080}..=\u{009f}`, `\u{2028}`, `\u{2029}`).
- **Data contract**: semantic equivalence with `.legacy-python/` (`FMT-1` double-quoted ambiguous YAML values + sorted keys; `FMT-2` additive `id`/`source_type`/`accessed_at` in `sources`), validated bidirectionally by `crates/parity-tests`.
- **Index & sessions**: SQLite (`PRAGMA user_version = 1`, WAL, `busy_timeout = 5000`, `foreign_keys = ON`) with sanitized FTS5 queries (`ORDER BY rank`, `KB-1`/`KB-2`), transactional session updates (`BEGIN IMMEDIATE`, `RE-1`), tag merge/delete rewriting `.md` files (`KB-7`), and full rebuild via `Vault::reindex` / `chieko reindex` (`KB-3`).

### 2. Dual-Era MCP Transport (`kit-mcp` over `rmcp` 3.13)

- **Single engine**: `kit-mcp` wraps `rmcp` 3.13 behind a stable seam (`Server`, `ServerInfo`, `ToolSpec`, `ToolHandler`, `ToolOutput`, `run_stdio_server`). The transitional `legacy_engine` has been removed.
- **Dual-era protocol support**:
  - Legacy revisions (`2024-11-05`, `2025-03-26`, `2025-06-18`, `2025-11-25`) via `initialize`.
  - Modern revision (`2026-07-28`) via `server/discover` and per-request `_meta["io.modelcontextprotocol/protocolVersion"]`, returning JSON-RPC error `-32022` with `data.supported`/`data.requested` for unsupported versions.
- **Guardrails**: static JSON schemas validated at startup (no `$schema`), tool-count budget checks (`assert_tool_budget`), `readOnlyHint` annotations, and `CHIEKO_READ_ONLY=1` refusing mutating tool calls while keeping them visible in `tools/list`.
- **6 MCP server binaries**:
  - `chieko-knowledge-server` (`add_knowledge`, `search_knowledge`, `list_knowledge`, `get_knowledge`)
  - `chieko-research-server` (`create_research_session`, `add_research_note`, `collect_source`, `generate_research_report`)
  - `chieko-web-search-server` (`fetch_page`)
  - `chieko-filesystem-server` (`read_file`, `write_file`, `list_files`)
  - `chieko-obsidian-server` (`list_vault_notes`, `read_vault_note`, `write_vault_note`, `search_vault`)
  - `chieko-harness-server` (`research_start`, `research_next`, `research_submit`)

### 3. Secure-by-Default Boundaries ([ADR-013](docs/adr/ADR-013-secure-by-default.md))

| Surface | Protection | Crate |
|---|---|---|
| Path traversal | `safe_join(root, rel)` blocks `..`, absolute paths, `\`, NUL, symlinks escaping root, and sibling prefixes (`vault-evil`) | `kit-safe-path`, `mcp-filesystem`, `mcp-obsidian` |
| SSRF & web fetching | `http`/`https` only, no URL credentials, private/loopback/metadata/IPv4-in-IPv6 IPs blocked before connect and via filtered DNS pinning, redirect hops revalidated, `.no_proxy()`, streaming byte caps, text-only MIME | `kit-web-fetch`, `kit-llm` |
| Read-only & file caps | `CHIEKO_READ_ONLY=1` blocks mutating MCP tools; `read_file` capped at 1 MiB (`MCP-10`); `search_vault` returns relative paths only (`MCP-8`) | `kit-mcp`, `mcp-filesystem`, `mcp-obsidian` |
| Web API (`chieko-web`) | Binds `127.0.0.1:8080` by default; `HostGuard` active on loopback (`403` on forged `Host`/`Origin`); non-loopback bind **refuses to start** without `CHIEKO_WEB_TOKEN` (constant-time Bearer check, `/health` open); 1 MiB body limit (`413`) | `chieko-web` |
| Code safety | `#![forbid(unsafe_code)]`; `unwrap`/`expect`/`panic`/`print_stdout` linted as warnings and compiled with `-D warnings` in CI | Workspace lints (`Cargo.toml`) |

### 4. Vendor-Agnostic LLM Layer & Model Discovery (`kit-llm`)

- **Provider contract**: `LlmProvider`, `LlmRequest`, `LlmEvent`, explicit `Capabilities` (`Support::{Supported, Unsupported, Unknown}`), incremental `SseParser`, and `Transport` (GET/POST) reusing `kit_web_fetch::is_forbidden_ip` with DNS pinning, body size/timeout limits, API key redaction, and explicit `EndpointPolicy` opt-in for loopback/private hosts.
- **Adapters**:
  - `OpenAiWireAdapter` with presets for OpenAI, OpenRouter, NVIDIA NIM, and xAI.
  - `GeminiAdapter` (Interactions API & GenerateContent; header auth `x-goog-api-key`).
  - `AnthropicAdapter` (`/v1/messages`, `x-api-key`, `anthropic-version: 2026-10-21`, `output_config.format` enforcing `additionalProperties: false`).
- **Model discovery (`ModelLister`)**: implemented across all 3 adapters (`src/models.rs`: `ModelInfo`, `Lifecycle`, 4 pure parsers, pagination with `MAX_PAGES = 20`, `MAX_MODELS = 5000`, repeated-cursor guard, 404 → `Unsupported("listing")`).
- *Pending in Wave 4B*: `thought_signature` / `previous_interaction_id` for Gemini 3.x multi-turn tool loops and Anthropic `thinking` block round-trips.

### 5. Deterministic Router & Rubric Judge (`kit-router`)

- Pure, deterministic `RoutePolicy` evaluating privacy class, locality, capability requirements, budget limits, cooldowns, and retry/fallback scheduling with `backon`.
- Deterministic verifiers and strict pointwise `RubricJudge` for structured quality scoring (human calibration pending end-to-end validation).

### 6. Knowledge Graph (`chieko-knowledge-graph`)

- Implements [ADR-003](docs/adr/ADR-003-knowledge-graph-architecture.md) Alternative A: `petgraph::stable_graph::StableDiGraph` as an in-process algorithm cache backed by SQLite WAL (`GraphStore`, sharing the `graph_entities` / `graph_edges` DDL of `chieko-store`).
- Synchronous regex `EntityExtractor` (`URL`, `EMAIL`, `ACRONYM`, `VERSION` with `KG-6`/`KG-7` fixes).
- Deterministic analytics independent of insertion order: `hubs` / `hubs_by(DegreeMetric, limit)`, bit-for-bit deterministic `pagerank` / `pagerank_unweighted`, `entities_by_type`, `stats`, `subgraph_by_type`, `induced_subgraph`, plus transactional `remove_entity` / `remove_relationship`. Zero `unwrap`/`expect` in production code.
- *Pending in Wave 4B*: CLI (`chieko graph`), Web API (`/api/v1/graph`), and MCP (`graph_hubs`, `graph_neighbors`) wiring.

### 7. Article Generator (`chieko-article-generator`)

- Pure-Rust deterministic renderer (`ArticleGenerator::generate`, `generate_outline`) supporting all 5 article formats (`Technical`, `BlogPost`, `ExecutiveSummary`, `LinkedInPost`, `ResearchReport`) with byte-for-byte parity against the legacy Jinja2 templates (`D-ag-2`).
- Deterministic tag ordering (`IndexMap`, `AG-1`), safe YAML title escaping (`AG-2`), injected clock (`AG-4`), and UTF-8 safe char truncation (`AG-6`).
- *Pending in Wave 4B*: CLI (`chieko article`), Web API, and MCP wiring.

### 8. Exportable Memory (`kit-memory-export`)

- Pure projection of FSM event logs into three pluggable formats: **OKF v0.3**, **Agent Skill (`SKILL.md`)**, and **SessionStart Brief** (`< 9k` chars).
- Atomic content-hash writes (`write_atomic_if_changed`, `.chieko-projection-hash`) and hook execution contract.
- Wired into `chieko memory export/verify/brief` (`chieko-cli`) and `Effect::ExportMemory` via `MemoryExportSink` (`BundleMemoryExporter`, `OffThreadMemoryExporter`) in `chieko-executor`.
- *Pending in Wave 4B*: configuration wiring of `BundleMemoryExporter` in `chieko-mcp-harness`, external hooks (`HookRan`), and human-review annotations (`human-reviewed`).

### 9. Layered Settings & Model Selection (`ADR-016` / `chieko-settings`)

> **Status:** `kit-llm::ModelLister`, `crates/settings` (`chieko-settings`, 60 testes) e [`docs/settings.md`](docs/settings.md) estão **implementados**; a exposição nos subcomandos `chieko models …` / `chieko settings schema` / `--byok` da CLI entra na **Onda 4C**.

- **Layered config**: user scope `~/.chieko/settings.json` + workspace scope `./.chieko/settings.json` with hand-written JSON Schema (`settings_json_schema()`).
- **Fail-closed trust boundary**: workspace settings **cannot** define or override `llm.providers` (`base_url`, key reference, loopback/private opt-in, `preset`), blocking API key exfiltration from cloned repositories.
- **No secrets on disk**: API keys are referenced indirectly via `KeyRef { env }` (process environment only); error messages and `Debug` are redacted.
- **Separate catalog cache**: `~/.chieko/cache/models.db` (`PRAGMA user_version = 1`, fail-closed on newer versions) stores redacted discovery responses offline without altering `chieko.db` ([ADR-011](docs/adr/ADR-011-storage-data-contract-markdown-sqlite.md)).
- **Planned CLI surface (Onda 4C)**: `chieko models refresh/list/select/add/remove/show/check`, `chieko settings schema`, and `chieko research ... --byok`.

---

## Core Data Flows

### Adding & Searching Knowledge

```text
Agent / CLI / HTTP
  → chieko-knowledge-server | chieko knowledge | chieko-web
    → chieko-store::Vault::add_item()
        → kit-frontmatter::emit() + atomic tmp/fsync/rename → ~/.chieko/vault/<uuid>.md
        → SQLite WAL upsert (items + tags + FTS5)           → ~/.chieko/chieko.db

Search:
  → chieko-store::Vault::search()
      → chieko-store::fts (sanitized FTS5 + ORDER BY rank)
      → loads matching Markdown items from vault
```

### Durable Research Run (Harness or BYOK)

```text
1. research_start (or ByokRunner::run) → Event::Started { at } → kit-fsm-sqlite v2
2. HarnessDriver executes local effects (Fetch via kit-web-fetch SSRF guard)
3. Harness mode returns Search/CallLlm tasks (deterministic task_id); BYOK mode calls kit-router → kit-llm
4. research_submit validates & reduces Event::LlmOutput / SearchResult → persists to fsm_events
5. Phase::Persisting → Effect::Persist (VaultPersister, UUIDv5) → Event::Persisted { at }
6. Effect::ExportMemory → MemoryExportSink (Noop or BundleMemoryExporter → OKF / SKILL.md / Brief)
7. Event::MemoryExported → Phase::Done (process restart at any step resumes from fsm_events / fsm_snapshots)
```

---

## Technology Stack (Rust Workspace)

| Component | Technology |
|---|---|
| Language & Edition | Rust (Edition 2024, `rustc 1.100.1`, resolver 3) |
| Async Runtime | `tokio` (`spawn_blocking` isolating synchronous SQLite I/O) |
| MCP SDK | `rmcp` 3.13 behind `kit-mcp` seam (dual-era stdio; Streamable-HTTP in Phase 6 Hosted) |
| HTTP Client & HTML | `reqwest` 0.13 (`rustls`) + `scraper` 0.29 + custom SSRF DNS pinning |
| Storage & Index | Markdown + `serde_yaml_ng` 0.10 (`kit-frontmatter`) + `rusqlite` 0.43 (`bundled`, WAL, FTS5) |
| Knowledge Graph | `petgraph` 0.8 (`StableDiGraph`) + SQLite WAL (`GraphStore`) |
| Web API | `axum` 0.8 + `tower` 0.5 |
| CLI | `clap` 4 + `comfy-table` 8 |
| Resilience & Hashing | `backon` (router fallback/retry), `sha2` 0.11, `uuid` 1 (v4/v5) |
| Observability | `tracing` + `tracing-subscriber` (stderr only in MCP servers; stdout reserved for JSON-RPC) |
| Parity & Quality Gates | `parity-tests` (48-case golden corpus), `clippy -D warnings`, `rustfmt`, `scripts/check-kit-independence.sh` |

---

## Legado Python (`.legacy-python/`)

A implementação original em Python 3.13+ (`uv` workspaces: `packages/`, `mcp/`, `apps/`, `tests/`, `pyproject.toml`) foi movida com `git mv` para [`.legacy-python/`](.legacy-python/) preservando o histórico Git.

- **Papel atual:** oráculo de paridade para o golden corpus em `tests/golden/` (gerado via `scripts/golden/generate.py` e verificado por `crates/parity-tests` nos dois sentidos de interoperabilidade).
- **Mudanças deliberadas frente ao legado:** documentadas por ID (`MCP-*`, `WEB-*`, `KB-*`, `RE-*`, `CLI-*`, `FMT-*`, `KG-*`, `AG-*`) em [`docs/rust-migration/CHANGELOG-vs-python.md`](docs/rust-migration/CHANGELOG-vs-python.md).
- **Regra de remoção (Fase 7):** `.legacy-python/` será removido (`git rm -r .legacy-python`) **somente após validar tudo** em ponta a ponta (app funcional local da Onda 4B completo, testes e clientes MCP reais validados e CI Rust único verde).
