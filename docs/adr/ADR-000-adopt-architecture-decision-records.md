# ADR-000

Adopt Architecture Decision Records with Specification-Driven Development and Grill-Me Review

## Status

Accepted

## Context

### Problem Statement

Chieko is a greenfield, multi-package, multi-agent-ecosystem platform with a single early-stage
maintainer and an open invitation for future contributors (OSS). Architecturally significant
decisions (storage engine, graph engine, MCP topology, orchestration model) will be made
incrementally, often under time pressure, by different contributors — human or AI coding agents —
over time. Without a durable, structured record, decisions and their rejected alternatives are
lost the moment a pull request discussion scrolls away, leading to repeated re-litigation, silent
architecture drift, and un-auditable "why is it built this way" questions. This is especially
risky for a project whose own pitch is *persistent memory* and *knowledge accumulation* — it would
be a poor advertisement for a research-memory platform to have no memory of its own design
decisions.

### Architectural Context

This is the foundational, process-level decision underlying every other ADR in this repository.
It defines the format, workflow, and review discipline that ADR-001 through ADR-006 — and all
future architecturally significant changes — follow.

### Requirements

- **R1.** Every architecturally significant decision (anything hard or costly to reverse: storage
  engines, MCP topology, orchestration model, public tool/API contracts) must be recorded with its
  context, the alternatives considered, and the reasoning — **before** implementation begins
  (Specification-Driven Development: spec precedes code).
- **R2.** Records must be reviewable via the same pull request workflow as code (diffable,
  versioned, attributable) rather than living in an external wiki/ticket system disconnected from
  the code they govern.
- **R3.** Every alternative considered must be subjected to adversarial ("Grill Me") scrutiny —
  assumptions questioned, hidden risks named — before a recommendation is accepted, to counter the
  natural bias toward whichever option the author already favors.
- **R4.** The record format must be lightweight enough that a solo maintainer or a coding agent can
  produce one in the course of normal work, or it will be abandoned under time pressure.
- **R5.** Superseding a decision must itself be traceable (a new ADR that explicitly supersedes an
  old one), not a silent edit of history.

### Constraints

- **C1.** Single maintainer today; the process must not require a committee, a scheduled review
  board, or dedicated tooling/licensing to operate.
- **C2.** Must work with plain Git/GitHub (issues, PRs, markdown) since that is the only
  collaboration substrate guaranteed to exist for an OSS project — no dependency on a specific
  paid ADR tool.
- **C3.** Must remain legible to both human contributors and AI coding agents (Copilot, Claude,
  etc.) reading the repository, since this project explicitly expects AI agents to read and act on
  its own documentation.

## Alternatives Considered

### Alternative A — Lightweight, git-native ADRs (extended Nygard style)

Markdown files in `docs/adr/`, one immutable file per decision, a `Status` field for lifecycle,
mandatory alternatives (A/B/C) with a fixed evaluation grid, a dedicated skeptical-review section,
and superseding handled by a new ADR that references the old one — reviewed through normal pull
requests.

| Dimension | Assessment |
|---|---|
| Advantages | Zero tooling dependency; fully diffable/PR-reviewable (R2); composable with SDD (the Requirements/Constraints sections *are* the spec); low authoring overhead once a template exists (R4); a widely recognized convention, reducing onboarding cost for humans and agents alike |
| Disadvantages | Nothing technical enforces that an ADR is written before code lands — it is a social/process convention unless paired with review discipline; files can go stale if `Status` isn't updated; no built-in cross-referencing beyond the index and grep |
| Complexity | Low |
| Cost | $0 |
| Maintainability | High — a handful of markdown files under normal git history |
| Scalability | Good to hundreds of ADRs over years, given a consistent index and numbering scheme |
| Security considerations | None beyond normal repo access control; must avoid embedding secrets, same as any checked-in file |
| MCP compatibility | Not directly applicable (this is a process decision), but resulting records are trivially readable by any MCP filesystem/knowledge tool |
| GitHub Copilot compatibility | Excellent — plain in-repo markdown is exactly the context Copilot chat, coding agent, and code review can retrieve and reason over natively |

**Technical Risks:** Format drift over time if contributors invent ad hoc structures instead of
following the template.

**Operational Risks:** Process abandonment under deadline pressure if writing an ADR is perceived
as bureaucratic overhead rather than a fast, valuable step.

### Alternative B — Heavyweight formal specification process

A dedicated RFC-style workflow with mandatory multi-reviewer sign-off, a separate documentation
site/tool (wiki or dedicated ADR SaaS), and a formal approval gate before any implementation PR
can be opened.

