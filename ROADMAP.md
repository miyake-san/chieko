# Roadmap — Chieko (知恵庫)

> **Estado atual (2026-12-10 · pós-Onda 4A):** O núcleo local da plataforma já está implementado em Rust no Cargo workspace [`crates/`](crates/README.md) (25 crates, Fases 0–5 em paridade + Onda 3 + Onda 4A concluídas). O plano técnico da migração está em [`docs/rust-migration/00-iniciar-migracao-rust.md`](docs/rust-migration/00-iniciar-migracao-rust.md) e o rastreamento detalhado em [`MEMORY.md`](MEMORY.md).
>
> **Regra de governança (2026-12-10):**
> 1. **Fechar primeiro o app funcional local (Onda 4B/4C)** — concluir `chieko-settings` (`ADR-016`), wiring CLI/Web/MCP, tool loops `thought_signature`/`thinking` e validação ponta a ponta com LLM real.
> 2. **Gatilho Phase 6 Hosted (`HTTP + OAuth`):** iniciar **após finalizar e validar o app funcional local**.
> 3. **Fase 7 (corte `.legacy-python/` + `cargo-dist`):** remover `.legacy-python/` **somente após validar tudo** ponta a ponta.

---

## Onda 4B / 4C — Fechamento do App Funcional Local (Próxima Entrega) 🚧 In Progress

**Goal**: Completar o wiring de produto, a descoberta/seleção de modelos em camadas e a validação ponta a ponta do app local antes de abrir a Phase 6 Hosted.

### Milestones

- [ ] **Settings em camadas e catálogo de modelos ([ADR-016](docs/adr/ADR-016-model-discovery-selection-and-settings.md) passos 2–6):** criar `crates/settings` (`chieko-settings`: `~/.chieko/settings.json` + `./.chieko/settings.json` fail-closed contra `llm.providers`, `KeyRef { env }`, cache SQLite `~/.chieko/cache/models.db`, resolução para `ModelCandidate` + `ByokProvider` delegando `ModelLister`)
- [ ] **CLI de modelos e BYOK:** expor `chieko models refresh/list/select/add/remove/show/check`, `chieko settings schema` e `chieko research … --byok` em `chieko-cli`
- [ ] **Tool loops & robustez em `kit-llm`:** capturar/repassar `thought_signature` em `ContentPart::ToolCall` (ou suportar `previous_interaction_id` como padrão no `GeminiAdapter`), devolver blocos `thinking` com assinatura na Anthropic e adicionar probe `#[ignore]` ao vivo de `list_models()` (Gemini/OpenRouter/NIM)
- [ ] **Wiring de Grafo e Artigos (CLI / Web / MCP):** ligar `chieko-knowledge-graph` (`chieko graph`, `/api/v1/graph`, tools MCP `graph_hubs`/`graph_neighbors`) e `chieko-article-generator` (`chieko article` / fluxo de geração)
- [ ] **Wiring final de memória exportável:** conectar `BundleMemoryExporter` via configuração em `chieko-mcp-harness`, hooks externos (`HookRan`) e leitura de verificações humanas (`human-reviewed`)
- [ ] **Validação ponta a ponta & aceite de ADRs:** executar `chieko models refresh` + pesquisa `--byok` e `chieko-harness-server` com LLM real, calibrar `RubricJudge`, atualizar `docs/settings.md`/`env.example` e promover ADR-003, ADR-008–011 e ADR-013–016 para `Accepted`

---

## Phase 1 — Knowledge Vault ✅ Core Local Implementado (Rust)

**Goal**: Build a robust, Obsidian-compatible, secure-by-default knowledge management system.

### Milestones

