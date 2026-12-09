# Relatório — Hotfix de segurança no legado Python (ADR-013 Alternativa C, tarefa 0.8)

> **Escopo autorizado:** somente `.legacy-python/**` e este arquivo.
> **Não feito:** nenhum `git commit`/`push`/`stash`/`reset`; nenhuma edição em `crates/`,
> `tests/golden/`, `scripts/golden/`, `Cargo.toml` ou `MEMORY.md`.
> **Data:** 2026-12-09 · **Toolchain:** `uv 0.13.5`, Python `3.13.15` (venv existente),
> `httpx 0.28.1`, `mcp 2.0.0`.

## 1. Vulnerabilidades tratadas

| ID | Sev. | O que mudou |
|---|---|---|
| MCP-1 | 🔴 | `read_vault_note` passou a resolver o caminho por `safe_join(vault, filename)` (antes: `vault_path / filename` + só `exists()`) |
| MCP-2 | 🔴 | `write_vault_note` idem — escrita confinada ao vault |
| MCP-3 | 🔴 | `filesystem-server._safe_path` delegado ao mesmo `safe_join`; a checagem por prefixo de string (`startswith`) foi eliminada |
| WEB-1 | 🔴 | bind padrão `127.0.0.1` (era `0.0.0.0`); bind não-loopback sem `CHIEKO_WEB_TOKEN` **recusa iniciar**; token exigido em toda rota e comparado in constant time |
| RE-7 | 🔴 | guarda SSRF: só `http`/`https`, sem credenciais na URL, resolução DNS filtrada (privado/loopback/link-local/multicast/reserved/CGNAT + IPv4 embutido em IPv6), revalidação a cada salto de redirect, limite de saltos, proxies de ambiente ignorados |
| RE-8 | 🟠 | corpo lido em streaming com teto rígido de **5 MiB** (`MAX_RESPONSE_BYTES`) |

## 2. Arquivos alterados

Novos:

