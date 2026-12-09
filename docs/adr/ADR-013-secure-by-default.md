# ADR-013

Secure-by-Default Behaviour for MCP Servers, Web API and Fetching

## Status

Proposed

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

- **Fixes are verified on the Rust side only.** Rust tests confirm the *new* behaviour; the old
  vulnerabilities were established by reading code (handoffs) plus the golden corpus for everything
  except security. Do not claim "verified exploitable in Python" without a golden or manual case.
  The Rust controls themselves were re-checked in code on 2026-12-09: `constant_time_eq` and
  `MAX_BODY_BYTES = 1 MiB` in `crates/web/src/lib.rs`; `no_proxy()` and `GuardedResolver` in
  `crates/kit/web-fetch/src/fetch.rs`; `is_forbidden_ip` covering IPv4 embedded in IPv6
  (`::ffff:`, NAT64, 6to4) in `crates/kit/web-fetch/src/guard.rs`; `MAX_READ_BYTES = 1 MB` (MCP-10)
  in `crates/mcp-filesystem`; `CHIEKO_READ_ONLY` in `crates/core/src/config.rs`.
- **SSRF defences are famously leaky.** DNS rebinding between check and connect, IPv6 forms,
  redirects, decimal/octal IPs and proxies are the classic bypasses. The listed controls cover
  several. In `crates/kit/web-fetch/src/fetch.rs` the filter is installed as the HTTP client's own DNS
  resolver (`GuardedResolver`), so the addresses used to connect are the filtered ones, which avoids
  a separate check-then-resolve gap. That was read from the code; there is no rebinding test, so this
  ADR does not assert the gap is closed (see Migration Path step 3).
- **`safe_join` and symlinks have TOCTOU races** between check and use; acceptable for a single-user
  local tool, not for a multi-tenant host. State that limit.
- **Read-only mode keeps mutating tools visible** in `tools/list` and refuses at call time. Some
  clients may still offer them to the model; hiding them would be safer but changes the tool list.
- **Loopback is not a security boundary** against other local processes and browsers (DNS-rebinding
  against `127.0.0.1`). The web API has no auth on loopback by default; if it is ever exposed to a
  browser, add Host/Origin checks.
- **Behaviour changes break people.** Treat ⚠️ rows as breaking changes in release notes.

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

1. Keep R1–R7 as the Rust behaviour (already implemented; tests carry the IDs).
2. Hotfix Python (task 0.8) in a separate PR; regenerate the golden corpus and review the diff.
3. Add tests for: DNS pinning / rebinding (if not present), redirect revalidation, IPv6 embedded
   IPv4, symlink escape, oversized responses and bodies, token absence on non-loopback bind.
4. Document the limits above in the user docs; add Host/Origin validation if the web UI is exposed.
5. Fuzz `safe_join` and the URL/IP classifier.

### Future Evolution Path

Revisit when the platform becomes multi-user or hosted (TOCTOU, tenancy, real authN/Z per ADR-004),
when a browser-facing UI is added, or when a vulnerability is found in any control above.

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
