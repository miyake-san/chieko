# Relatório: analytics de grafo via API local (`chieko-web`, ADR-003 R5)

> Data: 2026-12-10 · Escopo editado: `crates/web/**` e este arquivo.
> Nenhum `git commit/push/stash/reset` foi executado. `Cargo.toml` da raiz, `MEMORY.md`,
> `crates/README.md`, `crates/graph/**`, `crates/parity-tests/**` e demais crates **não** foram tocados.
> Única dependência adicionada em `crates/web/Cargo.toml`: `chieko-knowledge-graph = { path = "../graph" }`
> (interna, já no workspace; nenhuma dependência externa nova).

---

## 1. O que foi feito

### Estado e wiring

- `AppState` ganhou o campo privado `graph_store: Option<Arc<GraphStore>>` e o builder
  `AppState::with_graph_store(Arc<GraphStore>)`. `AppState::new`, `with_host_guard`, `router`,
  `validate_bind` e `HostGuard` mantêm assinatura e semântica (nenhuma linha dessas APIs mudou).
- `crates/web/src/main.rs`: `GraphStore::open(&config.db_path)` sobre o **mesmo `chieko.db`** do vault
  (ADR-003, Alternativa A), anexado com `.with_graph_store(...)`.
- As 6 rotas novas entram no sub-router `protected`, logo ficam atrás de `require_token` (WEB-1) e do
  `HostGuard` (WEB-5, camada mais externa), exatamente como `/knowledge*`. `/health` e as 6 rotas
  antigas do FastAPI e o contrato `{"detail": "..."}` não foram alterados.

### Rotas novas (todas `GET`, somente leitura; outros métodos → `405`)

Erros sempre `{"detail": "<texto>"}`. Os parâmetros de query são lidos como texto e validados à mão para
que qualquer valor inválido vire **`422`** (o `Query<struct>` do axum devolveria `400`).

| Rota | Parâmetros (padrão) | Sucesso (`200`) |
|---|---|---|
| `GET /api/v1/graph/stats` | — | objeto `GraphStats` |
| `GET /api/v1/graph/hubs` | `limit` (10, `1..=100`), `metric` (`total`\|`in`\|`out`, padrão `total`, case-insensitive) | array de hubs |
| `GET /api/v1/graph/pagerank` | `damping` (0.85, finito, `(0,1)` aberto), `iterations` (20, `0..=200`), `weighted` (`true`\|`false`, padrão `true`) | array ranqueado |
| `GET /api/v1/graph/entities` | `entity_type` (opcional; um dos 11 tipos, case-insensitive) | array de entidades |
| `GET /api/v1/graph/entities/{id}/neighbors` | `depth` (1, `1..=5`) | array de entidades |
| `GET /api/v1/graph/path` | `from`, `to` (UUIDs, obrigatórios) | array de entidades (origem → destino) |

### Schemas JSON

```jsonc
// stats
{"entity_count": 5, "relationship_count": 5, "isolated_count": 1,
 "entities_by_type": [{"entity_type": "concept", "count": 3}, ...]}   // ordenado por nome do tipo

// hubs  (ordem: grau da métrica desc, depois name asc, depois id asc; grau 0 omitido)
[{"id": "<uuid>", "name": "A", "entity_type": "concept",
  "in_degree": 0, "out_degree": 3, "total_degree": 3}]

// pagerank  (score desc; desempate name, id; soma ~ 1.0; bit a bit reprodutível)
[{"id": "<uuid>", "name": "D", "entity_type": "organization", "score": 0.31}]

// entities / neighbors / path  (EntityResponse: campos sempre presentes)
[{"id": "<uuid>", "name": "C", "entity_type": "person",
  "description": null, "properties": {}}]
// entities: ordenado por (name, id). neighbors: BFS NÃO direcionado, ordenado por (name, id),
// exclui a própria entidade. path: BFS DIRECIONADO, inclui origem e destino.
```

### Contrato de erros