| Arquivo | Conteúdo |
|---|---|
| `.legacy-python/packages/core/chieko_core/paths.py` | `safe_join(root, rel)` + `UnsafePathError` (subclasse de `PermissionError`, para o handler existente do filesystem continuar devolvendo `Permission denied: …`). Recusa `..`, absolutos, `\`, NUL e não-`str`; resolve e compara com `Path.is_relative_to` (componentes, nunca prefixo); cobre symlink de fuga inclusive de alvo inexistente (pai já symlinkado) |
| `.legacy-python/packages/research-engine/chieko_research_engine/web_guard.py` | `validate_url`, `is_forbidden_ip`, `resolve_host_addresses`, `allow_private_hosts`, `FetchGuardError`, constantes `MAX_RESPONSE_BYTES`/`MAX_REDIRECTS`/`ALLOWED_SCHEMES` |

Modificados:

| Arquivo | Mudança |
|---|---|
| `mcp/obsidian-server/chieko_obsidian_server/server.py` | `safe_join` em `read_vault_note`/`write_vault_note`; import de `pathlib.Path` removido (ficou sem uso) |
| `mcp/filesystem-server/chieko_filesystem_server/server.py` | `_safe_path` = `safe_join(root, relative)`; `Path` mantido (anotação do parâmetro) |
| `apps/web/chieko_web/main.py` | `is_loopback_host`, `resolve_bind` (host/porta/token + `SystemExit`), `with_bearer_token` (middleware `hmac.compare_digest`), `main()` usando ambos |
| `packages/research-engine/chieko_research_engine/collector.py` | `fetch_url` valida o 1º salto, faz GET manual com `follow_redirects=False` revalidando cada hop (`urljoin` para `Location` relativo), stream com teto; `trust_env=False` (ignora proxies); mantém `_parse_html`/`create_manual_source` intactos e `Source.url` = URL **pedida** (não a final) para preservar paridade |

Convenção de opt-out (mesma do port Rust, D-re-1): **`CHIEKO_ALLOW_PRIVATE_HOSTS=1`** libera
loopback/redes privadas no fetcher. Sem ela, o comportamento é bloquear.

## 3. Testes adicionados (121 casos)

| Arquivo | Casos | Cobre |
|---|---|---|
| `tests/unit/test_safe_join.py` | 21 | caminhos válidos (`.` , aninhado inexistente, Unicode, raiz inexistente), `..` em várias formas, absoluto, `\`, NUL, não-`str`, **prefixo irmão `vault-evil`** (inclusive provando que `startswith` antigo passaria), symlink de arquivo/diretório/pendente para fora, symlink interno permitido |
| `tests/integration/test_mcp_path_guard.py` | 17 | handlers reais dos dois servidores via shim de decorators (como `scripts/golden/generate.py`): leitura/escrita traversal no obsidian (relativa, profunda, absoluta, barra invertida, symlink), mensagem legada `Note '…' not found.` preservada, escrita normal preservada; filesystem: irmão com prefixo, absoluto, symlink, `delete_file` fora da raiz e CRUD normal |
| `tests/unit/test_web_guard.py` | 53 | esquemas proibidos, credenciais, URL vazia/espaço/porta inválida, IPs literais proibidos (loopback, RFC1918, `169.254.169.254`, CGNAT, multicast, `::1`, `fe80::`, `fd00::`, `::ffff:*`, 6to4), host que resolve para privado (qualquer resposta privada reprova), IPv4 embutido em IPv6, opt-out, collector com `httpx.MockTransport`: redirect para loopback/metadata/hostname privado reprovado, redirect permitido seguido, `Location` ausente, excesso de saltos, 1º salto validado, corpo acima/exatamente no teto, 4xx propagado |
| `tests/unit/test_web_bind.py` | 30 | `is_loopback_host` (positivos/negativos), `resolve_bind` (default `127.0.0.1:8080`, env, recusa sem token, token curto, porta inválida/fora de faixa), middleware bearer (sem token / token errado / esquema errado / token válido), `main()` com `uvicorn.run` e `create_app` monkeypatched: bind padrão loopback, recusa não-loopback sem token, guarda instalada quando há token |

Nenhum teste de rede real: resolução DNS é injetada (`resolver=`) e o transporte HTTP é
`httpx.MockTransport`.

## 4. Saída do `pytest` (verbatim)

Comando exato:

```
uv run --offline --frozen --directory .legacy-python pytest tests/ -v
```

Resultado (exit code **0**), final:

```
packages/research-engine/chieko_research_engine/web_guard.py          78     10    87%   77, 95-101, 163-164
------------------------------------------------------------------------------------------------
TOTAL                                                                856     46    95%
Coverage HTML written to dir htmlcov
============================= 185 passed in 1.54s ==============================
```

- `185 passed`, `0 failed`, `0 skipped`, `0 xfail`.
- Antes do hotfix a mesma suíte tinha **64 passed** → **+121** testes novos.
- Log completo em `/tmp/pytest-hotfix-final.log` (fora do repositório).

`ruff`/`mypy` nos arquivos tocados (não são gate do repo — ver §6):

```
ruff check <arquivos alterados> → 10 errors (10 fixed, 0 remaining)   # só ordenação/import morto
mypy paths.py web_guard.py main.py → Success: no issues found in 3 source files
mypy collector.py → 1 erro pré-existente (unused-ignore na linha do autor) + 1 falso positivo
                    "missing py.typed" (pré-existente, depende do cwd)
