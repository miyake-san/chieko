# ADR-008

Sans-IO Research Core (Pure State Machine and Recorded Effects)

## Status

Proposed <!-- Partially scaffolded in `crates/kit/fsm`, `crates/research/src/machine.rs`, and `crates/executor`. Must be Accepted before Phase 6 capabilities ship in the first Rust release (D7 = sim). -->

## Context

### Problem Statement

Deep research pipelines mix two fundamentally different kinds of work: deterministic state
management (iteration budgets, query deduplication, citation numbering and verification, retry
counters, failure handling) and non-deterministic external I/O (web search, HTTP fetching, LLM
inference, wall-clock timestamps, classifiers). When the control loop issues I/O directly inside an
imperative `async` function or delegates control flow to an LLM ReAct loop, any mid-run crash loses
progress, subtle budget/citation bugs become hard to unit-test, and runs cannot be replayed
deterministically (verified in `docs/research/validacao-das-pesquisas.md`: LLM providers do not
guarantee deterministic outputs even with fixed seeds, and Anthropic does not offer a deterministic
seed/temperature guarantee).

### Architectural Context

Implements the core of the Rust research engine (`crates/kit/fsm`, `crates/research/src/machine.rs`,
and `crates/executor`), building on ADR-007 (Rust migration). Provides the common deterministic
kernel shared by tool-first MCP harness execution (ADR-009), durable SQLite event logging
(ADR-010), LLM routing/judging (ADR-014), and pure log-projected memory export (ADR-015).

### Requirements

- **R1.** All research state transitions live in a pure reducer
  `reduce(state, event) -> (state, Vec<Effect>)` with zero network/disk I/O, zero wall-clock reads
  (`Utc::now()`), and zero randomness; time enters only as explicit event payload (`Started { at }`).
- **R2.** Every emitted `Effect` carries a deterministic `effect_id` / `task_id` derived from run,
  round, attempt, and key so retries and restarts are idempotent.
- **R3.** Every non-deterministic result (search results, fetched page text, LLM structured output,
  classifier scores) is returned to the reducer as an `Event` and persisted in the event log; replay
  reconstructs state by folding recorded events without re-executing external calls.
- **R4.** The reducer is independent of who executes `Effect::CallLlm` (MCP harness vs. BYOK
  provider vs. replay test).
- **R5.** Citation integrity (`[n]` references against collected sources) and budget limits are
  enforced deterministically inside the reducer, never trusted to free-form LLM text.
- **R6.** Duplicate or out-of-order events are rejected as errors without being appended to the log.

### Constraints

- **C1.** Rust edition 2024, `unsafe` forbidden, `unwrap`/`expect`/`panic` forbidden outside tests
  (`clippy.toml`).
- **C2.** `kit-fsm` must remain generic with zero dependencies on `chieko-*` crates
  (`scripts/check-kit-independence.sh`).
- **C3.** Single maintainer; avoid adopting pre-1.0 orchestration frameworks that impose breaking
  API churn or restrict Rust `async` idioms.

## Alternatives Considered

### Alternative A — Hand-rolled sans-IO reducer (`kit-fsm` + `chieko-research::machine`)

A small, owned `Machine` trait (`reduce`) separated from an `EffectRuntime` that executes effects
and appends resulting events to an `EventStore`.

| Dimension | Assessment |
|---|---|
| Advantages | Pure unit/property testing; bit-for-bit replay; zero framework lock-in; works identically for harness mode (ADR-009) and BYOK; small code footprint |
| Disadvantages | Upfront boilerplate (explicit `State`/`Event`/`Effect` enums); must manually ensure all pending work is reconstructible from state/log |
| Complexity | Medium (explicit state machine) |
| Cost | $0 |
| Maintainability | High — pure functions with exhaustive `match` enforced by the Rust compiler |
| Scalability | Good; reducer is CPU-light in-memory fold; I/O is isolated in the runtime |
| Security considerations | Narrow trust boundary: only `EffectRuntime` touches network/filesystem/secrets |
| MCP compatibility | Fits `research_start`/`research_next`/`research_submit` (ADR-009) cleanly |
| GitHub Copilot compatibility | Works transparently behind MCP tools |

**Technical Risks:** forgetting to model fan-out pending work in `State` (already encountered and
fixed via `ResearchState::outstanding()` because `Run::pending` only retains the last event's
effects).
**Operational Risks:** none beyond maintaining the owned `kit-fsm` crate.

### Alternative B — Model-driven ReAct agent loop (in-house or Strands Agents SDK)

Let the LLM decide tool calls, search queries, and stop conditions inside a standard agent loop
(e.g., `strands-agents` Rust SDK or a custom `while` loop).

