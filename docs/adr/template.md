# ADR-XXX

<Short, descriptive title of the decision>

## Status

Proposed <!-- One of: Proposed | Accepted | Rejected | Superseded by ADR-YYY | Deprecated -->

## Context

### Problem Statement

<What forces us to make this decision now? What breaks or stays unbuilt if we don't?>

### Architectural Context

<Where this decision sits in the system. What else it touches. What prior ADRs it builds on.>

### Requirements

<Numbered, testable requirements (R1, R2, ...) this decision must satisfy. Derived from the
project vision and from prior ADRs — this is the "specification" in Specification-Driven
Development: write these before evaluating any alternative.>

### Constraints

<Numbered constraints (C1, C2, ...): budget, team size, existing commitments, non-negotiables.>

## Alternatives Considered

Each alternative is evaluated on the same nine dimensions so options are genuinely comparable,
plus the two risk categories from the base ADR format.

### Alternative A — <name>

<One-paragraph description of the approach.>

| Dimension | Assessment |
|---|---|
| Advantages | |
| Disadvantages | |
| Complexity | |
| Cost | |
| Maintainability | |
| Scalability | |
| Security considerations | |
| MCP compatibility | |
| GitHub Copilot compatibility | |

**Technical Risks:**

**Operational Risks:**

### Alternative B — <name>

<Same structure as Alternative A.>

### Alternative C — <name>

<Same structure as Alternative A.>

## Skeptical Review (Grill Me)

<Act as a skeptical principal engineer. Question assumptions behind every alternative above.
Name hidden risks, vendor lock-in, scaling cliffs, security gaps, and operational costs that the
per-alternative tables above may understate. This section must reference concrete evidence
(benchmarks, prior art, documented failures in the reference architectures) wherever possible,
not just hypothetical concerns.>

## Decision

### Recommended Option

### Justification

### Migration Path

<Concrete, ordered steps from "nothing built yet" to the recommended option in production,
including the walking-skeleton / earliest-validated-slice step.>

### Future Evolution Path

<What would make us revisit this decision, and which alternative(s) above we'd move toward if
that happens. Every ADR is provisional — this section names the trigger conditions explicitly
instead of leaving them implicit.>

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
