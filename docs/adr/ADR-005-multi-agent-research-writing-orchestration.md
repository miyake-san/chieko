# ADR-005

Multi-Agent Orchestration for the Research-to-Writing Pipeline

## Status

Proposed

## Context

### Problem Statement

The vision calls for "deep research," "technical article generation," and "multi-agent workflows."
The two mandated reference materials disagree sharply on how much agent machinery that requires.
The workshop reference keeps it deliberately simple — a tool-use single agent per MCP server plus an
evaluator-optimizer loop for writing — and states its own field lesson plainly: a 12-agent design was
planned and one agent shipped, and it worked better. HyperResearch, at the opposite extreme, runs a
fixed pipeline with a dozen-plus specialized subagent roles for its deepest tiers, but even it
auto-routes simple queries to a short fast path rather than always running the maximal pipeline. We
must decide Chieko's default orchestration model for turning "research a topic" into "a finished
technical article/report."

### Architectural Context

Consumes ADR-002 (vault/memory) and ADR-003 (graph) as data sources, and is exposed through
ADR-001/ADR-004's MCP servers and transports. This ADR governs the `research-engine` and
`article-generator` packages' internal control flow.

### Requirements

- **R1.** Support the end-to-end pipeline implied by the vision: research → knowledge accumulation →
  article/report generation, callable by any MCP client.
- **R2.** Enforce quality gates on generated content: citation/source grounding traceable to vault
  sources, and an evaluator-optimizer style review/edit loop for writing quality.
- **R3.** Must not assume a single fixed heavy pipeline for every request — cheap/simple requests
  should not pay dissertation-scale cost.
- **R4.** Must be resumable/observable for long-running research, since deep research can take
  significant wall-clock time.
- **R5.** Must be explainable/debuggable by a human maintainer — avoid black-box agent swarms that
  are hard to reason about or test.
- **R6.** Should reuse the same MCP tool primitives (knowledge search, vault write, citation
  tracking) rather than duplicating research logic per feature.

### Constraints

- **C1.** Small-team/solo-maintainer bandwidth — cannot build and maintain a dozen bespoke subagent
  roles on day one.
- **C2.** LLM/agent orchestration frameworks change quickly; core pipeline logic should not be
  hard-locked to a specific SDK's abstractions if avoidable.
- **C3.** Must work as MCP tools/prompts (ADR-004) — orchestration must be invokable by an external
  harness (Copilot/Claude/Cursor), not just an internal CLI script.

## Alternatives Considered

### Alternative A — Deterministic, code-defined, tiered workflow graph

A small, fixed set of LLM-call "steps" (search → synthesize → cite-check → draft → review-edit loop
→ publish) defined as an explicit workflow graph (a lightweight library such as LangGraph, or a
hand-rolled step-function pattern), tiered by request classification (light/full), exposed as MCP
tools plus a guided MCP prompt per workflow.

| Dimension | Assessment |
|---|---|
| Advantages | Directly satisfies R5 — a deterministic graph of steps is the most debuggable/testable option, each step a plain, unit-testable function; tiering (R3) fits naturally by routing to a shorter graph for simple requests; resumability (R4) is straightforward since state transitions between explicit steps can be checkpointed; no "agent decides everything" black box, so behavior regressions are easy to bisect; reuses MCP tools as the graph's node implementations (R6), keeping business logic in packages rather than duplicated per pipeline |
| Disadvantages | Less flexible than a fully autonomous agent for genuinely novel/unplanned research paths a fixed graph was not designed for; designing good tiering/routing logic (light vs. full) is itself nontrivial and needs its own evaluation; more upfront design work than "give an agent tools and a system prompt" |
| Complexity | Medium — a workflow library adds a dependency and a learning curve, but bounds complexity better than ad hoc agent loops as the pipeline grows |
| Cost | LLM API cost scales with tier; tiering gives the clearest cost lever of the three options |
| Maintainability | High — explicit steps are easiest to onboard contributors to and easiest to test (unit test per step, integration test per graph) |
| Scalability | Good — steps can be parallelized explicitly where safe (e.g., multiple search fetches), without needing a generic multi-agent scheduler |
| Security considerations | Each step has a narrow, known tool surface (e.g., the "search" step only has search tools), easier to scope/sandbox than a general-purpose agent with every tool available at every step |
| MCP compatibility | Excellent — steps map naturally onto MCP tools, and the whole workflow maps onto an MCP prompt, exactly the pattern the reference workshop already validates |
| GitHub Copilot compatibility | Excellent — Copilot's agent mode can call the exposed tools/prompt directly; the deterministic graph behaves the same regardless of which harness invoked it |