- [x] Core data models & config (`chieko-core`: `KnowledgeItem`, `Source`, `Tag`, `ResearchSession`, `ChiekoConfig`)
- [x] Markdown-first storage with deterministic YAML frontmatter (`kit-frontmatter`, escrita atômica `KB-12`, equivalência semântica `FMT-1`/`FMT-2`)
- [x] SQLite WAL metadata database with sanitized FTS5 full-text search & `ORDER BY rank` (`chieko-store`, `PRAGMA user_version = 1`)
- [x] Tag management system rewriting `.md` files (`KB-7`) & full `Vault::reindex` / `chieko reindex` (`KB-3`)
- [x] Wikilink parsing and indexing
- [x] `kit-mcp` consolidated on `rmcp` 3.13 (motor único sem `legacy_engine`, dual-era `2024-11-05`..`2026-07-28`, `CHIEKO_READ_ONLY=1`, tool budget) ([ADR-012](docs/adr/ADR-012-binary-topology-and-mcp-transport.md) `Accepted`)
- [x] `chieko-knowledge-server`, `chieko-filesystem-server` (`safe_join` + 1 MiB cap), `chieko-obsidian-server` (`safe_join` + caminhos relativos)
- [x] Rust CLI (`chieko knowledge add/search/list`, `chieko reindex`) & `chieko-web` (axum, `127.0.0.1:8080`, `HostGuard`, `CHIEKO_WEB_TOKEN` obrigatório fora de loopback, 1 MiB body limit)
- [x] Golden parity corpus (`tests/golden/`, 48 casos) + `crates/parity-tests` + GitHub Actions CI (`rust.yml` + `scripts/check-kit-independence.sh`)
- [ ] Web UI (frontend dedicado)
- [ ] Import dedicado de vaults Obsidian externos
- [ ] Export para JSON/CSV e sistema de plugins para backends customizados

---

## Phase 2 — Research Automation ✅ Core Local Implementado (Rust)

**Goal**: Automate the research lifecycle from source discovery to durable synthesis and report generation.

### Milestones

- [x] Research session management (SQLite transacional `BEGIN IMMEDIATE`, `chieko-store`)
- [x] Web source collection com defesa SSRF, DNS pinning, revalidação de redirect, teto de bytes e MIME texto (`kit-web-fetch`)
- [x] Citation tracking & deterministic Markdown report generation (`chieko-research`, paridade byte a byte com legado)
- [x] `chieko-research-server` & `chieko-web-search-server` MCP servers
- [x] Sans-IO `ResearchMachine` (`kit-fsm` + `chieko-research`) com `Effect::Persist` e `Effect::ExportMemory`
- [x] Durable SQLite event log v2 (`kit-fsm-sqlite`: `fsm_events` + `fsm_snapshots`, compactação monotônica e guarda fail-closed de `user_version`)
- [x] `chieko-executor` (`HarnessDriver` + `ByokRunner`) & `chieko-harness-server` (`research_start`/`research_next`/`research_submit`, retomada após reinício)
- [ ] RSS/Atom feed monitoring
- [ ] Arxiv/PubMed/GitHub connectors
- [ ] Scheduled research jobs & research session templates
- [ ] Research session sharing and collaboration

---

## Phase 3 — Knowledge Graph 🚧 CLI & Web Prontos / MCP Onda 4C

**Goal**: Build a queryable, deterministic knowledge graph for relationship discovery.

### Milestones

