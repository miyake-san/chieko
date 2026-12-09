# Handoff 03 — `packages/knowledge-base` (Markdown + SQLite FTS5)

> **Série:** Chieko → Rust
> **Alvo Rust sugerido:** crate `chieko-knowledge-base` (`crates/knowledge-base`)
> **Arquivos varridos:** `database.py` (314 l.), `storage.py` (127), `vault.py` (82), `search.py` (30),
> `tags.py` (53), `__init__.py`, `pyproject.toml`; testes `test_storage.py`, `test_tags.py`,
> `test_vault.py`
> **Status da varredura:** concluída. Comportamentos de **biblioteca** (PyYAML /
> python-frontmatter) estão marcados 🔶 *inferido* — não foram executados (ver §9).

---

## 1. Papel e importância

É **o contrato de dados do produto**. Tudo que o usuário possui (vault `.md`, `chieko.db`) é lido e
escrito aqui. Numa migração *strangler* (D1 do handoff 01) Python e Rust **escreverão no mesmo vault
e no mesmo DB**, então este crate define se a migração é segura. É o crate de maior risco e deve
ser o segundo a portar (depois do `core`).

Componentes: `MarkdownStorage` (arquivos), `KnowledgeDatabase` (SQLite), `FullTextSearch`,
`TagManager`, e `KnowledgeVault` (fachada que implementa `KnowledgeBaseInterface`).

## 2. Contrato 1 — arquivos Markdown

### 2.1 Layout

- Diretório plano: `<vault>/<uuid>.md` (um arquivo por item, **sem subpastas**).
- `list_all()` = `glob("*.md")` **não recursivo** (inclui qualquer `.md` do diretório, mesmo não criado
  pelo Chieko).
- Criação do diretório do vault no construtor (`mkdir -p`).

### 2.2 Frontmatter escrito por `save()`

Chaves, na ordem de construção do dict:

| Chave | Valor |
|---|---|
| `id` | `str(uuid)` |
| `title` | título |
| `created_at`, `updated_at` | `datetime.isoformat()` (UTC-aware → `2025-01-01T00:00:00+00:00`; microssegundos **omitidos se zero**) |
| `tags` | lista de **nomes** (`Tag.color/description` **não** persistem) |
| `sources` | lista de `{title, url}` — **só esses 2 campos** |
| `summary` | só se truthy |
| …`item.frontmatter` | `meta.update(...)` por **último** (pode sobrescrever chaves acima — KB-6) |

Corpo = `item.content`. Serialização via `frontmatter.dumps(Post(content, **meta))`.

🔶 *Inferido do código-fonte de python-frontmatter/PyYAML:* o YAML é emitido com `yaml.dump(…,
default_flow_style=False, allow_unicode=True)`; **`sort_keys` default = True ⇒ chaves em ordem
alfabética** (`created_at, id, sources, summary, tags, title, updated_at, …`), **diferente** do
exemplo do `ARCHITECTURE.md` (id, title, tags, created_at). Strings que parecem timestamp são
emitidas **entre aspas** pelo PyYAML (para não virarem `datetime` no round-trip).

### 2.3 Parsing em `_parse_file()`

1. `frontmatter.load(path)` → `post.metadata` (dict) + `post.content` (🔶 conteúdo com `strip()`).
2. Chaves reservadas removidas do meta: `tags` (só itens `str` viram `Tag`), `sources` (só itens
   `dict` → `Source(title=s.get("title","Unknown"), url=s.get("url"))`), `id` (`UUID(...)`),
   `title` (default = `path.stem`), `created_at`/`updated_at` (`datetime.fromisoformat`),
   `summary`.
3. `wikilinks = re.findall(r"\[\[([^\]]+)\]\]", content)` — captura **bruta** (inclui `|alias` e
   `#heading`; duplicatas preservadas; ordem de aparição).
4. **Resto do meta** → `KnowledgeItem.frontmatter`.
5. Campos ausentes → defaults do modelo (**novo `id` aleatório a cada leitura** se não houver
   `id`; `created_at/updated_at` = *agora*).

### 2.4 Operações de arquivo

