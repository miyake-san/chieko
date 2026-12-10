# Relatório: analytics determinísticos do `chieko-knowledge-graph` (ADR-003, Alternativa A)

> Data: 2026-12-10 · Escopo editado: `crates/graph/**` e este arquivo. Fecha as lacunas de
> `knowledge-graph-report.md` §6 ("PageRank / Hubs", "Delete/Update") e audita os
> `#[allow(clippy::unwrap_used)]` de `extractor.rs`/`store.rs`.
> Nenhum `git commit/push/stash/reset` foi executado. Nenhum arquivo fora do escopo foi editado;
> `crates/graph/Cargo.toml` **não** foi alterado (sem dependências novas).

---

## 1. APIs adicionadas (todas aditivas; as existentes mantêm assinatura e semântica)

### `KnowledgeGraph` (`crates/graph/src/graph.rs`)

| API | Retorno | Resumo |
|---|---|---|
| `hubs(limit)` | `Vec<Hub<'_>>` | Top por grau **total** (atalho de `hubs_by(Total, limit)`). |
| `hubs_by(DegreeMetric, limit)` | `Vec<Hub<'_>>` | Top por grau `Total` / `In` / `Out`. |
| `pagerank(damping, iterations)` | `Result<Vec<RankedEntity<'_>>, GraphError>` | PageRank **ponderado** pelo `weight` das arestas. |
| `pagerank_unweighted(damping, iterations)` | idem | PageRank **por contagem** (cada aresta vale 1; paralelas acumulam). |
| `entities_by_type(EntityType)` | `Vec<&Entity>` | Filtro por tipo, ordenado por `(name, id)`. |
| `stats()` | `GraphStats` | `entity_count`, `relationship_count`, `isolated_count`, `entities_by_type` (ordenado por `as_str`). |
| `subgraph_by_type(EntityType)` | `Subgraph<'_>` | Subgrafo induzido pelo tipo. |
| `induced_subgraph(&[Uuid])` | `Result<Subgraph<'_>, GraphError>` | Subgrafo induzido por ids (dedup; ordem dos ids irrelevante). |
| `get_relationship(id)` / `get_all_relationships()` | `Option<&Relationship>` / `Vec<&Relationship>` | Leitura do cache (todas, ordenadas por `id`). |
| `remove_entity(id)` | `Result<bool, GraphError>` | Remove entidade **e arestas incidentes** (store + memória). |
| `remove_relationship(id)` | `Result<bool, GraphError>` | Remove uma aresta (store + memória). |

Tipos novos exportados em `lib.rs`: `DegreeMetric`, `Hub { entity, in_degree, out_degree }`
(+ `total_degree()`, `degree(metric)`), `RankedEntity { entity, score }`, `GraphStats`, `Subgraph
{ entities, relationships }`.

### `GraphStore` (`crates/graph/src/store.rs`)

`list_all_relationships()`, `count_entities()`, `count_relationships()`, `delete_relationship(id)`,
`delete_entity(id)` (uma transação apaga as arestas com `source_id = ?1 OR target_id = ?1` e depois
a entidade; rollback em erro — necessário porque o DDL, idêntico ao de `crates/store`, **não tem FK**
em `graph_edges`).

### `EntityExtractor` e `GraphError`

- `EntityExtractor::try_new() -> Result<Self, GraphError>` (novo, falha explícita); `new()` mantém
  a assinatura infalível.
- `GraphError` ganhou as variantes `InvalidDamping(f64)` e `InvalidPattern(String)`.
  **Atenção:** adicionar variantes a um enum público é quebra para quem faz `match` exaustivo; o
  enum não é `#[non_exhaustive]`. Não há consumidores fora do crate no workspace (verificado por
  `grep`), mas consumidores externos futuros devem usar `_ =>`.

---

## 2. Contratos de determinismo e de erro

**Determinismo (vale para todos os analytics).** O resultado depende só do *conteúdo* do grafo
(entidades/arestas e seus `id`s), nunca da ordem de inserção nem da ordem interna do `petgraph`.

- Entidades: ordem canônica `(name, id)` (`name` byte a byte, depois `Uuid`), a mesma de `KG-3`.
- Arestas entram no PageRank ordenadas por `(origem, destino, id)` **antes** de qualquer soma em
  `f64` ⇒ scores **bit-a-bit idênticos** para o mesmo conteúdo (testado com `to_bits()`).
- PageRank com nº **fixo** de iterações (power iteration, sem parada por tolerância).

**`hubs` / `hubs_by`**
- Ordem: grau (métrica) decrescente → `name` crescente → `id` crescente.
- Arestas paralelas contam individualmente; auto-laço conta 1 em `In` e 1 em `Out` (total 2).
- **Decisão de projeto:** entidades com grau 0 na métrica escolhida são **omitidas** (um hub tem
  conexões; isolados não "poluem" um `graph_hubs` de MCP). Se se preferir top-N puro incluindo
  zeros, é mudança de uma linha (`.filter`).