- [x] `Entity`, `EntityType`, `Relationship` models & `GraphStore` SQLite WAL compartilhando o DDL de `chieko-store` ([ADR-003](docs/adr/ADR-003-knowledge-graph-architecture.md))
- [x] `KnowledgeGraph` (`petgraph::stable_graph::StableDiGraph` em `chieko-knowledge-graph`) preservando arestas paralelas (`KG-1`), `find_path` (`KG-2`) e `get_neighbors` determinístico (`KG-3`)
- [x] Synchronous regex `EntityExtractor` (`KG-6`/`KG-7`/`KG-9`)
- [x] Deterministic analytics & mutations em `chieko-knowledge-graph`: `hubs`/`hubs_by`, `pagerank`/`pagerank_unweighted` bit-a-bit determinísticos, `entities_by_type`, `stats`, `subgraph_by_type`/`induced_subgraph`, `remove_entity`/`remove_relationship`, zero `unwrap` em `src/`
- [x] CLI (`chieko graph stats/hubs/pagerank/neighbors/path/extract`) e Web API read-only (`/api/v1/graph/{stats,hubs,pagerank,entities,entities/{id}/neighbors,path}`, protegido por `HostGuard` + `WEB-1`)
- [ ] MCP tools de grafo (`graph_hubs`, `graph_neighbors`) *(Onda 4C — decidir impacto na paridade do `chieko-knowledge-server`)*
- [ ] Automatic knowledge graph population from vault / research runs
- [ ] NLP/LLM-powered entity & relationship extraction
- [ ] Graph export (GraphML, Cypher) & optional external graph backend (Neo4j)

---

## Phase 4 — Article Generation & LLM Layer 🚧 Crates & Settings Prontos / CLI BYOK Onda 4C

**Goal**: Generate structured content and orchestrate vendor-agnostic LLM providers safely.

### Milestones

- [x] `chieko-article-generator` em Rust puro: 5 formatos (`Technical`, `BlogPost`, `ExecutiveSummary`, `LinkedInPost`, `ResearchReport`), `generate_outline`, paridade byte a byte com Jinja2 legado (`AG-1`..`AG-8`, `D-ag-2`) e wiring em CLI (`chieko article outline/generate`)
- [x] `kit-llm`: contrato `LlmProvider`/`Capabilities`/`SseParser`, `OpenAiWireAdapter` (OpenAI, OpenRouter, NVIDIA NIM, xAI), `GeminiAdapter`, `AnthropicAdapter`, guarda SSRF no `Transport` e `ModelLister` (descoberta paginada com 4 parsers puros)
- [x] `kit-router`: roteador determinístico (`RoutePolicy`, privacidade, orçamento, cooldown, fallback com `backon`) e `RubricJudge` estrito
- [x] `chieko-settings` ([ADR-016](docs/adr/ADR-016-model-discovery-selection-and-settings.md), [`docs/settings.md`](docs/settings.md)): `settings.json` em camadas fail-closed, `KeyRef { env }`, escrita atômica de `llm.models`, cache SQLite `models.db` e `ResolvedAdapter`
- [x] Probes ao vivo validados em Gemini (`gemini-3.5-flash-lite`), OpenRouter e NVIDIA NIM
- [ ] CLI `chieko models …`, `chieko settings schema`, `chieko research … --byok` e delegação de `ModelLister` em `ByokProvider` *(Onda 4C)*
- [ ] Tool loops `thought_signature`/`previous_interaction_id` (Gemini) e blocos `thinking` (Anthropic) + `list_models()` ao vivo em `live_probe.rs` *(Onda 4C)*
- [ ] Ollama local LLM preset/validação dedicada, multi-step refinement, DOCX/PDF export & article versioning

---

## Phase 5 — Exportable Memory & Multi-Agent Collaboration 🚧 Fundações Prontas

**Goal**: Persist and export verifiable agent memory across sessions and enable multi-agent research workflows.

### Milestones

- [x] `kit-memory-export`: projeção pura do event log para **OKF v0.3**, **Agent Skill (`SKILL.md`)** e **SessionStart Brief** (`< 9k` chars), escrita atômica por hash e contrato de hooks ([ADR-015](docs/adr/ADR-015-exportable-memory-and-componentization.md))
- [x] `chieko memory export/verify/brief` em `chieko-cli`
- [x] `Effect::ExportMemory` na `ResearchMachine` + `MemoryExportSink` (`BundleMemoryExporter`, `OffThreadMemoryExporter`) em `chieko-executor` (falha não-fatal preservando o relatório)
- [ ] Wiring de `BundleMemoryExporter` via `CHIEKO_MEMORY_EXPORT_DIR`/`CHIEKO_MEMORY_LICENSE` no `chieko-mcp-harness`, hooks externos (`HookRan`) e anotações `human-reviewed` *(Onda 4C)*
- [ ] Shared knowledge vault with conflict resolution
- [ ] Agent role system (researcher, writer, reviewer, fact-checker) & collaborative research sessions
- [ ] Human-in-the-loop approval workflows & agent activity audit
- [ ] Deeper native integrations (GitHub Copilot Workspace, Claude Projects, Cursor Rules)

