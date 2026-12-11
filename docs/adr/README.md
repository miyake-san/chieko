# Architecture Decision Records — Project Chieko (知恵庫)

This directory is the architectural memory of Project Chieko: an AI-powered Research Operating
System for deep research, knowledge accumulation, technical article generation, persistent memory,
knowledge graphs, and MCP-native interoperability with GitHub Copilot, Claude, ChatGPT, Cursor, and
future agent ecosystems.

Chieko is explicitly **not** meant to be "just another MCP server" — it is a modular platform. The
records in this directory are how that platform's foundational decisions get made, challenged, and
kept auditable over time. See [ADR-000](ADR-000-adopt-architecture-decision-records.md) for why this
process exists at all.

## Methodology

Every ADR in this set follows two disciplines requested for this project, on top of the base
Architecture Decision Record format:

1. **Specification-Driven Development (SDD).** Requirements and constraints are written down and
   agreed *before* alternatives are evaluated and *before* any implementation starts. An ADR's
   `Requirements`/`Constraints` sections are the specification; if an implementation can't be traced
   back to a requirement in an accepted ADR, that's a signal the spec is missing, not that the ADR
   step can be skipped.
2. **Grill Me review.** Every alternative is evaluated on the same nine dimensions (advantages,
   disadvantages, complexity, cost, maintainability, scalability, security considerations, MCP
   compatibility, GitHub Copilot compatibility), and every ADR includes a dedicated **Skeptical
   Review** section that questions assumptions, names hidden risks, and checks for vendor lock-in
   across *all* alternatives — including the one ultimately recommended. An option is not adopted
   because it's the author's favorite; it's adopted because it survives the cross-examination.

New ADRs should use [`template.md`](template.md) and follow the same structure.

## Reference architectures analyzed

These ADRs extract **patterns**, not vendor decisions, from three reference projects, replacing any
proprietary or disallowed dependency with open alternatives:

