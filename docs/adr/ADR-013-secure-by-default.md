# ADR-013

Secure-by-Default Behaviour for MCP Servers, Web API and Fetching

## Status

Accepted <!-- 2026-12-10. Todos os requisitos (R1–R7) estão implementados e testados no código Rust, e os defeitos críticos do Python (MCP-1/2/3, WEB-1, RE-7) foram hotfixados na tarefa 0.8. Ver § Evidências. -->

## Context

### Problem Statement

The Python implementation shipped serious defects (documented in
`docs/rust-migration/handoff-07-mcp-servers.md` and `handoff-10-migration-plan.md`, and listed by ID
in `docs/rust-migration/CHANGELOG-vs-python.md`): arbitrary file read (MCP-1) and write (MCP-2) in
the Obsidian server, prefix-string path check accepting sibling directories (MCP-3), a web API
listening on `0.0.0.0` without authentication and with `POST`/`DELETE` (WEB-1), SSRF and unbounded
downloads in the fetcher (RE-7/8/10). The Rust port must decide whether to reproduce behaviour
(parity) or fix it, and set one policy for all new code.

### Architectural Context

Cross-cutting: `kit-safe-path`, `kit-web-fetch`, `kit-mcp` (read-only mode, tool budget),
`chieko-web`, `chieko-mcp-*`. Complements ADR-004 (transport/auth) and ADR-007 (migration).
Clients register these servers with local credentials and file access, so the MCP surface is a
trust boundary.

### Requirements

- **R1.** All paths from tool arguments pass through one `safe_join(root, rel)`: refuses `..`,
  absolute paths, backslashes, NUL, and symlinks that escape; compares by path components, not
  string prefix.
- **R2.** The fetcher allows only `http`/`https`, no URL credentials, blocks private/loopback/
  link-local/metadata IPs (including IPv4 embedded in IPv6), filters DNS results, revalidates every
  redirect hop, ignores proxies, caps bytes while streaming, accepts text MIME types only.
- **R3.** `chieko-web` binds `127.0.0.1` by default; any non-loopback bind requires a bearer token
  (`CHIEKO_WEB_TOKEN`), compared in constant time, or the process refuses to start; request bodies
  are capped (1 MiB).
- **R4.** A read-only mode (`CHIEKO_READ_ONLY=1`) refuses every tool flagged `mutating` at call time.
- **R5.** Tool errors return `isError: true`; failures never masquerade as ordinary text.
- **R6.** Responses do not leak absolute host paths; reads are size-capped (1 MB).
- **R7.** Every deliberate behaviour change is recorded with its ID in `CHANGELOG-vs-python.md` and
  referenced by ID in code/test names.

### Constraints

- **C1.** Some fixes change contracts (⚠️ rows: WEB-1, MCP-6). Users who depended on the old
  behaviour must be told, not surprised.
- **C2.** The old behaviour was read from code, not always executed; `🔶` rows stay inferred until a
  golden case covers them.
- **C3.** No network egress allowed in tests: fetcher tests use a local HTTP server.

## Alternatives Considered

### Alternative A — Bug-for-bug parity with Python

| Dimension | Assessment |
|---|---|
| Advantages | Trivially "equal"; no behaviour surprises |
| Disadvantages | Ships known vulnerabilities in new code |
| Complexity | Low |
| Cost | Low now, high if exploited |
| Maintainability | Poor |
| Scalability | Neutral |
| Security considerations | Unacceptable: arbitrary file read/write, SSRF, unauthenticated mutating API |
| MCP compatibility | Same |
| GitHub Copilot compatibility | Same |

**Technical Risks:** reproduces exploitable behaviour. **Operational Risks:** user data exposure.

### Alternative B — Fix in Rust only; leave Python as is until cutover

| Dimension | Assessment |
|---|---|
| Advantages | No work in a codebase scheduled for deletion |
| Disadvantages | Vulnerable Python servers stay registered in users' clients during the migration |
| Complexity | Low |
| Cost | Lowest |
| Maintainability | Good |
| Scalability | Neutral |
| Security considerations | Exposure window = migration duration |
| MCP compatibility | Same |
| GitHub Copilot compatibility | Same |