**Technical Risks:** The workflow graph's steps reusing MCP tools means the graph and the MCP
servers must version together; a breaking tool-schema change can break the graph silently unless
contract-tested.

**Operational Risks:** A shallow tiering heuristic could misroute requests and blow past a cost
budget if not paired with an explicit spend cap.

### Alternative B — Single tool-using agent with a curated toolset

One LLM loop per request (a research agent or a writer agent) decides which of a small set of tools
(search vault, fetch source, save note, evaluate draft) to call and when, with no explicit graph —
closely matching the workshop's own stated preference.

| Dimension | Assessment |
|---|---|
| Advantages | Directly matches the explicit lesson from the mandated reference workshop's real production experience (a 12-agent design failed, single-agent-with-tools won); simplest mental model — one system prompt plus one toolset per agent role; most flexible for requests that do not fit a rigid step sequence; least code to build/maintain initially (no workflow-graph dependency) |
| Disadvantages | Weaker resumability by default — a single long agent loop does not naturally checkpoint between "steps" unless deliberately engineered with its own state-saving tool calls; weaker guarantee of quality gates (R2) — nothing forces a citation-check or review-edit loop to actually happen unless the agent "decides" to call those tools, versus a graph where those steps are mandatory; harder to reason about/test as a black box; tiering (R3) becomes an implicit, prompt-driven judgment call rather than an explicit, testable routing decision |
| Complexity | Low to start; hidden complexity resurfaces later in the prompt engineering/evals needed to make behavior reliable |
| Cost | Harder to bound/predict than Alternative A's tiered graph, since the agent's own tool-call count is not structurally capped |
| Maintainability | Medium — fewer moving parts, but behavior lives largely in prompt text rather than testable code |
| Scalability | Medium — works well up to the tool-count ceiling established in ADR-001; beyond that, the same "context rot" failure mode reappears inside a single agent, not just across MCP servers |
| Security considerations | A single agent with the full toolset for its domain has a wider blast radius per turn than Alternative A's per-step scoping |
| MCP compatibility | Good — this is exactly the "tool-use agent" pattern MCP was designed for |
| GitHub Copilot compatibility | Good — Copilot's own agent mode is itself a tool-using agent, so this composes naturally, though it becomes "an agent driving an agent" unless Chieko's agent loop is exposed as fine-grained tools instead of one opaque "do research" tool |

**Technical Risks:** Reliability depends heavily on prompt engineering rather than testable code
paths, which the reference workshop's own "harness engineering" thesis names as the real, ongoing
work.

**Operational Risks:** Nothing structurally prevents an ungated, low-quality result from being
returned, since quality-gate steps are optional tool calls rather than mandatory pipeline stages.

### Alternative C — Full autonomous multi-agent framework

A framework-managed "crew" of specialized roles (researcher, fact-checker, writer, editor, critic)
coordinating via a message bus/orchestrator (e.g., CrewAI/AutoGen-style), closer to HyperResearch's
mature subagent roster.

| Dimension | Assessment |
|---|---|
| Advantages | Highest ceiling for sophistication — mirrors the most advanced reference implementation (HyperResearch) at its deepest tiers: adversarial critics, independent fact-checkers, patch-only editors, cite-checkers; specialized roles can each get narrowly-scoped tools/prompts, good for R2's quality gates if roles include dedicated critic/cite-checker agents; the most impressive ceiling for output quality on hard, open-ended research tasks |
| Disadvantages | This is precisely the failure pattern the mandated workshop reference explicitly warns against adopting prematurely; highest complexity and cost of the three, both in engineering effort and LLM spend; adopting a specific multi-agent framework is itself a vendor/ecosystem lock-in risk — these frameworks have their own abstractions, release cadence, and breaking changes to track; hardest to debug (message-passing between autonomous agents is the least testable pattern) and hardest to make resumable/observable without significant extra engineering; requires the most mature evaluation infrastructure (LLM-as-judge, golden sets) to trust at all — an investment HyperResearch has made and this project has not yet earned |
| Complexity | Very high |
| Cost | Highest — both engineering cost and per-request LLM spend; no natural tiering unless deliberately bolted on, again converging back toward Alternative A's tiering idea on top of more machinery |
| Maintainability | Low relative to team size — a solo/small-team maintainer inheriting HyperResearch-scale subagent orchestration without HyperResearch-scale investment in evals/lint-gates is a realistic recipe for an unreliable, hard-to-change system |
| Scalability | Good in the abstract (this is what scales to the deepest research output), but the operational scalability — can the team actually keep improving it — is poor at current constraints |
| Security considerations | Largest blast radius — many autonomous agents each potentially holding broad tool access; requires the most careful per-role tool scoping and is the hardest of the three to audit |
| MCP compatibility | Workable (the crew can be wrapped behind MCP tools), but the internal framework's compatibility/version churn is a maintenance risk orthogonal to MCP itself |
| GitHub Copilot compatibility | Workable via the same "expose as tools" wrapper as Alternative B, but the internal complexity gains nothing from Copilot's perspective — Copilot just sees a slow, opaque tool call either way |

