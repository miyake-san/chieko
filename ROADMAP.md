# Roadmap — Chieko (知恵庫)

This roadmap outlines the development phases for the Chieko platform.

> **Migração em andamento: Python (`.legacy-python/`) → Rust (`crates/`).** As fases abaixo foram
> escritas para a implementação Python, hoje em [`.legacy-python/`](.legacy-python/). O Cargo workspace
> em [`crates/`](crates/README.md) a reescreve em Rust; o plano em fases da migração está em
> [`docs/rust-migration/00-iniciar-migracao-rust.md`](docs/rust-migration/00-iniciar-migracao-rust.md)
> e o estado atual em [`MEMORY.md`](MEMORY.md). Os itens abaixo não foram reavaliados em função da migração.

---

## Phase 1 — Knowledge Vault 🚧 In Progress

**Goal**: Build a robust, Obsidian-compatible knowledge management system.

### Milestones

- [x] Core data models (`KnowledgeItem`, `Source`, `Tag`, `ResearchSession`)
- [x] Abstract interfaces for all major components
- [x] Markdown-first file storage with YAML frontmatter
- [x] SQLite metadata database with FTS5 full-text search
- [x] Tag management system
- [x] Wikilink parsing and indexing
- [x] `KnowledgeVault` — unified storage and search
- [x] `chieko-knowledge-server` MCP server
- [x] `chieko-filesystem-server` MCP server
- [x] `chieko-obsidian-server` MCP server
- [x] GitHub Actions CI pipeline
- [x] CLI (`chieko knowledge add/search/list`)
- [x] FastAPI REST API skeleton
- [ ] Web UI (React/Svelte frontend)
- [ ] Import from Obsidian vault
- [ ] Export to standard formats (JSON, CSV)
- [ ] Plugin system for custom storage backends

---

## Phase 2 — Research Automation 📋 Planned

**Goal**: Automate the research lifecycle from source discovery to report generation.

### Milestones

- [x] Research session management
- [x] Web source collection (HTTP + HTML parsing)
- [x] Citation tracking and bibliography generation
- [x] Markdown report generation
- [x] `chieko-research-server` MCP server
- [x] `chieko-web-search-server` MCP server
- [ ] RSS/Atom feed monitoring
- [ ] Arxiv/PubMed/GitHub integration
- [ ] Automated source summarization (LLM-powered)
- [ ] Research session sharing and collaboration
- [ ] Audit trail for source provenance
- [ ] Scheduled research jobs
- [ ] Research session templates

---

## Phase 3 — Knowledge Graph 📋 Planned

**Goal**: Build a queryable knowledge graph for relationship discovery.

### Milestones

- [x] `Entity` and `Relationship` models
- [x] `NetworkXGraph` — SQLite-backed graph store per [ADR-003](docs/adr/ADR-003-knowledge-graph-architecture.md); NetworkX is an in-process algorithm cache, not the persistence layer
- [x] Basic regex-based entity extraction
- [ ] NLP-powered entity extraction (spaCy / transformers)
- [ ] LLM-powered relationship extraction
- [ ] Graph visualization API
- [ ] Neo4j backend implementation
- [ ] Graph-based search ("find concepts related to X")
- [ ] Automatic knowledge graph population from vault
- [ ] Graph export (GraphML, Cypher)
- [ ] MCP tools for graph queries

---

## Phase 4 — Article Generation 📋 Planned

**Goal**: Generate high-quality content from research notes and knowledge items.

### Milestones

- [x] Article type system (`TECHNICAL`, `BLOG_POST`, `EXECUTIVE_SUMMARY`, `LINKEDIN_POST`, `RESEARCH_REPORT`)
- [x] Template-based article scaffolding (Jinja2)
- [x] `ArticleGenerator` with knowledge item aggregation
- [ ] OpenAI GPT-4o integration
- [ ] Anthropic Claude integration
- [ ] Ollama local LLM integration
- [ ] Multi-step refinement workflows
- [ ] SEO optimization hints
- [ ] Automatic citation insertion
- [ ] Output to DOCX, PDF
- [ ] MCP tools for article generation
- [ ] Article versioning

---

## Phase 5 — Multi-Agent Collaboration 📋 Planned

**Goal**: Enable multiple AI agents to collaborate on research and knowledge creation.

### Milestones

- [ ] Shared knowledge vault with conflict resolution
- [ ] Agent memory persistence across sessions
- [ ] Agent role system (researcher, writer, reviewer, fact-checker)
- [ ] Research task queue
- [ ] Agent-to-agent communication via MCP
- [ ] Human-in-the-loop approval workflows
- [ ] Collaborative research sessions
- [ ] Agent activity logging and audit
- [ ] Integration with GitHub Copilot Workspace
- [ ] Integration with Claude Projects
- [ ] Integration with Cursor Rules

---

## Phase 6 — Hosted / Team Mode (HTTP + OAuth) 📋 Planned

**Goal**: Serve the MCP servers to remote and team clients with real authentication, without
giving up the local-first stdio default.

> Hoje **fora do escopo da v1**: o v1 é stdio-only e o `chieko-web` só tem token bearer em loopback
> ([ADR-004](docs/adr/ADR-004-mcp-transport-and-agent-interoperability.md); [ADR-013](docs/adr/ADR-013-secure-by-default.md) R3).
> Entra no roadmap a pedido do dono (2026-12-09), com **gatilho definido em 2026-12-10: iniciar após finalizar e validar o app funcional local**.

### Milestones

- [x] Define trigger (2026-12-10): start Phase 6 upon finishing the functional local app; scope/OAuth design still needs an ADR update (004/012) at that point
- [ ] `AuthProvider` interface in the MCP layer (no-op locally; hosted mode without a real provider **fails closed at startup**)
- [x] Adopt `rmcp` behind the `kit-mcp` seam — implemented over `rmcp` 3.13 in `crates/kit/mcp` and verified against `crates/spikes` + `crates/parity-tests` ([ADR-012](docs/adr/ADR-012-binary-topology-and-mcp-transport.md), 2026-12-09)
- [ ] Streamable-HTTP transport: enable `rmcp`'s `transport-streamable-http-server` and mount it in axum behind our auth layer (the `rmcp` OAuth support is client-side; the server-side token validation is ours)
- [ ] One real OAuth2/OIDC provider, with token validation, scopes per tool and a read-only gate for mutating tools
- [ ] Self-hosted deployment recipe (single container) as the default hosted path
- [ ] Threat model and acceptance tests for the hosted mode (SSRF, multi-tenant vault isolation, token handling)
- [ ] Client verification (Claude, Copilot, Cursor) against the hosted endpoint

---

## Future Ideas (Backlog)

- Browser extension for one-click source saving
- Mobile app for quick knowledge capture
- Voice-to-knowledge transcription
- Podcast/video transcript ingestion
- Slack/Teams bot integration
- Self-hosted cloud sync
- Public knowledge sharing (opt-in)
- AI-powered duplicate detection
- Knowledge decay tracking ("stale" notes)
- Multi-language support

---

## Contributing to the Roadmap

Have a feature idea? Open a [GitHub Discussion](https://github.com/miyake-san/chieko/discussions) or create a [Feature Request issue](https://github.com/miyake-san/chieko/issues).

We prioritize features based on:
1. Community demand (👍 reactions on issues)
2. Alignment with core design principles
3. Implementation feasibility and maintainability
