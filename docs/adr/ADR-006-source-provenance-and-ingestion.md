# ADR-006

Source Provenance and Knowledge Ingestion Pipeline

## Status

Proposed

## Context

### Problem Statement

The vision requires "knowledge accumulation," and the mandated reference architectures each name a
piece of this problem explicitly: HyperResearch's "source provenance," and Second Brain's
"self-maintaining knowledge base" (a self-growing wiki plus nightly consolidation). The project's
own draft scope for `research-engine` names "source collection workflow, citation tracking, audit
trail for sources" directly. Beyond *where* data lives (ADR-002) and *how* research is orchestrated
(ADR-005), we must decide the ingestion policy itself: how aggressively sources are captured, when
and how they are validated, and how the vault stays self-maintaining over time without silent
drift or unbounded, unreviewed growth.

### Architectural Context

Sits downstream of ADR-002 (provenance is metadata in that store) and is invoked as steps within
ADR-005's research workflows. Feeds ADR-003's graph (provenance edges) and any future citation
scoring.

### Requirements

- **R1.** Every persisted source/note must carry enough metadata to answer "where did this come
  from, when, and via what chain of suggestion" (provenance breadcrumbs).
- **R2.** The system must detect/handle syndicated or duplicate sources so quantity does not
  masquerade as independent corroboration.
- **R3.** Sources can become invalid after capture (retracted papers, deleted pages, updated docs);
  the vault must support re-validation over time.
- **R4.** Citation tracking from generated content (articles/reports) back to specific vault
  sources/passages, so generated output is auditable and grounded.
- **R5.** The knowledge base should get better/fresher over time with minimal manual curation
  (self-maintaining), rather than accumulating unreviewed cruft forever.
- **R6.** Must not block the research workflow with excessive per-source friction — a research
  workflow fetching dozens of sources in one pass cannot pause for human approval on each one.

### Constraints

- **C1.** Same zero-infrastructure/local-first/small-team constraints as prior ADRs.
- **C2.** No external paid fact-checking/citation APIs required by default (free academic APIs such
  as OpenAlex/Semantic Scholar/arXiv/PubMed are an acceptable optional enhancement; nothing paid is
  mandatory).
- **C3.** Must build on ADR-002's storage (provenance is metadata living in that store) and
  ADR-005's orchestration (ingestion happens as steps within research workflows).

## Alternatives Considered

### Alternative A — Permissive capture with post-hoc scoring

Fetch liberally during research, persist everything with rich metadata (fetch time, `suggested_by`
chain, source type), then run asynchronous/periodic enrichment (citation-authority scoring,
independence clustering, retraction sweeps) rather than gating ingestion itself. Trust is a
derived, evolving score, not a yes/no gate at capture time.

