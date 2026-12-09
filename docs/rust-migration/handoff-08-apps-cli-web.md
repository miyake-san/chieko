# Handoff 08 — Apps: CLI (`apps/cli`) e API Web (`apps/web`)

> **Série:** Chieko → Rust
> **Alvo Rust sugerido:** `crates/cli` (binário `chieko`) e `crates/web` (binário `chieko-web`, ou
> subcomando `chieko serve`)
> **Arquivos varridos:** `apps/cli/chieko_cli/main.py` (211 l.), `apps/web/chieko_web/{app,main}.py`
> (109 + 17), ambos `pyproject.toml`
> **Status da varredura:** concluída. Comportamento da biblioteca **Rich** marcado 🔶 (inferido).

---

## 1. Visão geral e cobertura

| App | Binário (script) | Superfície real | Testes |
|---|---|---|---|
| CLI (Click + Rich) | `chieko` | 6 comandos (3 `knowledge`, 3 `research`) | **nenhum** |
| Web (FastAPI + uvicorn) | `chieko-web` | 6 endpoints, só `knowledge` | **nenhum** |

Ambos usam `asyncio.run` / handlers `async` sobre o `KnowledgeVault` e `ResearchSessionManager`.
Dependências declaradas e **não usadas**: CLI → `chieko-article-generator`; Web → `chieko-research-engine`.
A docstring do CLI promete "…and generate articles", mas **não existe comando de artigo**.

## 2. CLI — contrato

Raiz: `chieko` com `--version` (`chieko, version 0.1.0`, formato padrão do Click) e `--help`.

| Comando | Argumentos / opções | Efeito e saída |
|---|---|---|
| `knowledge add TITLE CONTENT` | `-t/--tags` (repetível, `multiple=True`), `-s/--summary` | `ensure_dirs()`, `initialize`, `add_item`; imprime `✓ Added '<title>' (<uuid>)` (verde/negrito/dim) |
| `knowledge search QUERY` | `-l/--limit` (default 10) | tabela "Search: {query}" com colunas **ID** (dim, **largura fixa 36**), **Title**, **Tags** (`", "`); sem resultados: `No results for '{query}'` (amarelo) |
| `knowledge list` | `-l/--limit` (default 20); **sem offset** | tabela "Knowledge Vault": **ID** (8 primeiros chars), **Title**, **Updated** (`YYYY-MM-DD`); vazio: `Vault is empty.` |
| `research new TITLE` | `-d/--description` | `ensure_dirs()`; imprime `✓ Session '<title>' created` + `  ID: <uuid>` |
| `research list` | — | tabela "Research Sessions": **ID**(8), **Title**, **Status**, **Sources** (alinhado à direita) |
| `research report SESSION_ID` | `-o/--output PATH` | gera o relatório (handoff 05 §5); com `-o` grava UTF-8, senão imprime |

Códigos de saída: sucesso `0`; erro de uso (Click) `2`; exceção não tratada → traceback, `1`.

### Bugs e armadilhas da CLI

| ID | Sev. | Problema | Recomendação |
|---|---|---|---|
| CLI-0 | 🟠 | **O exemplo do README não funciona:** `knowledge add … --tags mcp ai --summary …`. Com `multiple=True`, `--tags` consome **um** valor; `ai` vira argumento posicional extra ⇒ erro "unexpected extra argument". Correto: `-t mcp -t ai` | Corrigir o README **e** decidir se o Rust aceita `--tags mcp ai` (clap: `num_args = 1..`) — recomendado, é o que o README promete |
| CLI-1 | 🟠 | 🔶 **Injeção de markup do Rich:** `console.print(f"…{title}…")` interpreta `[...]` do usuário (`[/x]` pode lançar `MarkupError`; `[red]` muda cor) | Rust não tem markup: imprimir texto literal (a diferença é **melhoria**) |
| CLI-2 | 🟠 | 🔶 `research report` **sem `-o`** passa o Markdown pelo `console.print`: `[https://…](https://…)` é consumido como tag de markup (o trecho entre colchetes some) e, fora de TTY, **quebra linhas a 80 colunas** ⇒ `chieko research report ID > r.md` produz arquivo corrompido | Rust: imprimir **bruto** em stdout (sem wrap/estilo); é a correção |
| CLI-3 | 🟠 | `research report` com **sessão inexistente** imprime erro em vermelho mas sai com **código 0** | Rust: código ≠ 0 (ex.: 1) e mensagem em **stderr** |
| CLI-4 | 🟠 | `UUID(session_id)` inválido → traceback | Rust: erro de uso claro (clap `value_parser` para `Uuid`) |
| CLI-5 | 🟡 | `search` herda KB-1 (sintaxe FTS crua → traceback) | tratar erro com mensagem útil |
| CLI-6 | 🟡 | `--limit` negativo vira `LIMIT -1` (sem limite no SQLite) | validar `>= 1` |
| CLI-7 | 🟡 | CLI mínima: não há `get`, `delete`, `tags`, `reindex`, notas/fontes/complete de sessão, nem artigos, embora o core/MCP suportem | Backlog **depois** da paridade; `reindex` (KB-3) entra na 1ª fase |
| CLI-8 | ⚪ | `get_config()` relê env/`.env` a cada comando; `ensure_dirs()` só em `add`/`new` (mas os construtores criam diretórios de qualquer forma) | `Config::load()` uma vez |

### Mapeamento para Rust

