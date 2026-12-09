# Handoff 02 — `packages/core` (modelos, interfaces, config, logging)

> **Série:** Chieko → Rust
> **Alvo Rust sugerido:** crate `chieko-core` (`crates/core`)
> **Arquivos varridos:** `packages/core/chieko_core/{models,interfaces,config,logging}.py`,
> `packages/core/pyproject.toml`, `tests/unit/test_models.py`, `tests/unit/test_config.py`
> **Status da varredura:** concluída

---

## 1. Papel no sistema

Base da pirâmide: todo outro pacote depende dele. Define os **tipos de domínio** (serializados em
JSON para MCP, API e CLI e em YAML/SQLite para persistência), as **interfaces abstratas** e a
**configuração**. É a primeira coisa a portar — e o lugar onde decisões de serialização afetam
todo o resto.

## 2. Modelos (`models.py`) — contrato de dados

Todos Pydantic v2 `BaseModel`. `id` = `UUID` v4 gerado por padrão; datas = `datetime` **timezone-aware
(UTC)** geradas por padrão.

| Modelo | Campos (tipo → default) |
|---|---|
| `Tag` | `name: str`, `color: str?`, `description: str?` |
| `Source` | `id: UUID=uuid4`, `url: str?`, `title: str`, `author: str?`, `published_at: datetime?`, `accessed_at: datetime=now(UTC)`, `source_type: str="web"`, `raw_content: str?`, `metadata: dict[str, Any]={}` |
| `KnowledgeItem` | `id`, `title: str`, `content: str`, `summary: str?`, `tags: list[Tag]=[]`, `sources: list[Source]=[]`, `created_at`, `updated_at`, `frontmatter: dict[str, Any]={}`, `wikilinks: list[str]=[]`, `embedding: list[float]?` |
| `ResearchSessionStatus` (str-Enum) | `active`, `paused`, `completed`, `archived` |
| `ResearchSession` | `id`, `title`, `description?`, `status=ACTIVE`, `tags`, `knowledge_items: list[UUID]`, `sources`, `notes: str=""`, `created_at`, `updated_at`, `metadata: dict` |
| `ArticleType` (str-Enum) | `technical`, `blog_post`, `executive_summary`, `linkedin_post`, `research_report` |
| `Article` | `id`, `title`, `content`, `article_type`, `outline: list[str]`, `sources`, `tags`, `session_id: UUID?`, `created_at`, `metadata` |
| `Entity` | `id`, `name`, `entity_type: str`, `description?`, `properties: dict`, `source_ids: list[UUID]` |
| `Relationship` | `id`, `source_entity_id: UUID`, `target_entity_id: UUID`, `relationship_type: str`, `weight: float=1.0`, `properties: dict`, `evidence: str?` |

### Mapeamento para Rust

```rust
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Source {
    #[serde(default = "Uuid::new_v4")]            pub id: Uuid,
    #[serde(default)]                              pub url: Option<String>,
    pub title: String,
    #[serde(default)]                              pub author: Option<String>,
    #[serde(default)]                              pub published_at: Option<DateTime<Utc>>,
    #[serde(default = "Utc::now")]                 pub accessed_at: DateTime<Utc>,
    #[serde(default = "default_source_type")]      pub source_type: String,   // "web"
    #[serde(default)]                              pub raw_content: Option<String>,
    #[serde(default)]                              pub metadata: serde_json::Map<String, serde_json::Value>,
}
#[derive(Serialize, Deserialize)] #[serde(rename_all = "snake_case")]
pub enum ArticleType { Technical, BlogPost, ExecutiveSummary, LinkedinPost, ResearchReport }
```

- `dict[str, Any]` → `serde_json::Map<String, Value>` (preserva a semântica "bag aberto").
- Enums `str, Enum` → `#[serde(rename_all = "snake_case")]`; **atenção** a `LINKEDIN_POST` → `linkedin_post`
  (o `rename_all` gera `linkedin_post` a partir de `LinkedinPost`; `LinkedInPost` geraria `linked_in_post` ✗).
