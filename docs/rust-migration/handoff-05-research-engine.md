# Handoff 05 — `packages/research-engine` (sessões, coleta, citações, relatório)

> **Série:** Chieko → Rust
> **Alvo Rust sugerido:** crate `chieko-research-engine` (`crates/research-engine`)
> **Arquivos varridos:** `session.py` (182 l.), `collector.py` (89), `citations.py` (70),
> `reporter.py` (68), `pyproject.toml`; testes `test_research.py`, `test_citations.py`
> **Status da varredura:** concluída. Comportamento de `httpx`/`BeautifulSoup` marcado 🔶 onde inferido.

---

## 1. Papel e consumidores (verificado por grep)

| Componente | Consumidores |
|---|---|
| `ResearchSessionManager` | `mcp/research-server`, `apps/cli`, `examples/workflows/research_workflow.py` |
| `SourceCollector` | `mcp/research-server`, `mcp/web-search-server` |
| `ReportGenerator` | `mcp/research-server`, `apps/cli`, exemplo |
| `CitationTracker` | só `ReportGenerator` e o exemplo |

`ResearchEngineInterface` (core) **não é implementada** por nada; `ResearchSessionManager` tem outra
assinatura e não possui `generate_report`. Dependência declarada em `chieko-knowledge-base` **não é
importada** por nenhum módulo do pacote (dependência morta no `pyproject`).

## 2. `ResearchSessionManager` — persistência de sessões

### 2.1 Esquema (tabela própria no **mesmo** `chieko.db`)

```sql
CREATE TABLE IF NOT EXISTS research_sessions (
  id TEXT PRIMARY KEY, title TEXT NOT NULL, description TEXT,
  status TEXT NOT NULL DEFAULT 'active', notes TEXT NOT NULL DEFAULT '',
  tags_json TEXT NOT NULL DEFAULT '[]', sources_json TEXT NOT NULL DEFAULT '[]',
  knowledge_item_ids_json TEXT NOT NULL DEFAULT '[]', metadata_json TEXT NOT NULL DEFAULT '{}',
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
```

- `status` ∈ `active|paused|completed|archived`; `_row_to_session` faz `ResearchSessionStatus(value)`
  → **`ValueError`** para valor desconhecido.
- `tags_json`: `[{name,color,description}]`; `sources_json`: `Source` completo (`model_dump(mode="json")`);
  `knowledge_item_ids_json`: lista de UUID str; datas `isoformat()`.
- **Desvio da ADR-002:** a tabela é criada/acessada por este pacote com `aiosqlite` direto, **fora**
  do módulo central de acesso a dados que a ADR-002 §Migration 3 exige. (Graph/KB usam
  `KnowledgeDatabase`; sessões não.) Em Rust: **um único módulo `db`** com migrações para todas as tabelas.

### 2.2 Operações

| Método | Comportamento |
|---|---|
| `initialize` | cria a tabela |
| `create_session(title, description=None, tags=None)` | cria + `_save`; retorna a sessão |
| `get_session(id)` | `SELECT *` → `None` se ausente |
| `update_session(s)` | **muta** `updated_at = now(UTC)`; `_save` (upsert; não valida existência) |
| `add_source(id, source)` | get → `ValueError("Session {id} not found")` se ausente → append → update |
| `add_note(id, note)` | idem; `notes += f"\n\n## {now.isoformat()}\n{note}"` |
| `complete_session(id)` | status → `completed` |
| `list_sessions(status=None)` | `ORDER BY updated_at DESC`; filtro opcional |
| `delete_session(id)` | `rowcount > 0` |
| `_save` | `INSERT … ON CONFLICT(id) DO UPDATE` (não atualiza `created_at`) |

Não há operação para anexar `knowledge_items` a uma sessão (o campo existe, nunca é escrito pelo
manager) nem para pausar/arquivar.

### 2.3 Armadilhas

| ID | Sev. | Problema | Recomendação |
|---|---|---|---|
| RE-1 | 🔴 | **Read-modify-write sem transação** em `add_source`/`add_note`/`complete_session`: duas chamadas concorrentes (ex.: 2 tool calls MCP, ou MCP + CLI) perdem atualização | Rust: `BEGIN IMMEDIATE` + WAL + `busy_timeout`, ou um único `UPDATE` atômico por operação |
| RE-2 | 🟠 | `notes` sempre começa com `\n\n## <timestamp>` (parte de `""`); o relatório embute essas notas sob `## Research Notes` com cabeçalhos `##` do mesmo nível | Manter para paridade de saída; considerar rebaixar para `###` (mudança deliberada) |
| RE-3 | 🟠 | Uma conexão SQLite por chamada, sem WAL (mesmo problema KB-9) | Conexão única por processo |
| RE-4 | 🟡 | Status inválido no DB derruba `list_sessions` inteiro | Tolerar: logar e pular a linha, ou mapear para `archived` |
| RE-5 | 🟡 | `update_session` cria a sessão se não existir (upsert silencioso) | Rust: `update` falha com `NotFound` |
| RE-6 | ⚪ | Chave `knowledge_items` sem escritor | Manter campo, sem API nova |

