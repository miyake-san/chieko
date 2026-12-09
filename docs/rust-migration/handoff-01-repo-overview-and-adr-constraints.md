# Handoff 01 — Visão geral do repositório e restrições das ADRs

> **Série:** Chieko → Rust (varredura do repositório)
> **Escopo:** inventário completo, topologia, tooling, e o que as ADRs permitem ou proíbem na migração
> **Commit varrido:** `01c09c8` (branch `main`, árvore limpa)
> **Status da varredura:** concluída para este tópico

---

## 1. Resumo executivo

Chieko (知恵庫) é um "Research Operating System" em **Python 3.13 + uv workspace**, com 12 membros
(5 pacotes, 5 servidores MCP, 2 apps). É **pequeno**: ~7,5 mil linhas fora o `uv.lock`
(≈ 3,2 mil de Python de produção incluindo `__init__.py`, ≈ 0,85 mil de testes, ≈ 0,2 mil de
exemplos, ≈ 2,6 mil de Markdown entre docs e ADRs; números medidos com `wc -l`).
Isso torna uma reescrita completa em Rust viável em esforço moderado; o risco principal **não é
volume de código**, é a **paridade de contrato** (formato dos arquivos Markdown, esquema SQLite,
protocolo MCP) com dados e clientes que já existem.

**Bloqueio de governança:** a ADR-001 fixa Python/uv como restrição (R4). Uma reescrita em Rust
**contradiz uma ADR aceita pelo próprio processo do projeto** e precisa de uma **ADR-007** antes de
qualquer código (ver §5).

## 2. Inventário

| Área | Caminho | Arquivos .py (incl. `__init__`) | Linhas .py | Handoff |
|---|---|---|---|---|
| Core (modelos, interfaces, config, logging) | `packages/core` | 5 | 427 | 02 |
| Knowledge base (Markdown + SQLite FTS5) | `packages/knowledge-base` | 6 | 621 | 03 |
| Knowledge graph | `packages/knowledge-graph` | 3 | 187 | 04 |
| Research engine | `packages/research-engine` | 5 | 422 | 05 |
| Article generator | `packages/article-generator` | 3 | 295 | 06 |
| Servidores MCP (×5) | `mcp/*` | 10 | 860 | 07 |
| CLI + Web | `apps/*` | 5 | 347 | 08 |
| Testes | `tests/` | 13 | 850 | 09 |
| Exemplos | `examples/` | 4 | 205 | 09 |
| Markdown (docs, ADRs, README…) | `*.md` | — | 2.597 | este |

Total Python de produção ≈ **3.159 linhas** (soma das 7 primeiras linhas).

Grafo de dependência (de baixo para cima), confirmado pelas ARCH + imports:

```
core ← knowledge-base ← { knowledge-graph, research-engine, article-generator }
                      ← mcp/* , apps/*
```

## 3. Tooling atual (o que precisa ter equivalente em Rust)

| Aspecto | Hoje | Equivalente Rust sugerido |
|---|---|---|
| Workspace | `uv` workspace, 12 membros, `uv.lock` | Cargo workspace + `Cargo.lock` |
| Modelos/validação | Pydantic v2 | `serde` + `serde_json` (+ `validator` se necessário) |
| Config | pydantic-settings (`CHIEKO_*`, lê `.env`) | `clap` (env) ou `figment`/`config` |
| Logging | structlog (JSON/console) | `tracing` + `tracing-subscriber` |
| SQLite | aiosqlite + FTS5 | `rusqlite` (feature `bundled` + FTS5) ou `sqlx` |
| HTTP cliente | (ver handoff 05) | `reqwest` |
| MCP | SDK `mcp` Python (low-level `Server`) | SDK oficial Rust `rmcp` (verificar maturidade/versão) |
| CLI | Click + Rich | `clap` (derive) + `comfy-table`/`owo-colors` |
| Web API | FastAPI + uvicorn | `axum` + `tokio` |
| Templates | Jinja2 | `minijinja` (compatível com sintaxe Jinja) ou `tera` |
| Grafo | NetworkX | `petgraph` |
| Testes | pytest + pytest-asyncio, cobertura | `cargo test`, `insta` (snapshots), `cargo-llvm-cov` |
| Lint/format/tipos | ruff + mypy strict | `clippy -D warnings` + `rustfmt` |
| CI | GitHub Actions (test/lint/typecheck, uv) | GitHub Actions (`dtolnay/rust-toolchain`, `Swatinem/rust-cache`) |
| Pre-commit | `.pre-commit-config.yaml` | mesmo, trocando hooks por `cargo fmt`/`clippy` |

> ⚠️ **Não verificado:** se `cargo`/`rustc` estão instalados na máquina. A checagem foi bloqueada
> pelo classificador de permissões da sessão. Confirmar manualmente (`rustc --version`) antes de
> iniciar a Fase 0.

## 4. Documentação que descreve o sistema atual (fonte de verdade do comportamento pretendido)

- `README.md`, `ARCHITECTURE.md`, `ROADMAP.md`, `CONTRIBUTING.md`, `.github/copilot-instructions.md`
- 7 ADRs em `docs/adr/` (000–006) — todas com status **Proposed**.

**Divergências doc × código já detectadas** (a confirmar nos handoffs seguintes):

