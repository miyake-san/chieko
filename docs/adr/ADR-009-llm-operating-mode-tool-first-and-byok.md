# ADR-009

LLM Operating Mode: Tool-First Harness Delegation Before BYOK

## Status

Proposed <!-- Harness tools scaffolded in `crates/mcp-harness`; BYOK execution via `LlmProvider` (ADR-014) enters the first Rust release per D7 = sim. -->

## Context

### Problem Statement

Chieko's research pipeline needs LLM reasoning (gap assessment, synthesis, report drafting) while
operating as a local-first MCP server platform (ADR-001, ADR-004). Four ways of obtaining LLM
inference exist: (1) delegating inference steps back to the host MCP harness via tools, (2) taking
user-supplied API keys (BYOK) inside Chieko, (3) reusing the user's consumer AI subscription OAuth
tokens inside Chieko, or (4) using MCP Sampling (`sampling/createMessage`). We must choose a
compliant, maintainable primary mode and a compatible secondary path without duplicating the core
research engine.

### Architectural Context

Builds on ADR-001 (multi-server MCP), ADR-004 (stdio-first interoperability), and ADR-008 (sans-IO
FSM where `Effect::CallLlm` suspends execution). Implemented in `crates/mcp-harness` (`research_start`,
`research_next`, `research_submit`) and `crates/executor`; paired with ADR-014 for BYOK adapters.

External compliance and protocol facts verified in `docs/research/validacao-das-pesquisas.md` and
`docs/rust-migration/parallel/adr-review-report.md` (2026-12-09):
- **MCP Sampling deprecated:** SEP-2577 (*Final*, integrated into MCP `2026-07-28`) deprecates
  `sampling/createMessage`; the official alternative is direct LLM API integration by the server.
  MRTR (`InputRequiredResult` in `2026-07-28`) covers elicitation and roots, not LLM completions.
- **Consumer subscription reuse blocked/restricted:** Anthropic forbids third-party apps from
  routing requests under consumer Free/Pro/Max/Ultra subscriptions (third-party access billed as
  paid "extra usage" since 2026-04-04). Google prohibits reusing Antigravity/Gemini CLI OAuth
  tokens outside official runtimes and forbids using the harness as a raw model proxy for an
  external agent loop. OpenAI's *Sign in with ChatGPT* (`chatgpt.tokens.use.direct`) is a limited
  partner trial with shared weekly quota limits and HTTP 429s.

### Requirements

- **R1.** Primary IDE/agent usage works with **zero API keys configured in Chieko**: the host
  harness (Claude Code, Copilot, Cursor) performs reasoning using the user's existing session.
- **R2.** Chieko retains full control over search collection, URL fetching/SSRF guards,
  deduplication, budgets, and deterministic `[n]` citation verification.
- **R3.** Every MCP tool response stays bounded (under 50,000 characters); full source texts live
  in the vault/DB and are referenced by `source_id` or pagination.
- **R4.** Standalone CLI/Web usage (no MCP harness) works via BYOK (`LlmProvider`, ADR-014) over the
  **exact same** `chieko-research::machine` reducer, without a separate research engine.
- **R5.** Zero Terms-of-Service violations: never scrape, store, or proxy consumer subscription OAuth
  tokens, and never use a host harness as a raw model proxy for an autonomous external loop.

### Constraints

- **C1.** Must work over stdio MCP with no dependency on opt-in MCP extensions (Tasks may be used
  as an optional optimization later, never as a requirement).
- **C2.** No paid backend, billing system, or credential proxy operated by Chieko ($0 baseline).
- **C3.** `research_start`, `research_next`, and `research_submit` mutate session state and must
  respect `CHIEKO_READ_ONLY=1` (ADR-013).

## Alternatives Considered

### Alternative A — Tool-first (`research_next`/`research_submit`), plus BYOK over the same FSM

The sans-IO FSM suspends on `Effect::CallLlm`. In harness mode (`chieko-mcp-harness`),
`research_next` returns the structured prompt, schema, and evidence pack, and `research_submit`
feeds the harness's structured answer back into the reducer. In CLI/Web mode, a BYOK executor
resolves `Effect::CallLlm` via `LlmProvider` (ADR-014).

| Dimension | Assessment |
|---|---|
| Advantages | Zero keys for IDE users; zero ToS risk; deterministic citation checks preserved; single research core for both modes |
| Disadvantages | Multi-turn tool round-trips in harness mode; relies on the host agent calling `research_next` -> `research_submit` cleanly |
| Complexity | Medium (already scaffolded in `chieko-mcp-harness`) |
| Cost | $0 (user's existing harness or user's own API key) |
| Maintainability | High — one FSM, two thin `EffectRuntime` drivers |
| Scalability | Good; stdio idle timeout is 30 min and progress notifications refresh it (`ldr-rust-fsm-byok-vs-tool-classificador.md`) |
| Security considerations | Harness mode holds zero LLM secrets; BYOK secrets stay in env/keychain, never in logs or vault files |
| MCP compatibility | Uses only standard `tools/list` and `tools/call` — works across all MCP revisions |
| GitHub Copilot compatibility | Works natively as regular MCP tools |

**Technical Risks:** host LLM emits malformed JSON on `research_submit` (mitigated by strict schema
validation and rejecting stale/invalid submissions without corrupting the log).
**Operational Risks:** UX friction if a harness aborts mid-loop (mitigated by SQLite event log
resumption via `session_id` / `task_id`).