- `Field(default_factory=…)` → `#[serde(default = "…")]` + `impl Default`/construtores `::new(title, …)`.
- Pydantic **valida/coage** na entrada (ex.: `"2025-01-01"` → datetime; UUID de string). `serde` é mais
  estrito. Onde o dado vem de YAML/JSON escrito à mão (frontmatter, argumentos MCP) isso importa —
  mapear caso a caso nos handoffs 03 e 07.

## 3. Interfaces (`interfaces.py`) — 6 ABCs assíncronas

| Interface | Métodos | Implementada por | Observação |
|---|---|---|---|
| `KnowledgeBaseInterface` | `add_item`, `get_item`, `update_item`, `delete_item`, `search(query, limit=10)`, `search_by_tags`, `list_items(offset=0, limit=50)` | `KnowledgeVault` | usada |
| `KnowledgeGraphInterface` | `add_entity`, `add_relationship`, `get_neighbors(id, max_depth=1)`, `extract_entities(text)`, `find_path` | `NetworkXGraph` | usada |
| `VectorSearchInterface` | `index_item`, `semantic_search`, `delete_index` | **ninguém** | morta (ADR-002 prevê `EmbeddingProvider`, nome diferente) |
| `ResearchEngineInterface` | `create_session`, `get_session`, `add_source`, `generate_report`, `list_sessions` | **ninguém** (ver handoff 05) | morta |
| `ArticleGeneratorInterface` | `generate`, `generate_outline` | **ninguém** declarada (ver handoff 06) | morta |
| `TagManagerInterface` | `create_tag`, `list_tags`, `delete_tag`, `merge_tags` | **ninguém** | morta |

> Verificação feita por `grep` em `*.py` (excl. testes e `.venv`): apenas `KnowledgeVault` e
> `NetworkXGraph` herdam de interfaces do core.

### Mapeamento para Rust

- **Não** há necessidade de `dyn Trait` em quase nenhum lugar; o ADR-002/003 prevê trocar
  backends, mas hoje há **uma** implementação cada. Recomendação: definir `trait`s com
  `async fn` nativo (Rust ≥ 1.75) e usar **genéricos** nos consumidores; só recorrer a
  `async-trait`/`Box<dyn …>` se um ponto real de plugabilidade em runtime aparecer.
- Considerar se `async` é necessário: SQLite (`rusqlite`) é síncrono. Python usa `aiosqlite`
  (que na prática roda sqlite numa thread). **Opção:** API síncrona nas camadas de storage/DB e
  `tokio::task::spawn_blocking` apenas nas bordas assíncronas (servidores MCP/web, HTTP). Isso
  simplifica muito o código — decidir na ADR-007 (ver D-core-1 abaixo).
- Descartar as 4 interfaces mortas, ou portá-las só como comentários de extensão no ARCHITECTURE.

## 4. Config (`config.py`) — `ChiekoConfig`

`pydantic-settings`, prefixo `CHIEKO_`, **lê `.env`** (UTF-8) do diretório corrente.

| Campo | Default | Usado fora do `core`? |
|---|---|---|
| `vault_path` | `~/.chieko/vault` (expandido **no import**) | ver handoffs 03/07/08 |
| `db_path` | `~/.chieko/chieko.db` | idem |
| `enable_vector_search` | `False` | **não** |
| `vector_db_provider` | `"chroma"` | **não** (e contradiz ADR-002) |
| `enable_knowledge_graph` | `False` | **não** |
| `graph_db_provider` | `"networkx"` | **não** |
| `mcp_host`, `mcp_port` | `localhost`, `8000` | **não** (só em teste) |
| `llm_provider`, `llm_model`, `llm_api_key` | `openai`, `gpt-4o`, `None` | **não** |
| `obsidian_vault_path` | `None` | ver handoff 07 |
| `log_level`, `log_format` | `INFO`, `json` | **não** (ninguém chama `configure_logging`) |

`ensure_dirs()` cria `vault_path` e o diretório pai de `db_path` (`mkdir -p`).

### Pegadinhas de comportamento

