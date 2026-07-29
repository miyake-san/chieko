# Chieko — GitHub Copilot Instructions

## Project Overview

**Chieko (知恵庫)** is an AI-powered Research Operating System built on MCP (Model Context Protocol).

- **Language**: Python 3.13+
- **Package manager**: uv (workspaces)
- **Architecture**: Modular monorepo

## Repository Structure

```
packages/core/              # chieko-core: base models and interfaces
packages/knowledge-base/    # chieko-knowledge-base: Markdown + SQLite storage
packages/research-engine/   # chieko-research-engine: sessions and citations
packages/article-generator/ # chieko-article-generator: content generation
packages/knowledge-graph/   # chieko-knowledge-graph: graph operations
mcp/*/                      # MCP servers (one per sub-directory)
apps/cli/                   # Click CLI
apps/web/                   # FastAPI web app
tests/                      # pytest test suite
```

## Coding Conventions

- Always use `from __future__ import annotations` at the top of every module
- Use Pydantic v2 models for all data structures (prefer `model_dump(mode="json")`)
- Use `async/await` for all I/O operations
- Use `structlog` for logging (not `logging` directly)
- All public APIs must have type annotations and docstrings
- Use `UUID` from `uuid` for all IDs; use `uuid4()` as default
- Use `aiosqlite` for async SQLite access
- Prefer `pathlib.Path` over `str` for filesystem paths
- Line length: 100 characters
- Python 3.13+ features are encouraged (e.g., `str | None` instead of `Optional[str]`)

## MCP Server Pattern

All MCP servers follow this pattern:

```python
from mcp.server import Server
import mcp.types as types

def create_server() -> Server:
    server = Server("chieko-{name}-server")

    @server.list_tools()
    async def list_tools() -> list[types.Tool]:
        return [types.Tool(name="...", description="...", inputSchema={...})]

    @server.call_tool()
    async def call_tool(name: str, arguments: dict) -> list[types.TextContent]:
        ...

    return server
```

## Testing Conventions

- Use `pytest` with `pytest-asyncio` (asyncio_mode = "auto")
- Use `tmp_path` fixture for all filesystem tests
- Integration tests go in `tests/integration/`
- Unit tests go in `tests/unit/`
- All async test methods should be `async def test_...`

## Key Models

```python
from chieko_core.models import (
    KnowledgeItem,   # A unit of knowledge
    ResearchSession, # A research session
    Source,          # A tracked source/citation
    Tag,             # A tag for categorization
    Article,         # A generated article
    Entity,          # A knowledge graph entity
    Relationship,    # A graph relationship
)
from chieko_core.config import ChiekoConfig
```

## Common Workflows

### Add knowledge via MCP

Ask Copilot:
> "Add a knowledge item about [topic] to my Chieko vault"

Copilot will use the `add_knowledge` tool from `chieko-knowledge-server`.

### Research a topic

Ask Copilot:
> "Create a research session about [topic] and fetch these URLs: [urls]"

Copilot will use `create_research_session`, `collect_source`, and `generate_research_report`.

### Generate an article

Ask Copilot:
> "Generate a technical article from my recent knowledge items about [topic]"

### Search existing knowledge

Ask Copilot:
> "Search my Chieko vault for everything about [topic]"

## Running Locally

```bash
uv sync --all-packages
uv run chieko --help
uv run pytest
uv run ruff check .
```