| Op | Comportamento |
|---|---|
| `save` | `path.write_text(...)` UTF-8, **trunca e escreve no lugar** (não atômico) |
| `load(id)` | `None` se o arquivo não existe |
| `load_by_title` | slug: `re.sub(r"[^\w\s-]","",title.lower()).strip()` → `re.sub(r"[-\s]+","-",slug)`; **nunca chamado** (código morto) |
| `delete` | `unlink`; `True/False` conforme existia |

## 3. Contrato 2 — esquema SQLite (DDL **literal**, deve ser preservado)

```sql
CREATE TABLE IF NOT EXISTS knowledge_items (
  id TEXT PRIMARY KEY, title TEXT NOT NULL, summary TEXT, content TEXT NOT NULL,
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
  tags_json TEXT NOT NULL DEFAULT '[]', sources_json TEXT NOT NULL DEFAULT '[]',
  metadata_json TEXT NOT NULL DEFAULT '{}');
CREATE VIRTUAL TABLE IF NOT EXISTS knowledge_fts
  USING fts5(id UNINDEXED, title, content, summary);
CREATE TABLE IF NOT EXISTS tags (name TEXT PRIMARY KEY, color TEXT, description TEXT);
CREATE TABLE IF NOT EXISTS item_tags (
  item_id TEXT NOT NULL, tag_name TEXT NOT NULL, PRIMARY KEY (item_id, tag_name));
-- ADR-003 (consumido pelo handoff 04)
CREATE TABLE IF NOT EXISTS graph_entities (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, entity_type TEXT NOT NULL, description TEXT,
  properties_json TEXT NOT NULL DEFAULT '{}', source_ids_json TEXT NOT NULL DEFAULT '[]');
CREATE TABLE IF NOT EXISTS graph_edges (
  id TEXT PRIMARY KEY, source_id TEXT NOT NULL, target_id TEXT NOT NULL,
  relationship_type TEXT NOT NULL, weight REAL NOT NULL DEFAULT 1.0,
  properties_json TEXT NOT NULL DEFAULT '{}', evidence TEXT);
CREATE INDEX IF NOT EXISTS idx_graph_edges_source ON graph_edges(source_id);
CREATE INDEX IF NOT EXISTS idx_graph_edges_target ON graph_edges(target_id);
```

Pontos do esquema:

- Sem FKs, sem `PRAGMA` (nem WAL, nem `foreign_keys`, nem `busy_timeout`), **sem versão de esquema**.
- FTS5 é tabela **standalone** (não *external content*), tokenizador default `unicode61`.
- `tags_json` = `[ {name,color,description}, … ]` (via `model_dump()`); `sources_json` = `Source`
  completo em JSON (`model_dump(mode="json")`) — **mais rico que o Markdown**; `metadata_json` =
  `item.frontmatter` (somente extras).
- Datas = `isoformat()` em TEXT. `list_item_ids` ordena por `updated_at DESC` (**ordem lexicográfica**).

### Operações (todas abrem **uma conexão nova** por chamada)

| Método | SQL / efeito |
|---|---|
| `initialize` | cria o esquema acima + `commit` |
| `upsert_item` | `INSERT … ON CONFLICT(id) DO UPDATE` (não atualiza `created_at`); FTS: `DELETE WHERE id=?` + `INSERT`; `item_tags`: delete + `INSERT OR IGNORE` por tag; 1 commit |
| `get_item_row` | `SELECT *` (não usado pelo vault) |
| `delete_item` | delete em `knowledge_items`, `knowledge_fts`, `item_tags`; retorna `rowcount>0` de `knowledge_items` |
| `full_text_search(q, limit)` | `SELECT id FROM knowledge_fts WHERE knowledge_fts MATCH ? LIMIT ?` — **query crua, sem `ORDER BY rank`** |
| `get_items_by_tag` | `SELECT item_id FROM item_tags WHERE tag_name=?` (case-sensitive) |
| `list_item_ids` | `ORDER BY updated_at DESC LIMIT ? OFFSET ?` |
| `upsert_tag` / `list_tags` / `delete_tag` | CRUD em `tags`; `delete_tag` também apaga `item_tags` (retorno = `rowcount` da tabela `tags`) |
| `retag_item` | `INSERT OR IGNORE INTO item_tags` |
| `upsert_entity`, `list_entity_rows`, `add_edge`, `list_edge_rows` | tabelas do grafo (handoff 04) |