---

## Phase 6 — Hosted / Team Mode (HTTP + OAuth) 📋 Planned (Gatilho: Pós-App Local)

**Goal**: Serve the MCP servers to remote and team clients with real authentication, without giving up the local-first stdio default.

> **Gatilho confirmado (2026-12-10):** iniciar **somente após finalizar e validar o app funcional local** (Onda 4B/4C). A v1 local permanece stdio-only com `chieko-web` em loopback ([ADR-004](docs/adr/ADR-004-mcp-transport-and-agent-interoperability.md), [ADR-013](docs/adr/ADR-013-secure-by-default.md) R3).

### Milestones

- [x] Define trigger (2026-12-10): start Phase 6 upon finishing the functional local app; scope/OAuth design will amend ADR-004/ADR-012 at that point
- [x] Adopt `rmcp` 3.13 as sole engine behind `kit-mcp` seam (legacy fallback removed in Wave 4A; verified against `crates/spikes` + `crates/parity-tests`, [ADR-012](docs/adr/ADR-012-binary-topology-and-mcp-transport.md))
- [ ] `AuthProvider` interface in the MCP layer (no-op locally; hosted mode without a real provider **fails closed at startup**)
- [ ] Streamable-HTTP transport: enable `rmcp`'s `transport-streamable-http-server` and mount it in `axum` behind our auth layer (`rmcp` OAuth is client-side; server-side token validation is ours)
- [ ] One real OAuth2/OIDC provider, with token validation, scopes per tool and a read-only gate for mutating tools
- [ ] Self-hosted deployment recipe (single container) as the default hosted path
- [ ] Threat model and acceptance tests for hosted mode (SSRF, multi-tenant vault isolation, token handling)
- [ ] Client verification (Claude, Copilot, Cursor) against the hosted endpoint

---

## Phase 7 — Cutover & Zero-Dependency Distribution 📋 Planned (Somente Após Validar Tudo)

**Goal**: Retire the legacy Python oracle and ship Chieko as a single zero-dependency Rust bundle.

> **Regra de corte confirmada (2026-12-10):** executar **somente após validar tudo** ponta a ponta (Fases 1–5 + núcleo local da Fase 6 / Onda 4B validados, golden corpus e paridade verdes em Rust, clientes MCP reais validados nos binários Rust e CI Rust único verde).

### Milestones

- [x] Reconcile D3 × D6 ([ADR-012](docs/adr/ADR-012-binary-topology-and-mcp-transport.md) `Accepted`): keep 8 domain binaries + single distribution bundle via `cargo-dist`
- [ ] Remove legacy Python code (`git rm -r .legacy-python`) and switch CI to Rust-only
- [ ] Package & publish zero-dependency release bundle with `cargo-dist`

---

## Future Ideas (Backlog)

- Browser extension for one-click source saving
- Mobile app for quick knowledge capture
- Voice-to-knowledge transcription & podcast/video transcript ingestion
- Slack/Teams bot integration
- Self-hosted cloud sync & opt-in public knowledge sharing
- AI-powered duplicate detection & knowledge decay tracking ("stale" notes)
- Multi-language support

---

## Contributing to the Roadmap

Have a feature idea? Open a [GitHub Discussion](https://github.com/miyake-san/chieko/discussions) or create a [Feature Request issue](https://github.com/miyake-san/chieko/issues).

We prioritize features based on:
1. Community demand (👍 reactions on issues)
2. Alignment with core design principles
3. Implementation feasibility and maintainability