| Python | Rust |
|---|---|
| Click groups/commands | `clap` (derive): `#[derive(Parser)] struct Cli { #[command(subcommand)] … }` |
| Rich `Table` | `comfy-table` (ou `tabled`); **paridade byte-a-byte da moldura é impraticável e desnecessária** — manter títulos, colunas e dados; largura 36 do ID não importa |
| cores Rich | `owo-colors`/`anstream` com detecção de TTY e `NO_COLOR` |
| emojis/símbolos (`✓`) | manter |
| `--output` | `std::fs::write` (criar diretórios pai opcional) |
| (novo) | `--json` global para saída máquina-legível (útil para scripts e testes de paridade) |

## 3. API Web — contrato

`create_app()`: carrega `ChiekoConfig()`, cria o `KnowledgeVault` (já cria diretórios), e no *lifespan*
roda `ensure_dirs()` + `vault.initialize()`.

| Método e rota | Entrada | Resposta |
|---|---|---|
| `GET /health` | — | `200 {"status":"ok","service":"chieko-api"}` |
| `POST /knowledge` | JSON `{title*, content*, summary?, tags: [str]=[]}` | `201` `KnowledgeResponse` |
| `GET /knowledge` | query `offset=0`, `limit=20` | `200` `[KnowledgeResponse]` |
| `GET /knowledge/search` | query `q*`, `limit=10` | `200` `[KnowledgeResponse]` |
| `GET /knowledge/{item_id}` | `item_id: UUID` | `200` `KnowledgeResponse` ou `404 {"detail":"Knowledge item not found"}` |
| `DELETE /knowledge/{item_id}` | `item_id: UUID` | `204` ou `404 {"detail":"Knowledge item not found"}` |

`KnowledgeResponse = {id: str, title, summary: str|null, tags: [nomes], created_at: ISO, updated_at: ISO}`
— **não inclui `content`** (a API não consegue devolver o corpo da nota).

Implícitos do FastAPI que o cliente vê: validação → **`422 {"detail":[{type,loc,msg,input}…]}`**;
`/docs`, `/redoc`, `/openapi.json` automáticos; rota `/knowledge/search` é declarada **antes** de
`/knowledge/{item_id}` (a ordem importa — em `axum` rotas literais têm precedência, sem esse risco).

`main()`: `uvicorn.run(app, host="0.0.0.0", port=8080)`.

### Bugs e riscos da API

| ID | Sev. | Problema | Recomendação |
|---|---|---|---|
| WEB-1 | 🔴 | **Escuta em `0.0.0.0:8080` sem autenticação** (o `# noqa: S104` silencia o linter de propósito) e expõe `POST`/`DELETE`: qualquer máquina na rede apaga/cria notas. Contradiz o "fail-closed"/local-first da ADR-004 | Rust: padrão `127.0.0.1`; `CHIEKO_WEB_HOST`/`CHIEKO_WEB_PORT` (hoje `mcp_host/mcp_port` na config **não** são usados); exigir token (`CHIEKO_WEB_TOKEN`) para bind não-loopback (fail-closed) |
| WEB-2 | 🟠 | Sem CORS definido, sem limite de tamanho de corpo, sem rate limit | `tower-http`: `RequestBodyLimitLayer`, CORS explícito |
| WEB-3 | 🟠 | `GET /knowledge/search?q=…` com sintaxe FTS inválida → **500** (KB-1) | mapear para `400` com mensagem |
| WEB-4 | 🟡 | `offset`/`limit` sem validação (negativos) | validar (`limit` 1..=100, `offset` ≥ 0) |
| WEB-5 | 🟡 | Resposta sem `content`; sem rotas de pesquisa/sessões/tags | decisão de produto (fora da paridade) |
| WEB-6 | 🟡 | Sem testes | suíte com `axum::Router` + `tower::ServiceExt::oneshot` |

### Mapeamento para Rust

| Python | Rust |
|---|---|
| FastAPI + Pydantic | `axum` + `serde`; extratores `Json`, `Query`, `Path<Uuid>` |
| uvicorn | `tokio` + `axum::serve` |
| lifespan | inicialização antes de `serve` (abrir DB, `initialize`) |
| OpenAPI automático | opcional: `utoipa` (+ `utoipa-swagger-ui`); **não** é parte do contrato explícito, decidir |
| erro 422 padrão | **decisão D-app-2** (replicar forma `{"detail":[…]}` ou simplificar) |

## 4. Decisões em aberto

| ID | Decisão | Recomendação |
|---|---|---|
| D-app-1 | Web como binário separado (`chieko-web`) ou `chieko serve`? | Manter `chieko-web` (compatível com scripts/serviços existentes); alias `chieko serve` opcional |
| D-app-2 | Compatibilidade do formato de erro 422 | Replicar `{"detail": …}` para 404/400 (trivial); 422 simplificado documentado, já que **nenhum cliente conhecido** o consome |
| D-app-3 | Paridade visual das tabelas | Não. Garantir dados/colunas; adicionar `--json` |
| D-app-4 | Corrigir CLI-0..3 e WEB-1 na portagem | **Sim**, todos (são defeitos ou riscos); WEB-1 é bloqueante para release |
| D-app-5 | OpenAPI/Swagger | Só se houver consumidor; `utoipa` é barato de adicionar depois |

## 5. Checklist de aceite

- [ ] `chieko --help/--version` e os 6 comandos com as mesmas opções (curta e longa) e defaults
- [ ] `--tags a b` e `-t a -t b` equivalentes; README corrigido
- [ ] `research report` stdout = Markdown bruto; sessão inexistente → exit ≠ 0 e stderr
- [ ] 6 rotas web com os mesmos status/corpos (testes de contrato); bind padrão loopback
- [ ] Teste de paridade E2E: o exemplo `examples/workflows/research_workflow.py` portado como teste de integração (ver handoff 09)

---
Anterior: [`handoff-07`](handoff-07-mcp-servers.md) · Próximo: [`handoff-09-tests-ci-tooling.md`](handoff-09-tests-ci-tooling.md)