### Alternative B — BYOK-only standalone CLI/Web/MCP

Require users to configure `CHIEKO_LLM_API_KEY` even when running inside Claude Code or Copilot.

| Dimension | Assessment |
|---|---|
| Advantages | Simpler single-shot MCP tool (`run_research(topic)`); no multi-step harness handshake |
| Disadvantages | High onboarding friction (users already paying for Copilot/Claude must also manage separate API keys); duplicates billing for IDE users |
| Complexity | Low–medium |
| Cost | Direct API cost to user on top of IDE subscription |
| Maintainability | Good |
| Scalability | Good |
| Security considerations | Chieko processes API keys on every install |
| MCP compatibility | Simple single tool call, though long calls risk client timeouts without Tasks/progress |
| GitHub Copilot compatibility | Same |

**Technical Risks:** long-running HTTP timeouts on stdio tool calls.
**Operational Risks:** lower adoption by IDE users.

### Alternative C — Consumer subscription reuse / OAuth passthrough (Model A2)

Authenticate users via Claude/Gemini consumer OAuth or host an app-level model subscription.

| Dimension | Assessment |
|---|---|
| Advantages | Seamless single-login UX if permitted |
| Disadvantages | Explicitly prohibited by Anthropic and Google consumer terms; OpenAI SIWC is a limited partner trial with shared weekly 429 limits; app-hosted subscription requires billing/quota backend |
| Complexity | High |
| Cost | Margin risk + billing infrastructure |
| Maintainability | High compliance burden |
| Scalability | Rate-limited per user/app |
| Security considerations | Storing third-party OAuth tokens is high-risk |
| MCP compatibility | N/A |
| GitHub Copilot compatibility | N/A |

**Technical Risks:** sudden HTTP 400/429 blocks or account bans. **Operational Risks:** ToS violation.

### Alternative D — Rely on MCP Sampling (`sampling/createMessage`)

Have Chieko's MCP servers send `sampling/createMessage` requests back to the client.

| Dimension | Assessment |
|---|---|
| Advantages | Single tool call from the agent's perspective |
| Disadvantages | Deprecated by SEP-2577 (`2026-07-28`); never supported in Claude Code (issue #1785); experimental/partial elsewhere |
| Complexity | Low |
| Cost | $0 |
| Maintainability | Dead end — scheduled for removal (~07/2027 per SEP-2596) |
| Scalability | N/A |
| Security considerations | Client controls approval |
| MCP compatibility | Broken in `2026-07-28` direction and major clients |
| GitHub Copilot compatibility | Partial/experimental |

**Technical Risks:** protocol removal breaks the architecture. **Operational Risks:** fails in Claude Code.

## Skeptical Review (Grill Me)

- **Google's "raw model proxy for an outside agent loop" rule deserves care.** In Alternative A, the
  user's agent *drives* Chieko by calling `research_start`/`next`/`submit` to fetch/verify evidence
  and synthesise its own task — Chieko is not running an external autonomous loop that hijacks the
  harness as a dumb completion proxy. Keep the tool descriptions and semantics strictly tool-like
  (evidence retrieval + citation verification), never a generic `ask_llm` relay.
- **Harness UX can feel chatty.** Multi-step `next`/`submit` loops consume extra turns in the host
  agent. This is why BYOK over the same FSM is included in the first Rust release (D7 = `sim`), so
  CLI, Web, and API-key users get single-shot execution without changing the core.
- **Current scaffold status.** Today `chieko-mcp-harness` delegates both `Search` and `CallLlm` to
  the harness and uses `Fetcher` + `VaultPersister` locally (`MEMORY.md` §2.7), and has not yet
  been tested with a live LLM/agent. Real-agent testing is a mandatory gate before accepting this ADR.

## Decision

### Recommended Option

**Alternative A** — tool-first delegation (`research_start`/`research_next`/`research_submit`) in
`chieko-mcp-harness` as the zero-key primary MCP experience, paired with BYOK execution over the
same `chieko-research::machine` FSM via `LlmProvider` (ADR-014) for standalone CLI/Web/server use.
Models C (consumer OAuth) and D (MCP Sampling) are explicitly rejected.

### Justification

It respects provider ToS and MCP `2026-07-28` reality, eliminates API-key friction for IDE users,
preserves deterministic citation/budget enforcement inside Rust, and avoids building two separate
research engines for MCP vs. CLI/Web.

### Migration Path

1. Keep `chieko-mcp-harness` (`research_start`, `research_next`, `research_submit`) backed by
   `SqliteEventStore` (ADR-010) and `VaultPersister`.
2. Enforce the `< 50,000` char bound on tool responses with pagination / `source_id` lookups.
3. Implement `LlmProvider` adapters (ADR-014) and a BYOK `EffectRuntime` driver for `chieko-cli`
   and `chieko-web` (single-shot research without an MCP harness).
4. Run an end-to-end test of `chieko-harness-server` driven by a real agent (Claude Code / Copilot)
   and verify rejected/stale `research_submit` recovery.

### Future Evolution Path

If MCP Tasks (`2026-07-28` extension) gains wide client adoption, expose long-running BYOK runs as
optional MCP Tasks without changing `chieko-research::machine`. Only consider OpenAI *Sign in with
ChatGPT* if Chieko ever ships an approved hosted product.

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