| Dimension | Assessment |
|---|---|
| Advantages | Fast to prototype; minimal explicit state modeling |
| Disadvantages | Non-deterministic control flow; impossible to replay without network/LLM mocks; violates ADR-005's bounded/structured pipeline; `strands-agents` Rust SDK is `v0.1.x` developer preview with MSRV `1.96` |
| Complexity | Low initially, high when debugging budget overruns or dropped citations |
| Cost | Higher token waste when loops drift |
| Maintainability | Poor for invariants and regression testing |
| Scalability | Harder to pause/resume cleanly across stdio restarts |
| Security considerations | Prompt-injected web pages can steer the LLM's control flow directly |
| MCP compatibility | Requires BYOK or deprecated MCP Sampling; cannot cleanly suspend for harness mode |
| GitHub Copilot compatibility | Competes with Copilot's own agent loop |

**Technical Risks:** SDK churn (`0.1.x` preview); prompt injection hijacking tool selection.
**Operational Risks:** runaway token spend and non-reproducible bugs.

### Alternative C — Third-party Rust FSM / code-replay orchestration crates (`statig`, `duroxide`, `assay-core`)

Adopt an existing Rust state-machine or orchestration-replay crate as the core execution model.

| Dimension | Assessment |
|---|---|
| Advantages | Ready-made macros/VCR or orchestration primitives |
| Disadvantages | All evaluated candidates are pre-1.0 or preview (`duroxide` `0.2.1` preview); code-replay engines impose restrictions (no `tokio::select!`, `std::time`, or `rand` in orchestration code) that duplicate a pure reducer's guarantees with macro complexity |
| Complexity | Medium–high (learning macro/runtime rules) |
| Cost | $0 |
| Maintainability | Vulnerable to pre-1.0 upstream breaking changes |
| Scalability | Varies by crate |
| Security considerations | Larger dependency tree |
| MCP compatibility | Neutral |
| GitHub Copilot compatibility | Neutral |

**Technical Risks:** upstream abandonment or breaking macro changes before 1.0.
**Operational Risks:** debugging through macro-generated state machines.

## Skeptical Review (Grill Me)

- **State machine boilerplate can slow feature work.** Modeling every round-trip as `State` +
  `Event` + `Effect` takes more code than a linear `async fn`. This pays off only if replay,
  crash recovery, and harness suspension are actually used — which they already are in
  `chieko-mcp-harness` (`research_start`/`next`/`submit`).
- **Replay is only as faithful as what gets logged.** Replay reproduces *recorded* LLM outputs and
  fetched snippets, not fresh reasoning; if an `Effect` result is truncated in the log (e.g.
  `Fetch` text capped at 20k chars in `chieko-executor`), replay sees the truncated string. Document
  truncation boundaries explicitly.
- **Gap between research doc and current scaffold.** `docs/research/ldr-rust-fsm-byok-vs-tool-classificador.md`
  §3.2 describes `Ranking`, `Screening`, and optional local classifiers (`ort`/fastembed-rs, Prompt
  Guard 2 22M); the current `chieko-research::machine` goes `Idle -> Searching -> Fetching ->
  Assessing -> (Searching | Synthesizing) -> Persisting -> Done | Failed` with instantaneous
  `Verifying` and no classifier step yet. Treat classifiers as additive effects later, not a
  prerequisite to stabilize the core loop.
- **No real-LLM end-to-end run yet.** As noted in `MEMORY.md` §2.7, `chieko-mcp-harness` has only
  been tested with simulated responses, not a live agent/LLM.

## Decision

### Recommended Option

**Alternative A — hand-rolled sans-IO reducer (`kit-fsm` + `chieko-research::machine`)** driving an
external `EffectRuntime`.

### Justification

Only A gives deterministic replay, clean suspension for MCP harness mode (ADR-009), immunity to
pre-1.0 framework churn, and strict compiler-enforced invariants without duplicating orchestration
machinery.

### Migration Path

1. Keep `kit-fsm` generic and `chieko-research::machine` pure (`Idle -> Searching -> Fetching ->
   Assessing -> Synthesizing -> Persisting -> Done | Failed`), preserving `ResearchState::outstanding()`.
2. Wire `chieko-executor` with real `Search`, `Fetch` (via `kit-web-fetch`), `Persist` (via
   `chieko-store`), and `Llm` (ADR-009 / ADR-014) adapters, recording every effect outcome via
   `EventStore` (ADR-010).
3. Add property/replay tests verifying that re-folding any recorded run produces identical state
   and `MemoryExport` inputs (ADR-015) with zero external calls.
4. Add an end-to-end smoke test with a real MCP harness/LLM before marking this ADR `Accepted`.

### Future Evolution Path

Revisit toward **C** only if a mature (`>= 1.0`) Rust sans-IO or durable-workflow crate eliminates
significant boilerplate without breaking harness suspension; revisit **B** only for an isolated,
explicitly non-deterministic exploratory sub-runner behind `LlmPort` (per
`strands-agents-avaliacao.md`).

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