**Technical Risks:** none new. **Operational Risks:** the README still tells users to register the
Python servers.

### Alternative C — Fix in Rust **and** hotfix the critical Python defects now

Small Python patch: one `safe_join`, bind `127.0.0.1`.

| Dimension | Assessment |
|---|---|
| Advantages | Closes the window immediately; the patch is small |
| Disadvantages | Touches the legacy tree that also serves as the golden oracle (must not change oracle behaviour for non-security cases) |
| Complexity | Low–medium |
| Cost | Small |
| Maintainability | Throwaway |
| Scalability | Neutral |
| Security considerations | Best |
| MCP compatibility | Same |
| GitHub Copilot compatibility | Same |

**Technical Risks:** regenerating the golden corpus after the patch may change security-related
outputs. **Operational Risks:** extra review work on code to be deleted.

## Skeptical Review (Grill Me)

- **Fixes are verified on the Rust side only.** Rust tests confirm o *novo* comportamento; as
  vulnerabilidades antigas foram estabelecidas por leitura de código (handoffs) e pelo golden
  corpus (exceto segurança). Não afirme "verificado como explorável no Python" sem um caso golden
  ou manual. Os controles Rust foram re-checados em código: `constant_time_eq` e
  `MAX_BODY_BYTES = 1 MiB` em `crates/web/src/lib.rs`; `no_proxy()` e `GuardedResolver` em
  `crates/kit/web-fetch/src/fetch.rs`; `is_forbidden_ip` (IPv4 embutido em IPv6, `::ffff:`, NAT64,
  6to4) em `crates/kit/web-fetch/src/guard.rs`; `MAX_READ_BYTES = 1 MB` (MCP-10) em
  `crates/mcp-filesystem`; `CHIEKO_READ_ONLY` em `crates/core/src/config.rs`.
- **SSRF defences são famosamente vazantes.** DNS rebinding entre check e connect, formas IPv6,
  redirects, IPs decimais/octais e proxies são os bypasses clássicos. Os controles listados cobrem
  vários. Em `crates/kit/web-fetch/src/fetch.rs` o filtro está instalado como o resolvedor DNS do
  próprio cliente HTTP (`GuardedResolver`), então os endereços usados para conectar são os
  filtrados, evitando um gap separado de check-then-resolve. Isso foi lido do código; não há
  teste de rebinding, então este ADR **não** afirma que o gap está fechado (ver Migration Path step
  3).
- **`safe_join` e symlinks têm raças TOCTOU** entre checagem e uso; aceitável para ferramenta
  single-user local, não para multi-tenant. Limite declarado.
- **Read-only mode mantém ferramentas mutáveis visíveis** em `tools/list` e recusa na chamada. Alguns
  clientes podem ainda oferecê-las ao modelo; escondê-las seria mais seguro, mas muda a lista de
  tools.
- **Loopback não é fronteira de segurança** contra outros processos locais e navegadores (DNS-rebinding
  contra `127.0.0.1`). A web API não tem auth em loopback por padrão; se for exposta a um navegador,
  adicione checagem Host/Origin.
- **Mudanças de comportamento quebram pessoas.** Trate linhas ⚠️ como mudanças quebradoras nas release notes.

## Decision

### Recommended Option

**Alternative C**: secure defaults are mandatory in Rust (R1–R7), and the critical Python defects
(MCP-1/2/3, WEB-1, RE-7) get a minimal hotfix now, **in a separate change that preserves non-security
oracle behaviour**.

### Justification

Parity with vulnerable behaviour is rejected; waiting for the cutover leaves the documented install
instructions pointing at exploitable servers. The patch is small and independent of the Rust decision.
If the owner prefers not to touch the legacy tree, fall back to B and change the README to say the
Python servers are unsafe.

### Migration Path

