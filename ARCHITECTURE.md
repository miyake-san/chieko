# Architecture — Chieko (知恵庫)

## Overview

Chieko is designed as a **modular, AI-first Research Operating System** built on the Model Context Protocol (MCP). Its architecture separates concerns into independent packages that can be used standalone or composed together.

---

## Migração em andamento: Python (`.legacy-python/`) → Rust (`crates/`)

Este documento descreve a arquitetura da implementação **Python legada**, hoje em
[`.legacy-python/`](.legacy-python/) (os caminhos `packages/`, `mcp/` e `apps/` abaixo são relativos a
essa pasta). Em paralelo, o Cargo workspace em [`crates/`](crates/README.md) reescreve a plataforma
em Rust (camada genérica `kit-*` + domínio `chieko-*`). A arquitetura-alvo, a validação das pesquisas
e as propostas de ADR estão em
[`docs/rust-migration/00-iniciar-migracao-rust.md`](docs/rust-migration/00-iniciar-migracao-rust.md);
o estado atual e as pendências estão em [`MEMORY.md`](MEMORY.md).

---

## Design Principles

| Principle | Description |
|-----------|-------------|
| **AI-first** | Every component is designed to be consumed by AI agents via MCP |
| **Open source** | MIT licensed; community-driven development |
| **MCP-native** | All capabilities exposed as MCP tools |
| **Markdown-first** | Knowledge stored as human-readable Markdown files |
| **Vendor agnostic** | Abstraction interfaces for LLMs, vector DBs, graph DBs |
| **Local-first** | Works fully offline; cloud sync is optional |
| **Extensible** | Plugin-friendly architecture with clear interfaces |

---

## Architecture Decision Records

Foundational architecture decisions (platform topology, storage, knowledge graph, MCP transport,
orchestration, ingestion) are recorded as Architecture Decision Records (ADRs) under
[`docs/adr/`](docs/adr/README.md), following a Specification-Driven Development process with
mandatory skeptical ("Grill Me") review of every alternative. This document describes the
resulting architecture; see the ADRs for the alternatives considered and the rationale behind
each decision.

---

## Layer Architecture

Diagrama do legado Python; os caminhos `packages/`, `mcp/` e `apps/` são relativos a `.legacy-python/`.

```
┌────────────────────────────────────────────────────────┐
│                    MCP Servers Layer                    │
│  research-server │ knowledge-server │ obsidian-server  │
│  web-search-server │ filesystem-server                  │
└───────────────────────────┬────────────────────────────┘
                            │ uses
┌───────────────────────────▼────────────────────────────┐
│                  Application Layer                      │
│           apps/cli (Click)  │  apps/web (FastAPI)      │
└───────────────────────────┬────────────────────────────┘
                            │ uses
┌───────────────────────────▼────────────────────────────┐
│                   Packages Layer                        │
│  article-generator │ research-engine │ knowledge-graph  │
│           knowledge-base                                │
└───────────────────────────┬────────────────────────────┘
                            │ uses
┌───────────────────────────▼────────────────────────────┐
│                     Core Layer                          │
│   chieko-core: models, interfaces, config, logging      │
└────────────────────────────────────────────────────────┘
```

---

## Package Responsibilities

### `.legacy-python/packages/core` — Foundation

The core package defines the shared data models and **abstract interfaces** that all other packages depend on. It has minimal runtime dependencies (only Pydantic and structlog).

Key components:
- `models.py` — Pydantic models: `KnowledgeItem`, `ResearchSession`, `Source`, `Tag`, `Article`, `Entity`, `Relationship`
- `interfaces.py` — Abstract base classes: `KnowledgeBaseInterface`, `VectorSearchInterface`, `KnowledgeGraphInterface`, `ResearchEngineInterface`, `ArticleGeneratorInterface`
- `config.py` — `ChiekoConfig` using pydantic-settings with `CHIEKO_` env prefix
- `logging.py` — Structured logging via structlog

### `.legacy-python/packages/knowledge-base` — Storage

Implements the `KnowledgeBaseInterface` with:
- **Markdown files** for human-readable, Obsidian-compatible storage
- **SQLite + FTS5** for fast full-text search and metadata queries
- **Tag management** with many-to-many item-tag relationships

Storage format:
```markdown
---
id: "550e8400-e29b-41d4-a716-446655440000"
title: "My Knowledge Note"
tags: [ai, research]
created_at: "2025-01-01T00:00:00"
---

# My Knowledge Note

Content with [[wikilinks]] and #tags.
```

