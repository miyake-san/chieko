# ADR-014

LLM Provider Contract, Deterministic Router, and Rubric Judge

## Status

Proposed <!-- No implementation exists yet; required before the first Rust release per owner decision D7 = sim. -->

## Context

### Problem Statement

For BYOK execution (ADR-009) and automated research evaluation, Chieko needs to call heterogeneous
LLM providers, select models under cost/latency/privacy budgets with deterministic fallbacks, and
evaluate research outputs. Treating "OpenAI-compatible" as a single uniform protocol fails in
practice: Anthropic Messages and Google Gemini Interactions have incompatible payloads, headers,
and streaming events; OpenRouter, NVIDIA NIM, xAI, and local endpoints vary per model in tool
calling, structured output, and audio routes (for example, xAI TTS uses `POST /v1/tts` rather than
`/audio/speech`). Meanwhile, adopting a heavy gateway or adaptive bandit prematurely adds operational
complexity without labeled evaluation data.

### Architectural Context

Implements the BYOK and evaluation boundary behind ADR-008 (`Effect::CallLlm` in the sans-IO FSM)
and ADR-009. Grounded in `docs/research/llm-provider-compatibility-and-voice-roadmap.md`,
`docs/research/llm-router-and-judge-rust.md`, and `docs/research/verificacao-fatos-externos.md`
(2026-12-09).

### Requirements

- **R1.** Internal `serde` domain types (`LlmRequest`, `LlmResponse`, `LlmEvent`, `ModelId`,
  `ProviderId`, `Capabilities`, `RouteDecision`, `JudgeVerdict`) never leak vendor SDK structs across
  crate boundaries.
- **R2.** Capabilities (`tool_calling`, `json_schema_strict`, `stream_reasoning`, `embeddings`,
  etc.) are declared per `(provider, model)` — never inferred from provider name or `/models` alone;
  `unknown` is a valid state.
- **R3.** Stage-1 adapters cover (a) `OpenAiWireAdapter` (OpenAI Responses/Chat, OpenRouter, NIM,
  xAI text, and opt-in custom endpoints) and (b) `GeminiAdapter` (`POST /v1beta/interactions` +
  Generate Content), followed by (c) `AnthropicAdapter` (`/v1/messages` with `x-api-key`,
  `anthropic-version`, and `output_config.format` requiring `additionalProperties: false`).
- **R4.** `RoutePolicy` is a pure function over `RouteContext` returning a typed, auditable
  `RouteDecision` + `RouteTrace` (policy version, candidates, reason, estimated cost/latency),
  enforcing hard privacy rules ("local-only never routes to cloud") and bounded fallback/cooldown
  (`backon`, never `backoff` per `validacao-das-pesquisas.md`).
- **R5.** Quality evaluation combines programmatic checks (citations, URLs, JSON Schema, limits)
  with a pointwise `RubricJudge` emitting structured `JudgeVerdict` records; the judge **never**
  mutates research state directly or overrides programmatic invariants.
- **R6.** Zero secret leakage in logs, `RouteTrace`, or `EventStore`; non-loopback custom endpoints
  must pass HTTPS and SSRF/allowlist checks (ADR-013).
- **R7.** Voice (`VoiceInput`/`VoiceOutput`, local `whisper.cpp`/`sherpa-onnx`, Apple Speech, or
  cloud voice) is **out of scope** for the initial Rust release and gated behind separate license
  audits (`piper1-gpl` is GPL-3.0-or-later and voice models carry separate licenses).

### Constraints

- **C1.** Single HTTP stack: `reqwest` + Tokio + custom incremental SSE parser (do not assume event
  names); WebSocket only for adapters that need it later.
- **C2.** Zero live network calls in CI: every adapter and schema combination must be verified with
  recorded wire fixtures against a local mock server.
- **C3.** Exclude non-commercial classifiers (Bespoke Nimble v3/v4 is CC-BY-NC-4.0); defer
  adaptive bandits and pairwise Elo/BT until offline labeled human calibration exists.

## Alternatives Considered

### Alternative A — Owned `LlmProvider` port (`reqwest`/Tokio) + pure `RoutePolicy` + phased pointwise `RubricJudge`

Small `kit-llm` / `kit-router` layer owning wire adapters, deterministic rule/budget routing, and
structured rubric grading, leaving semantic routing and offline pairwise/bandit behind explicit gates.

| Dimension | Assessment |
|---|---|
| Advantages | Single binary, $0 infra, pure unit/property-testable routing, full control over capability probing, aligned with LiteLLM's `litellm-router-core` pure-core/host split |
| Disadvantages | We maintain 3 wire adapters (`OpenAI`, `Gemini`, `Anthropic`) and SSE parsers ourselves |
| Complexity | Medium (cleanly phased: contract -> 2 adapters + rule router -> Anthropic -> rubric judge) |
| Cost | $0 infra |
| Maintainability | High — small DTOs, capability tables, fixture tests |
| Scalability | Good for single-node and concurrent Tokio tasks with bounded semaphores |
| Security considerations | Direct control over secret redaction, `Retry-After`, and SSRF allowlists |
| MCP compatibility | Drives `Effect::CallLlm` in CLI/Web without breaking harness mode |
| GitHub Copilot compatibility | N/A (BYOK path) |

**Technical Risks:** upstream provider wire changes (mitigated by preserving unknown JSON fields in
`extra: Map<String, Value>` where secret-safe, and fixture tests per capability).
**Operational Risks:** rate-limit storms without bounded cooldowns (mitigated by property tests for
bounded fallback termination).

### Alternative B — External LLM gateway (LiteLLM proxy or TensorZero) as mandatory dependency

Require running LiteLLM or TensorZero as a separate gateway process for routing, fallbacks, and
experimentation.

