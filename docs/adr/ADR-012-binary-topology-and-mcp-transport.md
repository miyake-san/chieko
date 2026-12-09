# ADR-012

Binary Topology and MCP Transport Implementation (`kit-mcp` vs `rmcp`)

## Status

Proposed <!-- Refines ADR-001/ADR-004 for the Rust port. -->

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
- **R5.** Unknown methods before `initialize` get JSON-RPC `-32601`; the process never exits on them.
  *(This is what makes the spec's stdio probe fall back on a legacy server; the spec only guarantees
  that the error is non-modern, so do not treat `-32601` as a contract with clients.)*
- **R6.** Tool count per server ≤ 20, enforced in CI; read-only mode refuses mutating tools at call time.
- **R7.** No logic lives in handlers beyond argument parsing; servers are `lib.rs` + a thin `main.rs`.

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
| Advantages | Tracks the spec: `KNOWN_VERSIONS` covers all five revisions, dual-era included |
| Disadvantages | Larger dependency tree; API churn between majors; `kit-mcp` call sites must migrate |
| Complexity | Medium (macros, transport features: `server` + `transport-io`) |
| Cost | Migration of `kit-mcp` call sites |
| Maintainability | Better long term |
| Scalability | Same |
| Security considerations | Third-party code on the trust boundary; pin and audit |
| MCP compatibility | Best for new revisions; unknown for legacy ones |
| GitHub Copilot compatibility | Depends on revision support |

**Technical Risks:** moving the seam to `rmcp` changes error shapes and transport framing; legacy
clients are covered per C3 (verified). **Operational Risks:** upstream breaking changes.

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
- **Binary count.** Six server binaries plus CLI plus web is eight release artifacts — a lot for one
  maintainer; a single binary with subcommands would be simpler and aligns with one reading of the
  owner's D6 answer (*"um único binário"* in `00-iniciar-migracao-rust.md` §3), whereas D3 in §5
  still says `sim` for one binary per server. Note that a single multicall binary (e.g.
  `chieko mcp <domain>` / `chieko web`) still satisfies ADR-001's process-per-server isolation when
  invoked as separate subprocesses by MCP clients, while breaking R1's identical binary names.
  Keep separate binaries for now unless the owner explicitly chooses multicall consolidation over R1;
  reconsider if release friction hurts (cargo-dist can bundle them).
- **Prior art in this repo:** the golden generator needed an in-memory shim because `mcp==2.0.0`
  changed its API — evidence that SDK churn is real on the Python side too, not an `rmcp`-only risk.

## Decision

### Recommended Option

**Alternative C now, with Alternative B decided by spike.** Keep the binary topology (one per server,
Python names, 8 binaries total). C is a **behaviour** choice — dual-era: legacy `initialize` *and*
modern `server/discover`/`_meta`/`-32022` — not necessarily a bespoke-code choice: `rmcp` 3.13
implements dual-era itself, so C can be delivered by extending `kit-mcp` or by swapping the transport
behind the existing seam. Implement R3 and R5 immediately (R3 needs `2025-11-25` added to
`SUPPORTED_PROTOCOLS`); run the spike and adopt `rmcp` if it behaves as a dual-era server with real
clients and its dependency footprint is acceptable.

### Justification

It keeps a working, tested transport and protects legacy-era clients while the build-vs-buy choice
is settled on the one unknown that remains (client behaviour, C2). Revision coverage — the earlier
blocker for `rmcp` — is settled in its favour (C3), so the decision is no longer "does the SDK work"
but "do we want the dependency": the seam makes that reversible in both directions.

### Migration Path

1. ~~Confirm revisions and negotiation rules on the spec site~~ **Done 2026-12-09** on the primary
   source: current revision `2026-07-28`, `server/discover` mandatory for servers, `-32022`,
   dual-era rules, stdio probe/fallback.
2. ~~Add the missing pieces of R3/R4/R5~~ **Implemented in `kit-mcp` (`39d3f5d`):** `2025-11-25`,
   `server/discover`, per-request `_meta`, `-32022` with `data.supported`; `ttlMs`/`cacheScope`/
   `instructions` in `DiscoverResult` remain unverified/omitted.
3. Add tests: initialize per revision echoes the version; unknown version → newest supported; unknown
   method pre-initialize → `-32601`; `server/discover` shape; stdout cleanliness.
4. **Spike (`fd4c176`, `spikes-report.md`):** local stdio matrix across all 5 revisions + edge
   cases between `kit-mcp` and `rmcp` 3.13 completed (recommends keeping `kit-mcp`, 40 vs 76 crates in
   normal tree, and reviewing `supportedVersions` / pre-`initialize` `tools/list`). **Remaining:**
   run each server through real shipped clients (Claude Desktop/Code, Copilot, Cursor) following
   `docs/rust-migration/passo-a-passo-verificacao-spikes.md` and record their `protocolVersion` /
   probe behaviour.
5. Decide A/B/C; record the outcome here and in `MEMORY.md`.

### Future Evolution Path

Move to **B** when the spike shows `rmcp` behaves as a dual-era server with the clients we care about
and its dependency footprint is acceptable (C3 already shows it covers every revision). Drop legacy
revisions only when client telemetry or release notes show no client still needs them. Revisit the
topology if the release overhead of eight binaries becomes the bottleneck.

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
