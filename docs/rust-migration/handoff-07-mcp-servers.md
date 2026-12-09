# Handoff 07 — Servidores MCP (`mcp/*`, 5 servidores, 18 tools)

> **Série:** Chieko → Rust
> **Alvo Rust sugerido:** 5 binários (`chieko-knowledge-server`, `chieko-research-server`,
> `chieko-web-search-server`, `chieko-filesystem-server`, `chieko-obsidian-server`) em `crates/mcp-*`
> **Arquivos varridos:** os 5 `server.py` (94–197 l.), 5 `pyproject.toml`,
> `tests/integration/test_mcp_tool_budget.py`
> **Status da varredura:** concluída. Comportamento do **SDK `mcp`** marcado 🔶 (ver §1).

---

## 1. ⚠️ Risco prévio: SDK `mcp` 2.0.0

`uv.lock` fixa **`mcp = 2.0.0`** (os `pyproject` pedem `mcp>=1.0`). O código usa o padrão da série
**1.x**: `Server(...)`, `@server.list_tools()`, `@server.call_tool()`,
`mcp.server.stdio.stdio_server()`, `server.run(r, w, server.create_initialization_options())`. Não foi
possível confirmar se esse padrão continua válido no 2.0 (não há `.venv`; ver handoff 03 §9) — e o
teste de budget comenta explicitamente o risco de *drift* da API. **Primeira tarefa de verificação:**
`uv sync && uv run chieko-knowledge-server` + `tools/list` real. Isso muda o oráculo de paridade:
o comportamento **observável** hoje é o do 2.0, não do 1.x.
Todas as afirmações abaixo sobre como o SDK trata exceções/validação são 🔶 **inferidas do 1.x**.

## 2. Padrão comum

- Transporte: **stdio** apenas (ADR-004 Alt. A); sem HTTP/OAuth/`AuthProvider`.
- Cada servidor: `create_server()` (cria `ChiekoConfig()`, `ensure_dirs()`, objetos de domínio) e
  `main()` (`asyncio.run` + `stdio_server`). Entry points: `chieko-<nome>-server`.
- **Saída = sempre um único `TextContent`**; para dados, `json.dumps(...)` (padrão do Python:
  separadores `", "`/`": "` e **`ensure_ascii=True`** → não-ASCII sai como `\uXXXX`). Clientes
  fazem parse, então o Rust pode emitir JSON compacto/UTF-8 — **mas** testes de paridade devem
  comparar JSON parseado, não texto.
- Sem `try/except` (exceto web-search e filesystem parcialmente): exceções sobem ao SDK 🔶 que as
  converte em resultado de erro (`isError=true`, mensagem `str(exc)`).
- Tool desconhecida: devolve texto `Unknown tool: {name}` (**sem** `isError`).
- `initialize()` do vault/sessões é chamado **a cada `call_tool`** (idempotente, mas no vault são 8
  instruções DDL `IF NOT EXISTS` — 6 objetos de tabela + 2 índices — a cada chamada). Rust: inicializar **uma vez** no startup.
- `ChiekoConfig()` lê env `CHIEKO_*` **e `.env` do CWD** (cwd do servidor = o do cliente MCP).
- **Logs em stdout corrompem o protocolo** (JSON-RPC por stdout): em Rust, `tracing` → **stderr**.

## 3. Contrato por servidor (nome, entrada, saída)

### 3.1 `chieko-knowledge-server` — usa `KnowledgeVault` (4 tools)

| Tool | Entrada (`required`) | Saída |
|---|---|---|
| `add_knowledge` | `title`*, `content`*, `summary`, `tags: [str]` | JSON `{"id","title"}` |
| `search_knowledge` | `query`*, `limit` (default 10) | JSON `[{"id","title","summary"}]` |
| `get_knowledge` | `item_id`* | JSON `{"id","title","content","tags":[nomes]}`; não achado → texto `Item not found.` (**não** é erro); UUID inválido → erro |
| `list_knowledge` | `offset` (0), `limit` (20) | JSON `[{"id","title"}]` |

Notas: `tags` com `null` → `TypeError` (erro); campos faltando → `KeyError`; sem `update`/`delete`
via MCP; `get_knowledge` não devolve `summary/sources/wikilinks`; `search_knowledge` herda KB-1
(sintaxe FTS5 crua).

### 3.2 `chieko-research-server` — `ResearchSessionManager`, `SourceCollector`, `ReportGenerator` (5 tools)

| Tool | Entrada | Saída |
|---|---|---|
| `create_research_session` | `title`*, `description` | JSON `{"session_id","title"}` |
| `list_research_sessions` | — | JSON `[{"id","title","status","source_count"}]` (todas, sem paginação) |
| `add_research_note` | `session_id`*, `note`* | texto `Note added to session '{title}'`; sessão ausente → erro `Session {id} not found` |
| `collect_source` | `session_id`*, `url`* | texto `Source '{title}' added to session '{title}'` |
| `generate_research_report` | `session_id`* | Markdown do relatório; ausente → texto `Session not found.` (não erro) |