### `.legacy-python/packages/research-engine` — Research Workflows

Manages the full research lifecycle:
- `ResearchSessionManager` — CRUD for research sessions in SQLite
- `SourceCollector` — HTTP fetching and HTML parsing of web sources
- `CitationTracker` — Citation key management and bibliography formatting
- `ReportGenerator` — Structured Markdown report generation

### `.legacy-python/packages/article-generator` — Content Generation

Scaffold-based article generation (LLM integration via override):
- `ArticleGenerator` — Generates structured articles from `KnowledgeItem` lists
- `TemplateEngine` — Jinja2 templates for each `ArticleType`

Article types: `TECHNICAL`, `BLOG_POST`, `EXECUTIVE_SUMMARY`, `LINKEDIN_POST`, `RESEARCH_REPORT`

### `.legacy-python/packages/knowledge-graph` — Graph Intelligence

Entity and relationship management:
- `NetworkXGraph` — Implements `KnowledgeGraphInterface`; per [ADR-003](docs/adr/ADR-003-knowledge-graph-architecture.md), entities and relationships are persisted as tables (`graph_entities`, `graph_edges`) in the shared `KnowledgeDatabase` (`.legacy-python/packages/knowledge-base`) rather than a standalone graph database. NetworkX itself is used only as an in-process algorithm cache — `load()` rebuilds it from the database on demand.
- `EntityExtractor` — Regex-based entity extraction (URL, email, acronym, version)
- Future: Neo4j backend via the same interface

---

## MCP Server Architecture

Each MCP server is a standalone Python package that:
1. Creates a `mcp.server.Server` instance
2. Registers tools via `@server.list_tools()` and `@server.call_tool()`
3. Runs over stdio for universal MCP client compatibility

```
MCP Client (Copilot / Claude / Cursor)
    │
    │ stdio (JSON-RPC)
    ▼
chieko-{name}-server (Python process)
    │
    │ Python imports
    ▼
chieko-core + chieko-knowledge-base + ...
    │
    │ reads/writes
    ▼
~/.chieko/vault/ (Markdown files)
~/.chieko/chieko.db (SQLite)
```

---

## Data Flow

### Adding Knowledge

```
User/Agent → MCP add_knowledge tool
    → KnowledgeVault.add_item()
        → MarkdownStorage.save()    # writes .md file
        → KnowledgeDatabase.upsert_item()  # indexes in SQLite FTS5
```

### Searching Knowledge

```
User/Agent → MCP search_knowledge tool
    → KnowledgeVault.search()
        → FullTextSearch.search()
            → KnowledgeDatabase.full_text_search()  # FTS5 query
            → MarkdownStorage.load()  # reads .md files for results
```

### Research Session Workflow

```
1. create_research_session → ResearchSessionManager.create_session()
2. collect_source → SourceCollector.fetch_url() + add_source()
3. add_research_note → ResearchSessionManager.add_note()
4. generate_research_report → ReportGenerator.generate()
```

---

## Extension Points

### Custom LLM Backend (Article Generation)

```python
from chieko_article_generator.generator import ArticleGenerator
from chieko_core.models import Article, ArticleType, KnowledgeItem

class MyLLMArticleGenerator(ArticleGenerator):
    async def generate(self, knowledge_items, article_type, title=None, ...) -> Article:
        # Call your LLM API here
        ...
```

### Custom Vector Search

```python
from chieko_core.interfaces import VectorSearchInterface

class ChromaVectorSearch(VectorSearchInterface):
    async def index_item(self, item): ...
    async def semantic_search(self, query, limit=10): ...
    async def delete_index(self, item_id): ...
```

### Custom Knowledge Graph Backend

```python
from chieko_core.interfaces import KnowledgeGraphInterface

class Neo4jGraph(KnowledgeGraphInterface):
    async def add_entity(self, entity): ...
    async def add_relationship(self, relationship): ...
    ...
```

---

## Technology Stack

| Component | Technology |
|-----------|-----------|
| Language | Python 3.13+ |
| Package manager | uv (workspaces) |
| Data models | Pydantic v2 |
| Database | SQLite (aiosqlite) + FTS5 |
| File storage | Markdown + YAML frontmatter |
| Graph engine | NetworkX (default), Neo4j (future) |
| MCP framework | `mcp` Python SDK |
| Web API | FastAPI + uvicorn |
| CLI | Click + Rich |
| Logging | structlog |
| Testing | pytest + pytest-asyncio |
| Linting | Ruff |
| Type checking | mypy |
| CI | GitHub Actions |