- **[HyperResearch](https://github.com/jordan-gibbs/hyperresearch)** — persistent research vault,
  tiered research pipelines, source provenance, search-first design, quality/independence scoring.
  Patterns reused directly in ADR-002, ADR-003, ADR-005, and ADR-006.
- **[Second Brain](https://github.com/LindaHaviv/second-brain)** — shared memory, semantic search,
  knowledge graph, multi-layer agent memory, self-maintaining knowledge base. Its **Oracle AI
  Database** is explicitly out of scope; only the architectural patterns are kept, rebuilt on open
  alternatives (ADR-002, ADR-003, ADR-004).
- **[designing-real-world-ai-agents-workshop](https://github.com/miyake-san/designing-real-world-ai-agents-workshop)**
  — Deep Research Agent + Writer Agent, MCP server design (tools/resources/prompts via FastMCP),
  evaluator-optimizer loops, and the explicit, documented lesson that simple, tool-using agents
  beat premature multi-agent complexity. Central to ADR-001, ADR-004, and ADR-005.

## Index

| ADR | Title | Status |
|---|---|---|
| [ADR-000](ADR-000-adopt-architecture-decision-records.md) | Adopt Architecture Decision Records with Specification-Driven Development and Grill-Me Review | Accepted |
| [ADR-001](ADR-001-modular-platform-architecture.md) | Modular Multi-Server MCP Platform Architecture | Proposed |
| [ADR-002](ADR-002-persistent-memory-and-storage.md) | Persistent Memory and Storage Architecture | Proposed |
| [ADR-003](ADR-003-knowledge-graph-architecture.md) | Knowledge Graph Architecture | Proposed |
| [ADR-004](ADR-004-mcp-transport-and-agent-interoperability.md) | MCP Transport, Auth, and Cross-Agent Compatibility | Proposed |
| [ADR-005](ADR-005-multi-agent-research-writing-orchestration.md) | Multi-Agent Orchestration for the Research-to-Writing Pipeline | Proposed |
| [ADR-006](ADR-006-source-provenance-and-ingestion.md) | Source Provenance and Knowledge Ingestion Pipeline | Proposed |
| [ADR-007](ADR-007-rewrite-platform-in-rust.md) | Rewrite the Chieko Platform in Rust (Incremental) — amends ADR-001 R4/C4 | Accepted |
| [ADR-008](ADR-008-sans-io-research-core-fsm.md) | Sans-IO Research Core (Pure State Machine and Recorded Effects) | Proposed |
| [ADR-009](ADR-009-llm-operating-mode-tool-first-and-byok.md) | LLM Operating Mode: Tool-First Harness Delegation Before BYOK | Proposed |
| [ADR-010](ADR-010-durable-execution-and-event-log.md) | Durable Execution and Event Log Architecture (`SqliteEventStore` First) | Accepted |
| [ADR-011](ADR-011-storage-data-contract-markdown-sqlite.md) | Storage Data Contract for the Rust Implementation | Accepted |
| [ADR-012](ADR-012-binary-topology-and-mcp-transport.md) | Binary Topology and MCP Transport (`kit-mcp` over `rmcp` 3.13) | Accepted |
| [ADR-013](ADR-013-secure-by-default.md) | Secure-by-Default MCP Servers, Web API and Fetching | Accepted |
| [ADR-014](ADR-014-llm-providers-router-and-judge.md) | LLM Provider Contract, Deterministic Router, and Rubric Judge | Proposed |
| [ADR-015](ADR-015-exportable-memory-and-componentization.md) | Exportable Memory (OKF v0.3 / Skill / Brief) and Declarative Componentization | Proposed |
| [ADR-016](ADR-016-model-discovery-selection-and-settings.md) | Model Discovery, User Selection, and Layered Settings (`settings.json` + SQLite catalog cache) — clarifies ADR-014 R2 | Proposed |

> Per owner decision D7 (`sim`, 2026-12-09), Phase 6 (`ADR-008`–`ADR-010`, `ADR-014`, `ADR-015`) enters
> the first Rust release; those ADRs must move to `Accepted` as their verification gates complete.
>
> **Review log — 2026-12-09:** ADR-012's protocol facts (current revision `2026-07-28`, no
> `initialize`, `server/discover`, `-32022`, dual-era and stdio-probe rules) were re-checked against
> the primary pages on `modelcontextprotocol.io`, and its `rmcp` claims against the published
> 3.13.0 crate source; ADR-011/013 claims were checked against the Rust tree and the legacy Python
> code. What remains unverified is **shipped client behaviour**, and that is marked in the ADRs that
> depend on it.

## How these decisions relate

```
ADR-000  Process: how we decide and record decisions (this index's own methodology)
   |
ADR-001  Platform topology: modular multi-server MCP platform
   |-- ADR-004  How each server is reached (transport/auth) and by which agent ecosystems
   |       `-- ADR-012  Binary topology and which MCP implementation speaks stdio; replaces
   |                    ADR-004's "adopt rmcp" assumption with a measured decision
   |-- ADR-007  Implementation language/runtime of everything below (Rust, strangler); amends R4/C4
   |-- ADR-013  Security defaults for every server, the web API and the fetcher (cross-cutting)
   |
ADR-002  Storage: Markdown-first vault + SQLite (system of record for everything below)
   |-- ADR-011  The concrete data contract Python and Rust must share during the migration
   |-- ADR-003  Knowledge graph: a view over ADR-002's store, not a new database
   |-- ADR-006  Ingestion policy: what gets written to ADR-002's store, and when it's trusted
   |
ADR-005  Orchestration: how research/writing workflows call ADR-001's servers and
         read/write ADR-002/ADR-003/ADR-006
   |-- ADR-008  Sans-IO research FSM (`reduce` + recorded effects)
   |-- ADR-009  LLM mode: tool-first (`research_next`/`research_submit`), then BYOK
   |-- ADR-010  Durable execution and SQLite event log (`kit-fsm-sqlite`)
   |-- ADR-014  LLM providers, deterministic `RoutePolicy`, and pointwise `RubricJudge`
   |       `-- ADR-016  Model discovery via provider APIs, user selection in layered settings.json,
   |                    SQLite catalog cache (BYOK only)
   `-- ADR-015  Pure log-projected memory export (OKF v0.3 / Skill / Brief) and KRM/KCL/WASM
```

## Status lifecycle

- **Proposed** — written, evaluated, not yet acted on; open for review.
- **Accepted** — the recommended option is the basis for implementation.
- **Rejected** — considered and declined; kept for institutional memory.
- **Superseded by ADR-XXX** — replaced by a later decision; the old record stays as history.
- **Deprecated** — no longer applicable (e.g., the feature it governed was removed).

`ADR-000`, `ADR-007`, `ADR-010`, `ADR-011`, `ADR-012`, and `ADR-013` are `Accepted` (covering the
ADR process, the Rust strangler migration amending ADR-001 R4/C4, the SQLite event log, the
Markdown+SQLite data contract, `rmcp` 3.13 behind `kit-mcp`, and the secure-by-default guarantees);
`ADR-001` through `ADR-006`, `ADR-008`, `ADR-009`, and `ADR-014` through `ADR-016` remain
`Proposed`: they are architectural recommendations for review, not yet implementation commitments.
Moving any of them to `Accepted` should happen in the pull request that closes its verification
gate, per ADR-000's migration path. (See also [`docs/settings.md`](../settings.md) for the
`settings.json` reference accompanying `ADR-016`.)

## Adding a new ADR

1. Copy [`template.md`](template.md) to `ADR-NNN-short-title.md`, using the next unused number —
   check this file's index table first to avoid a collision.
2. Fill in `Context` (problem statement, architectural context, requirements, constraints) before
   writing any alternative — this is the SDD discipline.
3. Write at least three alternatives, each scored on the same nine dimensions, each with named
   technical and operational risks.
4. Write the `Skeptical Review (Grill Me)` section last, after the alternatives are drafted —
   actively look for reasons the recommendation could be wrong.
5. Add the new row to the index table above.