**Technical Risks:** Framework churn (breaking changes, abandoned projects) in the fast-moving
multi-agent-framework ecosystem is a real, named dependency risk.

**Operational Risks:** Without HyperResearch-scale investment in evaluation and ship-gates, this
alternative is more likely to produce unreliable output than a genuinely superior one.

## Skeptical Review (Grill Me)

The mandated reference workshop's own headline lesson is "don't overengineer, a single agent with
tools won in practice" — Alternative C directly contradicts the one piece of first-party evidence
available in this task's own reference material. Any recommendation for Alternative C must explain
why Chieko's case is different from that documented failure; absent that evidence, defaulting to it
is architecture-by-resume, not architecture-by-requirements. Second: is Alternative A just a more
rigid, less capable version of what a good single agent (Alternative B) would do anyway, at extra
engineering cost? The counter-argument is that R2's quality gates (citation grounding, a mandatory
review-edit loop) are exactly the kind of "must always happen" behavior HyperResearch itself
enforces structurally (tool-locked patchers, hard blocks at a verification gate) rather than
trusting an agent's judgment — so Alternative A's rigidity is a deliberate, evidenced feature, not
just caution. Third: where is the evaluation infrastructure? None of the three alternatives is safe
to ship without some evaluation harness (LLM-as-judge, golden sets, or at minimum a manual quality
checklist) — both reference architectures independently converge on this. Building a pipeline is not
the same as knowing the pipeline produces good output, and this ADR must not be mistaken for a
substitute for that separate, future evaluation-strategy decision. Fourth, cost predictability is
under-specified: Alternative A is credited with "the clearest cost lever," but that is only true if
tiering is implemented well — a shallow heuristic could just as easily misroute and blow past
budget, so an explicit hard spend cap should be treated as a requirement of Alternative A's
implementation, not an assumption. Fifth, the hidden coupling risk named in Alternative A's technical
risk (steps and MCP tools must version together) is real and should be treated as a first-class
testing requirement, not an afterthought.

## Decision

### Recommended Option

**Alternative A** (deterministic, code-defined, tiered workflow graph exposed as MCP tools and a
guided prompt), with Alternative B's philosophy — prefer a single well-scoped tool-using agent over
unnecessary multi-agent sprawl — explicitly adopted *within* each step where a step itself needs LLM
judgment (for example, the "synthesize" step is itself one tool-using LLM call, not a further
sub-swarm). Alternative C's specialized-critic pattern is reserved as an opt-in enhancement to
specific steps (for example, an optional fact-check step) only once evaluation evidence justifies
the added cost.

### Justification

This is the only option that satisfies the hard, structural quality-gate requirement (R2) the
reference material itself proves matters, stays debuggable/testable at the team's actual current
scale (C1), and explicitly follows the one piece of documented, first-party evidence in the task's
own reference set — the workshop's "single agent with tools won" lesson — rather than defaulting to
the more impressive-looking but evidence-contradicted Alternative C.

### Migration Path

1. Implement the "light" tier first: search vault → single-agent synthesize (an Alternative-B-style
   tool-using step) → save report; ship as one MCP tool plus prompt on the research server.
2. Add explicit tiering/classification (even a simple heuristic, such as word/question count of the
   request) routing between "light" and a slightly deeper "full" graph.
3. Add the mandatory citation-grounding check as its own explicit, testable step (not agent-optional)
   before a report/article can be marked complete — the first structural quality gate (R2).
4. Add the writer-agent evaluator-optimizer loop (generate → review → edit × N, the workshop's
   pattern) as the article-generator package's core workflow, reusing the same graph-step pattern.
5. Only after real usage/evals show a specific step's quality is the bottleneck, consider promoting
   that one step to a specialized multi-agent enhancement (Alternative C's pattern), scoped narrowly
   (for example, "add a dedicated adversarial critic step to the writer pipeline"), never as a
   wholesale rewrite to a general multi-agent framework.

### Future Evolution Path

As the step library matures, the workflow graph and its steps become the natural home for
HyperResearch-style enhancements (resumable run manifests, budget caps, ship-gate verification)
without needing a framework migration. A future ADR should revisit orchestration only if/when
evaluation evidence shows a specific, named quality gap that the tiered-graph-of-tool-using-steps
model structurally cannot close.

---

*This ADR follows the [Chieko ADR process](README.md).*
