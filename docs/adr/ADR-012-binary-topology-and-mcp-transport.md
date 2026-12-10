# ADR-012

Binary Topology and MCP Transport Implementation (`kit-mcp` vs `rmcp`)

## Status

Accepted (2026-12-09) <!-- Refines ADR-001/ADR-004 for the Rust port. -->

`rmcp` 3.13 has landed behind the `kit-mcp` seam (`rmcp-engine` default feature, `legacy_engine`
retained behind `--no-default-features` for the transition window) and passed the parity gate
(Migration Path steps 3–5). Real-client verification (step 6 / C2) and Phase 6 HTTP+OAuth (step 7)
remain open follow-ups on the adopted engine.

## Context

### Problem Statement

The Rust port must choose (a) how many binaries ship and how they are named, and (b) which MCP
implementation speaks stdio JSON-RPC. The first scaffold shipped a minimal in-house transport
(`kit-mcp`) without validating it against real clients.

The protocol baseline is now **verified on the primary source** (2026-12-09,
`modelcontextprotocol.io/specification/versioning`, `/server/discover`, `/basic/transports/stdio`):

- The **current** revision is `2026-07-28`; `2025-11-25`, `2025-06-18`, `2025-03-26` and
  `2024-11-05` are *legacy* (handshake-based) revisions.
- The handshake is really gone in the current revision: there is **no `initialize`**. Every request
  declares its version in `_meta` (`io.modelcontextprotocol/protocolVersion`); an unsupported version
  is answered with `UnsupportedProtocolVersionError` (code `-32022`, `data.supported`/`data.requested`).
- Servers **MUST** implement `server/discover`, returning `supportedVersions`, `capabilities`,
  `_meta['io.modelcontextprotocol/serverInfo']` and optional `instructions` (cacheable via
  `ttlMs`/`cacheScope`). Calling it is optional for clients.
- A **dual-era** server may serve both: `initialize` selects legacy semantics, per-request `_meta`
  selects modern semantics. On stdio a dual-era client SHOULD probe with `server/discover` first and
  fall back to `initialize` on **any** error that is not a recognised modern error; the spec forbids
  keying the fallback to one code (legacy servers commonly answer `-32601`/`-32602`, or nothing).
- `2026-07-28` also **removed** `ping`, `logging/setLevel` and `notifications/roots/list_changed`;
  log level travels per request in `_meta`.

Consequence for this repository: `kit-mcp` started legacy-era only, and in commit `39d3f5d`
(`crates/kit/mcp/src/lib.rs`) was extended to **dual-era**: `SUPPORTED_PROTOCOLS` includes
`["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"]`, `MODERN_PROTOCOLS` is `["2026-07-28"]`,
`server/discover` returns `{resultType, supportedVersions, capabilities, _meta.serverInfo}`, and
per-request `_meta["io.modelcontextprotocol/protocolVersion"]` validates versions and returns
`-32022` (`data.supported`/`data.requested`) on mismatch. Requests without `_meta` keep legacy
handshake semantics, and unknown methods return `-32601`. What remains unverified is **client
behaviour** against real shipped harnesses (Claude Desktop/Code, Copilot, Cursor).

Earlier the same facts were recorded from web-search summaries
(`docs/research/verificacao-fatos-externos.md`), with the primary pages *not* opened; that caveat is
now closed for the protocol itself and remains open only for **client behaviour**.

**The deciding driver is the future, not today's stdio.** The owner wants a guaranteed path to
Streamable HTTP and OAuth (ADR-004 defers both "until real demand"; the roadmap now carries them as
Phase 6). The stdio spike (`docs/rust-migration/parallel/spikes-report.md`, commit `fd4c176`) found
`kit-mcp` and `rmcp` equivalent on every handshake scenario and recommended *keeping* `kit-mcp` on
cost alone (40 vs 76 packages in the normal tree, 1.73 MB vs 2.42 MB for a minimal release server).
That cost-only recommendation did not weigh HTTP/OAuth; with it, the owner chose `rmcp`.

### Architectural Context

ADR-001: one MCP server per domain, tool budget ≤ 20 per server. ADR-004: stdio first. Current
crates: `kit-mcp` (static tool table, tool budget, read-only mode), five `chieko-mcp-*` servers,
`chieko-mcp-harness` (`research_start/next/submit`), `chieko-cli`, `chieko-web`.

### Requirements