1. **`Path("~/…").expanduser()` roda no import da classe**, não na instanciação: mudar `$HOME`
   depois do import não tem efeito, e `CHIEKO_VAULT_PATH=~/x` vindo do ambiente **não** é expandido
   (pydantic converte string→`Path` sem `expanduser`). Em Rust, expandir `~` explicitamente
   (`shellexpand` ou `dirs::home_dir`) em **ambos** os casos — decidir se isso é correção
   deliberada (provável) e documentar como mudança de comportamento.
2. Leitura de `.env` do CWD é comportamento implícito e potencialmente surpreendente (arquivos
   `.env` costumam guardar segredos; `llm_api_key` está na config). Em Rust: `dotenvy` opcional
   e explícito; **nunca** logar a config inteira (manter `llm_api_key` como `secrecy::SecretString`).
3. A maior parte dos campos é **especulativa**. Para a migração: portar apenas
   `vault_path`, `db_path`, `obsidian_vault_path`, e os que os handoffs 03–08 provarem usados;
   o restante entra quando houver consumidor (YAGNI).

## 5. Logging (`logging.py`)

`configure_logging(level, fmt)` (structlog JSON/console) e `get_logger(name)`.
**Nenhum código chama `configure_logging`** e nenhum módulo chama `get_logger` (grep). Ou seja:
hoje não há logging estruturado efetivo. Em Rust: adotar `tracing` desde o início — com
`tracing-subscriber` escrevendo **em stderr** (crítico: servidores MCP stdio usam **stdout** para
JSON-RPC; qualquer log em stdout corrompe o protocolo).

## 6. Dependências

`pydantic`, `pydantic-settings`, `python-dateutil` (**não usado** em nenhum `.py` — dependência
morta), `structlog`. Rust: `serde`, `serde_json`, `uuid`(v4+serde), `chrono`(serde), `thiserror`,
`tracing`, `tracing-subscriber`, `clap`(env) ou `figment`.

## 7. Testes existentes (a reproduzir)

`test_models.py` (12 casos: construção, defaults, enums, `Relationship.weight == 1.0`) e
`test_config.py` (defaults, tipos `Path`, `ensure_dirs` em `tmp_path`). Triviais; portar 1:1 como
testes unitários do crate + **adicionar** testes de round-trip JSON (golden) porque o formato
serializado é o contrato real com MCP/Markdown.

## 8. Riscos e questões em aberto

| ID | Questão | Recomendação |
|---|---|---|
| D-core-1 | API assíncrona ou síncrona nas camadas de storage? | Síncrona + `spawn_blocking` nas bordas (menos complexidade, `rusqlite` é sync) |
| D-core-2 | `tags` no `KnowledgeItem` são `Tag` (objeto) mas no frontmatter são nomes (strings) | Manter `Vec<Tag>` no domínio; conversão explícita na camada de storage (ver handoff 03) |
| D-core-3 | Formato de datas: modelo usa aware-UTC; `ARCHITECTURE.md` exemplifica frontmatter **naive** (`2025-01-01T00:00:00`) | Verificar o que o storage realmente escreve/lê (handoff 03) e aceitar ambos na leitura |
| D-core-4 | Campos ADR-006 (`suggested_by`, `quality_score`, licença) não existem em `Source` | Fora de escopo da migração; registrar como backlog pós-paridade |
| D-core-5 | `Tag` não tem identidade além de `name` | Em Rust, derivar `Eq/Hash` por `name` só se for usado em conjuntos; senão manter igualdade estrutural |

## 9. Checklist de aceite do crate `chieko-core`

- [ ] Todos os modelos de §2 com `serde` e testes de round-trip JSON contra fixtures geradas pelo Python
- [ ] Enums serializam exatamente como valores Python (`"blog_post"`, etc.)
- [ ] Config lê env `CHIEKO_*`, expande `~`, `ensure_dirs` idempotente
- [ ] Logging em stderr, nível/formato configuráveis
- [ ] Nenhum item morto de §3/§4 portado sem consumidor

---
Anterior: [`handoff-01`](handoff-01-repo-overview-and-adr-constraints.md) · Próximo: [`handoff-03-knowledge-base.md`](handoff-03-knowledge-base.md)
