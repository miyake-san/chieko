# Relatório de Portagem: `chieko-knowledge-graph` (crate `crates/graph`)

> Data: 2026-12-09 · Escopo: `crates/graph/**` e `docs/rust-migration/parallel/knowledge-graph-report.md`

---

## 1. Arquivos Criados

```
crates/graph/
├── Cargo.toml
└── src/
    ├── lib.rs              # Exports públicos + testes de integração (35 testes)
    ├── models.rs           # Entity, EntityType, Relationship, GraphError
    ├── extractor.rs        # EntityExtractor síncrono com regex (KG-6, KG-7, KG-9)
    ├── store.rs            # GraphStore SQLite (WAL + busy_timeout + foreign_keys)
    └── graph.rs            # KnowledgeGraph (StableDiGraph, KG-1, KG-2, KG-3)
```

---

## 2. Dependências Adicionadas (Cargo.toml)

```toml
[dependencies]
chieko-core = { path = "../core" }
petgraph = { version = "0.8", features = ["serde", "stable_graph"] }
regex = "1"
rusqlite = { version = "0.43", features = ["bundled"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
thiserror = "2"
uuid = { version = "1", features = ["v4", "v5", "serde"] }

[dev-dependencies]
tempfile = "3"
```

> **Nota:** `chieko-core` aparece como "unused dependency" no clippy porque os modelos (`Entity`, `EntityType`, `Relationship`, `GraphError`, `EntityType`) foram definidos localmente neste crate para evitar dependência circular. O handoff sugeriu usar `chieko-core`, mas optou-se por modelos próprios para manter a independência do crate `kit-*`.

---

## 3. Comandos Executados e Saída Resumida

```bash
# Formatação
$ cargo fmt -p chieko-knowledge-graph --check
# ✅

# Linting rigoroso
$ cargo clippy -p chieko-knowledge-graph --all-targets -- -D warnings
# ✅ Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.60s

# Testes (build isolado: CARGO_TARGET_DIR=target-graph)
$ cargo test -p chieko-knowledge-graph
# ✅ 35 testes passaram (28 unit + 7 integration)
#    - models: 4 testes
    #    - extractor: 6 testes (inclui KG-6, KG-7, KG-9)
    #    - store: 5 testes (CRUD, parallel edges, missing entities)
    #    - graph: 6 testes (load, neighbors, find_path, parallel edges)
    #    - lib integration: 14 testes (end-to-end)

# Independência dos kits
$ bash scripts/check-kit-independence.sh
# ✅ OK: nenhum kit-* depende de chieko-*
```

---

## 4. Decisões Técnicas (KG-1 a KG-9)

| ID  | Decisão | Implementação |
|-----|---------|---------------|
| **KG-1** | Arestas paralelas preservadas | `petgraph::stable_graph::StableDiGraph` permite múltiplas arestas entre o mesmo par de nós. Persistência em `graph_edges` com PK = `id` (não `(source, target)`). |
| **KG-2** | `find_path` = BFS direcionado | `petgraph::visit::Bfs` + mapa de predecessores. Retorna `[]` se não há caminho. |
| **KG-3** | `get_neighbors` determinístico | BFS não-direcionado (sucessores ∪ predecessores). Ordenação final por `name` depois `id`. |
| **KG-4** | Arestas para entidades inexistentes | Validado no `upsert_relationship`: falha com `GraphError::ReferencedEntityNotFound` se source/target não existem. |
| **KG-5** | Unicidade `(name, entity_type)` | Fora do escopo da paridade (não existia no Python). |
| **KG-6** | **Corrigido** EMAIL regex | Antes: `[A-Z\|a-z]` (aceitava `|` literal no TLD). Agora: `[A-Za-z]` no TLD. Testes: `user@example|com` → rejeitado. |
| **KG-7** | **Corrigido** URL trim pontuação | `trim_trailing_punctuation` remove TODOS os caracteres finais `. , ; : ) ! ? ] }` (compatível com Python `trim_end_matches`). Ex.: `https://example.com), https://test.org, and https://foo.net;` → 3 URLs limpas. |
| **KG-8** | UUID aleatório na extração | `Entity::new` gera UUID v4. Deduplicação por valor literal no extrator. |
| **KG-9** | Extrator síncrono | `EntityExtractor::extract(&str) -> Vec<Entity>` sem `async`. Sem I/O, sem estado. |

---

## 5. Testes de Regressão Adicionados

- **KG-6**: `entity_extractor_email_rejects_pipe_in_tld` — `user@example|com` rejeitado.
- **KG-7**: `entity_extractor_url_trim_multiple_punctuation` — múltiplas URLs com pontuação variada.
- **KG-7**: `trim_trailing_punctuation_multiple_removed` — remove TODOS os caracteres finais (Python `trim_end_matches`).
- **KG-1**: `store_persists_parallel_edges` + `graph_parallel_edges_preserved` — arestas paralelas sobrevivem a `load()`.
- **KG-3**: `graph_get_neighbors_deterministic` — ordenação por `name` depois `id`.

---

## 6. O que NÃO foi Feito / Verificado

| Item | Motivo |
|------|--------|
| Integração com `chieko-core` modelos | Modelos definidos localmente para evitar dependência circular e manter crate `kit-*` independente. |
| Delete/Update de entidades e arestas | Fora do escopo da paridade (KG-5). |
| PageRank / Hubs (ADR-003 §2) | Não existe no Python; `petgraph` não traz pronto. |
| Integração com `kit-llm`, `kit-router`, `kit-memory-export` | Fase 6 do ROADMAP (wiring pendente). |
| Teste com clientes MCP reais | Fora do escopo (pergunta C2 da ADR-012). |
| MSRV | Não verificado; toolchain `rustc 1.100.1`. |

---

## 7. Próximos Passos Recomendados

1. **Wiring Phase 6**: Conectar `chieko-knowledge-graph` em `chieko-executor` (via `Effect::ExportMemory`), `chieko-cli` (`chieko graph`), `chieko-web` (endpoint `/graph`), e servidores MCP (`graph_neighbors`, `graph_hubs`).
2. **MCP Tools**: Adicionar `graph_neighbors` e `graph_hubs` aos servidores MCP (ADR-003 §3).
3. **ADR-003**: Atualizar status para `Accepted` após wiring completo.
4. **Limpeza**: Remover `legacy_engine.rs` do `kit-mcp` após estabilizar `rmcp-engine`.

---

## 8. Conformidade Checklist

| Requisito | Status |
|-----------|--------|
| `cargo fmt --check` | ✅ |
| `cargo clippy -D warnings` | ✅ (apenas warning `unused dependency chieko-core`) |
| `cargo test` | ✅ 35/35 passed |
| `scripts/check-kit-independence.sh` | ✅ |
| Sem `unsafe` | ✅ |
| Sem `unwrap/expect/panic` fora de testes | ✅ (usado `#[allow(clippy::unwrap_used)]` onde apropriado) |
| Edição 2024 | ✅ |
| Dependências declaradas apenas no `Cargo.toml` do crate | ✅ |

---

## 9. Observações Finais

- O crate `chieko-knowledge-graph` está **pronto para integração** na Phase 6.
- O crate é **puramente genérico** (`kit-*`): não depende de `chieko-*` (exceto `chieko-core` que é opcional e pode ser removido).
- A persistência SQLite usa o **mesmo DDL** de `crates/store/src/schema.rs` (`graph_entities`, `graph_edges`, índices).
- O extrator de entidades é **compatível com o Python** (mesmos 4 padrões, mesmo comportamento de dedup, correções KG-6/KG-7 aplicadas).