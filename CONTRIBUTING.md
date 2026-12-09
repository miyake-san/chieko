# Contributing to Chieko

Thank you for your interest in contributing to Chieko (知恵庫)! This guide will help you get started.

---

## Code of Conduct

Be respectful, inclusive, and constructive. We follow the [Contributor Covenant](https://www.contributor-covenant.org/).

---

## Migração em andamento: Python (`.legacy-python/`) → Rust (`crates/`)

O código Python foi movido para [`.legacy-python/`](.legacy-python/) (temporário) e está sendo
reescrito em Rust no Cargo workspace [`crates/`](crates/README.md). Até a migração terminar, as duas
árvores coexistem: o CI Python (`.github/workflows/ci.yml`) roda dentro de `.legacy-python/` e o CI
Rust (`.github/workflows/rust.yml`) roda `cargo fmt`, `clippy`, `test` e o script de independência
do kit na raiz. Todos os comandos Python deste guia devem ser executados **dentro de
`.legacy-python/`**. Veja [`crates/README.md`](crates/README.md),
[`docs/rust-migration/00-iniciar-migracao-rust.md`](docs/rust-migration/00-iniciar-migracao-rust.md)
e [`MEMORY.md`](MEMORY.md) para o estado atual.

---

## Getting Started

### Prerequisites

- Python 3.13+ (legado, dentro de `.legacy-python/`)
- [uv](https://docs.astral.sh/uv/) package manager
- Git
- Toolchain Rust (versão fixada em [`rust-toolchain.toml`](rust-toolchain.toml)) para trabalhar em `crates/`

### Setup

```bash
# Fork and clone the repository
git clone https://github.com/YOUR_USERNAME/chieko.git
cd chieko

# Python (legado): tudo dentro de .legacy-python/
cd .legacy-python

# Install all dependencies (including dev tools)
uv sync --all-packages

# Install pre-commit hooks (a configuração fica na raiz: .pre-commit-config.yaml)
uv run pre-commit install

# Verify your setup
uv run pytest
uv run ruff check .
uv run mypy packages/ mcp/ apps/
```

Rust (a partir da raiz do repositório):

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
scripts/check-kit-independence.sh
```

---

## Project Structure

See [ARCHITECTURE.md](ARCHITECTURE.md) for a detailed explanation. Key directories:

```
.legacy-python/packages/   # Core Python packages (legado)
.legacy-python/mcp/        # MCP server implementations (legado)
.legacy-python/apps/       # CLI and Web applications (legado)
.legacy-python/tests/      # Test suite do legado
crates/                    # Cargo workspace (Rust): kit-* genéricos e chieko-* de domínio
tests/golden/              # Corpus de paridade Python x Rust
docs/                      # Documentation
.legacy-python/examples/   # Usage examples (legado)
```

---

## Development Workflow

### Branching

- `main` — stable, always deployable
- `develop` — integration branch
- Feature branches: `feature/your-feature-name`
- Bug fixes: `fix/short-description`

### Making Changes

1. Create a feature branch from `develop`:
   ```bash
   git checkout develop
   git checkout -b feature/my-feature
   ```

2. Make your changes. Follow the [code style](#code-style) guidelines.

3. Write or update tests (Python legado: dentro de `.legacy-python/`):
   ```bash
   cd .legacy-python
   uv run pytest tests/
   ```

4. Lint and type-check (Python legado: dentro de `.legacy-python/`):
   ```bash
   uv run ruff check . --fix
   uv run ruff format .
   uv run mypy packages/ mcp/ apps/
   ```

5. Commit with a clear message:
   ```bash
   git commit -m "feat: add vector search support to KnowledgeVault"
   ```

6. Push and open a Pull Request against `develop`.

---

## Code Style

### Python

- **Formatter**: Ruff (`ruff format`)
- **Linter**: Ruff (`ruff check`)
- **Type checker**: mypy (strict mode)
- **Line length**: 100 characters
- **Python version**: 3.13+ features encouraged

All public functions must have type annotations. Example:

```python
async def search(self, query: str, limit: int = 10) -> list[KnowledgeItem]:
    """Search knowledge items using full-text search."""
    ...
```

### Imports

- Use `from __future__ import annotations` in all modules
- Group imports: stdlib → third-party → local
- Use absolute imports within the monorepo

### Docstrings

- All public classes and methods require docstrings
- Use Google-style or simple one-liner docstrings

---

## Testing

### Running Tests

Python (legado), dentro de `.legacy-python/`:

```bash
# All tests
uv run pytest

# Specific test file
uv run pytest tests/unit/test_models.py -v

# With coverage
uv run pytest --cov=packages --cov-report=html
```

Rust, a partir da raiz: `cargo test --workspace --locked`.

### Writing Tests

- Place unit tests in `.legacy-python/tests/unit/`
- Place integration tests in `.legacy-python/tests/integration/`
- Use `pytest-asyncio` for async tests
- Use `tmp_path` fixture for filesystem tests
- Mock external HTTP calls with `pytest-httpx` or `respx`

Example:

```python
import pytest
from chieko_core.models import KnowledgeItem

class TestKnowledgeItem:
    async def test_create_item(self, tmp_path) -> None:
        item = KnowledgeItem(title="Test", content="Content")
        assert item.title == "Test"
```

---

## Adding a New MCP Server

Instruções para o legado Python (novos servidores devem ser pensados já para Rust, ver
[`crates/README.md`](crates/README.md)):

1. Create directory: `.legacy-python/mcp/my-server/`
2. Add `pyproject.toml` with `name = "chieko-my-server"`
3. Create package: `.legacy-python/mcp/my-server/chieko_my_server/`
4. Add `server.py` with `create_server()` and `main()` functions
5. Register tools via `@server.list_tools()` and `@server.call_tool()`
6. Add the package to the workspace in `.legacy-python/pyproject.toml`
7. Add tests and update documentation

Per [ADR-001](docs/adr/ADR-001-modular-platform-architecture.md), keep each server within a budget
of ~10-20 tools — past that, agent tool-selection quality measurably degrades. This is enforced by
`.legacy-python/tests/integration/test_mcp_tool_budget.py`, which runs automatically for any server
placed under `.legacy-python/mcp/`. If a server's tool surface is approaching the budget, split it
into a new server instead of growing past the limit.

---

## Adding a New Package

Instruções para o legado Python:

1. Create directory: `.legacy-python/packages/my-package/`
2. Add `pyproject.toml` with `name = "chieko-my-package"`
3. Create package: `.legacy-python/packages/my-package/chieko_my_package/`
4. Implement the relevant interface from `chieko_core.interfaces`
5. Register in `.legacy-python/pyproject.toml` workspace members
6. Add tests in `.legacy-python/tests/`

---

## Pull Request Guidelines

- **Title**: Use conventional commits format: `feat:`, `fix:`, `docs:`, `test:`, `refactor:`
- **Description**: Explain what you changed and why
- **Tests**: All new features must have tests; all bug fixes must have regression tests
- **CI**: All CI checks must pass before merging
- **Scope**: Keep PRs focused — one feature or fix per PR
- **ADRs**: If your change makes or revises an architecturally significant decision, link the
  relevant [ADR](docs/adr/README.md) in the PR description, or add a new one (see
  [ADR-000](docs/adr/ADR-000-adopt-architecture-decision-records.md))

---

## Reporting Issues

Use [GitHub Issues](https://github.com/miyake-san/chieko/issues) with:

- **Bug reports**: Use the bug report template; include Python version, OS, and reproduction steps
- **Feature requests**: Describe the use case and desired behavior
- **Questions**: Use GitHub Discussions

---

## License

By contributing to Chieko, you agree that your contributions will be licensed under the [MIT License](LICENSE).