Notas: o **README omite `list_research_sessions`** (5 tools reais vs 4 documentadas).
`collect_source` **busca a URL antes de validar a sessão** (fetch inútil se a sessão não existe) e
persiste o `raw_content` **inteiro** em `sources_json` (cresce sem limite; `list_research_sessions`
desserializa todos os `raw_content` só para contar — considerar `json_array_length` em SQL, mantendo
o esquema). Herda SSRF/limites de tamanho (RE-7/RE-8).

### 3.3 `chieko-web-search-server` — `SourceCollector` (1 tool)

| Tool | Entrada | Saída |
|---|---|---|
| `fetch_page` | `url`* | JSON `{"title","url","author","content"(≤5000 chars),"accessed_at"(ISO)}`; **qualquer** exceção → JSON `{"error": str(exc)}` (**sem** `isError`) |

Notas: apesar do nome **não há busca**, só *fetch*. O corte de **5000** é por *code points*
(Rust: `chars().take(5000)`). Depende de `chieko-research-engine` (arrasta aiosqlite/bs4 só para o
coletor) — em Rust, extrair o coletor para crate próprio (`chieko-web-fetch`) e evitar essa dependência.

### 3.4 `chieko-filesystem-server` — sem DB (4 tools)

`root = (allowed_root or config.vault_path).expanduser().resolve()`.

| Tool | Entrada | Saída |
|---|---|---|
| `read_file` | `path`* (relativo) | conteúdo UTF-8 estrito (binário → erro) |
| `write_file` | `path`*, `content`* | `Written {N} bytes.` (cria diretórios-pai; sobrescreve; **não atômico**) |
| `list_files` | `path` (default `.`) | JSON `[{"name","type":"file|directory","size":int|null}]`, ordenado por `Path` |
| `delete_file` | `path`* | `Deleted '{path}'.` / `File '{path}' not found.` |

Notas: o README lista só 3 (omite `delete_file`). `PermissionError` (inclusive o do SO) →
`Permission denied: {exc}`; demais exceções → erro do SDK.

### 3.5 `chieko-obsidian-server` — `MarkdownStorage` + `python-frontmatter` (4 tools)

`vault_path = (config.obsidian_vault_path or config.vault_path).expanduser()` — (aqui o `~` **é**
expandido mesmo vindo de env; nos demais lugares não — ver handoff 02 §4).

| Tool | Entrada | Saída |
|---|---|---|
| `list_vault_notes` | — | JSON `[{"name","size"}]` de `*.md` (não recursivo, **sem ordenar**) |
| `read_vault_note` | `filename`* | JSON `{"frontmatter":{...},"content"}`; ausente → texto `Note '{filename}' not found.` |
| `write_vault_note` | `filename`*, `content`*, `title`, `tags`, `aliases` | `Written '{filename}' to vault.` |
| `search_vault` | `query`* | JSON `[{"name","path"(absoluto)}]` — substring case-insensitive no texto bruto (frontmatter incluso), sem limite |

## 4. 🔴 Vulnerabilidades e bugs (priorizar na portagem)

| ID | Sev. | Servidor | Problema |
|---|---|---|---|
| MCP-1 | 🔴 | obsidian | **`read_vault_note` sem proteção contra traversal**: `vault_path / filename` com `../../etc/passwd` ou caminho absoluto lê **qualquer arquivo** legível (só checa `exists()`) |
| MCP-2 | 🔴 | obsidian | **`write_vault_note` sem proteção**: escreve/sobrescreve **qualquer caminho** (`../../.ssh/authorized_keys`, absoluto). Um agente (ou um prompt injection) tem escrita arbitrária de arquivos |
| MCP-3 | 🔴 | filesystem | **Checagem de prefixo ingênua**: `str(resolved).startswith(str(root))` aceita **diretórios irmãos com o mesmo prefixo** (`root=/h/vault` permite `/h/vault-evil/x` via `../vault-evil/x`) |
| MCP-4 | 🔴 | obsidian | `read_vault_note` faz `json.dumps(post.metadata)`; YAML com data **sem aspas** (`date: 2024-01-01`, comum no Obsidian) vira `date`/`datetime` → `TypeError: not JSON serializable` → a nota **não pode ser lida** |
| MCP-5 | 🟠 | todos | SSRF e sem limite de bytes no coletor (RE-7/RE-8) expostos como tools |
| MCP-6 | 🟠 | filesystem/obsidian | Ferramentas **mutáveis sem modo somente-leitura** (a ADR-004 §Migration 4 prevê flag env); `delete_file` sem confirmação |
| MCP-7 | 🟠 | filesystem/obsidian | `write_file`/`write_vault_note` não passam pelo `MarkdownStorage`/DB ⇒ notas criadas aqui **não entram no índice** nem têm `id` (KB-3); `write_vault_note` não grava `id/created_at` ⇒ `id` aleatório a cada leitura |
| MCP-8 | 🟡 | obsidian | `search_vault` expõe caminho **absoluto** do host; varre todos os arquivos a cada chamada (O(n)) |
| MCP-9 | 🟡 | obsidian/filesystem | Sobreposição funcional (ADR-001 já pedia fundir/cortar o obsidian-server) |
| MCP-10 | 🟡 | filesystem | `read_file` sem limite de tamanho (pode devolver arquivos enormes ao contexto do agente) |