| Situação | Status / `detail` |
|---|---|
| `limit`/`metric`/`damping`/`iterations`/`weighted`/`depth`/`entity_type` inválidos (inclui não numérico, negativo, `nan`, `inf`, vazio) | `422` com mensagem específica (ex.: `limit must be between 1 and 100`, `metric must be one of: total, in, out`, `damping must be a number strictly between 0 and 1`, `iterations must be between 0 and 200`, `depth must be between 1 and 5`, `entity_type must be one of: concept, person, ...`) |
| `{id}` de `neighbors` não é UUID; `from`/`to` ausentes ou não UUID | `422` (`id must be a valid UUID` / `from must be a valid UUID` / `to must be a valid UUID`) |
| `neighbors`: entidade inexistente; `path`: `from` **ou** `to` inexistente | `404 {"detail": "Entity not found"}` |
| `path`: ambas existem, mas não há caminho direcionado | `404 {"detail": "No path found"}` |
| `path` com `from == to` existente | `200` com array de 1 entidade |
| `AppState` sem `GraphStore` (ex.: `AppState::new` antigo) | `503 {"detail": "graph store unavailable"}` |
| Falha de SQLite / `JoinError` | `500 {"detail": "Internal server error"}` (log via `tracing::error!`) |
| Token ausente/errado / Host-Origin fora da lista | `401` / `403`, como nas demais rotas |

Ordem de checagem: validação de parâmetros (`422`) vem **antes** do `503`; o `503` vem antes de qualquer
`404`. Em grafo vazio: `stats` zerado, `hubs`/`pagerank`/`entities` = `[]`, `neighbors`/`path` = `404`.

### Execução assíncrona

Toda leitura roda em `tokio::task::spawn_blocking` (helper `with_graph`). Dentro do bloco bloqueante,
`load_snapshot` lê `list_all_entities` + `list_all_relationships` do `Arc<GraphStore>` compartilhado
(somente leitura) e monta um `KnowledgeGraph` sobre um `GraphStore` **em memória** (porque
`KnowledgeGraph::new` toma posse do store e `crates/graph` não podia ser alterado), via `load()`.
Arestas com ponta ausente são descartadas antes (o DDL não tem FK; sem esse filtro uma aresta órfã
faria a rota inteira falhar). Sem `unwrap/expect/panic/println!` em código de produção; `unsafe` proibido
pelo lint do workspace.

---

## 2. Testes (`crates/web/src/lib.rs`, `tower::ServiceExt::oneshot`, sem socket)

13 testes novos (33 no total em `src/lib.rs`, contra 20 antes):

| Teste | Cobre |
|---|---|
| `graph_routes_answer_503_when_no_graph_store_is_attached` | 6 rotas → `503`; `/health` e `/knowledge` seguem `200` |
| `graph_routes_on_an_empty_graph` | grafo vazio nas 6 rotas |
| `graph_stats_on_a_populated_graph` | contagens, isolados, `entities_by_type` ordenado; dados escritos **depois** de criar o router são vistos |
| `graph_hubs_are_ordered_deterministically_and_honour_metric_and_limit` | empate por nome, arestas paralelas contam, grau 0 omitido, `in`/`out`/`total`, `limit`, repetibilidade |
| `graph_hubs_reject_invalid_parameters_with_422` | `limit=0/101/abc/-1`, `metric=bogus/vazio` |
| `graph_pagerank_is_ranked_normalised_and_deterministic` | ordenação, soma ≈ 1, igualdade entre chamadas, padrões explícitos == padrões, `weighted=false`, `iterations=0` (uniforme), `iterations=200` |
| `graph_pagerank_rejects_invalid_parameters_with_422` | `damping` `0/1/1.5/-0.1/nan/inf/abc`, `iterations=201/-1/x`, `weighted=maybe`; grafo vazio também valida |
| `graph_entities_lists_canonically_and_filters_by_type` | ordem `(name,id)`, filtro por tipo (case-insensitive), tipo válido sem entidades → `[]`, `entity_type` inválido → `422` |
| `graph_neighbors_are_deterministic_and_validate_depth_and_existence` | `depth` 1/2, BFS não direcionado, isolada, `depth=0/6/-1/abc/vazio` → `422`, `404` inexistente, id não UUID → `422` |
| `graph_path_is_the_shortest_directed_path_with_documented_404s` | menor caminho, `from==to`, sem caminho reverso/até isolada → `404 No path found`, entidade ausente → `404 Entity not found`, params faltando/mal formados → `422` |
| `token_web1_protects_every_graph_route` | sem token / errado / prefixo+extra → `401`; token certo → `200` |
| `host_guard_web5_protects_every_graph_route` | Host forjado (com e sem token válido) e Origin forjado → `403`; Host bom sem token → `401`; com token → `200` |
| `graph_routes_are_read_only` | `POST/PUT/DELETE/PATCH` → `405`; nada alterado |

Os 20 testes pré-existentes seguem passando sem modificação.

---

## 3. Comandos executados e saída resumida

Build isolado: `CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-web-graph`, sempre
`-p chieko-web` (nunca `--workspace`).