- **R1.** Keep one binary per server plus `chieko` and `chieko-web`, with the **same binary names**
  as the Python entry points so user client configs only change the command.
- **R2.** stdout carries only JSON-RPC; logs go to stderr.
- **R3.** Accept clients that negotiate any of `2024-11-05`, `2025-03-26`, `2025-06-18`,
  `2025-11-25`: echo the requested version if supported, else answer with the newest supported one.
  *(Implemented in `kit-mcp` in commit `39d3f5d`.)*
- **R4.** A path to `2026-07-28` (stateless: `server/discover` returning `DiscoverResult`, per-request
  `_meta`, `-32022` for an unsupported version) must exist without rewriting the servers.
- **R5.** Unknown methods before `initialize` get a JSON-RPC **error** (never silence) and the process
  never exits on them. `-32601` was the original target; `rmcp` answers `-32602` (it treats the call
  as a modern request without `_meta`). The spec only guarantees that the error is non-modern, so the
  fallback probe works either way (spike scenario U5) and `-32601` is **not** a contract with clients.
- **R6.** Tool count per server ≤ 20, enforced in CI; read-only mode refuses mutating tools at call time.
- **R7.** No logic lives in handlers beyond argument parsing; servers are `lib.rs` + a thin `main.rs`.
  The `ToolSpec` table and the `ToolHandler` trait remain the **stable seam**: the six servers must not
  change when the protocol engine does.
- **R8.** A supported path to **Streamable HTTP** and **OAuth** (ADR-004 step 4, roadmap Phase 6)
  without replacing the protocol engine again. Hosted mode without a real auth provider must **fail
  closed at startup** (ADR-004 step 3).
- **R9.** Contract points locked by the golden corpus and the Python behaviour survive the engine swap:
  unknown tool → plain text without `isError` (spike T1); `tools/list` schemas byte-stable (no
  `$schema` injected, spike); `serverInfo` set explicitly; `readOnlyHint` from `mutating`.

### Constraints

- **C1.** `rustc 1.100.1`; `rmcp` 3.13.0 declares `rust-version = 1.88` and edition 2024 (✅ verified
  in the crates.io metadata, 2026-12-09) — not a blocker.
- **C2.** What shipped clients actually send in `protocolVersion`, and whether they probe with
  `server/discover` before `initialize`, is **not verified**; needs a spike with Claude Desktop/Code,
  Copilot and Cursor. The spec describes a dual-era *client*, not the clients people run.
- **C3.** ~~Whether `rmcp` 3.x still serves the oldest revisions is not verified.~~ **Resolved
  2026-12-09** by reading the `rmcp` 3.13.0 source: `ProtocolVersion::KNOWN_VERSIONS` contains all
  five revisions (`2024-11-05`, `2025-03-26`, `2025-06-18`, `2025-11-25`, `2026-07-28`), with
  `LATEST = 2026-07-28`, `LATEST_WITH_INITIALIZE = 2025-11-25`, `has_initialize()` and dual-era
  `server/discover`/`initialize` tests. Upstream churn — not revision coverage — is the remaining
  risk.
- **C4.** `rmcp` ≥ 3.12 floor (from the earlier validation); latest is **3.13.0**, published
  2026-12-09 (`cargo search` + crates.io metadata).
- **C5.** Spike measurements (`fd4c176`, stdio only, one request at a time): all 5 revisions,
  `server/discover`, `-32022`, stdout cleanliness and clean exit on EOF behave **identically** in
  `kit-mcp` and `rmcp`. `rmcp` differs on: unknown tool (`-32602` instead of text), unknown method
  pre-`initialize` (`-32602` instead of `-32601`), malformed JSON (silence instead of `-32700`),
  `server/discover` without `_meta` (rejected), a `$schema` key in `inputSchema`, and a default
  `serverInfo` taken from the `rmcp` build environment. It lists all five versions in
  `supportedVersions` / `data.supported`; `kit-mcp` lists only `2026-07-28` (open point K1 in the
  report: what a dual-era server must advertise was not re-read on the spec).
- **C6.** What `rmcp` gives for **R8**, verified in the 3.13.0 source and feature list (2026-12-09):
  a Streamable HTTP **server** (`transport-streamable-http-server`, `StreamableHttpService`, a
  `tower::Service` that composes with axum layers — `chieko-web` already uses axum 0.8). Its `auth`
  feature (`oauth2`, token refresh, metadata resolver) is **client-side**: no server-side match for
  protected-resource metadata or `WWW-Authenticate` exists in the server modules. So **the OAuth
  resource-server side (token validation, scopes per tool, protected-resource metadata, fail-closed
  startup) is ours to build** as a tower/axum layer in front of `rmcp`; the SDK does not remove that
  work, it only removes the HTTP transport and protocol work.
