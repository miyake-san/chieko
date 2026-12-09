# Handoff 09 — Testes, CI, tooling, exemplos e documentação

> **Série:** Chieko → Rust
> **Arquivos varridos:** `tests/**` (12 arquivos), `.github/workflows/ci.yml`, `.pre-commit-config.yaml`,
> raiz `pyproject.toml`, `.gitignore` (trechos), `examples/**`, `.github/copilot-instructions.md`,
> `README.md`, `CONTRIBUTING.md`, `uv.lock` (versões)
> **Status da varredura:** concluída. **Nenhum teste foi executado** (sem `.venv`).

---

## 1. Inventário de testes (oráculo disponível)

| Arquivo | Tipo | Casos (aprox.) | Cobre | Portar como |
|---|---|---|---|---|
| `unit/test_models.py` | unit | 12 | construção/defaults dos modelos | testes do crate `core` + round-trip JSON |
| `unit/test_config.py` | unit | 3 | defaults, tipos `Path`, `ensure_dirs` | `core` |
| `unit/test_storage.py` | unit | 6 | `MarkdownStorage` (save/load/delete/list/frontmatter/source) | `knowledge-base` |
| `unit/test_tags.py` | unit | 5 | `TagManager` (create/list/delete/3× merge) | `knowledge-base` |
| `unit/test_citations.py` | unit | 5 | `CitationTracker`, `ReportGenerator` | `research-engine` |
| `unit/test_article_generator.py` | unit | 5 | `ArticleGenerator` | `article-generator` (fase tardia) |
| `unit/test_knowledge_graph.py` | unit | 11 | grafo + extrator | `knowledge-graph` (fase tardia) |
| `integration/test_vault.py` | integr. | 5 | `KnowledgeVault` ponta-a-ponta | `knowledge-base` |
| `integration/test_research.py` | integr. | 6 | `ResearchSessionManager` | `research-engine` |
| `integration/test_mcp_tool_budget.py` | guardrail | 1 + 5 params | ≤ 20 tools por servidor (AST) | reescrever (handoff 07 §5) |

Total: **64 casos** (contagem manual por arquivo; o budget conta 1 + 5 parametrizações). Configuração: `asyncio_mode="auto"`, `addopts = --cov=packages ...`,
cobertura sobre `packages`, `mcp`, `apps` (omitindo `__init__`).

### Lacunas (zero testes hoje)

CLI · API web · `SourceCollector` (HTTP/HTML) · handlers dos 18 tools MCP · colisões de chave de
citação · concorrência SQLite · notas escritas à mão/Obsidian · FTS com caracteres especiais ·
formato exato de relatório/artigo · exemplos. Várias das falhas dos handoffs 03–08 vivem justamente
nessas lacunas — **o Python não é um oráculo confiável nessas áreas**; nelas, o contrato é o
**código lido neste conjunto de handoffs**, validado manualmente.

## 2. Estratégia de paridade recomendada

1. **Golden corpus** (a criar, uma vez, rodando o Python): vault com ~10 notas (unicode, aliases
   `[[a|b]]`, sources, extras no frontmatter, datas com/sem microssegundos), `chieko.db` resultante,
   saídas dos 18 tools MCP, 6 comandos CLI e 6 rotas web para entradas fixas, relatório e artigos com
   relógio fixo e `PYTHONHASHSEED=0`. Guardar em `tests/golden/` (commitado).
2. **Testes cruzados Python⇄Rust** durante o *strangler*: (a) Rust lê o corpus escrito pelo Python;
   (b) Python lê o corpus escrito pelo Rust (datas YAML entre aspas — KB-4). Enquanto o Python existir
   no repo, isso roda em CI.
3. **Snapshots** (`insta`) para relatório/artigos/tabelas; **propriedade** (`proptest`) para o parser de
   frontmatter, slug e cortes por caracteres.
4. **Contrato MCP por stdio** (processo real): `initialize` → `tools/list` → `tools/call` para as 18 tools,
   mais teste "stdout só contém frames JSON-RPC".
5. **Lista de mudanças deliberadas** (changelog): todo item 🔴/🟠 corrigido nos handoffs vira linha
   explícita, para o teste golden **não** exigir bug-a-bug.

## 3. Mapeamento de tooling

| Hoje | Rust | Observação |
|---|---|---|
| `pytest` + `pytest-asyncio` | `cargo test` / `cargo nextest` | testes async com `#[tokio::test]` onde houver |
| `pytest-cov` + Codecov | `cargo-llvm-cov` + `codecov-action` | manter `fail_ci_if_error: false` |
| `ruff check` / `ruff format --check` | `cargo clippy -- -D warnings` / `cargo fmt --check` | |
| `mypy --strict` | o próprio compilador | |
| `pre-commit` (ruff, mypy, hooks) | hooks `cargo fmt`/`clippy` + os hooks genéricos | ver abaixo |
| `uv sync --all-packages` | `cargo build --workspace` | |
| `uv.lock` | `Cargo.lock` (commitar: há binários) | `.gitignore` já tem `target/` |
| `hatchling` wheels | `cargo build --release`; distribuição via `cargo-dist`/GitHub Releases | muda a instalação (README) |

### CI atual (`ci.yml`)