```text
$ cargo fmt -p chieko-web -- --check
  (sem saída, exit 0)

$ cargo clippy -p chieko-web --all-targets -- -D warnings
  Finished `dev` profile — sem warnings

$ cargo test -p chieko-web
  src/lib.rs      : 33 passed; 0 failed
  src/main.rs     : 0 tests
  tests/binary.rs : 6 passed; 0 failed
  doc-tests       : 0
```

Histórico honesto: a 1ª execução de `cargo test --lib` teve 1 falha num teste que eu mesmo escrevi
(`graph_ignores_edges_whose_endpoints_are_missing`): `GraphStore::upsert_relationship` recusa arestas
com ponta inexistente (`ReferencedEntityNotFound`), então não dá para criar uma aresta órfã pela API
pública do store, ao contrário do que o relatório do grafo sugeria. O teste foi **removido**; o filtro
de órfãs em `load_snapshot` permanece como defesa, **sem teste** (ver §5).

### Sandbox e `tests/binary.rs`

`tests/binary.rs` (6 testes, que abrem sockets TCP loopback reais e agora também executam
`GraphStore::open` no startup do binário) **passou 6/6 dentro do sandbox desta sessão**; não houve
`Operation not permitted`. Nenhum bloqueio de sandbox a registrar nesta execução. Mesmo assim, o
`MEMORY.md` registra que esse tipo de teste costuma exigir execução fora do sandbox; se o ambiente de
quem for validar for mais restrito, trate `binary.rs` como "requer revalidação fora do sandbox".

---

## 4. Decisões de projeto a confirmar

1. **Formato de lista**: `hubs`, `pagerank`, `entities`, `neighbors` e `path` devolvem **array JSON no
   topo** (como `/knowledge`), sem envelope `{"items": ...}`. Mudar para envelope é trivial, mas quebra clientes.
2. **`pagerank`/`entities` sem paginação** (o pedido não incluía `limit`/`offset` aí): a resposta cresce
   com o grafo. Aceitável para o alvo do ADR-003 (C3, milhares a dezenas de milhares de nós).
3. **Hubs de grau 0 omitidos** (herdado do contrato do crate `graph`).
4. **`entity_type` estrito na API**, ao contrário de `EntityType::parse` (que mapeia desconhecido para
   `other`): a API recusa com `422` para não mascarar erros de digitação.
5. **Snapshot por requisição**: cada chamada relê `graph_entities`/`graph_edges` e reconstrói o grafo
   (O(V+E)). Simples e sempre consistente com o banco, mas sem cache. As duas leituras não compartilham
   uma transação (uma escrita concorrente entre elas é tolerada pelo filtro de órfãs).

---

## 5. O que NÃO foi feito / NÃO foi verificado

- **`crates/parity-tests` e o workspace inteiro não foram executados** (restrição `-p chieko-web`).
  A não regressão nas 6 rotas antigas está evidenciada apenas pelos 20 testes antigos de `chieko-web`
  e pelos 6 de `binary.rs`; o golden/parity do web não foi rodado.
- **Filtro de arestas órfãs em `load_snapshot` sem teste**: não há como criar órfãs pela API pública do
  `GraphStore`; seria preciso SQL cru (`rusqlite`), que não é dependência de `chieko-web`.
- **Nenhum teste de `main.rs` com dados reais**: `binary.rs` valida que o binário sobe com `GraphStore`
  aberto no `chieko.db`, mas nenhum teste faz requisição HTTP às rotas de grafo no processo real.
  A cobertura das rotas é via `oneshot`.
- **Sem teste de carga/escala nem medição de latência** do snapshot por requisição; sem verificação de
  concorrência real de escritores (processos externos gravando no `chieko.db` durante leituras).
- **Não verificado**: que `spawn_blocking` nunca bloqueia o runtime sob carga (é apenas a construção
  correta; não há teste de starvation).
- Sem rotas de escrita (add/remove de entidades), sem cache, sem paginação, sem `subgraph`; nenhuma
  tool MCP `graph_hubs`/`graph_neighbors`, nenhuma UI `/graph`, nenhum comando `chieko graph`.
- **Não atualizados** (fora do escopo permitido): `MEMORY.md`, `crates/README.md`, status da ADR-003,
  `.env`/`env.example`, documentação de API. O `Cargo.lock` da raiz pode ter sido regravado pelo cargo
  por causa da nova dependência de caminho: `git status` mostra `Cargo.lock` modificado, mas como outros
  agentes rodam em paralelo no mesmo diretório não dá para atribuir a mudança só a este trabalho; o
  arquivo não foi editado manualmente nem revertido por mim.
- Testado apenas em macOS (Darwin 25.6.0); MSRV não verificada.
