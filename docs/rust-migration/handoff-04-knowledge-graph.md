# Handoff 04 — `packages/knowledge-graph` (grafo de entidades)

> **Série:** Chieko → Rust
> **Alvo Rust sugerido:** crate `chieko-knowledge-graph` (`crates/knowledge-graph`) — **prioridade baixa**
> **Arquivos varridos:** `graph.py` (137 l.), `extractor.py` (41), `pyproject.toml`,
> `tests/unit/test_knowledge_graph.py` (161); tabelas `graph_*` em `knowledge-base/database.py`
> **Status da varredura:** concluída

---

## 1. Achado principal: código sem consumidor

`grep` em `mcp/`, `apps/`, `examples/` e `packages/article-generator` por `NetworkXGraph`,
`EntityExtractor`, `chieko_knowledge_graph`, `get_neighbors`, `find_path`, `extract_entities`:
**zero ocorrências**. O pacote só é exercitado pelos próprios testes. O ROADMAP confirma:
"MCP tools for graph queries" e "Automatic knowledge graph population from vault" estão **abertos**.

**Implicação:** não há comportamento de produção a preservar, nem cliente quebrando. Pode ser
portado **por último** (ou adiado para depois da paridade) sem risco ao usuário. A única
restrição real: **manter as tabelas `graph_entities`/`graph_edges` no esquema** (já criadas pelo
`initialize()` do knowledge-base — handoff 03 §3), para não divergir do DB existente.

## 2. Componentes

### 2.1 `NetworkXGraph(KnowledgeGraphInterface)`

Estado: `graph: nx.DiGraph` (cache), `_entities: dict[str, Entity]`, `database: KnowledgeDatabase`.

| Método | Comportamento |
|---|---|
| `add_entity` | `database.upsert_entity` **e** indexa em memória (nó com `name`, `entity_type`, `description`) |
| `add_relationship` | `database.add_edge` **e** `graph.add_edge(src, dst, id, relationship_type, weight, evidence)` |
| `get_neighbors(id, max_depth=1)` | BFS **não-direcionado** (sucessores ∪ predecessores) até `max_depth`; exclui o nó inicial e os já visitados; retorna só nós presentes em `_entities`; **ordem = iteração de `set`** (não determinística) |
| `find_path(src, dst)` | `nx.shortest_path` no grafo **direcionado**, **sem peso** (BFS); `[]` se sem caminho ou nó inexistente; `src==dst` → `[src]`; filtra do resultado nós sem entidade |
| `extract_entities(text)` | delega ao `EntityExtractor` (não persiste nada) |
| `load()` | zera cache; relê `graph_entities` e `graph_edges` do DB e reindexa (coerção `str→UUID` pelo Pydantic) |

> O cache em memória **só existe após `add_*` ou `load()`**. Uma instância nova consultada sem
> `load()` retorna vazio. Quem consumir (futuro) precisa chamar `load()`.

### 2.2 `EntityExtractor` (regex, sem estado)

| Tipo | Regex (Python) |
|---|---|
| `URL` | `https?://[^\s]+` |
| `EMAIL` | `\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Z\|a-z]{2,}\b` |
| `ACRONYM` | `\b[A-Z]{2,}\b` |
| `VERSION` | `\bv?\d+\.\d+(?:\.\d+)?\b` |

Algoritmo: para cada padrão, na ordem acima, `finditer`; dedup por **valor literal** num `seen`
compartilhado entre padrões (primeira ocorrência vence, o tipo é o do primeiro padrão que a
achou); cada achado vira `Entity(name=valor, entity_type=TIPO)` com **UUID novo**.
Padrões são independentes (um `VERSION` dentro de uma `URL` é extraído também).

## 3. Bugs e armadilhas

