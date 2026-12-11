# Rust vs. Python — mudanças deliberadas

> Estado: atualizado em 2026-12-10 (pós-Onda 4A). Cada linha é um desvio **intencional** do comportamento do
> `.legacy-python/` (o "oráculo"). Os IDs vêm dos handoffs `03/04/05/06/07/08`; o mesmo ID aparece em
> comentários e nomes de teste no código (`grep -rn "MCP-1" crates`).
>
> **Verificação:** o corpus `tests/golden/` (48 casos) valida paridade com o Python real (`CHIEKO_GOLDEN_TARGET_DIR=target cargo test -p parity-tests`: 22 passed, 1 ignored `FINDING-3a`);
> após o hotfix de segurança no legado (tarefa 0.8), MCP-1/2/3, WEB-1 e RE-7/8 também passaram
> a ser protegidos em `.legacy-python/`. **`FINDING-3b` foi fechado** (paridade restaurada em `chieko research list` vazio).

Legenda de **Tipo**: 🔒 segurança · 🛠 correção de bug · ✨ melhoria · ⚠️ muda contrato (quebra quem dependia do antigo).

## Segurança

| ID | Tipo | Python | Rust | Onde |
|---|---|---|---|---|
| MCP-1 | 🔒 | `read_vault_note` lê qualquer caminho (`../`, absoluto) | `safe_join` recusa `..`, absoluto, `\`, NUL e symlink que escapa; erro volta com `isError` | `kit-safe-path`, `mcp-obsidian` |
| MCP-2 | 🔒 | `write_vault_note` escreve em qualquer caminho | idem MCP-1 | `mcp-obsidian` |
| MCP-3 | 🔒 | `startswith(root)` aceita diretório irmão `vault-evil` | comparação por componentes (`Path::starts_with`) após canonicalizar | `kit-safe-path`, `mcp-filesystem` |
| WEB-1 | 🔒 ⚠️ | escuta `0.0.0.0` sem autenticação | `127.0.0.1` por padrão; fora de loopback **exige** `CHIEKO_WEB_TOKEN` (senão o processo não sobe); `Bearer` em tempo constante; `/health` aberto | `chieko-web` |
| RE-7 | 🔒 | busca qualquer URL, segue redirect (inclui `localhost`, metadata de nuvem) | só `http/https`, sem credenciais na URL, IPs proibidos bloqueados (inclui IPv4 embutido em IPv6), DNS filtrado, redirect revalidado a cada salto, `no_proxy` | `kit-web-fetch` |
| RE-8 | 🔒 | sem limite de resposta | teto de bytes aplicado em streaming | `kit-web-fetch` |
| RE-10 | 🔒 | `"text/html" in content-type`; binário vira texto | MIME analisado; só texto é aceito | `kit-web-fetch` |
| MCP-6 | 🔒 ⚠️ | ferramentas mutáveis sempre ativas | modo somente-leitura (`CHIEKO_READ_ONLY=1`): tools `mutating` continuam em `tools/list` (com `readOnlyHint: false`) e são **recusadas na chamada** | `kit-mcp`, `ChiekoConfig` |
| MCP-10 | 🔒 | `read_file` sem limite | corte em 1 MB (`MAX_READ_BYTES`) | `mcp-filesystem` |
| MCP-8 | 🔒 | `search_vault` expõe caminho absoluto do host | caminho relativo ao vault | `mcp-obsidian` |
| WEB-2 | 🔒 | corpo sem limite | `DefaultBodyLimit` de 1 MiB → 413 | `chieko-web` |
| WEB-5 | 🔒 ⚠️ | sem checagem de `Host`/`Origin` em loopback | `HostGuard` ligado por padrão em loopback (`localhost`/`127.0.0.1`/`::1` → 403 se forjado; `CHIEKO_WEB_ALLOWED_HOSTS` configura, `*` desliga) | `chieko-web` |

## Corretude e dados

| ID | Tipo | Python | Rust | Onde |
|---|---|---|---|---|
| KB-1 | 🛠 | query FTS crua → `OperationalError` | sanitiza (termos entre aspas); `SearchMode::Raw` opcional | `chieko-store::fts` |
| KB-2 | ✨ | sem `ORDER BY rank` | com `ORDER BY rank` | `chieko-store` |
| KB-3 | 🛠 | não há reindex | `Vault::reindex` / `chieko reindex` (indexa, remove órfãos, pula não-UUID e ilegíveis) | `chieko-store`, `chieko-cli` |
| KB-4 / MCP-4 | 🛠 | data sem aspas vira `datetime` → `TypeError`; `tags: ai` itera caracteres | leitura tolerante (datas ficam texto, tag escalar vira lista) | `kit-frontmatter` |
| KB-7 | 🛠 | merge/delete de tag só no SQLite; reindex desfaz | reescreve os `.md` afetados | `chieko-store` |
| KB-9 | 🛠 | uma conexão por operação, sem WAL | conexão única por processo, WAL, `busy_timeout=5000`, `foreign_keys=ON` | `chieko-store::db` |
| KB-11 | ✨ | sem versão de esquema | `PRAGMA user_version = 1` | `chieko-store::schema` |
| KB-12 | 🛠 | escrita não atômica | `tmp + fsync + rename` | `chieko-store::markdown` |
| RE-1 | 🛠 | read-modify-write sem transação | `BEGIN IMMEDIATE` nas mutações de sessão | `chieko-store::sessions` |
| RE-4 | 🛠 | status inválido derruba `list_sessions` | status desconhecido é lido como `archived` | `chieko-store::sessions` |
| RE-5 | ⚠️ | `update_session` faz upsert silencioso | `NotFound` | `chieko-store::sessions` |
| RE-12 | 🛠 | `author`/`title` só com espaços → `IndexError` | `split_whitespace().next()` com fallback | `chieko-research::citations` |
| — | ⚠️ | `collect_source` busca antes de validar a sessão | valida a sessão **antes** de buscar | `mcp-research` |
| — | ⚠️ | caminho negado volta como texto comum | volta com `isError: true` | `mcp-filesystem`, `mcp-obsidian` |
| WEB-3 | 🛠 | busca com sintaxe FTS inválida → 500 | nunca 500 (query sanitizada) | `chieko-web` |
| WEB-4 | 🛠 | `limit`/`offset` sem validação | `limit` 1..=100, `offset` ≥ 0 → 422 `{"detail": "..."}` (texto simples, não a lista do Pydantic) | `chieko-web` |
| FMT-1 | ✨ | frontmatter do `python-frontmatter`: aspas simples, UUID e chaves como escalares, sem `\n` final | emissor próprio: aspas duplas, strings ambíguas (datas, UUID, palavras YAML 1.1 como `yes`/`n`) **sempre** entre aspas, chaves ordenadas, `\n` final (e escape de `\u{007f}`, C1, `\u{2028}`, `\u{2029}`). **Decidido pelo dono em 2026-12-09** (antes `FINDING-2`) | `kit-frontmatter` |
| FMT-2 | ✨ | cada entrada de `sources` no `.md` guarda só `title` e `url`; ao ler, gera `id` e `accessed_at` novos a cada vez (KB-5) | grava também `id`, `source_type` e `accessed_at` (formato **aditivo**: o Python ignora os campos a mais). **Decidido pelo dono em 2026-12-09** (antes `FINDING-1`) | `chieko-store::markdown` |

> **Contrato de armazenamento:** o `.md` do Rust **não** precisa ser byte a byte igual ao do Python; o contrato é de *equivalência semântica* (mesmas chaves de topo, mesmos valores; só `sources` pode ter os 3 campos a mais). Verificado nos dois sentidos com o código legado real: Rust escreve → `MarkdownStorage.load` do Python lê; Python escreve → `chieko reindex` e `search` do Rust encontram. Testes: `crates/parity-tests` (`markdown_storage_is_semantically_equal_*`).

## CLI

| ID | Python | Rust |
|---|---|---|
| CLI-0 | `--tags a b` falha (só `-t a -t b` funciona) | aceita as duas formas (`ArgAction::Append`, `num_args = 1..`) |
| CLI-1 | markup do Rich interpreta `[...]` | texto literal |
| CLI-2 | `report` sem `-o` passa pelo Rich (colchetes somem, quebra a 80 col) | Markdown **bruto** em stdout |
| CLI-3 | sessão inexistente → código 0 | código ≠ 0, mensagem em stderr |
| CLI-4 | UUID inválido → traceback | erro de uso do clap |
| CLI-6 | `--limit` negativo = sem limite | validado ≥ 1 |
| FINDING-3b (fechado) | `chieko research list` vazio imprime `No research sessions found.` | **paridade restaurada**: `crates/cli` imprime exatamente `No research sessions found.` (coberto pelo teste ativo em `parity-tests`); apenas `FINDING-3a` (glifos de borda Rich × `comfy-table` em `knowledge list`) permanece `#[ignore]` |