## 4. Fachada `KnowledgeVault`

- `initialize()` → só `database.initialize()` (**quem chama precisa chamar antes de `add_item`**).
- `add_item`: `storage.save` **depois** `database.upsert_item` (sem transação conjunta).
- `update_item`: **muta** `item.updated_at = now(UTC)`, depois save + upsert; **não** verifica existência.
- `get_item`: lê **só do Markdown** (não consulta o DB).
- `delete_item`: `file_deleted or db_deleted`.
- `search`: FTS → ids → `storage.load` (ids sem arquivo são **ignorados silenciosamente**).
- `search_by_tags(tags)`: união (OR) dedupada por UUID, na ordem de `tags` e depois ordem do DB.
- `list_items(offset, limit)`: ids paginados do DB → Markdown (itens sem arquivo somem da página).
- `tag_manager.merge_tags(src, dst)`: re-associa `item_tags` de `src`→`dst` **somente no DB**,
  apaga a tag `src` (retorna a `Tag` destino, criando-a em memória se não houver linha).

## 5. Catálogo de bugs e lacunas (decidir: **paridade** ou **correção**)

Severidade: 🔴 perda/corrupção ou crash em uso normal · 🟠 comportamento surpreendente ·
🟡 dívida/ADR · ⚪ cosmético.

| ID | Sev. | Problema | Recomendação para o Rust |
|---|---|---|---|
| KB-1 | 🔴 | `MATCH` com **query crua**: `foo-bar`, `C++`, aspas desbalanceadas, `AND` isolado etc. levantam `sqlite3.OperationalError (fts5: syntax error)` **não tratado** → vira erro/stack na CLI/MCP | Corrigir: tokenizar e citar termos (`"term"`), com modo `--raw` opcional; teste com entradas hostis |
| KB-2 | 🟠 | Sem `ORDER BY rank` → resultados sem relevância | Adicionar `ORDER BY rank` (melhoria de qualidade; documentar) |
| KB-3 | 🔴 | **Não há `resync`/`reindex`** (ADR-002 §Migration 1: "non-negotiable"). Notas escritas à mão/Obsidian nunca entram no índice; perder o DB perde busca/listagem (`list_items` usa o DB) | Implementar `chieko reindex` (varre o vault, `upsert_item` de tudo, limpa órfãos). **Pré-requisito** do strangler |
| KB-4 | 🔴 | Parsing frágil de notas escritas à mão: `created_at` não-citado no YAML vira `datetime`/`date` → `fromisoformat` lança `TypeError`; `id` inválido → `ValueError`; `tags: ai` (escalar) itera **caracteres** (`a`,`i`); `tags:`/`sources:` nulos → `TypeError`. O erro derruba a listagem inteira no servidor Obsidian | Parser tolerante: aceitar timestamp nativo YAML, string, naive (assume UTC), escalar→lista, nulo→vazio; **nunca** falhar a listagem por 1 arquivo (retornar `Result` por arquivo) |
| KB-5 | 🟠 | Round-trip **com perda**: `Source` só guarda `{title,url}` no `.md`; ao carregar, gera **novo `id` e novo `accessed_at`** a cada leitura; `Tag.color/description` perdidos; `wikilinks`/`embedding` fornecidos não persistem | Decidir o formato canônico (ver D-kb-2). No mínimo, persistir `id`/campos de `Source` no frontmatter de forma retrocompatível |
| KB-6 | 🟠 | `meta.update(item.frontmatter)` por último permite que extras **sobrescrevam** `id/title/tags/...` no arquivo | Reservar chaves; extras não podem colidir (erro ou ignorar) |
| KB-7 | 🔴 | `merge_tags`/`delete_tag` alteram **apenas o SQLite**. O Markdown (fonte da verdade) mantém a tag antiga → `get_item` mostra tag velha, e um reindex **desfaz** o merge | Fazer merge/delete reescrever os `.md` afetados (ou reindexar após) — alinhar com ADR-003 "centralizar retag" |
| KB-8 | 🟠 | Tabela `tags` só é populada por `create_tag`; tags vindas de itens só existem em `item_tags` ⇒ `list_tags` **não lista** tags realmente em uso; `delete_tag` retorna `False` para tag só-de-itens (mas apaga as associações) | Derivar `list_tags` de `tags ∪ item_tags`; retorno de `delete_tag` por "algo removido" |
| KB-9 | 🟠 | **Uma conexão por operação**, sem WAL/`busy_timeout`. ADR-002 R9 quer vários servidores MCP + CLI no mesmo DB ⇒ risco real de `database is locked` | Rust: `PRAGMA journal_mode=WAL; busy_timeout=5000; foreign_keys=ON`; conexão reutilizada por processo |
| KB-10 | 🟡 | FTS `DELETE … WHERE id=?` em coluna `UNINDEXED` = **scan completo** da tabela FTS a cada upsert (O(n)) | Opcional: usar `rowid` = hash/ID inteiro mapeado; só se o esquema puder mudar sem quebrar leitores Python |
| KB-11 | 🟡 | Sem versão de esquema/migrações | `PRAGMA user_version`; manter DDL idempotente compatível |
| KB-12 | 🟠 | Escritas **não atômicas**: arquivo truncado no lugar e arquivo→DB sem transação; crash entre as etapas deixa estado dividido | `write tmp + fsync + rename`; ordem arquivo→DB aceitável **se** houver `reindex` (KB-3) |
| KB-13 | 🟡 | ADR-002 R8 (**`visibility`**) e vetores/`sqlite-vec` **não implementados**; ROADMAP diz "wikilink parsing **and indexing**" mas só há parse ao ler (nada indexado) | Fora do escopo da paridade; registrar backlog. Não inventar `visibility` na migração |
| KB-14 | 🟠 | `list_items`/`search` descartam silenciosamente itens cujo `.md` sumiu → páginas menores que `limit` | Manter comportamento, mas logar `warn` com o id órfão |
| KB-15 | ⚪ | `load_by_title` nunca usado; `FullTextSearch` importa `KnowledgeBaseInterface` sem usar; dependência `markdown` sem uso | Não portar |
| KB-16 | 🟡 | Arquivos nomeados por UUID: `[[Título]]` do Obsidian **não resolve** para eles (grafo do Obsidian não liga); contradiz a promessa "Obsidian-compatible" | Decisão de produto (D-kb-3), **fora** da paridade |