## 3. `SourceCollector` — coleta web

### 3.1 `fetch_url(url) -> Source`

- `httpx.AsyncClient(timeout=30.0, follow_redirects=True, headers={"User-Agent": "Chieko-Research-Bot/0.1"})`.
- `GET`; `raise_for_status()` (qualquer 4xx/5xx → `HTTPStatusError`; rede → `httpx.HTTPError`/`TimeoutException`).
- Se `"text/html" in content-type` (**substring**) → `_parse_html`. Caso contrário (inclui
  `application/xhtml+xml`, JSON, PDF…): `Source(title = último segmento do path or url, url, raw_content = response.text, source_type="document")`.
  🔶 Para binário, `response.text` decodifica com lixo/replacement.

### 3.2 `_parse_html(url, html)` (BeautifulSoup + `html.parser`)

1. `title` = texto de `<title>` com `strip=True`; se não houver a tag → `urlparse(url).netloc`
   (tag vazia → `""`).
2. **Remove** (`decompose`) **em todo o documento**: `script, style, nav, footer, header`
   (inclusive os aninhados dentro de `main`/`article`).
3. Raiz de conteúdo: `main` → senão `article` → senão `body`; se nenhuma → `raw_content = ""`.
4. `raw_content = raiz.get_text(separator="\n", strip=True)` (nós de texto aparados, vazios descartados,
   unidos por `\n`).
5. `author` = `content` de `<meta name="author">` (se existir).
6. `Source(title, url, author, raw_content, source_type="web", accessed_at=now, metadata={"domain": netloc})`.
   **Não** extrai `published_at` (apesar do comentário "Author / date meta").

`create_manual_source(title, content, url=None, author=None, source_type="manual")` — construtor
simples, `accessed_at=now`.

### 3.3 Riscos de segurança e robustez (relevantes para MCP)

| ID | Sev. | Problema | Recomendação |
|---|---|---|---|
| RE-7 | 🔴 | **SSRF:** busca qualquer URL e segue redirects, incluindo `localhost`, redes privadas e metadados de nuvem (`169.254.169.254`); exposto a agentes via MCP (`collect_source`, `fetch_page`) | Rust: allowlist de esquema `http/https`; bloquear IPs privados/loopback/link-local **após resolução DNS e a cada redirect**; limite de redirects; opt-out explícito por config |
| RE-8 | 🟠 | **Sem limite de tamanho** de resposta → memória ilimitada | Teto (ex. 5–10 MB) com leitura em streaming |
| RE-9 | 🟡 | Timeout único de 30 s para connect/read/write/pool | Rust: `connect_timeout` + `timeout` total |
| RE-10 | 🟡 | Heurística `"text/html" in content-type` e `response.text` p/ binário | Checar `Content-Type` com parse de MIME; rejeitar/limitar binário |
| RE-11 | 🟠 | 🔶 `html.parser` é leniente e **não** cria `<body>`; `html5ever` (usado por `scraper`) segue HTML5 e **sempre** sintetiza `html/head/body` → HTML fragmento vira `raw_content=""` no Python mas texto no Rust | Teste de paridade com fixtures malformadas; aceitar a diferença se documentada |

Mapeamento: `httpx` → `reqwest` (feature `rustls-tls`, redirect policy custom p/ RE-7);
`BeautifulSoup` → `scraper` (`Html::parse_document`, seletores CSS) **ou** `lol_html`/`kuchikiki`; a
função `get_text(separator, strip)` precisa ser **reimplementada** (percorrer nós de texto
excluindo subárvores removidas; `trim`; filtrar vazios; `join("\n")`).

## 4. `CitationTracker`

Estado: `dict[str, Source]` — **Python preserva ordem de inserção**; em Rust usar `indexmap::IndexMap`
(não `HashMap`) senão a numeração da bibliografia muda.

- `add_source(src) -> key`: `key = _make_key`; se `key` já existe com `id` diferente, tenta `key_2`,
  `key_3`… até achar livre **ou** o mesmo `id`; grava e retorna a chave. Idempotente para o mesmo `id`.
