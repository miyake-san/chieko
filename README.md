# Chieko (知恵庫) — AI-powered Research Operating System

[![CI](https://github.com/miyake-san/chieko/actions/workflows/ci.yml/badge.svg)](https://github.com/miyake-san/chieko/actions/workflows/ci.yml)
[![Python 3.13+](https://img.shields.io/badge/python-3.13+-blue.svg)](https://www.python.org/downloads/)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

> **Chieko** (知恵庫, "Wisdom Vault") is an open-source, AI-powered Research Operating System built on the [Model Context Protocol (MCP)](https://modelcontextprotocol.io). It helps AI agents collect, organize, search, synthesize, and reuse knowledge across research sessions.

> [!WARNING]
> **Migração em andamento: Python (`.legacy-python/`) → Rust (`crates/`).** O código Python foi movido para
> [`.legacy-python/`](.legacy-python/) (temporário, será apagado ao fim da migração) e o Cargo workspace
> em [`crates/`](crates/README.md) o reescreve em Rust. Comece por
> [`docs/rust-migration/00-iniciar-migracao-rust.md`](docs/rust-migration/00-iniciar-migracao-rust.md)
> (arquitetura em Mermaid, validação das pesquisas, propostas de ADR 007–015) e por [`MEMORY.md`](MEMORY.md)
> (estado atual). Os comandos `uv run ...` abaixo valem para o legado: rode-os dentro de `.legacy-python/`.

---

## ✨ What is Chieko?

Chieko is a **modular knowledge platform** designed from the ground up for AI-first workflows. It provides:

- 📚 **Persistent knowledge management** — Markdown-first, Obsidian-compatible vault
- 🔍 **Full-text & semantic search** — SQLite FTS5 + vector search abstraction
- 🧪 **Research session workflows** — structured research with citation tracking
- ✍️ **Article generation** — technical articles, blog posts, executive summaries
- 🕸️ **Knowledge graph** — entity extraction, relationship mapping
- 🤖 **MCP-native** — every feature is accessible through MCP tools
- 🔗 **GitHub Copilot & Claude integration** — built-in instructions and examples

---

## 🏗️ Architecture

**Legacy (Python, em `.legacy-python/`)** — monorepo [uv workspaces](https://docs.astral.sh/uv/concepts/workspaces/). **Alvo (Rust)**: Cargo workspace em `crates/`, ver o diagrama Mermaid em [`docs/rust-migration/00-iniciar-migracao-rust.md`](docs/rust-migration/00-iniciar-migracao-rust.md#1-arquitetura-alvo-rust).

```
chieko/
├── .legacy-python/   # Python legado (packages/ mcp/ apps/ tests/ pyproject.toml) — apagar na Fase 7
├── crates/           # Cargo workspace (Rust): kit-* genéricos e chieko-* de domínio
├── tests/golden/     # corpus de paridade Python x Rust
├── docs/             # adr/ · research/ · rust-migration/
└── MEMORY.md         # estado e handoffs da migração
```

Estrutura do legado (os caminhos abaixo são relativos a `.legacy-python/`):

```
.legacy-python/
├── packages/
│   ├── core/              # Base models, interfaces, config
│   ├── knowledge-base/    # Markdown storage + SQLite FTS
│   ├── research-engine/   # Sessions, citations, reports
│   ├── article-generator/ # Article/blog/summary generation
│   └── knowledge-graph/   # Entity extraction, NetworkX graph
│
├── mcp/
│   ├── research-server/   # MCP tools for research workflows
│   ├── knowledge-server/  # MCP tools for knowledge vault
│   ├── web-search-server/ # MCP web page fetching
│   ├── filesystem-server/ # Safe filesystem MCP access
│   └── obsidian-server/   # Obsidian vault integration
│
├── apps/
│   ├── cli/               # `chieko` command-line interface
│   └── web/               # FastAPI REST API
│
├── tests/                 # pytest test suite
├── examples/              # Usage examples and workflows
└── docs/                  # Extended documentation
```

See [ARCHITECTURE.md](ARCHITECTURE.md) for a full architectural overview. Foundational architecture
decisions (platform topology, storage, knowledge graph, MCP transport, orchestration, ingestion) are
recorded as Architecture Decision Records (ADRs) under [`docs/adr/`](docs/adr/README.md), following a
Specification-Driven Development process with mandatory skeptical ("Grill Me") review of every
alternative.

---

## 🚀 Quick Start

### Prerequisites

- *(legado, dentro de `.legacy-python/`)* Python 3.13+
- [uv](https://docs.astral.sh/uv/) package manager

```bash
# Install uv
curl -LsSf https://astral.sh/uv/install.sh | sh

# Clone the repository
git clone https://github.com/miyake-san/chieko.git
cd chieko

# Python legado: entre em .legacy-python/
cd .legacy-python

# Install all workspace dependencies
uv sync --all-packages

# Run the CLI
uv run chieko --help
```

### First Steps

```bash
# Add a knowledge item
uv run chieko knowledge add "MCP Overview" \
  "The Model Context Protocol enables AI agents to communicate." \
  --tags mcp ai --summary "MCP intro"

# Search the vault
uv run chieko knowledge search "Model Context Protocol"

# Create a research session
uv run chieko research new "AI Research 2025" \
  --description "Exploring the latest AI developments"

# Generate a research report
uv run chieko research report <session-id>
```

---

## 🤖 MCP Integration

### For GitHub Copilot

Add to `.vscode/settings.json` (legado Python: o `uv` precisa rodar dentro de `.legacy-python/`):

```json
{
  "github.copilot.chat.mcp.servers": {
    "chieko-knowledge": {
      "command": "uv",
      "args": ["--directory", ".legacy-python", "run", "chieko-knowledge-server"]
    },
    "chieko-research": {
      "command": "uv",
      "args": ["--directory", ".legacy-python", "run", "chieko-research-server"]
    }
  }
}
```

### For Claude Desktop

Add to `~/Library/Application Support/Claude/claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "chieko-knowledge": {
      "command": "uv",
      "args": ["--directory", "/path/to/chieko/.legacy-python", "run", "chieko-knowledge-server"]
    },
    "chieko-research": {
      "command": "uv",
      "args": ["--directory", "/path/to/chieko/.legacy-python", "run", "chieko-research-server"]
    }
  }
}
```

---

## 🗂️ Obsidian Integration

Chieko stores all knowledge as Obsidian-compatible Markdown:

- **YAML frontmatter** — `id`, `title`, `tags`, `sources`, `created_at`
- **Wikilinks** — `[[Note Title]]` are parsed and indexed
- **Graph-ready** — notes link to each other for Obsidian's Graph View

Point Obsidian at your Chieko vault:

```bash
export CHIEKO_VAULT_PATH=~/Documents/ObsidianVault
export CHIEKO_OBSIDIAN_VAULT_PATH=~/Documents/ObsidianVault
uv run chieko-obsidian-server
```

---

## 📖 MCP Available Tools

| Server | Tool | Description |
|--------|------|-------------|
| `knowledge-server` | `add_knowledge` | Add an item to the vault |
| `knowledge-server` | `search_knowledge` | Full-text search |
| `knowledge-server` | `list_knowledge` | Paginated listing |
| `knowledge-server` | `get_knowledge` | Get by ID |
| `research-server` | `create_research_session` | Start a research session |
| `research-server` | `add_research_note` | Add notes to a session |
| `research-server` | `collect_source` | Fetch & save a web source |
| `research-server` | `generate_research_report` | Generate Markdown report |
| `web-search-server` | `fetch_page` | Fetch and extract web page content |
| `filesystem-server` | `read_file` | Read a file from vault |
| `filesystem-server` | `write_file` | Write a file to vault |
| `filesystem-server` | `list_files` | List vault directory |
| `obsidian-server` | `list_vault_notes` | List Obsidian vault notes |
| `obsidian-server` | `read_vault_note` | Read a vault note |
| `obsidian-server` | `write_vault_note` | Write a vault note |
| `obsidian-server` | `search_vault` | Search vault by keyword |

---

## 🔧 Configuration

Chieko is configured via environment variables (prefix `CHIEKO_`):

| Variable | Default | Description |
|----------|---------|-------------|
| `CHIEKO_VAULT_PATH` | `~/.chieko/vault` | Knowledge vault directory |
| `CHIEKO_DB_PATH` | `~/.chieko/chieko.db` | SQLite database path |
| `CHIEKO_ENABLE_VECTOR_SEARCH` | `false` | Enable vector/semantic search |
| `CHIEKO_LLM_PROVIDER` | `openai` | LLM provider for generation |
| `CHIEKO_LLM_MODEL` | `gpt-4o` | LLM model name |
| `CHIEKO_LLM_API_KEY` | — | LLM API key |
| `CHIEKO_OBSIDIAN_VAULT_PATH` | — | Path to Obsidian vault |

---

## 🧪 Development

Python (legado), dentro de `.legacy-python/`; para o Rust veja [`crates/README.md`](crates/README.md).

```bash
cd .legacy-python

# Install dev dependencies
uv sync --all-packages

# Run tests
uv run pytest

# Lint
uv run ruff check .
uv run ruff format --check .

# Type check
uv run mypy packages/ mcp/ apps/

# Install pre-commit hooks
uv run pre-commit install
```

---

## 📚 Documentation

- [MEMORY.md](MEMORY.md) — Estado da migração e fluxo de handoffs
- [docs/rust-migration/](docs/rust-migration/README.md) — Plano, handoffs 01–10 e propostas de ADR para Rust
- [docs/research/](docs/research/README.md) — Pesquisas e validação
- [ARCHITECTURE.md](ARCHITECTURE.md) — System architecture and design decisions
- [docs/adr/](docs/adr/README.md) — Architecture Decision Records (ADRs) for foundational design decisions
- [CONTRIBUTING.md](CONTRIBUTING.md) — How to contribute to Chieko
- [ROADMAP.md](ROADMAP.md) — Project roadmap and phases
- [.legacy-python/examples/](.legacy-python/examples/) — Usage examples and workflow demos (legado)
- [examples/copilot/](examples/copilot/README.md) — Copilot usage example
- [crates/](crates/README.md) — Cargo workspace (Rust)

---

## 🗺️ Roadmap

| Phase | Status | Focus |
|-------|--------|-------|
| Phase 1 | 🚧 In Progress | Knowledge Vault |
| Phase 2 | 📋 Planned | Research Automation |
| Phase 3 | 📋 Planned | Knowledge Graph |
| Phase 4 | 📋 Planned | Article Generation |
| Phase 5 | 📋 Planned | Multi-Agent Collaboration |

See [ROADMAP.md](ROADMAP.md) for details.

---

## 🤝 Contributing

We welcome contributions! See [CONTRIBUTING.md](CONTRIBUTING.md) to get started.

---

## 📄 License

MIT License — see [LICENSE](LICENSE) for details.

---

## 🙏 Acknowledgments

Built with:
- [Model Context Protocol](https://modelcontextprotocol.io) by Anthropic
- [uv](https://docs.astral.sh/uv/) by Astral
- [Pydantic](https://docs.pydantic.dev/)
- [NetworkX](https://networkx.org/)
- [FastAPI](https://fastapi.tiangolo.com/)