- **C7.** The `rmcp` README warns that its default `chrono` feature is affected by RUSTSEC-2026-0543
  and recommends `default-features = false` with `["base64", "macros", "server", "transport-io"]`.
  The spike uses `default-features = false`; the adoption must too (and drop `macros` if the adapter
  does not use `#[tool]`).

## Alternatives Considered

### Alternative A — Keep the in-house `kit-mcp` (minimal JSON-RPC over stdio)

| Dimension | Assessment |
|---|---|
| Advantages | Tiny surface, full control, no SDK churn; already passes its tests and a stdio smoke test |
| Disadvantages | We own protocol drift; today only the legacy handshake; each new revision is our work |
| Complexity | Low now, grows with each revision |
| Cost | Maintainer time |
| Maintainability | Risky as MCP keeps evolving (a new revision per few months) |
| Scalability | Enough for local stdio |
| Security considerations | Smaller dependency tree; but hand-rolled parsing must be fuzzed |
| MCP compatibility | Legacy era only unless extended (current revision needs `server/discover` + `_meta`) |
| GitHub Copilot compatibility | Works only with legacy-era clients |

**Technical Risks:** divergence from clients' expectations. **Operational Risks:** protocol work competes with features.

### Alternative B — Adopt the official `rmcp` SDK

| Dimension | Assessment |
|---|---|
| Advantages | Tracks the spec: `KNOWN_VERSIONS` covers all five revisions, dual-era included (verified by source **and** by the stdio matrix, C5); ships the Streamable HTTP **server** transport (C6); other spec features (resources, prompts, sampling) available if ever needed |
| Disadvantages | Larger dependency tree (76 vs 40 unique packages, measured); +40% release binary on a minimal server; API churn between majors; five behavioural differences from today's contract (C5) to neutralise; OAuth resource-server side is **not** included (C6) |
| Complexity | Medium: an adapter implementing `ServerHandler` over the static `ToolSpec` table (no `#[tool]` macros needed) |
| Cost | One adapter inside `kit-mcp`; the six servers do not change (R7) |
| Maintainability | Better long term: new MCP revisions arrive as upstream releases |
| Scalability | Same for stdio; HTTP path available |
| Security considerations | Third-party code on the trust boundary: pin the version, audit in CI (`cargo audit`/`cargo deny`), `default-features = false` (C7) |
| MCP compatibility | Verified on all 5 revisions over stdio; not yet with real clients (C2) |
| GitHub Copilot compatibility | Same as `kit-mcp` on the handshake matrix; real client untested |

**Technical Risks:** moving the engine to `rmcp` changes error shapes (C5) — mitigated by the adapter
and the parity gate. **Operational Risks:** upstream breaking changes; a larger audit surface.

### Alternative C — Dual-era shim: `kit-mcp` keeps legacy `initialize`; add `server/discover`/`_meta` handling, optionally delegating to `rmcp` later

| Dimension | Assessment |
|---|---|
| Advantages | Serves every client generation; incremental; reversible |
| Disadvantages | Two code paths; needs a test matrix per revision |
| Complexity | Medium |
| Cost | Moderate |
| Maintainability | OK if the version logic is isolated in one module |
| Scalability | Same |
| Security considerations | Same as A |
| MCP compatibility | Broadest |
| GitHub Copilot compatibility | Broadest |

**Technical Risks:** subtle state/stateless mix-ups. **Operational Risks:** test matrix growth.

## Skeptical Review (Grill Me)

- **The protocol facts are verified; client behaviour is not.** The revision, the absence of
  `initialize`, `server/discover`, `-32022` and the stdio probe rules were read on
  `modelcontextprotocol.io` on 2026-12-09 (see Problem Statement). What has **not** been observed is
  what any shipped client sends. Do not build the modern path because "clients already speak it"
  (unproven); build it because a server on `2026-07-28` **MUST** implement `server/discover`.
- **Building the modern path now is cheap only if it is a behaviour, not a second protocol stack.**
  `server/discover` + `_meta` version reading + `-32022` is a small addition to `kit-mcp`; a second
  full implementation of the stateless era is not. If the choice turns into "write a second
  transport", that is the signal to take `rmcp` instead.