- `_make_key`: partes = `[primeira palavra de author em minúsculas]` **ou** (se sem author)
  `[primeira palavra do title em minúsculas]`; + `[str(published_at.year)]` se houver; `"_".join(partes)`;
  se vazio → `str(id)[:8]`.
- `format_bibliography(style="apa")`: `["## References\n"]` + uma linha por fonte, `"\n".join(...)`.
  - `apa`: `f"{i}. {author or 'Unknown'} {'(YYYY)' | '(n.d.)'}. *{title}*.{' Retrieved from '+url if url}"`
  - qualquer outro `style`: `f"{i}. {title}{' <url>' if url}"`
- `get_citation`, `list_sources` triviais.

| ID | Sev. | Problema | Recomendação |
|---|---|---|---|
| RE-12 | 🔴 | `author`/`title` **só com espaços** (truthy) → `split()[0]` → `IndexError` (crash) | Rust: `split_whitespace().next()` com fallback ao próximo critério |
| RE-13 | 🟡 | Chaves não sanitizadas (`o'brien,`, unicode) | Opcional: normalizar; manter para paridade por ora |
| RE-14 | 🟡 | Duas entradas com o mesmo `id` colapsam na bibliografia mas aparecem 2× em "Sources Collected" | Documentar |

## 5. `ReportGenerator`

`generate(session) -> str` (Markdown), linhas unidas por `\n`:

```
# Research Report: {title}
<blank>
> Generated: {now UTC 'YYYY-MM-DD HH:MM UTC'}
> Status: {status.value.title()}          # Active|Paused|Completed|Archived
<blank>
[## Overview / <blank> / {description} / <blank>]          # se description
[**Tags:** `a` `b` / <blank>]                              # se tags
[## Research Notes / <blank> / {notes} / <blank>]          # se notes
[## Sources Collected / <blank>                            # se sources
 {i}. **{title}**[ — [{url}]({url})] *(accessed YYYY-MM-DD)*   # data de accessed_at SEM converter tz
 <blank> / {bibliografia APA: "## References\n" + linhas}]
<blank>
---
*Session ID: {uuid}*
```

`generate_summary(session)`:
```
# {title} — Summary

**Status:** {status.value}
**Tags:** {a, b | none}
**Sources:** {n}

{description or 'No description provided.'}
```

**Não determinismo:** `Generated:` usa `datetime.now`. Em Rust, **injetar o relógio**
(`generate(&session, now: DateTime<Utc>)`) para testes golden e snapshots (`insta`).
Atenção: `strftime('%Y-%m-%d')` sobre `accessed_at` usa o fuso armazenado (sem conversão para UTC).

## 6. Testes existentes

- `test_research.py` (integração, 6): create/get, add_note, add_source, complete, list (≥3), delete.
- `test_citations.py` (5): add_source/get, bibliografia APA contém título e autor, `list_sources` (3),
  relatório contém título/fonte/notas, resumo contém título e `active`.
- **Lacunas:** nenhum teste de `SourceCollector` (zero cobertura de HTTP/HTML), colisão de chaves
  (`_2`), `style != apa`, concorrência, status inválido, `author` só-espaços, formato exato do relatório.
  → No Rust: servidor HTTP local de teste (`wiremock`/`httpmock`) + fixtures HTML + `insta`.

## 7. Decisões em aberto

| ID | Decisão | Recomendação |
|---|---|---|
| D-re-1 | SSRF: bloquear por padrão? | **Sim** (RE-7), com `CHIEKO_ALLOW_PRIVATE_HOSTS=1` para uso local deliberado |
| D-re-2 | Relatório byte-a-byte igual ao Python ou melhorado (RE-2)? | Igual na 1ª entrega (golden), melhorias depois |
| D-re-3 | Parser HTML (`scraper` vs outro) | Spike com 10 páginas reais comparando `raw_content` (RE-11) |
| D-re-4 | Esquema `research_sessions` | Manter idêntico; migração única central (junto com handoff 03) |

## 8. Checklist de aceite

- [ ] `research_sessions` com DDL idêntico; sessões criadas pelo Python legíveis no Rust e vice-versa
- [ ] `add_source`/`add_note` atômicos (teste com 2 threads/processos)
- [ ] `ReportGenerator` com relógio injetável; snapshot idêntico ao Python para o golden corpus
- [ ] `CitationTracker` com `IndexMap`; testes de colisão `_2`, `_3`
- [ ] Collector com SSRF guard, limite de bytes e testes com servidor local
- [ ] RE-12 corrigido com teste de regressão

---
Anterior: [`handoff-04`](handoff-04-knowledge-graph.md) · Próximo: [`handoff-06-article-generator.md`](handoff-06-article-generator.md)