## 6. Mapeamento para Rust

| Python | Rust |
|---|---|
| `aiosqlite` | `rusqlite` com `features = ["bundled"]` (FTS5 incluso no bundle) |
| `python-frontmatter` + PyYAML | split manual de `---` + parser YAML. **`serde_yaml` está arquivado/deprecado** — avaliar `serde_yaml_ng`/`serde_norway`, ou `saphyr`. Verificar manutenção atual antes de fixar |
| `re` (wikilinks, slug) | `regex` (`\w` é Unicode por padrão, como no Python 3 `str`) |
| `uuid`, `datetime` | `uuid`, `chrono` (`DateTime<Utc>`, `to_rfc3339_opts(SecondsFormat::AutoSi, false)` para `+00:00`) |
| `json.dumps` (`tags_json`, …) | `serde_json` — **atenção** a diferenças de formatação (`json.dumps` usa `", "` e `": "` por padrão; `serde_json::to_string` é compacto). Leitores devem parsear, não comparar texto |

### Requisitos de compatibilidade cruzada (strangler)

1. **Datas no YAML sempre entre aspas** ao escrever — um serializador que emita
   `created_at: 2025-01-01T00:00:00+00:00` sem aspas faria o PyYAML produzir `datetime` e o leitor
   Python quebrar (KB-4).
2. Ler **tudo** que o Python escreve e escrever só o que o Python lê (testar nos dois sentidos).
3. Não alterar nomes/colunas/DDL; novas colunas só aditivas e opcionais.
4. Preservar `[[...]]` regex exatamente (inclui alias/heading como texto).
5. 🔶 Não depender da **ordem das chaves** no YAML: semântica, não byte-a-byte. (Se a paridade
   byte-a-byte for desejada, alfabética conforme §2.2 — validar com golden.)

