# Crates

Workspace Cargo em duas camadas. A regra é verificada em CI por
[`scripts/check-kit-independence.sh`](../scripts/check-kit-independence.sh).

```
kit-*      genéricos, sem conhecer o Chieko  → reaproveitáveis em qualquer projeto
chieko-*   domínio e binários                → dependem do kit, nunca o contrário
```

## Kit (reutilizável)

| Crate | Para que serve | Dependências notáveis |
|---|---|---|
| `kit-safe-path` | `safe_join(root, rel)`: junta caminho sem escapar da raiz (`..`, absoluto, symlink, NUL) | — |
| `kit-frontmatter` | Lê/escreve Markdown com frontmatter YAML (leitura tolerante, escrita determinística) | `serde_yaml_ng` (isolado em `yaml.rs`) |
| `kit-web-fetch` | HTTP com defesa SSRF (IP privado/metadata, DNS filtrado, redirect revalidado, limite de bytes, só texto) + extração de HTML | `reqwest`, `scraper` |
| `kit-mcp` | Servidor MCP stdio atrás de costura estável (`Server`, `ToolSpec`, `ToolHandler`) sobre `rmcp` 3.13 (motor único; `legacy_engine` removido), *dual-era* (`initialize` até 2025-11-25 + `server/discover`/`_meta` 2026-07-28), orçamento de tools e modo somente-leitura | `rmcp` 3.13, `serde_json`, `tokio` |
| `kit-fsm` | Máquina de estados *sans-IO*: `Machine::reduce`, log de eventos, replay, ids de efeito determinísticos | `sha2` |
| `kit-fsm-sqlite` | Backend SQLite (WAL, esquema v2) do log de eventos do `kit-fsm`: append concorrente (`BEGIN IMMEDIATE`), snapshots/compactação monotônica (`fsm_snapshots`), guarda fail-closed de `user_version`, replay e `list_runs` | `rusqlite`, `chrono` |
| `kit-llm` | Contrato agnóstico de provedor LLM (`LlmRequest`/`LlmEvent`/`Capabilities`), descoberta de modelos (`ModelLister`/`ModelInfo`/parsers puros), parser SSE incremental e adapters `OpenAiWireAdapter` (presets OpenAI/OpenRouter/NIM/xAI) / `GeminiAdapter` / `AnthropicAdapter`; guarda SSRF no transporte (GET/POST, IP privado/metadata bloqueado inclusive no DNS; loopback e rede privada só por opt-in em `EndpointPolicy`) | `reqwest`, `tokio`, `kit-web-fetch` (`is_forbidden_ip`) |
| `kit-router` | Roteador puro e determinístico (`RoutePolicy`, privacidade, orçamento, cooldown, fallback com `backon`) + verificadores e `RubricJudge` estrito | `backon`, `serde` |
| `kit-memory-export` | Projeção pura do log e exportadores `OKF v0.3`, `SKILL.md` e `Brief` (< 9k chars), escrita atômica por hash e contrato de hooks | `sha2`, `serde_yaml_ng` |

Para usar em outro projeto: `kit-x = { git = "…", path = "crates/kit/x" }` (ou copie o diretório;
cada crate tem seu `Cargo.toml` e testes próprios).

## Domínio

| Crate | Papel |
|---|---|
| `chieko-core` | Modelos (`KnowledgeItem`, `ResearchSession`…), configuração por env, timestamps |
| `chieko-store` | Cofre em Markdown (fonte da verdade) + índice SQLite/FTS5 + repositório de sessões |
| `chieko-research` | Citações, relatório Markdown, coletor de fontes (genérico sobre `Fetcher`) e `ResearchMachine` (FSM de pesquisa sobre `kit-fsm`, incluindo `Effect::ExportMemory` / `Event::MemoryExported`) |
| `chieko-executor` | Driver da `ResearchMachine` em **modo harness** (Fetch/Persist locais + `MemoryExportSink`/`BundleMemoryExporter` off-thread via `kit-memory-export`, tarefas `Search`/`CallLlm` com `task_id` determinístico) + **modo BYOK** (`ByokRunner` usando `kit-llm` e `kit-router`, `OffThread`) |
| `chieko-knowledge-graph` | Grafo de conhecimento (`petgraph`), persistência SQLite (`GraphStore` WAL), extração por regex (`EntityExtractor`) e analytics determinísticos (`hubs`/`hubs_by`, `pagerank`, `subgraph_by_type`/`induced_subgraph`, `stats`) |
| `chieko-article-generator` | Gerador determinístico de artigos Markdown em 5 formatos a partir de `KnowledgeItem` (`ArticleGenerator`, `generate_outline`) |
| `chieko-settings` | Configuração em camadas (`~/.chieko/settings.json` + `./.chieko/settings.json` fail-closed para `llm.providers`), `KeyRef { env }`, escrita atômica de `llm.models`, cache SQLite `models.db` e resolução para `ModelCandidate`/`CapabilityTable`/`ResolvedAdapter` (`ADR-016`) |

## Binários

| Crate | Binário |
|---|---|
| `chieko-mcp-knowledge` | `chieko-knowledge-server` |
| `chieko-mcp-research` | `chieko-research-server` |
| `chieko-mcp-web-search` | `chieko-web-search-server` |
| `chieko-mcp-filesystem` | `chieko-filesystem-server` (escrita atômica, `MAX_READ_BYTES` 1 MB, `MAX_WRITE_BYTES` 5 MiB, recusa `delete_file` em diretório) |
| `chieko-mcp-obsidian` | `chieko-obsidian-server` (escrita atômica, `MAX_READ_BYTES` 1 MB em leitura/busca, `MAX_WRITE_BYTES` 5 MiB) |
| `chieko-mcp-harness` | `chieko-harness-server` (3 tools: `research_start`/`research_next`/`research_submit`; log de eventos em SQLite, retoma pesquisas após reinício) |
| `chieko-cli` | `chieko` (`knowledge`, `research`, `reindex`, `memory export/verify/brief`, `graph stats/hubs/pagerank/neighbors/path/extract` e `article outline/generate`) |
| `chieko-web` | `chieko-web` (axum; `127.0.0.1:8080`; 6 rotas FastAPI + 6 rotas read-only `/api/v1/graph/*`; guarda `Host`/`Origin` ligada em loopback; fora de loopback exige `CHIEKO_WEB_TOKEN`) |

Cada servidor MCP é um `lib.rs` (tools + handler testável) mais um `main.rs` de poucas linhas.

## Convenções

- Traits com `async fn` nativo e genéricos (não `dyn`); I/O síncrono (SQLite) isolado com `spawn_blocking`.
- `unsafe` proibido; `unwrap`/`expect`/`panic`/`print` só em testes (ver `clippy.toml`).
- Mudanças deliberadas frente ao Python (MCP-1/2/3/4/6/8/10, WEB-1/2/3/4, KB-*, CLI-*) estão
  listadas em [`docs/rust-migration/CHANGELOG-vs-python.md`](../docs/rust-migration/CHANGELOG-vs-python.md)
  e referenciadas no código pelo ID do item.
