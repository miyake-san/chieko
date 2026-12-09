# ADR-007

Rewrite the Chieko Platform in Rust (Incremental, Strangler-Style)

## Status

Accepted <!-- Accepted 2026-12-09 after owner confirmed D1 (strangler), D2 (same repo, crates/), D6 (motivation), and D7 (Phase 6 in first release) in docs/rust-migration/00-iniciar-migracao-rust.md. Amends ADR-001 R4/C4. -->

## Context

### Problem Statement

The owner has decided to move Chieko from Python 3.13/`uv` to Rust. ADR-001 R4 and C4 previously
required keeping Python 3.13+/`uv`, so this ADR formally amends them to resolve the process gap
(ADR-000) and record *how* the move happens, what it must preserve, and which evidence would make us
revisit it.

**Owner motivation (D6, recorded 2026-12-09 in `docs/rust-migration/00-iniciar-migracao-rust.md`):**
1. **Single binary** (*"um único binário"* — see the topology note in Grill Me and ADR-012 regarding
   reconciliation with D3's per-server binaries).
2. **Minimal failures via Rust's compiler strictness** (*"mínimo de falhas devido à rigidez com
   que o Rust lida com o compilador"*).
3. **Ecosystem gap**: no existing deep research OS/tool found in Rust (*"não achei nenhum deep
   research em Rust"*).

*(Numeric success criteria — e.g. startup latency or binary size targets — were not specified by
the owner and remain optional.)*

### Architectural Context

Builds on ADR-001 (multi-server topology, tool budget), ADR-002 (Markdown vault + SQLite as the
data contract) and ADR-004 (stdio MCP). Siblings written together with this one: ADR-011
(storage contract), ADR-012 (binary topology and MCP transport), ADR-013 (secure-by-default).
State on 2026-12-09 (see `MEMORY.md`): Python code moved to `.legacy-python/`; a 19-crate Cargo
workspace exists (six `kit-*` + thirteen domain/test crates, 8 binaries); a golden corpus generated
by actually running the legacy code (`mcp==2.0.0`, Python 3.13.15, 17 cases / 37 files,
`tests/golden/MANIFEST.json`) is the parity oracle. The two format findings it raised are closed as
accepted contract decisions (**FMT-1** frontmatter quoting/`\n`, **FMT-2** extra `sources` fields)
and are enforced by semantic-equivalence assertions in `crates/parity-tests`.

### Requirements

- **R1.** Preserve the data contract: vault `.md` files + `chieko.db` DDL (ADR-002) stay readable by
  both implementations during the migration (semantic equivalence, ADR-011).
- **R2.** Preserve the multi-server topology and the ≤ 20 tools-per-server budget (ADR-001).
- **R3.** stdio MCP must work in Claude Desktop/Claude Code, Copilot and Cursor (ADR-004).
- **R4.** Migration is incremental and reversible per server (the harness config selects the binary).
- **R5.** Zero paid infrastructure; MIT; local-first.
- **R6.** The 🔒 security defects found in the Python code are fixed in Rust and listed in
  `docs/rust-migration/CHANGELOG-vs-python.md`; they are not ported bug-for-bug.
- **R7.** Python is deleted only after explicit exit criteria (see Decision) are met.

### Constraints

- **C1.** Single maintainer; two codebases may coexist only for a short, bounded period.
- **C2.** Behaviour claims about the old code must come from the golden corpus, not from reading it.
- **C3.** Per owner decision **D7 = `sim`** (`00-iniciar-migracao-rust.md` §5, 2026-12-09),
  Phase 6 capabilities (FSM, event log, LLM adapter/router, exportable memory from
  `docs/research/`) are **in scope for the first Rust release**, alongside parity (Phases 1–5).
  To prevent scope bleed, parity crates and Phase 6 crates remain separate and each Phase 6
  capability must be backed by its own accepted ADR (`ADR-008..010`, `014`, `015`) before shipping.
- **C4.** Toolchain is `rustc 1.100.1` / `cargo 1.100.1`, edition 2024; MSRV has not been validated.

## Alternatives Considered

### Alternative A — Big-bang rewrite

Freeze Python, rewrite everything in Rust, switch once.

| Dimension | Assessment |
|---|---|
| Advantages | One cutover; no dual maintenance; clean design |
| Disadvantages | No working system for weeks; parity bugs found late; hard to roll back |
| Complexity | Medium to write, high to validate |
| Cost | Highest schedule risk for a single maintainer |
| Maintainability | Best at the end, worst during |
| Scalability | Neutral |
| Security considerations | Known 🔒 defects stay live in shipped Python until the cutover |
| MCP compatibility | Untested until the end |
| GitHub Copilot compatibility | Untested until the end |

**Technical Risks:** silent contract drift (YAML/frontmatter, FTS5 behaviour).
**Operational Risks:** users keep running vulnerable servers for the whole rewrite.

### Alternative B — Incremental rewrite (strangler) in the same repo

Cargo workspace beside the Python tree; port by crate/server in phases (core+store → fetch+research →
MCP servers → CLI/web); cut over one MCP server at a time; Python kept read-only as the oracle in
`.legacy-python/`.

| Dimension | Assessment |
|---|---|
| Advantages | Always a working system; per-server rollback; golden corpus gives early feedback |
| Disadvantages | Dual CI and dual config for a while; risk of dragging on |
| Complexity | Medium; needs cross-read tests (Rust reads Python output and vice versa) |
| Cost | Moderate, spread out |
| Maintainability | Good if the cutover date is enforced |
| Scalability | Neutral |
| Security considerations | 🔒 fixes land per server as each is ported |
| MCP compatibility | Verified per server against real clients |
| GitHub Copilot compatibility | Verified per server |

**Technical Risks:** SQLite lock contention if both implementations write one DB (mitigated: WAL +
`busy_timeout`, cut over per server, `reindex` as safety net).
**Operational Risks:** scope creep ("while we're at it"); mitigated by C3.

### Alternative C — Keep Python and harden it

Fix the 🔒 defects, add `reindex`, package with `uv tool`/PyInstaller.

| Dimension | Assessment |
|---|---|
| Advantages | Cheapest; the honest baseline the Rust gain must be measured against |
| Disadvantages | Does not deliver the owner's decision to move to Rust; Python runtime still required |
| Complexity | Low |
| Cost | Lowest |
| Maintainability | Unchanged |
| Scalability | I/O-bound workload; Python is adequate |
| Security considerations | Fixable in Python too (`safe_join`, bind 127.0.0.1) |
| MCP compatibility | Existing |
| GitHub Copilot compatibility | Existing |

**Technical Risks:** `mcp 2.0.0` API drift (the golden generator needed an in-memory shim because the
SDK no longer exposes what the old code used).
**Operational Risks:** none new; but contradicts the owner's direction.

### Alternative D — Rust core with a Python shell (PyO3/maturin)

Port `store`/frontmatter to Rust, keep Python MCP servers and CLI.

| Dimension | Assessment |
|---|---|
| Advantages | Keeps the Python MCP ecosystem; smaller Rust surface |
| Disadvantages | Permanent two-language build; wheels per platform; no single binary |
| Complexity | High (FFI, packaging) |
| Cost | Ongoing |
| Maintainability | Poor for one maintainer |
| Scalability | Neutral |
| Security considerations | FFI boundary adds surface; Python-side defects remain |
| MCP compatibility | Via Python SDK |
| GitHub Copilot compatibility | Via Python SDK |

**Technical Risks:** wheel/ABI matrix. **Operational Risks:** two toolchains forever.

## Skeptical Review (Grill Me)

- **The workload is I/O-bound** (SQLite, HTTP fetch, stdio JSON-RPC). A CPU speed-up is not a
  credible driver; the owner's stated motivations (D6) are single-binary distribution, compiler
  strictness to minimize runtime failures, and filling the absence of a deep research platform in
  Rust.
- **Tension between D6 ("single binary") and D3 ("one binary per server").** In
  `00-iniciar-migracao-rust.md`, D6 states *"um único binário"* while D3 stays `sim` for one binary
  per MCP server (8 binaries total in ADR-012). If the intent is "no Python/`uv` runtime per
  binary", D3 and D6 align; if the intent is literally one multicall executable (`chieko` with
  subcommands), ADR-012 must be updated to consolidate the 8 binaries.
- **Alternative C is cheaper and fixes the same 🔒 bugs.** Rust is justified by the owner's
  decision (D6) and static-binary/type-safety goals; do not claim a security advantage that C also
  delivers.
- **"Parity" was previously read, not run.** That changed: the golden corpus ran the Python code and
  already exposed two serialization differences (frontmatter quoting/newline; extra `sources`
  metadata) that reading alone missed. Treat any claim about old behaviour without a golden case as 🔶.
- **Scope creep is the main risk** (risk R6 in `handoff-10`). With D7 = `sim`, the first Rust
  release includes both parity (Phases 1–5) and the new Phase 6 core (FSM, event log, router, OKF
  export), which increases schedule and maintenance pressure on a single maintainer. Keeping parity
  crates decoupled from `kit-fsm`/`executor`/`mcp-harness` and gating Phase 6 behind
  `ADR-008..010`/`014`/`015` is what keeps the release tractable.
- **Dual-writer SQLite.** Python does not use WAL. Never run both writers against one DB; cut over
  per server and verify with the cross-read tests.
- **Recorded failure of a similar shortcut:** the first scaffold chose a hand-rolled MCP transport
  instead of `rmcp`; that is a reversible bet recorded in ADR-012, not a settled fact.

## Decision

### Recommended Option

**Alternative B — incremental (strangler) rewrite in this repository.** Amend ADR-001 R4/C4 (see
the amendment note in ADR-001): the implementation language is Rust; Python lives only in
`.legacy-python/` as a temporary oracle.

### Justification

Only B keeps a working, testable system at every step, lets security fixes ship per server and uses
the golden corpus as an objective gate. A is rejected for risk; D for permanent complexity; C is kept
as the baseline for judging whether the Rust gains were worth it (Future Evolution).

### Migration Path

1. **Phase 0 (largely done):** toolchain confirmed; golden corpus generated from the legacy code;
   `.legacy-python/` frozen; workspace scaffolded; owner decisions D1–D8 recorded (D1=strangler,
   D2=same repo, D6=motivation, D7=Phase 6 in first release, D8=Python hotfix). *Still open:*
   `rmcp` / real-client spike (ADR-012), YAML parser spike (ADR-011), dual CI, and the Python
   hotfix for 🔒 defects (task 0.8, per ADR-013).
2. **Phase 1:** `chieko-core` + `chieko-store` (+ `reindex`). Gate: Rust reads the golden corpus;
   Python reads what Rust writes.
3. **Phase 2:** `kit-web-fetch` + `chieko-research`. Gate: snapshots match golden.
4. **Phase 3:** MCP servers one by one. Gate: `tools/list` snapshot, clean stdout, budget ≤ 20,
   traversal battery, real-client smoke tests.
5. **Phases 4–5:** CLI and web.
6. **Phase 6 (in first Rust release per D7 = `sim`; requires ADR-008..010, 014, 015):** FSM, event
   log, `llm` provider port, router/judge, exportable memory.
7. **Phase 7 — remove `.legacy-python/` only when all hold:** phases 1–5 gates green; golden
   suite passing in Rust CI; client configs point to Rust binaries; the FMT-1/FMT-2 format decisions
   (which replaced the two findings) still enforced by the parity tests; Rust CI is the only CI.
   Then `git rm -r .legacy-python`.

### Future Evolution Path

Revisit toward **C** if: the golden suite cannot be made to pass without changing the data contract,
or maintenance of two trees exceeds the bound set in Phase 7 (suggest: 8 weeks from Phase 1 start —
owner to confirm). Revisit toward **D** if `rmcp`/own MCP transport proves unusable with real clients
while the Python SDK works.

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