| ID | Sev. | Problema | Recomendação |
|---|---|---|---|
| KG-1 | 🟠 | **Arestas paralelas perdidas em memória:** `DiGraph.add_edge(u,v)` repetido sobrescreve atributos; o DB guarda ambas (PK = id da relação). Cache ≠ DB | `petgraph::StableGraph` (permite paralelas) ou `GraphMap` com `Vec<Edge>` por par — preferir multigrafo |
| KG-2 | 🟠 | `get_neighbors` ignora direção; `find_path` respeita direção → semânticas inconsistentes | Documentar; opcionalmente `find_path` com flag `directed` (default = comportamento atual) |
| KG-3 | 🟠 | Saída de `get_neighbors` não determinística | Rust: ordenar (ex.: por `name`, depois `id`) → testes estáveis |
| KG-4 | 🟡 | Arestas podem apontar para entidades inexistentes (nó "fantasma" sem atributos); `find_path` remove esses nós do resultado, devolvendo caminho "encurtado" que não é um caminho | Validar existência no `add_relationship` (erro) ou manter e documentar |
| KG-5 | 🟡 | Sem unicidade `(name, entity_type)`; sem delete/update de entidades e arestas | Fora do escopo da paridade |
| KG-6 | ⚪ | `EMAIL`: classe `[A-Z\|a-z]` aceita `\|` no TLD (erro clássico) | Corrigir para `[A-Za-z]` (mudança trivial; documentar) |
| KG-7 | 🟠 | `URL` greedy inclui pontuação final (`https://x.com.` → inclui o `.`; `)` e `,` também) | Melhoria opcional: trim de `.,;:)!?` finais |
| KG-8 | 🟡 | Extração gera `Entity` com UUID aleatório — não idempotente, sem dedup contra o DB | Decisão futura (ADR-003 §4: gate de qualidade) |
| KG-9 | 🟡 | `extract_entities` é `async` sem I/O (só embrulha função síncrona) | Rust: função síncrona |

## 4. Mapeamento para Rust

| Python | Rust |
|---|---|
| `networkx.DiGraph` | `petgraph::stable_graph::StableDiGraph<NodeData, EdgeData>` + `HashMap<Uuid, NodeIndex>` |
| `nx.shortest_path` (BFS) | `petgraph::algo::astar` com custo 1, ou BFS manual (`petgraph::visit::Bfs` + predecessores) |
| `re` | crate `regex` — todos os 4 padrões usam só features suportadas (sem lookaround/backrefs); `\b`/`\w` são Unicode por padrão em ambos |
| `json.loads(row[...])` | `serde_json::from_str` com tratamento de erro (hoje um JSON inválido derruba `load()` inteiro) |

Dependência do crate: `chieko-core` + `chieko-knowledge-base` (para as operações `upsert_entity`,
`add_edge`, `list_*_rows`). Em Rust, preferir **tipos** (`Entity`, `Relationship`) na API do DB em
vez de `dict` cru (`list_entity_rows` devolve `dict[str, Any]` hoje).

## 5. Testes existentes

8 testes de grafo (add/persist entidade e relação, neighbors, find_path com `len(path) >= 2`,
`load` reconstrói entidades e arestas) + 3 de extrator (URL ≥ 2, `MCP` entre acrônimos, ≥ 1 versão).
Observação: acessam **atributos privados** (`graph._entities`, `graph.graph.has_edge`); no Rust
expor acessores `#[cfg(test)]` ou testar via API pública (`neighbors`, `has_edge`).
Asserções são frouxas (`>= 2`, `any(...)`) — endurecer (ex.: `find_path` == `[a, b, c]` exatos).

## 6. Decisões em aberto

| ID | Decisão | Recomendação |
|---|---|---|
| D-kg-1 | Portar agora ou adiar? | **Adiar** até existir consumidor (MCP tools `graph_neighbors`/`graph_hubs` da ADR-003 §3). Se portar, manter mínimo |
| D-kg-2 | PageRank/hubs (ADR-003 §2) | Não existe no Python; `petgraph` não traz PageRank pronto → implementar depois, se necessário |
| D-kg-3 | Corrigir KG-1/KG-6/KG-7 na portagem? | Sim, são baratos; registrar no changelog da migração |

## 7. Checklist de aceite (quando for portado)

- [ ] Esquema `graph_*` inalterado; DB criado pelo Python abre no Rust e vice-versa
- [ ] `get_neighbors`/`find_path` com saída determinística e testes de igualdade exata
- [ ] Multigrafo preserva arestas paralelas após `load()`
- [ ] Extrator com os 4 padrões e casos de borda (pontuação final, e-mail com TLD inválido)

---
Anterior: [`handoff-03`](handoff-03-knowledge-base.md) · Próximo: [`handoff-05-research-engine.md`](handoff-05-research-engine.md)