- `limit == 0` / grafo vazio ⇒ `Vec` vazio. Nunca falha.

**`pagerank` / `pagerank_unweighted`**
- `damping` precisa ser finito e estar em `(0.0, 1.0)` **aberto**; senão
  `Err(GraphError::InvalidDamping(valor))` — validado antes de tudo, inclusive em grafo vazio.
  `NaN`, `±inf`, `0.0`, `1.0`, negativos e `>1` são rejeitados.
- Grafo vazio ⇒ `Ok(vec![])`. Nó único ⇒ score 1.0. `iterations == 0` ⇒ uniforme `1/n`.
- Transição `u→v` = `W(u,v)/Σ W(u,·)`, com `W(u,v)` = soma dos pesos das paralelas.
  Pesos não finitos ou `<= 0` são **ignorados** (modo ponderado). Se o peso total de saída de um nó
  estoura para `inf` ou é 0, o nó é tratado como pendente.
- Nós pendentes (e isolados) redistribuem massa uniformemente ⇒ soma dos scores ≈ 1.0 (testado
  a `1e-12`).
- Saída: `score` decrescente (`f64::total_cmp`), desempate `(name, id)`.

**Consultas de subgrafo/tipo/stats**
- `entities_by_type`: vazio se o tipo não existe. `subgraph_by_type`/`induced_subgraph`: só arestas
  com **ambas** as pontas no conjunto, ordenadas por `id`. `induced_subgraph` devolve
  `EntityNotFound(<primeiro id ausente>)`.
- `remove_*`: o store é alterado primeiro; se o SQLite falhar, o cache em memória **não** muda.

---

## 3. Bugs pré-existentes encontrados e corrigidos (não pedidos explicitamente)

1. **`add_entity`/`add_relationship` com `id` repetido duplicavam nó/aresta em memória**, embora o
   SQLite fizesse upsert (`ON CONFLICT(id)`). Isso inflaria `hubs`, `stats` e `PageRank`. Agora é
   upsert por `id` (índice `edge_map`); testes `re_adding_same_*`.
2. **`EntityExtractor::default()` (via `derive(Default)`) produzia extrator sem padrões** (nunca
   extraía nada). Agora `Default` = `new()`; teste `default_extractor_is_equivalent_to_new`.
3. `KnowledgeGraph::load()` fazia N+1 consultas (uma por entidade); agora usa
   `list_all_relationships()` (1 consulta). Mesma semântica (arestas com ponta ausente são
   ignoradas).

---

## 4. Verificação de `unwrap_used` / `expect` / `panic`

Estado inicial (lido, não presumido): 6 `#[allow(clippy::unwrap_used)]` em código **de produção**
— `extractor.rs::new` (`Regex::new(..).unwrap()`) e `store.rs::{get_entity, get_relationship,
list_outgoing_edges, list_incoming_edges, list_all_entities}` (`Uuid::parse_str(..).unwrap()` dentro
dos closures de linha). O relatório anterior afirmava "sem unwrap fora de testes", o que era
**falso**: os `allow` apenas silenciavam o lint, e um UUID corrompido no banco causava pânico.

Estado final:

- `store.rs`: UUID inválido → `rusqlite::Error::FromSqlConversionFailure` → `GraphError::Database`
  (helper `parse_uuid`; mapeadores `row_to_entity`/`row_to_relationship` compartilhados). Teste
  `store_corrupt_uuid_is_error_not_panic`.
- `extractor.rs`: `try_new()` propaga `GraphError::InvalidPattern`; `new()` usa `filter_map(.ok())`
  (padrões estáticos cobertos por `all_static_patterns_compile`; se um dia falhar, o padrão é
  omitido em vez de pânico).
- `graph.rs`: removidas as indexações que podiam entrar em pânico (`prev[&current]`,
  `self.graph[idx]`) em favor de `.get()`/`node_weight()`; `#[allow(dead_code)]` de `EdgeData`
  removido (o campo agora é usado).
- Auditoria por `grep` (padrões `unwrap(`, `expect(`, `panic!`, `unreachable!`, `todo!`,
  `println!`, `eprintln!`, `dbg!`, `allow(`, `unsafe`): **zero ocorrências em código de produção**
  em `crates/graph/src` (todas as restantes estão após `#[cfg(test)]`). **Zero `#[allow(...)]`
  em `src/`.** O único `allow` do crate é `#![allow(clippy::unwrap_used, clippy::float_cmp)]` em
  `tests/analytics.rs` (código de teste).
- `clippy -D warnings` passa com o lint `unwrap_used = "warn"` do workspace **sem** `allow` em
  produção, o que confirma o resultado de forma mecânica.

Ressalva: `properties_json` ilegível continua degradando para mapa vazio (`unwrap_or_default`,
comportamento original). Isso não é pânico, mas esconde corrupção; deixei como estava para não
mudar semântica de leitura sem decisão sua.