| Dimension | Assessment |
|---|---|
| Advantages | Strong guarantee of multi-person review, if reviewers exist; a dedicated tool may offer nicer cross-linking, search, and status dashboards than plain markdown |
| Disadvantages | Assumes a reviewer pool this single-maintainer project does not have — a mandatory multi-reviewer gate with one maintainer is either fiction or a bottleneck; introduces a new tool dependency (violates C2), with its own accounts, cost, and lock-in; substantially raises the cost of writing any record (violates R4), creating pressure to skip the process entirely; disconnects the spec from the code it governs |
| Complexity | High |
| Cost | Potentially nonzero tooling cost, and — more importantly — high process/time overhead |
| Maintainability | Poor for a small team; a heavy process with no one to run it decays into ignored ritual or a bottleneck |
| Scalability | Good for a large, multi-team organization; mismatched to this project's current scale |
| Security considerations | A separate external tool is an additional system to secure and to trust with architectural detail |
| MCP compatibility | Poor — decisions living outside the repository are invisible to an MCP filesystem tool scoped to the repo |
| GitHub Copilot compatibility | Poor — a Copilot session scoped to the repository cannot see externally hosted specs unless separately synced/exported |

**Technical Risks:** Tooling migration risk if the chosen SaaS product changes terms, shuts down,
or is later deemed unnecessary.

**Operational Risks:** The process becomes a bottleneck or is silently bypassed, reproducing the
exact undocumented-decision problem this ADR exists to prevent.

### Alternative C — No formal record

Architectural reasoning lives only in PR descriptions, commit messages, and issue comments, on the
assumption that Git history and GitHub search are sufficient memory.

| Dimension | Assessment |
|---|---|
| Advantages | Zero upfront process cost; nothing new to learn or maintain; matches how many small OSS projects operate in their earliest days |
| Disadvantages | Directly contradicts R1/R3 — no structured requirement to consider alternatives or record skeptical review; PR/issue search is a poor substitute for a curated index, scattered and easy to lose behind force-pushes, squash-merges, or locked issues; inconsistent with a project whose entire pitch is persistent memory for its *users* while having none for its own architecture; makes onboarding materially harder |
| Complexity | Lowest of the three |
| Cost | $0 upfront, high hidden cost in repeated re-litigation and onboarding time later |
| Maintainability | Degrades as the project grows past what one person can remember |
| Scalability | Poor — the opposite of scalable institutional memory |
| Security considerations | No dedicated record of security-relevant tradeoffs, so that reasoning is as scattered and unauditable as everything else |
| MCP compatibility | Weak — an agent can grep history, but with far worse signal-to-noise than a curated ADR set |
| GitHub Copilot compatibility | Weak, for the same reason — no single retrievable artifact for "why is it built this way" |

**Technical Risks:** None specific to tooling (there is none), but "no risk register" is itself a
risk.

**Operational Risks:** Silent architecture drift; repeated re-debate of already-settled questions;
inconsistent decisions across similar problems addressed months apart.

## Skeptical Review (Grill Me)

Is Alternative A just process theater that a solo maintainer abandons the first time a deadline
looms — the same failure mode named as Alternative B's core weakness? The mitigating difference is
cost: A's per-decision cost is a markdown file from an existing template (minutes), not a
scheduling/reviewer-coordination problem, so the abandonment risk is real but much smaller in
degree, not absent. This ADR set itself is the only available evidence of feasibility at this
project's current scale — but it is one data point, produced under an explicit instruction to do
so, and does not by itself prove the practice survives ordinary day-to-day feature work without
continued discipline. Recommendation: make "link the relevant ADR, or add a new one" an explicit,
written expectation in `CONTRIBUTING.md` once that file exists, rather than relying on memory or
goodwill. Separately: numbering collisions are a real, boring risk the moment more than one
contributor opens an ADR pull request concurrently — `docs/adr/README.md` must be treated as the
single source of truth for "next number," and reviewers must check for that collision explicitly,
or this lightweight process will accumulate its own small archaeology problem.

## Decision

### Recommended Option

**Alternative A** — lightweight, git-native ADRs with mandatory alternatives and skeptical review.

### Justification

Only Alternative A satisfies every requirement (R1–R5) within every constraint (C1–C3)
simultaneously; Alternative B fails C1, C2, and R4; Alternative C fails R1 and R3 entirely.
Alternative A's principal named risk (process abandonment) is mitigated by low authoring cost and
by making the practice an explicit, checked contributor expectation rather than an unenforced
ideal.

### Migration Path

1. Establish `docs/adr/README.md` (index) and `docs/adr/template.md` — done as part of this same
   change.
2. Record the already-identified, architecturally significant decisions (ADR-001 through ADR-006)
   using the template.
3. Reference the relevant ADR number(s) in the description of any future pull request that makes
   or revises an architecturally significant decision.
4. Once a `CONTRIBUTING.md` exists, add "link the relevant ADR, or add a new one" as an explicit
   item in the PR checklist/template.

### Future Evolution Path

If the contributor base grows enough that multiple people propose conflicting ADRs concurrently,
revisit toward a lightweight version of Alternative B (for example, require one additional
reviewer sign-off on `Status: Accepted` for ADRs touching security or data storage) without
adopting a separate tool. If tooling pain (search, cross-linking) becomes real at scale, prefer
generating a static docs site *from* `docs/adr/` over migrating the source of truth to a
proprietary system, to avoid the lock-in risk named in Alternative B.

---

*This ADR follows the [Chieko ADR process](README.md).*