- **`rmcp` no longer loses on revision coverage (C3 resolved).** The decisive test is therefore not
  "does it speak legacy" but "does it behave like a dual-era server against real clients", i.e. the
  same spike for both candidates. A fair comparison is *`kit-mcp` extended for dual-era* vs *`rmcp`
  with dual-era*, not *`rmcp` modern-only* vs *`kit-mcp`*.
- **The owner overrode the spike's cost-only recommendation, on purpose.** The spike said "keep
  `kit-mcp`" because, for stdio alone, `rmcp` costs 36 more packages and 40% more binary and breaks
  five contract points for no feature the product uses today. Adopting `rmcp` is a bet that
  HTTP/OAuth (Phase 6) will be needed and that re-implementing Streamable HTTP in `kit-mcp` would cost
  more than carrying the dependency. If Phase 6 never starts, this ADR paid the cost for nothing —
  that is why the adapter keeps the seam (a rollback is cheap) and why the `kit-mcp` engine is kept
  until the parity gate passes.
- **"Guarantees OAuth" is half true.** `rmcp` guarantees the HTTP transport and a dual-era protocol
  engine; it does **not** provide the OAuth resource-server side (C6). The roadmap item for it is ours:
  token validation, scopes per tool, protected-resource metadata, DNS-rebinding/`Origin` guard (as
  `chieko-web` already has), fail-closed startup. Whether the MCP authorization spec fits that design
  was **not** read on the primary source for this ADR.
- **Neutralising the divergences is real work, not free.** An adapter that serves `tools/list` and
  `tools/call` from the static table, maps `ToolError` to `isError`, answers unknown tools as text, and
  sets `serverInfo` explicitly — and a golden/`tools-list` snapshot that fails if `$schema` appears.
  Pre-`initialize` behaviour (`-32602`, silent parse error) is accepted, not patched (R5).
- **Binary count (D3 × D6 reconciled 2026-12-10).** Six server binaries plus CLI plus web is eight release artifacts — a lot for one maintainer; whereas `00-iniciar-migracao-rust.md` §3 D6 also mentioned *"um único binário"*. Reconciling both: a multicall binary (`chieko mcp <domain>`) would break R1's identical binary names, while separate binaries preserve ADR-001's per-server boundary and avoid linking web/MCP dependencies into unrelated tools. **Decision:** keep **8 separate domain binaries** (D3) and package them as a **single release bundle via `cargo-dist`** (D6 goal: zero-dependency installation), keeping `chieko mcp <domain>` as an additive future option only if release friction later outweighs R1.
- **Prior art in this repo:** the golden generator needed an in-memory shim because `mcp==2.0.0`
  changed its API — evidence that SDK churn is real on the Python side too, not an `rmcp`-only risk.

## Decision

### Recommended Option

**Alternative B — adopt `rmcp` 3.13 as the MCP protocol engine**, decided by the owner on
2026-12-09 to secure the path to Streamable HTTP and OAuth (R8). Keep the binary topology (one per
server, Python names, 8 binaries total). The dual-era *behaviour* of Alternative C (legacy
`initialize` **and** modern `server/discover`/`_meta`/`-32022`) is retained — `rmcp` provides it
itself (C3, C5).

How, concretely: `rmcp` is introduced **inside `kit-mcp`** as an adapter implementing `ServerHandler`
over the existing static `ToolSpec` table and `ToolHandler` trait. `kit-mcp`'s public API
(`Server::new`, `read_only`, `serve_stdio`, `run_stdio_server`, `assert_tool_budget`,
`validate_tools`) does not change, so the six servers and their tests are untouched (R7). Features:
`rmcp` with `default-features = false`, `server` + `transport-io` now; `transport-streamable-http-server`
added only when Phase 6 starts. Version pinned to the 3.13 line and audited in CI (C7).

**What is not decided here:** the OAuth design (provider, token validation, scopes, metadata) and the
HTTP deployment model. Those are Phase 6 and need their own ADR/amendment to ADR-004; this ADR only
guarantees the transport engine will not have to be replaced to host them (C6 states what `rmcp`
does and does not cover).

### Justification