**Regra para o Rust (inegociável):** um único utilitário `safe_join(root, rel)` compartilhado por
filesystem e obsidian: rejeitar caminhos absolutos e componentes `..`; canonicalizar (resolve
symlinks) o alvo — ou o **pai**, se o alvo não existe — e usar `Path::starts_with` (comparação por
**componentes**, não por string); testes com `../irmão-com-prefixo`, symlink de fuga, caminho absoluto,
`\` e `..` codificados, Unicode e nomes com NUL.

## 5. Teste de budget (ADR-001) e como replicar

`test_mcp_tool_budget.py` faz `ast.parse` de `mcp/*/*/server.py`, conta chamadas `*.Tool(...)` dentro
de funções chamadas `list_tools`, e exige `≤ 20` por servidor (+ garante que o glob acha ≥ 1 servidor).
Contagem atual: **knowledge 4 · research 5 · web-search 1 · filesystem 4 · obsidian 4 = 18**.

**Em Rust:** (1) cada servidor declara suas tools numa tabela estática (`const TOOLS: &[ToolSpec]`)
e um teste unitário afirma `TOOLS.len() <= 20`; (2) um teste de integração sobe cada binário,
faz `initialize` + `tools/list` por stdio e confere o mesmo limite **e** os nomes/`inputSchema`
(snapshot) — isto também vira o teste de contrato de ADR-001 ("contract tests between packages and servers").

## 6. Mapeamento para Rust

| Aspecto | Python | Rust |
|---|---|---|
| SDK | `mcp` (low-level `Server`) | **`rmcp`** (SDK oficial Rust) — validar versão/maturidade e suporte a stdio, `tools/list`, `tools/call`, `isError` |
| Schemas de entrada | dict JSON à mão | `schemars` + `#[derive(JsonSchema, Deserialize)]` por tool (ou JSON literal para paridade exata) |
| Runtime | `asyncio` | `tokio` (SQLite síncrono via `spawn_blocking`) |
| Config | `ChiekoConfig()` por servidor | `ChiekoConfig::load()` uma vez; sem ler `.env` implicitamente |
| Erros | exceção → `isError` | `Result<_, ToolError>` → `CallToolResult::error(msg)`; **decidir** os 3 casos que hoje devolvem texto "não achado" como sucesso (ver D-mcp-2) |

Layout sugerido: `crates/mcp-common` (loop stdio, helpers de resposta, `safe_join`, `ToolRegistry`),
mais um crate fino por servidor. Um servidor por binário preserva a decisão da ADR-001 (raio de falha
e escopo de credenciais).

## 7. Decisões em aberto

| ID | Decisão | Recomendação |
|---|---|---|
| D-mcp-1 | Corrigir MCP-1/2/3/4 **antes** de qualquer paridade? | **Sim** — são falhas de segurança, não comportamento a preservar. Não portar o bug |
| D-mcp-2 | Respostas "não encontrado" (texto, sem erro) | Manter texto idêntico na 1ª entrega (clientes/agentes podem depender); marcar `isError` só em falhas reais |
| D-mcp-3 | Fundir `obsidian-server` em `filesystem-server` (ADR-001 §Migration 4) | Decisão da ADR-007; se mantidos separados, compartilham `safe_join` |
| D-mcp-4 | Modo somente-leitura (`CHIEKO_READ_ONLY=1`) | Adicionar já (barato; fecha MCP-6) |
| D-mcp-5 | Nomes dos binários | Manter os atuais (`chieko-*-server`) para não quebrar `claude_desktop_config.json`/Copilot (README) |
| D-mcp-6 | Paridade com `mcp 2.0.0` | Verificar o comportamento real do SDK atual (§1) antes de fixar o oráculo |

## 8. Testes existentes

Apenas o **budget** (acima). **Nenhum teste** exercita as tools de qualquer servidor (nem handlers,
nem `list_tools`, nem traversal). Portar o budget e **criar** a suíte de contrato (stdio) para as 18 tools,
incluindo os casos de segurança de §4.

## 9. Checklist de aceite

- [ ] Os 18 nomes de tool e `inputSchema` idênticos ao `tools/list` do Python (snapshot)
- [ ] Respostas de sucesso equivalentes por parse JSON; textos fixos idênticos (`Item not found.`, etc.)
- [ ] `safe_join` com testes de MCP-1/2/3; `read_vault_note` tolera datas YAML (MCP-4)
- [ ] Nada em stdout além de JSON-RPC (teste: capturar stdout, todo byte deve ser frame MCP)
- [ ] Budget ≤ 20 tools/servidor em CI
- [ ] Read-only mode bloqueia `write_*`/`delete_*`

---
Anterior: [`handoff-06`](handoff-06-article-generator.md) · Próximo: [`handoff-08-apps-cli-web.md`](handoff-08-apps-cli-web.md)