## Knowledge Graph (`chieko-knowledge-graph` — Onda 3 + Onda 4A)

| ID | Tipo | Python | Rust | Onde |
|---|---|---|---|---|
| KG-1 | ✨ | `DiGraph` sobrescreve aresta paralela entre o mesmo par | `petgraph::stable_graph::StableDiGraph` preserva arestas paralelas; PK = `id` em `graph_edges` | `chieko-knowledge-graph::graph`, `store` |
| KG-2 | 🛠 | `find_path` por menor caminho direcionado | BFS direcionado (`petgraph::visit::Bfs`) com mapa de predecessores; retorna `[]` se inalcançável | `chieko-knowledge-graph::graph` |
| KG-3 | ✨ | ordem de `get_neighbors` dependente de dict/set | BFS não-direcionado determinístico, ordenado por `(name, id)` | `chieko-knowledge-graph::graph` |
| KG-4 | 🛠 | aresta para entidade ausente não validada no upsert | `upsert_relationship` falha explicitamente com `GraphError::ReferencedEntityNotFound` | `chieko-knowledge-graph::store` |
| KG-5 | — | sem restrição de unicidade `(name, entity_type)` | mantido fora de escopo (paridade) | `chieko-knowledge-graph` |
| KG-6 | 🛠 | regex de email aceitava `\|` literal no TLD (`[A-Z\|a-z]`) | corrigido para `[A-Za-z]` (`user@example\|com` rejeitado) | `chieko-knowledge-graph::extractor` |
| KG-7 | 🛠 | pontuação final em URLs podia vazar no valor extraído | `trim_trailing_punctuation` remove todos os caracteres finais `. , ; : ) ! ? ] }` | `chieko-knowledge-graph::extractor` |
| KG-8 / KG-9 | ✨ | extração `async` com UUID v4 | `EntityExtractor::extract(&str)` **síncrono** (sem I/O/estado) + `try_new()`; UUID v4 com dedup por valor literal | `chieko-knowledge-graph::extractor` |
| KG-Analytics / Hardening | ✨ 🛠 | sem analytics ou remoção transacional; riscos de erro silencioso | adicionados `hubs`/`hubs_by`, `pagerank`/`pagerank_unweighted` (determinísticos bit a bit), `entities_by_type`, `stats`, `subgraph_by_type`/`induced_subgraph`, `remove_entity`/`remove_relationship`; removidos todos os `#[allow(clippy::unwrap_used)]` de `src/` (UUID corrompido vira erro, não panic); corrigidos upsert duplicado em memória, `EntityExtractor::default()` vazio e N+1 em `load()` | `chieko-knowledge-graph` (71 testes + 1 doctest) |