1. ADR-004 fala em **FastMCP**; o código usa o `mcp.server.Server` de baixo nível
   (`copilot-instructions.md` e CONTRIBUTING documentam esse padrão).
2. ADR-002 prevê **`sqlite-vec`**, `EmbeddingProvider` e tabelas de memória com coluna `visibility`;
   `ChiekoConfig.vector_db_provider` ainda diz `chroma | weaviate | pinecone`. Vetores/visibilidade
   provavelmente **não estão implementados** (confirmar no handoff 03).
3. ADR-006 exige *provenance-lint*, `suggested_by`, `quality_score`; o modelo `Source` não tem esses
   campos (ver handoff 02).
4. ADR-005 (workflow tiered com gates de citação) não tem correspondente em código além de
   `ReportGenerator`/`ArticleGenerator` baseados em template.
5. `README` anuncia `chieko-knowledge-server` etc. via `uv run`; o equivalente em Rust será um
   binário — todo o texto de instalação muda.

## 5. Restrições e impactos das ADRs na migração

| ADR | O que decide | Impacto na migração para Rust |
|---|---|---|
| **000** | Processo de ADR (SDD + "Grill Me") | A migração é decisão arquiteturalmente significativa → **exige ADR-007** |
| **001** | Multi-servidor modular; **R4: consistência Python/uv** (!); guardrail de tool-budget em CI; filesystem/obsidian sobrepostos | **Conflito direto com R4.** Manter topologia (um binário por servidor ou um binário multi-subcomando — decidir). Portar o teste de budget de tools. |
| **002** | Markdown = fonte da verdade; SQLite = cache reconstruível (FTS5, `sqlite-vec`); visibilidade centralizada | **Compatibilidade de formato é inegociável**: vaults e `chieko.db` existentes têm que continuar abrindo. Exige comando de `resync`/reindex. |
| **003** | Grafo como *view* sobre SQLite; NetworkX só como cache de algoritmo | `petgraph` ocupa o papel do NetworkX; tabelas `graph_entities`/`graph_edges` devem manter esquema. |
| **004** | stdio por padrão; `AuthProvider` plugável; hosted/HTTP adiado; teste fail-closed | Rust **facilita** a camada stdio; o SDK Rust deve suportar stdio. Nada de HTTP/OAuth na primeira entrega. |
| **005** | Workflow determinístico tiered, gates de citação, loop evaluator-optimizer | Majoritariamente **futuro**; portar apenas o que existe (templates + report). Não expandir escopo na migração. |
| **006** | Captura permissiva + scoring posterior; provenance-lint; pruning | Majoritariamente **futuro**; idem. |

## 6. Decisões necessárias do dono do projeto (bloqueiam o plano)

Estas perguntas **não podem ser resolvidas pelo código**; precisam de decisão humana. Cada uma tem
uma recomendação default.

| # | Decisão | Opções | Recomendação |
|---|---|---|---|
| D1 | **Estratégia:** big-bang ou incremental? | (a) reescrita total; (b) *strangler*: servidores/CLI Rust falam com o mesmo vault/DB enquanto o Python é aposentado módulo a módulo | **(b)**, porque o contrato de dados (Markdown+SQLite) é compartilhável e permite validar paridade com os testes atuais rodando contra ambas as implementações |
| D2 | **Layout:** monorepo único (Python e Rust lado a lado) ou novo repositório? | `crates/` no mesmo repo vs repo novo | Mesmo repo, em `crates/`, até a paridade; depois remover Python |
| D3 | **Binários:** 5 binários MCP + CLI + web separados, ou um `chieko` com subcomandos? | — | Manter 1 binário por servidor MCP (preserva ADR-001: blast radius e config do cliente) + 1 `chieko` CLI; web como subcomando `chieko serve-web` |
| D4 | **SDK MCP:** `rmcp` (oficial) vs protocolo JSON-RPC manual | — | `rmcp`, após spike de 1 dia validando stdio + `list_tools`/`call_tool` com Claude Desktop/Copilot |
| D5 | **Escopo dos itens mortos** (config não usada, interfaces sem implementação, `dateutil`) | portar ou descartar | Descartar; portar só o que tem uso (ver handoffs 02–08) |
| D6 | **Motivação** (performance, binário único, segurança de memória, aprendizado) | — | Registrar na ADR-007; define critérios de sucesso (ex.: startup, tamanho do binário). O código atual é I/O-bound (SQLite/HTTP/arquivos); **ganho de performance puro será modesto** — o ganho real é distribuição (binário único sem Python/uv) e tipagem |

## 7. Próximos passos recomendados (neste nível)

1. Responder D1–D6 e redigir **ADR-007 "Rewrite in Rust"** (status Proposed → Accepted), atualizando
   o R4 da ADR-001.
2. Concluir os handoffs 02–09 (em andamento) — viram o backlog de portagem.
3. Congelar um **golden corpus** (vault de exemplo + `chieko.db` gerado + saídas de CLI/MCP) a partir
   da implementação Python para servir de teste de paridade (ver handoff 09).
4. Spike técnico de `rmcp` (D4) e de `rusqlite` + FTS5 bundled.

## 8. Referências cruzadas

- Índice da série: [`README.md`](README.md)
- Próximo: [`handoff-02-core.md`](handoff-02-core.md)