`rmcp` is the only candidate that carries the HTTP transport and tracks new MCP revisions upstream;
the stdio spike showed it is behaviourally equivalent to `kit-mcp` on every handshake scenario (C5), so
choosing it costs dependency weight and a bounded adapter, not compatibility. Putting it behind the
`kit-mcp` seam keeps the decision **reversible** (R7): if Phase 6 is cancelled or `rmcp` churn hurts,
the old engine is one cargo feature away until it is removed. The cost-only argument for `kit-mcp`
(Grill Me, "the owner overrode…") was weighed and is accepted as the price of the HTTP/OAuth path.

### Migration Path

1. ~~Confirm revisions and negotiation rules on the spec site~~ **Done 2026-12-09** on the primary
   source: current revision `2026-07-28`, `server/discover` mandatory for servers, `-32022`,
   dual-era rules, stdio probe/fallback.
2. ~~Add the missing pieces of R3/R4/R5~~ **Implemented in `kit-mcp` (`39d3f5d`):** `2025-11-25`,
   `server/discover`, per-request `_meta`, `-32022` with `data.supported`; `ttlMs`/`cacheScope`/
   `instructions` in `DiscoverResult` remain unverified/omitted.
3. Add tests: initialize per revision echoes the version; unknown version → newest supported; unknown
   method pre-initialize → `-32601`; `server/discover` shape; stdout cleanliness.
4. **Spike (`fd4c176`, `spikes-report.md`) — done:** local stdio matrix across all 5 revisions + edge
   cases, `kit-mcp` vs `rmcp` 3.13 (C5). The matrix and its assertions live in `crates/spikes`
   (`tests/mcp_matrix_facts.rs`) and become the acceptance suite of step 5.
5. **Adopt `rmcp` behind the seam — done (2026-12-09):**
   1. `rmcp` `3.13` (`default-features = false`, `server`, `transport-io`) added to `kit-mcp` only;
      `scripts/check-kit-independence.sh` passes.
   2. Adapter implemented in `crates/kit/mcp/src/rmcp_engine.rs` (`ToolSpec` + `ToolHandler`,
      `ToolError` → `isError`, unknown tool → plain text without `isError`, `readOnlyHint` from
      `mutating`, read-only mode & tool budget unchanged, explicit `serverInfo`, static schemas without
      `$schema`).
   3. **Parity gate green:** `chieko-spikes` (`mcp_matrix_facts` 4/4, `mcp_spike` 1/1) adapted to R5/R9,
      `crates/parity-tests` (22/22 passed, 1 ignored `FINDING-3a`) against the five rebuilt MCP
      binaries, all six MCP server suites unchanged, `fmt`/`clippy --workspace --all-targets -D warnings`
      green.
   4. ~~Both engines ship behind `rmcp-engine` (default = on; `--no-default-features` keeps `legacy_engine`
      passing 15/15 unit tests + doctest for rollback during the transition window); remove legacy
      engine in a follow-up cleanup.~~ **Done (2026-12-10):** `legacy_engine.rs` and the
      `rmcp-engine` feature flag were removed; `rmcp` 3.13 is now the sole protocol engine behind
      `kit-mcp` (`kit-mcp-cleanup-report.md`, 18 unit tests + doctest).
   5. Dual-era `supportedVersions`/`data.supported` (all 5 revisions) and `ping` are now handled by
      `rmcp` directly.
6. **Verify with real shipped clients (C2):** on 2026-12-10, both `spike-kit` and `spike-rmcp` were
   connected in a real MCP client and succeeded on the `echo` tool (`ping spike-kit` /
   `ping spike-rmcp`; `wipe` intentionally skipped). Per-client wire-header profiling across
   Copilot/Cursor remains optional follow-up validation.
7. **Phase 6 (HTTP + OAuth), trigger defined (2026-12-10) = upon finishing the functional local app:**
   enable `transport-streamable-http-server`, mount `StreamableHttpService` in axum behind our own auth
   layer (C6), add the `Origin`/`Host` guard, fail closed at startup when hosted mode has no real
   provider (R8). Needs its own ADR (and an amendment to ADR-004); read the MCP authorization spec
   on the primary source first.
8. Status moved to `Accepted` on 2026-12-09 upon landing step 5; `MEMORY.md` updated.

### Future Evolution Path

Add HTTP/OAuth per step 7 when Phase 6 starts. Drop legacy revisions only when client telemetry or
release notes show no client still needs them. If `rmcp` churn or its audit surface becomes the
problem, the `kit-mcp` seam allows returning to an in-house engine (Alternative C) without touching
the servers. Revisit the topology if the release overhead of eight binaries becomes the bottleneck.

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