```

## 5. Efeito no oráculo (golden corpus) — medido

Sondagem local (script descartável em `/tmp/golden_probe.py`, **não** commitado) reexecutando os
mesmos casos de `scripts/golden/generate.py` sem tocar em `tests/golden/`:

| Caso | Resultado após o hotfix |
|---|---|
| `mcp/filesystem` | **idêntico** (comparação semântica de JSON, após normalizar a raiz para `<VAULT>`) |
| `mcp/obsidian` | **idêntico** (mesmas chaves/valores; `search_vault` continua devolvendo caminho absoluto ⇒ `diverges:MCP-8` segue válido) |
| `mcp/web-search` | **MUDA**: o fixture usa um servidor HTTP em `127.0.0.1`, que agora é recusado (`{"error": "Host '127.0.0.1' resolves to the non-public address 127.0.0.1; …"}`). Com `CHIEKO_ALLOW_PRIVATE_HOSTS=1` a saída volta a ser a esperada (`Servidor local` / `Conteudo local`) |
| `stdio/web-search` | inalterado (já era `diverges:RE-7`; a URL do caso não é `http`) |

Ou seja: **o corpus armazenado não precisa ser regenerado para os testes atuais passarem** (o
`crates/parity-tests` compara com os JSON gravados, não reexecuta o Python). Mas se alguém rodar
`scripts/golden/generate.py` de novo, `tests/golden/mcp/web-search.*` vai divergir.

## 6. O que NÃO foi verificado

- **Nenhum exploit real**: as vulnerabilidades eram conhecidas por leitura de código/handoffs; os
  testes novos exercitam os handlers/servidores Python diretamente, mas não foram feitos contra um
  cliente MCP externo nem contra um alvo remoto.
- **DNS rebinding**: a validação acontece antes do connect; `httpx` não permite fixar o IP validado
  (não há equivalente ao `GuardedResolver` do Rust). Fechar essa gap exigiria transporte próprio —
  não feito. Risco residual documentado no docstring de `web_guard.py`.
- **TOCTOU de symlink** em `safe_join`: check e uso são syscalls separados. Limite aceito pela
  ADR-013 para ferramenta single-user; não testado sob corrida.
- **Proxies**: `trust_env=False` foi aplicado, mas não há teste com `HTTP_PROXY` no ambiente.
- **IPv6 NAT64/`64:ff9b::/96`**: coberto só indiretamente por `is_global` (bloqueado por não ser
  global? — **não confirmado caso a caso**); Teredo é bloqueado; 6to4 é reavaliado pelo `sixtofour`.
- **Porta/`:8080`**: `CHIEKO_WEB_PORT` não existia antes; qualquer script/documentação que
  dependa de `0.0.0.0` agora quebra — não procurei consumidores em docs/README (fora do escopo).
- **MCP-4** (datas YAML), **MCP-6** (read-only), **MCP-10** (leitura sem teto) e **MCP-8** (caminho
  absoluto em `search_vault`) **não** foram tratados: a tarefa 0.8 pediu só os 🔴.
- **`uv sync`** não foi rodado (`--offline --frozen` com o `.venv` já existente); `mypy`/`ruff`
  completos do legado continuam falhando por dívida pré-existente (50/63 erros no relatório `ci-docs`).
- **Lado Rust** não foi tocado nem reexecutado (outros agentes mexem em `crates/`).

## 7. Pendências / decisões para o dono

1. **Golden corpus**: escolher entre (a) marcar `mcp/web-search` como `diverges:RE-7` e regenerar
   (`scripts/golden/generate.py` **sem** opt-out), ou (b) manter `identical` e acrescentar
   `os.environ["CHIEKO_ALLOW_PRIVATE_HOSTS"] = "1"` no gerador (arquivo de outro dono/T-C). Enquanto
   isso, nada em `tests/golden/` foi alterado.
2. **Equivalência no fetcher Rust**: `crates/kit/web-fetch` já usa `allow_private_hosts: false` por
   padrão e o mesmo nome de env — o hotfix Python agora segue a mesma convenção, então nada a
   mudar do lado Rust, mas a paridade RE-7/RE-8 não foi re-testada nesta sessão.
3. **`CHIEKO_WEB_TOKEN`**: mínimo de 16 caracteres foi imposto (hardening); se incomodar, remover a
   checagem é uma linha. Não há rotação/escopo de token (ADR-004 trata authN/Z de verdade).
4. **Host/Origin** na API web não foram adicionados (ADR-013 §Migration 4: só se a UI for exposta a
   browser/loopback-DNS-rebinding).
5. **CI**: o pipeline Python não roda o pacote `tests/` novo no Rust CI; nenhum workflow foi
   alterado (fora do escopo autorizado).
6. Registar as mudanças de contrato no `CHANGELOG-vs-python.md` se o dono quiser que WEB-1/RE-7
   apareçam como ⚠️/mudança deliberada — não editei esse arquivo (fora do escopo).