| Dimension | Assessment |
|---|---|
| Advantages | Does not block research velocity (R6) — matches the proven pattern in the mandated reference (HyperResearch ships exactly this model); nothing is thrown away, so later re-scoring can recover value from sources that looked weak at fetch time but are corroborated later; provenance (R1) is naturally rich since every fetch already records its trigger; independence clustering (R2) and retraction sweeps (R3) are well-precedented, concretely designed features |
| Disadvantages | A permissive vault can accumulate low-quality or junk sources that inflate storage and search noise before scoring catches up; asynchronous scoring leaves a window where an agent could cite a source before it is flagged low-quality/retracted; requires building the enrichment jobs (citation-authority lookups, clustering, retraction sweep) as real, tested subsystems, not a "nice to have" |
| Complexity | Medium — an asynchronous enrichment pipeline is new machinery, but each job is independently simple and best-effort |
| Cost | $0 using free academic APIs; scoring jobs are periodic, not always-on infrastructure |
| Maintainability | Good — jobs are independent, testable, and degrade gracefully (if an API is unreachable, scoring is merely stale, not broken) |
| Scalability | Good for the target persona; periodic jobs scale with corpus size in a predictable, batchable way |
| Security considerations | Low incremental risk — enrichment jobs only read public metadata (DOIs, URLs) and call read-only external APIs; must still apply ADR-002's visibility filtering so private/business-scoped notes are never sent to external enrichment APIs by mistake |
| MCP compatibility | Excellent — proven at MCP-adjacent scale already (HyperResearch's tool suite is designed for exactly this kind of agent-driven, high-volume fetch use) |
| GitHub Copilot compatibility | Excellent — Copilot (or any agent) can fetch/save aggressively during a research session without waiting on synchronous validation, keeping the interaction responsive |

**Technical Risks:** Independence-clustering and retraction-sweeps are genuinely hard NLP/data
problems to replicate well; this must be scoped as a real, separately estimated capability, not "just
copy the feature."

**Operational Risks:** Without a paired archival/pruning policy, "nothing is thrown away" quietly
becomes "nothing is ever cleaned up," undermining the "self-maintaining" requirement (R5) in its
pruning direction.

### Alternative B — Gate-at-ingestion (strict curation)

Every candidate source must pass defined criteria (allowed domains/source types, license check,
minimum quality heuristic) *before* it is written to the vault; nothing enters provisionally.

| Dimension | Assessment |
|---|---|
| Advantages | The vault stays clean by construction — no later cleanup/scoring pass is needed since nothing substandard ever gets in; simplest mental model for provenance trust ("if it's in the vault, it already passed the bar"); reduces legal/licensing risk by checking source terms before persisting content |
| Disadvantages | Directly conflicts with R6 — a hard gate on every fetch during a wide research sweep either serializes/slows the pipeline or requires a sophisticated pre-ingestion classifier that is itself a hard, error-prone ML problem, arguably worse than post-hoc scoring since a false negative here means a good source is silently never captured at all (data loss, versus Alternative A's more recoverable noise); no comparably mature reference precedent in the mandated source material — neither HyperResearch nor the workshop repo gates ingestion this strictly; independence/retraction detection (R2/R3) still has to happen at some point, so a "gate once, done" premise is undermined by needing a bolt-on recheck anyway |
| Complexity | High — a reliable pre-ingestion quality/license classifier is a harder engineering problem than post-hoc scoring of already-captured text and metadata |
| Cost | $0 technically, but higher human/engineering cost to build and tune a trustworthy gate than Alternative A's enrichment jobs |
| Maintainability | Medium — a strict gate needs constant tuning as source types evolve, or it becomes too strict (losing good sources) or a rubber stamp (defeating its purpose) |
| Scalability | Poor for a fast, wide-research-sweep workflow (R6); better suited to a slow, curated personal-wiki use case, a narrower slice of the vision than "deep research" |
| Security considerations | Marginally better license/compliance posture if truly enforced, but a false-confidence risk ("it passed the gate, so it must be trustworthy") if the gate's criteria are weak |
| MCP compatibility | Workable but adds latency to every "save source" tool call, a poor interactive experience for an agent mid-research-session |
| GitHub Copilot compatibility | Workable but the same latency/friction concern could stall a Copilot agent-mode research loop waiting on a gate decision per source |

**Technical Risks:** A pre-ingestion quality/license classifier reliable enough to trust is a hard,
open-ended ML problem with a data-loss failure mode (silent false negatives).

**Operational Risks:** Constant retuning burden as source types evolve; a too-strict gate silently
starves the research workflow of sources.

### Alternative C — Human-in-the-loop curation

The agent proposes candidate sources/notes, but nothing is persisted to the vault until a human
explicitly approves them (a review queue) — closer to a personal-wiki/second-brain-with-a-curator
model.

| Dimension | Assessment |
|---|---|
| Advantages | Strongest trust guarantee of the three — a human always reviews before anything is "real"; naturally prevents unreviewed junk from ever entering search results; aligns well with a "your content, your thinking" personal-vault philosophy for the user's own authored notes/ideas specifically |
| Disadvantages | Fundamentally incompatible with R6 and with "deep research" at the scale the vision implies (HyperResearch-scale runs collect far more sources per run than a human can realistically approve one by one); turns Chieko from an autonomous research companion into a review-queue manager, undermining the core "deep research" vision pillar; no precedent for this at scale in either mandated reference for the *research ingestion* use case specifically — more appropriate for the user's own authored content, a different, narrower stream than fetched research sources |
| Complexity | Low to build (a review queue with approve/reject is simple CRUD), but high *process* cost — a human is now a required step in every research loop |
| Cost | $0 engineering-wise, but a real, ongoing human-time cost that scales with usage — the most expensive option in the resource that matters most, undermining the "saves you time" value proposition |
| Maintainability | High from a code perspective, poor from a "does anyone actually keep up with the queue" perspective — a real risk of an ever-growing, ignored backlog |
| Scalability | Poor for research ingestion at any real volume; fine only for a low-volume, high-value stream (the user's own original notes, or a "promote to permanent wiki" step layered on top of Alternative A) |
| Security considerations | Best content-trust guarantee if actually used, but a large unreviewed backlog is its own risk if tools do not distinguish queue-state from vault-state carefully |
| MCP compatibility | Workable as an "approve" tool/resource, but breaks the autonomous research flow other MCP tools assume |
| GitHub Copilot compatibility | Same friction — a Copilot-driven research loop would stall waiting for human approval mid-flow, a poor experience for what should be an agentic capability |

**Technical Risks:** None specific to the mechanism itself (it is simple CRUD), but building UX that
actually gets used regularly is a real, separate product problem.

**Operational Risks:** A neglected review queue is a known, common failure mode of this UX pattern in
general, and would silently starve the vault of new material.

## Skeptical Review (Grill Me)

Alternative A's "nothing is thrown away" ethos sounds appealing but has a real cost: storage growth
and search-quality dilution over time if enrichment/pruning jobs are ever neglected. "Self-maintaining"
(R5) must include an explicit pruning/archival policy (low-score, old, never-cited sources demoted or
archived), or Alternative A quietly becomes "nothing is ever cleaned up," which is not the same
thing as self-maintaining. Second, independence-clustering and retraction-sweeps sound like solved
problems because HyperResearch documents them, but replicating them well is real, nontrivial
engineering — this ADR must not understate that as "just copy the feature," and should scope it as
an explicit, separately estimated capability. Third, the three alternatives are presented as
mutually exclusive, but the strongest real design is likely a hybrid: Alternative A (permissive
capture plus post-hoc scoring) for agent-driven research fetches, with an optional
Alternative-C-style "promote to curated/permanent" human action reserved for the user's own
authored ideas or for elevating a research finding into a self-growing wiki layer — a single policy
should not be forced across fundamentally different content streams (bulk research sources versus
the user's own first-party notes). Fourth, provenance metadata (R1) is only as trustworthy as its
weakest link — if the `suggested_by` chain can be forged or is missing for some ingestion paths (for
example, a manual import script that skips it), a lint/validation check catching disconnected
provenance must be a first-class, enforced check from day one, not an afterthought. Fifth, legal and
licensing risk (raised as an Alternative B advantage) is not actually solved by any of the three
options as described — even Alternative A's permissive capture needs a baseline policy on what
content is acceptable to store or quote (a summary plus link versus full copyrighted text). This ADR
flags that as a genuine, separate gap needing its own lightweight policy regardless of which
ingestion option is chosen, rather than implying Alternative B uniquely solves it (it only
front-loads the same unsolved question).

## Decision

### Recommended Option

**Alternative A** (permissive capture with post-hoc scoring) as the default policy for agent-driven
research ingestion, explicitly layered with (a) a mandatory provenance-lint check from day one and
(b) an explicit archival/pruning policy so "self-maintaining" includes cleanup, not just
accumulation. Alternative C's human-approval pattern is retained narrowly as an optional "promote to
wiki/permanent" action layered on top of Alternative A — not as the ingestion gate itself — reserved
for a future self-growing knowledge-wiki layer and the user's own first-party notes.

### Justification

Requirement R6 (must not block active research) rules out Alternative B and Alternative C as the
default ingestion policy. Alternative A is the only one with real precedent at the scale the
vision's "deep research" pillar implies, and its main weaknesses (unbounded growth, forged or
missing provenance) are addressable with concrete, named guardrails rather than requiring a
fundamentally different, slower policy.

### Migration Path

1. Define the source/note metadata schema on top of ADR-002's store: fetch timestamp, source type,
   `suggested_by` (provenance parent), a license/type flag, and a `quality_score` column (initially a
   simple heuristic).
2. Ship the provenance-lint check (flagging notes with missing/broken `suggested_by` chains) as part
   of the vault's health-check command from day one.
3. Add citation tracking linking generated report/article passages back to specific source notes
   (supports R4; feeds ADR-005's mandatory grounding quality gate).
4. Add periodic (not synchronous) enrichment jobs: independence/duplicate clustering and, where
   applicable, free academic API-based authority scoring, explicitly excluding any note outside the
   content-visibility scope from external calls.
5. Add an archival/pruning policy (age plus low-score plus never-cited → archive, not delete) so
   growth stays bounded, satisfying R5's "self-maintaining" in both the growing and pruning
   directions.
6. Layer an optional "promote to wiki" human-approval action on top (Alternative C's pattern, scoped
   narrowly) once a self-growing knowledge-wiki concept is prioritized.

### Future Evolution Path

The `quality_score`/enrichment pipeline defined here is the natural hook for the knowledge graph's
centrality/PageRank signal (ADR-003) and for the research pipeline's tiering/budget decisions
(ADR-005). A future ADR should revisit ingestion policy if/when Chieko adds team/shared-vault support,
since multiple contributors changes the trust model materially — "suggested by me" and "suggested by
a teammate" may need different default trust levels.

---

*This ADR follows the [Chieko ADR process](README.md).*