---

## 5. Testes

Novos: `crates/graph/tests/analytics.rs` (30 testes, API pública, ids fixos via `Uuid::from_u128`)
+ 6 unit tests em `store.rs`/`extractor.rs` + 1 doctest em `pagerank`.

| Área | Cobertura |
|---|---|
| `hubs` | paralelas contam; empate por `(name,id)` com homônimos e inserção fora de ordem; métricas In/Out/Total; `limit` 0/truncagem/grafo vazio; auto-laço; independência da ordem de inserção |
| `pagerank` | grafo vazio; `damping` inválido (7 valores, ponderado e não ponderado, mensagem de erro); nó isolado = 1.0; isolados uniformes + ordem; forma fechada `A→B` (`rA = 1/(2+d)`) e soma ≈ 1; soma ≈ 1 com pendentes/isolados/ciclos; `iterations=0`; simétricos por nome; ponderado vs. não ponderado; paralelas (2×1.0 ≡ 1×2.0 bit-a-bit); pesos `0`/negativo/`inf` ignorados; overflow de peso → pendente; auto-laço; **bit-identidade entre ordens de inserção** |
| tipos/subgrafo | `entities_by_type`; `stats`; `subgraph_by_type`; `induced_subgraph` (dedup, id ausente, vazio) |
| upsert/remoção | id repetido de entidade/aresta; cascata de `remove_entity` (memória + SQLite + `load`); `remove_relationship` |
| persistência | arquivo SQLite em `tempdir`: grava → descarta → reabre → `load()` → `Snapshot` (entidades com `description`/`properties`, arestas com tipo/peso/evidência/propriedades, `stats`, `hubs`, **PageRank bit-a-bit**) idêntico; remoção persiste após reabrir; arestas órfãs deixadas por escritor externo são ignoradas no `load` |

---

## 6. Comandos executados e saída resumida

Build isolado: `CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-graph`, sempre
`-p chieko-knowledge-graph` (nunca `--workspace`).

```text
$ cargo test -p chieko-knowledge-graph              # baseline, antes de editar
  35 passed; 0 failed (única suíte, `src/lib.rs`; 41 hoje = 35 + 6 novos)

$ cargo fmt -p chieko-knowledge-graph -- --check    # final
  (sem saída, exit 0)

$ cargo clippy -p chieko-knowledge-graph --all-targets -- -D warnings   # final
  Finished `dev` profile — sem warnings

$ cargo test -p chieko-knowledge-graph              # final
  unit (src/lib.rs):      41 passed; 0 failed
  tests/analytics.rs:     30 passed; 0 failed
  doc-tests:               1 passed; 0 failed

$ bash scripts/check-kit-independence.sh
  OK: nenhum kit-* depende de chieko-*.
```

---

## 7. O que NÃO foi feito / NÃO verificado

- **Mutation check não executado.** Troquei os pesos do teste de bit-identidade para
  `1.0, 1.0, 1e16` (soma em `f64` dependente da ordem) e tentei remover o desempate por `id` das
  arestas para confirmar que o teste falharia, mas a execução foi bloqueada pelo ambiente e a
  mutação foi **revertida** sem rodar. Portanto a *sensibilidade* desse teste a uma regressão
  da ordenação **não está comprovada empiricamente**; só que ele passa com o código atual.
- Sem benchmark/limites de escala (ADR-003 pede spike com critérios de aceitação para a Alt. C):
  PageRank é O(iterações · (V + E)) em memória; nada foi medido.
- Pesos `NaN`: o SQLite converte `NaN` em `NULL` e a coluna é `NOT NULL`, então `add_relationship`
  com `NaN` falha no store (erro `Database`). Comportamento deduzido do DDL, **não testado**.
- `properties_json` corrompido segue sendo silenciosamente ignorado (ver §4).
- `get_all_entities()` mantém ordem de inserção interna (compatibilidade); para ordem canônica use
  `entities_by_type`/`induced_subgraph`.
- Não há `Update` parcial de entidades/arestas além do upsert por `id`; unicidade `(name,
  entity_type)` (KG-5) continua fora de escopo.
- Não foram feitas: ferramentas MCP `graph_hubs`/`graph_neighbors`, wiring em `chieko-executor`/
  `chieko-cli`/`chieko-web`, atualização do status da ADR-003 — todos fora do escopo permitido
  (`MEMORY.md`, `crates/README.md`, ADRs e outros crates não foram tocados). O
  `knowledge-graph-report.md` anterior também **não** foi editado; esta página o complementa e
  corrige a afirmação sobre `unwrap` (§4).
- MSRV não verificada. Testado apenas no macOS (Darwin 25.6.0) com o toolchain do repositório.
- Concorrência: `GraphStore` serializa acessos por `Mutex`; nada foi testado com múltiplas threads
  ou múltiplos processos escrevendo (apenas um escritor externo sequencial, no teste de órfãs).