3 jobs em `ubuntu-latest`: **test** (matriz só `3.13`; `uv run pytest tests/ -v --tb=short`; upload
Codecov), **lint** (`ruff check`, `ruff format --check`), **typecheck**
(`mypy packages/ mcp/ apps/ --ignore-missing-imports`). Gatilhos: push/PR em `main` e `develop`.
Sugestão Rust: jobs `fmt`, `clippy`, `test` (matriz `ubuntu` + `macos` — o autor usa macOS), `contract`
(MCP stdio), e opcionalmente `cross-python` enquanto os dois mundos coexistirem.

### Inconsistências de tooling encontradas

| ID | Problema |
|---|---|
| T-1 | `.pre-commit-config.yaml` usa `mypy` com `additional_dependencies: [types-all]` — pacote **obsoleto/quebrado** (🔶 provável falha de instalação do hook) |
| T-2 | CI roda `mypy … --ignore-missing-imports`; README/CONTRIBUTING mandam `mypy packages/ mcp/ apps/` **sem** a flag — comandos divergem |
| T-3 | `pytest` `addopts` força `--cov` sempre (e gera `htmlcov/`), tornando execuções locais lentas/ruidosas |
| T-4 | Pre-commit fixa `ruff v0.8.0`/`mypy v1.13.0` enquanto o lock tem versões muito mais novas (ex.: `mcp 2.0.0`, `fastapi 0.140.13`, `rich 15.0.0`) |
| T-5 | `CONTRIBUTING` cita `pytest-httpx`/`respx` para mockar HTTP, **ausentes** das dev-dependencies |
| T-6 | `CONTRIBUTING` manda abrir PR contra `develop`; `git branch -a` mostra apenas `main` (+ branches `copilot/*` no remoto) — **não existe `develop`** (o CI também escuta `develop`) |

## 4. Exemplos (`examples/`)

| Arquivo | O que faz | Valor para a migração |
|---|---|---|
| `workflows/research_workflow.py` | cria config temporária, vault + sessão, 2 notas, busca "MCP", fonte manual, nota de pesquisa, imprime relatório (≤ 1000 chars) | **Excelente smoke test E2E** — portar como `tests/e2e_research_workflow.rs` (relógio fixo) |
| `workflows/article_generation.py` | gera artigos TECHNICAL, LINKEDIN_POST, EXECUTIVE_SUMMARY a partir de 2 itens | base dos snapshots do handoff 06 |
| `copilot/README.md` | config VS Code (`uv run chieko-*-server`) e prompts de exemplo | reescrever com o binário Rust (comando direto, sem `uv`) |

Observações: usam `ChiekoConfig(vault_path=…, db_path=…)` por *kwargs* (init explícito, sem env);
o passo "Collect web sources" do docstring do workflow não coleta da web (usa fonte manual).

## 5. Documentação que muda com a migração

| Documento | Mudança necessária |
|---|---|
| `README.md` | badges (Python → Rust/MSRV), pré-requisitos, instalação (binário/`cargo install`), snippets Copilot/Claude (`"command": "chieko-knowledge-server"` sem `uv`), tabela de tools (corrigir: +`list_research_sessions`, +`delete_file`), exemplo `--tags` (CLI-0), seção Development |
| `ARCHITECTURE.md` | tabela de stack, padrão de servidor MCP, diagrama (processo Rust), extension points (traits em vez de ABCs) |
| `CONTRIBUTING.md` | setup, estilo (rustfmt/clippy), "Adding a New MCP Server/Package" (crates), mock HTTP |
| `.github/copilot-instructions.md` | convenções inteiras (Python-específicas: `from __future__`, Pydantic, structlog, `uv`) — reescrever |
| `ROADMAP.md` | marcar marcos (ex.: "Plugin system", "Import from Obsidian"); itens ADR (vetores, visibilidade) seguem abertos |
| `docs/adr/` | **ADR-007** (decisão de reescrever) e emenda do **R4 da ADR-001**; ADR-002/003/004 citam FastMCP/NetworkX/`sqlite-vec`: revisar menções de stack |
| `LICENSE` | MIT — sem mudança |

## 6. Versões travadas relevantes (`uv.lock`)

`mcp 2.0.0` (⚠️ ver handoff 07 §1) · `pydantic 2.13.4` · `aiosqlite 0.22.1` · `httpx 0.28.1` ·
`beautifulsoup4 4.15.0` · `jinja2 3.1.6` · `networkx 3.6.1` · `python-frontmatter 1.3.0` ·
`pyyaml 6.0.3` · `click 8.4.2` · `rich 15.0.0` · `fastapi 0.140.13` · `uvicorn 0.52.0` ·
`structlog 26.1.0`. Útil para reproduzir **exatamente** o comportamento ao gerar o golden corpus
(`uv sync --frozen`).

## 7. Checklist

- [ ] Golden corpus gerado e commitado (com `uv sync --frozen`, `PYTHONHASHSEED=0`, relógio fixo)
- [ ] Suíte de contrato MCP por stdio (18 tools) + "stdout limpo"
- [ ] CI Rust: fmt, clippy, test (ubuntu+macos), contract
- [ ] Teste E2E portado do `research_workflow.py`
- [ ] T-1..T-6 resolvidos ou descartados explicitamente
- [ ] Documentação da §5 atualizada **no mesmo PR** que muda o comportamento

---
Anterior: [`handoff-08`](handoff-08-apps-cli-web.md) · Próximo: [`handoff-10-migration-plan.md`](handoff-10-migration-plan.md)