| Dimension | Assessment |
|---|---|
| Advantages | Ready-made multi-provider normalization, Track-and-Stop bandits (TensorZero), cooldowns |
| Disadvantages | Breaks single-binary / zero-daemon local-first goal (LiteLLM adds Python; TensorZero adds a gateway + ClickHouse/DB); overkill for Phase 1 |
| Complexity | High operational setup for laptop users |
| Cost | Extra local memory/storage and ops |
| Maintainability | External upgrade cycles |
| Scalability | High |
| Security considerations | Extra local network hop and key store |
| MCP compatibility | Neutral |
| GitHub Copilot compatibility | Neutral |

**Technical Risks:** impedance mismatch with Chieko's sans-IO `EventStore` trace.
**Operational Risks:** poor local-first UX.

### Alternative C — Adopt an all-in-one Rust LLM/agent crate (`rig` / `rig-evals` or `async-openai` only)

Build core domain types around `rig`/`rig-evals` or `async-openai`.

| Dimension | Assessment |
|---|---|
| Advantages | Faster initial client scaffolding |
| Disadvantages | `async-openai` covers only OpenAI wire (forces unnatural translation for Gemini Interactions and Anthropic Messages); `rig` imposes its own agent/evaluator abstractions over Chieko's sans-IO FSM |
| Complexity | Low initially, high when working around non-OpenAI native features |
| Cost | $0 |
| Maintainability | Coupled to external crate breaking changes |
| Scalability | Same |
| Security considerations | Dependency surface |
| MCP compatibility | Neutral |
| GitHub Copilot compatibility | Neutral |

**Technical Risks:** leaky vendor types if SDK structs enter `chieko-core`.
**Operational Risks:** rewrites when upstream agent APIs shift.

### Alternative D — Semantic classifier + adaptive bandit router from day one

| Dimension | Assessment |
|---|---|
| Advantages | Automatic cheap-first promotion and adaptive exploration |
| Disadvantages | No labeled Chieko dataset or confusion matrix yet; bandits with delayed feedback risk runaway spend; Nimble v3/v4 disqualified by non-commercial license; Laya benchmark unverified |
| Complexity | High |
| Cost | High dev/calibration time before any real traffic |
| Maintainability | Hard to debug non-stationary routing |
| Scalability | Same |
| Security considerations | Untrusted input routed into classifier unless sandboxed |
| MCP compatibility | Neutral |
| GitHub Copilot compatibility | Neutral |

**Technical Risks:** misrouting without baseline calibration. **Operational Risks:** unpredictable cost.

## Skeptical Review (Grill Me)

- **"OpenAI-compatible" is not a specification.** NIM, OpenRouter, xAI, and local servers frequently
  drop strict JSON schema flags, leak XML/text around tool arguments, or reject unfamiliar fields
  with `400`. Never enable `tool_calling` or `json_schema_strict` for a model unless a fixture test
  or explicit user config declares it.
- **Keep `RoutePolicy` and `RubricJudge` strictly subordinate to `ResearchMachine`.** Neither the
  router nor the judge may choose FSM state transitions or emit raw text that bypasses JSON Schema
  validation (invalid judge JSON must error explicitly, never silently become a score).
- **Judge bias is documented across literature** (position, verbosity, self-preference). Pointwise
  rubrics calibrated against a small human-annotated corpus come first; pairwise comparison stays
  offline with A/B order permutation; bandits stay off until volume, delayed feedback, and a daily
  cost kill-switch exist.
- **Verification caveat:** provider facts for Gemini Interactions, Anthropic `output_config.format`,
  OpenRouter, NIM, xAI `/v1/tts`, LiteLLM `litellm-router-core`, TensorZero, and vLLM Semantic Router
  were confirmed via web-search summaries citing official docs in `verificacao-fatos-externos.md`
  (primary pages not opened); verify wire payloads directly against live API docs when writing each
  adapter's golden fixtures.

## Decision

### Recommended Option

**Alternative A** — owned `LlmProvider` port (`reqwest` + Tokio + SSE), pure `RoutePolicy`, and
phased hybrid evaluation (programmatic checks + structured pointwise `RubricJudge`). Voice remains
deferred out of the initial Rust release.

### Justification

It preserves single-binary local-first execution, models native Gemini/Anthropic contracts honestly
without forcing them through OpenAI-only types, keeps routing pure and property-testable, and avoids
premature gateway or bandit complexity.

### Migration Path

1. Define `kit-llm` domain types (`LlmRequest`, `LlmResponse`, `LlmEvent`, `Capabilities`) and
   `kit-router` pure types (`RouteContext`, `RouteDecision`, `RouteTrace`, `JudgeVerdict`) with
   golden serialization tests.
2. Implement `OpenAiWireAdapter` + `GeminiAdapter` and wire-fixture tests (no live network in CI);
   add `AnthropicAdapter` next.
3. Implement `RoutePolicy` v1 (rule/priority, local-privacy invariant, budget caps, `backon` retries,
   cooldown, bounded fallback) with property tests ("never exceeds budget", "local-only never routes
   to cloud", "fallback terminates").
4. Implement programmatic checks + pointwise `RubricJudge` with strict JSON Schema validation and a
   small human-calibrated test set.
5. Connect `LlmProvider` + `RoutePolicy` to `chieko-executor` for standalone BYOK runs.

### Future Evolution Path

Revisit toward **D** (semantic classifier via `ort`/WASM plugin + cheap-first cascade, then
offline pairwise A/B, then gated bandit) only after the Chieko evaluation corpus has human-labeled
calibration and a hard daily cost kill-switch; revisit toward **B** only if Chieko evolves into a
shared multi-tenant team gateway. Add voice (`VoiceInput`/`VoiceOutput`) under a dedicated ADR after
model-by-model license audits.

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