## Article Generator (`chieko-article-generator` — Onda 3)

| ID | Tipo | Python | Rust | Onde |
|---|---|---|---|---|
| AG-1 | ✨ | coleta de tags via `set` / dict | `IndexMap` preservando ordem determinística de primeira aparição | `chieko-article-generator::generator` |
| AG-2 | 🔒 🛠 | título interpolado diretamente no frontmatter Jinja2 | `escape_yaml_inner` escapa `\`, `"`, controles C0/C1, `U+007F`, `U+2028`, `U+2029` (títulos limpos saem byte a byte idênticos) | `chieko-article-generator::templates` |
| AG-3 / AG-8 | — | sufixo `...` em `Source Notes` e fontes sem deduplicação | preservados por paridade byte a byte com os templates legados | `chieko-article-generator` |
| AG-4 | ✨ | `datetime.now()` acoplado ao gerador | relógio injetado (`now: DateTime<Utc>`) para determinismo e testabilidade | `chieko-article-generator::generator` |
| AG-5 | ✨ | acesso dinâmico a atributo em template | `SourceCtx::year` pré-computado em Rust | `chieko-article-generator::model` |
| AG-6 | 🛠 | fatiamento de string em 200/300 chars | `truncate_chars` por `char_indices().nth(max_chars)` (seguro para UTF-8 multibyte/emojis) | `chieko-article-generator::templates` |
| AG-7 / D-ag-2 | ✨ | API `async` sobre Jinja2 | API síncrona (`generate`, `generate_outline`) com renderizador puro em Rust para os 5 tipos (`Technical`, `BlogPost`, `ExecutiveSummary`, `LinkedInPost`, `ResearchReport`), verificado **byte a byte** contra Jinja2 do legado | `chieko-article-generator` |

## Não alterado de propósito (paridade)

- Formato do relatório Markdown e de citações (byte a byte contra `reporter.py`/`citations.py`; relógio injetado).
- Nomes, descrições e `inputSchema` das tools MCP (copiados dos `server.py`). Tool desconhecida devolve texto sem `isError`.
- Arquivos do cofre `<uuid>.md`, DDL do SQLite (mais a tabela `research_sessions`). **KB-16**: `[[Título]]` do Obsidian continua sem resolver para arquivos nomeados por UUID (decisão de produto D-kb-3, fora da paridade).
- Resposta da API web sem o campo `content` (como no FastAPI).

## Ainda não coberto

- **RE-2** (cabeçalho das notas) e **KB-5** (round-trip de `Source`/`Tag`) seguem as decisões do handoff, mas **não há teste de paridade contra saída real do Python**.
- **RE-11** (HTML fragmento: `html.parser` vs `html5ever`) depende de fixtures malformadas ainda não geradas.
- **MCP-5** (SSRF/limite no coletor exposto como tool) é coberto pelo guard do `kit-web-fetch`; **MCP-7** (escrita via MCP não indexa nem gera `id`) e **MCP-9** (fundir/cortar o `obsidian-server`) **não** foram tratados.
- **`chieko-knowledge-graph` e `chieko-article-generator`**: ambos os crates já estão portados e testados no workspace (71+1 e 6 testes, respectivamente), mas o **wiring em CLI (`chieko graph`/`article`), Web (`/api/v1/graph`) e MCP (`graph_hubs`/`graph_neighbors`)** segue planejado/em andamento na **Onda 4B** (não há testes golden de CLI/Web/MCP para essas rotas ainda).