1. Manter R1–R7 como comportamento Rust (já implementado; testes carregam os IDs). ✓ feito
2. Hotfix Python (tarefa 0.8) em PR separado; regenerar golden corpus e revisar diff. ✓ feito
   (`docs/rust-migration/parallel/python-hotfix-report.md`; `CHANGELOG-vs-python.md` atualizado)
3. Adicionar testes: pinção/rebinding de DNS (se presente), revalidação de redirect, IPv4 embutido
   em IPv6, escape de symlink, corpos/respostas grandes, ausência de token em bind não-loopback.
   Parcialmente feito: symlink escape e token não-loopback cobertos (`tests/unit/test_safe_join.py`,
   `tests/unit/test_web_bind.py` no `.legacy-python/`); rebinding DNS e oversized bodies pendentes.
4. Documentar limites acima nos docs do usuário; adicionar Host/Origin se a web UI for exposta.
   WEB-5 (`HostGuard`) já implementado em `chieko-web`. ✓ feito
5. Fuzz `safe_join` e o classificador de URL/IP — pendente.

### Future Evolution Path

Revisit when the platform becomes multi-user or hosted (TOCTOU, tenancy, real authN/Z per ADR-004),
when a browser-facing UI is added, or when a vulnerability is found in any control above.

## Evidências (verificação em código-fonte, 2026-12-10)

| Requisito | Onde está no código | Suíte de testes | Status |
|---|---|---|---|
| R1: `safe_join(root, rel)` (recusa `..`, absoluto, `\), NUL, symlinks que escapam; compara componentes) | `crates/kit/safe-path/src/lib.rs`; usado em `crates/mcp-obsidian/src/lib.rs` e `crates/mcp-filesystem/src/lib.rs` | `crates/mcp-obsidian/tests/`, `crates/mcp-filesystem/tests/` (MCP-1/2/3) | ✓ |
| R2: fetcher só `http/https`, sem credenciais, bloqueia IPs privados/loopback/link-local/metadados, filtra DNS, revalida redirects, ignora proxies, teto de bytes, só MIME texto | `crates/kit/web-fetch/src/guard.rs`, `crates/kit/web-fetch/src/fetch.rs` | `crates/kit/web-fetch/src/ssrf_tests.rs` (RE-7/8/10) | ✓ |
| R3: `chieko-web` bind `127.0.0.1` por padrão; não-loopback exige `CHIEKO_WEB_TOKEN` (tempo constante) ou recusa subir; corpos limitados 1 MiB | `crates/web/src/lib.rs` (`validate_bind`, `MAX_BODY_BYTES`, `constant_time_eq`) | `crates/web/tests/binary.rs` (WEB-1/2/5) | ✓ |
| R4: `CHIEKO_READ_ONLY=1` recusa tools `mutating` na chamada | `crates/core/src/config.rs` (`read_only`); `crates/kit/mcp/src/lib.rs` (`read_only`, `readOnlyHint`) | `crates/core/tests/` | ✓ |
| R5: erros de tool retornam `isError: true`; falhas nunca se disfarçam de texto comum | `crates/mcp-filesystem/src/lib.rs`, `crates/mcp-obsidian/src/lib.rs` | `tests/mcp/*.rs` | ✓ |
| R6: respostas não vazam caminhos absolutos do host; leituras limitadas (1 MB) | `crates/mcp-obsidian` (caminhos relativos — MCP-8); `crates/mcp-filesystem` (`MAX_READ_BYTES`) | `tests/mcp/obsidian.expected.json` (MCP-8) | ✓ |
| R7: toda mudança deliberada registrada por ID em `CHANGELOG-vs-python.md` e referenciada em código/testes | `docs/rust-migration/CHANGELOG-vs-python.md` (MCP-1/2/3, WEB-1, RE-7/8/10, MCP-6, MCP-10, MCP-8) | IDs em comentários/nomes de teste (`grep -rn "MCP-1" crates`) | ✓ |

### Pendentes (não bloqueiam o aceite)
- Fuzz de `safe_join` e classificador de URL/IP.
- Teste de DNS rebinding real.
- Teste com clientes MCP reais (spike 0.5).

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