### Esboço de API

```rust
pub struct Vault { storage: MarkdownStorage, db: KnowledgeDb /* 1 Connection, WAL */ }
impl Vault {
    pub fn open(vault: &Path, db: &Path) -> Result<Self>;       // faz initialize()
    pub fn add_item(&self, item: &KnowledgeItem) -> Result<()>;
    pub fn get_item(&self, id: Uuid) -> Result<Option<KnowledgeItem>>;
    pub fn update_item(&self, item: &mut KnowledgeItem) -> Result<()>;
    pub fn delete_item(&self, id: Uuid) -> Result<bool>;
    pub fn search(&self, q: &str, limit: usize) -> Result<Vec<KnowledgeItem>>;
    pub fn search_by_tags(&self, tags: &[String]) -> Result<Vec<KnowledgeItem>>;
    pub fn list_items(&self, offset: usize, limit: usize) -> Result<Vec<KnowledgeItem>>;
    pub fn reindex(&self) -> Result<ReindexReport>;              // NOVO (KB-3)
}
```

(Síncrono — ver D-core-1. Envolver com `spawn_blocking` nas bordas async.)

## 7. Testes existentes e lacunas

Existentes (portar 1:1): save/load (id, título, tags, wikilinks), delete (+ inexistente), `list_all`
(3 arquivos), roundtrip de frontmatter custom, roundtrip de `Source`, CRUD/merge de tags (3 cenários
de merge: normal, destino sem linha, sem duplicar associação), vault: add/get, search ("Protocol"),
list com limit, delete, search_by_tags.

**Lacunas a cobrir no Rust (nenhum teste hoje):** hand-authored (datas sem aspas, id ausente,
tags escalar, nulos), FTS com caracteres especiais, ordem/paginação de `list_items`, round-trip
cruzado Python⇄Rust, concorrência (2 processos), reindex, e propriedade (`proptest`) do parser
de frontmatter.

## 8. Decisões abertas

| ID | Decisão | Recomendação |
|---|---|---|
| D-kb-1 | Paridade bug-a-bug ou corrigir KB-1/4/7? | **Corrigir** KB-1, 3, 4, 7, 9, 12 (são defeitos); manter o resto; listar mudanças no CHANGELOG da migração |
| D-kb-2 | Formato canônico de `Source`/`Tag` no `.md` | Estender o frontmatter de forma **aditiva** (ex.: `sources[].id/author/...`) e manter leitura do formato legado |
| D-kb-3 | Nomear arquivos por UUID vs slug do título (KB-16) | Fora do escopo; ADR própria depois |
| D-kb-4 | Parser YAML a adotar | Spike curto comparando `serde_yaml_ng` / `serde_norway` / `saphyr` com a suíte de §7 |

## 9. Verificação pendente (para quem assumir)

Rodar uma vez no Python (após `uv sync --all-packages`) um script que gere o **golden corpus**:
um vault com ~10 notas (inclusive unicode, aliases `[[a|b]]`, sources, extras no frontmatter, datas
com/sem microssegundos) + `chieko.db`, e commitá-lo em `tests/golden/`. Isso transforma os itens
🔶 em fatos e dá o oráculo de paridade para os crates Rust.

## 10. Checklist de aceite

- [ ] DDL idêntico (diff de `sqlite_master` contra um DB gerado pelo Python)
- [ ] Rust lê o vault golden e produz os mesmos `KnowledgeItem`s (JSON igual, exceto ids/datas regeneradas)
- [ ] Python lê vault escrito pelo Rust (datas citadas) — teste cruzado em CI
- [ ] KB-1/3/4/7/9/12 corrigidos com testes de regressão
- [ ] `reindex` idempotente reconstrói busca a partir só do vault
- [ ] Nenhum item de KB-15 portado

---
Anterior: [`handoff-02`](handoff-02-core.md) · Próximo: [`handoff-04-knowledge-graph.md`](handoff-04-knowledge-graph.md)
