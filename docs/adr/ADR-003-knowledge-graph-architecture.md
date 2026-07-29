# ADR-003

Knowledge Graph Architecture

## Status

Proposed

## Context

### Problem Statement

The project vision lists "Knowledge graphs" as a first-class pillar, and the project's own draft
scope defines a `packages/knowledge-graph` with "entity extraction interfaces, relationship
mapping, graph persistence abstraction, future support for Neo4j." Second Brain's architecture
foregrounds a knowledge graph in its web UI; HyperResearch already implements a lightweight
link/provenance graph (`graph hubs`, `graph backlinks`, `graph rank`/PageRank) directly on top of
its SQLite vault, with no dedicated graph database at all. We must decide what technology backs
"knowledge graph" here — and what "knowledge graph" even means for v1: an explicit
entity-relationship graph, or a lightweight note-link graph — before building the abstraction PR-1's
scope already promises.

### Architectural Context

Builds directly on ADR-002's storage decision. Feeds the knowledge-server's MCP tools (ADR-001) and
any future web UI graph visualization. Entity extraction quality is treated as a separate, later
concern from graph persistence/query, per requirement R6 below.

### Requirements

- **R1.** Represent relationships between knowledge units: note-to-note links/backlinks
  (wikilink-style, for Obsidian compatibility), note-to-source citations/provenance, and,
  ambitiously, entity-to-entity relationships extracted from content (people, organizations,
  concepts).
- **R2.** Support common graph queries: neighbors/backlinks, hub/centrality ranking (proven useful
  in HyperResearch for source quality), and multi-hop traversal ("how are X and Y connected").
- **R3.** The graph must be derivable/rebuildable from the canonical vault (consistent with
  ADR-002's rebuildability requirement) — never the sole copy of facts already present in notes.
- **R4.** Provide a persistence abstraction so the backing engine is swappable (explicit project
  requirement: "graph persistence abstraction... future support for Neo4j").
- **R5.** Usable both by MCP tools (an agent asking "what's related to X") and a future web UI graph
  visualization.
- **R6.** Entity extraction (NER/LLM-based) is a separate, optional enrichment step from graph
  storage/queries — the storage choice must not presuppose a specific extraction method.

### Constraints

- **C1.** Same zero-mandatory-infra, local-first constraint as ADR-002.
- **C2.** Must not conflict with ADR-002's storage decision — ideally reuse it rather than adding a
  second database by default.
- **C3.** Realistic graph scale for the target persona (personal/team research vault) is thousands
  to low tens of thousands of nodes/edges, not web-scale.
- **C4.** "Future support for Neo4j" is an explicit stated aspiration, not a v1 mandate; the
  abstraction must not block it, but v1 must not require a JVM-based service either.

## Alternatives Considered

### Alternative A — Graph-as-a-view over the relational store

An edges/links table in ADR-002's SQLite database, queried with recursive CTEs; PageRank/centrality
computed in-process (HyperResearch-style), all behind a `GraphStore` abstraction interface.

| Dimension | Assessment |
|---|---|
| Advantages | No new infrastructure — directly reuses ADR-002's store; matches the proven HyperResearch pattern (backlinks, hubs, PageRank shipped today on plain SQLite); trivially rebuildable from the vault by construction (edges are just another derived, indexed table); simplest to reason about transactionally (same database/transaction as the content it links) |
| Disadvantages | Deep multi-hop traversal or complex pattern matching is awkward and slow to express in recursive CTEs compared to a native graph query language; no built-in graph-algorithms library (must hand-roll or bolt on `networkx` in-process for anything beyond basic centrality); typed entity-relationship modeling (properties on nodes/edges) is possible but schema-heavy in a relational table versus a native property graph |
| Complexity | Low — extends ADR-002's chosen store, no new service |
| Cost | $0 |
| Maintainability | High — one less moving part; the team already maintains the SQLite layer |
| Scalability | Adequate for the stated persona (C3); would need reconsideration only at a scale this project isn't targeting for v1 |
| Security considerations | Inherits ADR-002's Alternative A posture and risks (hand-rolled visibility filtering) — no new surface |
| MCP compatibility | Excellent — this is exactly what HyperResearch's `graph hubs`/`graph backlinks` tools already prove works well for agent consumption (small, fast, JSON-friendly outputs) |
| GitHub Copilot compatibility | Excellent — plain SQL/files, no special driver, directly inspectable in a sandboxed coding-agent session |

**Technical Risks:** Recursive-CTE traversal performance degrades on deep or highly connected
graphs; no native graph-algorithm library means correctness bugs in hand-rolled centrality code are
a real possibility.

**Operational Risks:** None beyond ADR-002's own (this alternative adds no new operational surface).

### Alternative B — Dedicated open-source graph database (embedded Kùzu, or server-based Neo4j/Memgraph)

A native property-graph engine as the canonical graph store from day one — an embedded, in-process
engine (e.g., Kùzu, Cypher-like, no server) or a server-based option (Neo4j Community, Memgraph).

| Dimension | Assessment |
|---|---|
| Advantages | Native property-graph model (typed nodes/edges/properties) is the correct data model for real entity-relationship graphs, not a workaround; expressive query language makes multi-hop/path queries natural; built-in graph algorithms (centrality, community detection, shortest path) without hand-rolling; directly satisfies the project's explicit "future Neo4j support" aspiration if Neo4j/Memgraph is chosen; embedded engines like Kùzu need no server process, addressing the "no mandatory JVM service" constraint while still providing a real graph engine |
| Disadvantages | A second storage engine alongside ADR-002's SQLite/Markdown means a second system to keep in sync (the same class of drift risk flagged in ADR-002) and a second thing to back up/rebuild; server-based options (Neo4j/Memgraph) reintroduce the "must run a service just to take a note" friction this project is avoiding for v1; Neo4j Community Edition has real limitations (no hot backup, no clustering, license clauses worth checking) even though it is nominally open source; embedded newer engines (Kùzu) carry ecosystem/maturity risk versus SQLite's decades of battle-testing |
| Complexity | Medium (Kùzu embedded) to High (Neo4j/Memgraph server) — new query language, new schema/migration story, new failure modes |
| Cost | $0 for embedded/self-hosted community editions; nonzero if a managed offering (e.g., Neo4j AuraDB) is used, which must be avoided as a default |
| Maintainability | Medium — a second engine's upgrades, backups, and query language must be learned/maintained alongside SQLite |
| Scalability | Very good — the option that scales best if the entity-relationship knowledge-graph ambition (the more ambitious half of R1) actually materializes at scale |
| Security considerations | Server-based graph databases add a network-exposed service to secure (auth, encryption in transit), a materially larger surface than Alternative A; embedded options (Kùzu) keep a local-file security profile similar to SQLite |
| MCP compatibility | Good — an official Neo4j MCP server exists as prior art; Kùzu is newer with less MCP prior art to lean on |
| GitHub Copilot compatibility | Reduced versus Alternative A — a coding-agent session cannot casually inspect a running Neo4j server's contents the way it can grep SQLite/markdown; an embedded Kùzu database file is closer to Alternative A's friendliness but still an opaque binary format without tooling |

**Technical Risks:** A "persistence abstraction" expressive enough to span both a relational
edges-table and a native property-graph tends to regress to the lowest common denominator
(`add_edge`/`get_neighbors`), potentially forfeiting the advanced graph-algorithm value this
alternative is supposed to provide.

**Operational Risks:** Who operates/upgrades a graph database for a single-maintainer OSS project's
typical user? This is a real support and documentation burden, and Neo4j/Memgraph licensing terms
deserve a check before being named a default recommendation.

### Alternative C — In-process graph library computed on demand (NetworkX/igraph, "compute, don't store")

No persistent graph storage at all: the graph is built ad hoc at query/analysis time directly from
ADR-002's data.

| Dimension | Assessment |
|---|---|
| Advantages | Zero persistence/sync burden — the graph is always freshly derived from the single source of truth, so it can never drift (the strongest possible version of R3); trivial to prototype and iterate on graph algorithms (NetworkX has virtually every classic algorithm); lowest infrastructure footprint of all three options — a Python library import |
| Disadvantages | Rebuilding the in-memory graph on every query does not scale past a fairly small corpus, even at the "modest" scale in C3; no durable graph-specific indexing, so repeated complex queries pay the full reconstruction cost each time (mitigable with caching, which reintroduces a persistence/invalidation problem by another name); weakest fit for a future web UI graph visualization that expects a queryable backend, not a batch script |
| Complexity | Low to start, but caching/invalidation logic to make it viable at even moderate scale adds back real complexity, converging toward Alternative A once a cache is built |
| Cost | $0 |
| Maintainability | High initially; degrades if ad hoc caching logic proliferates without a clear ownership boundary |
| Scalability | Weakest of the three for anything beyond small/toy vaults or infrequent batch analysis (a nightly "recompute hubs" job is actually a reasonable niche for this option, just not as the primary query path) |
| Security considerations | Same posture as Alternative A (no new surface), since it reads the same store |
| MCP compatibility | Workable for infrequent/batch graph tools (e.g., "recompute knowledge map") but risky for latency-sensitive interactive tools an agent calls mid-conversation |
| GitHub Copilot compatibility | Same as Alternative A (plain files underneath); no special tooling needed |

**Technical Risks:** No benchmark yet exists showing on-the-fly graph construction is fast enough at
real corpus sizes — an untested performance assumption.

**Operational Risks:** Ad hoc caching added under time pressure, without a designed invalidation
strategy, is a classic source of stale/incorrect results.

## Skeptical Review (Grill Me)

Does Chieko need a "knowledge graph" at all in the ambitious sense (typed entities/relationships),
versus the much cheaper "note-link graph" HyperResearch already validates? The vision names
"knowledge graphs" as a pillar, but the project's own current scope is just an abstraction/interface
— there is no evidence yet that LLM-based entity extraction will be good enough to make a real
entity graph more useful than simple wikilink backlinks plus tags. The entity-relationship KG should
be treated as a distinct, later-phase bet gated on extraction quality, not used to prematurely
justify a second database now. Second, the "persistence abstraction" (R4) sounds free but is a real
design cost, as noted in Alternative B's technical risk — do not oversell it as risk-free
future-proofing. Third, the hidden operational risk in Alternative B (who operates a graph database
for a typical single-maintainer-project user?) is a real support-burden and documentation cost that
dwarfs "just add a table," and must not be hand-waved away as future work. Fourth, on vendor
lock-in: Neo4j's licensing has shifted between Community and Enterprise feature gating historically
— even "open source" graph databases deserve a license-terms check before being named a default,
not just a features check. Fifth, Alternative C's "modest scale is fine" assumption is untested; per
SDD, a benchmark spike with explicit acceptance criteria should be required before committing to
it as more than an in-process algorithm helper.

## Decision

### Recommended Option

**Alternative A** (graph-as-a-view over the relational store) for v1, with the `GraphStore`
abstraction kept deliberately minimal (edge CRUD, neighbor/backlink queries, centrality), explicitly
deferring Alternative B (embedded Kùzu first; server-based Neo4j/Memgraph only for a hosted/advanced
tier) until entity-extraction quality and real usage justify it. Alternative C's libraries
(NetworkX) are used only as an in-process algorithm helper computed over Alternative A's edge table
(e.g., a PageRank/hubs job), not as a competing persistence strategy.

### Justification

Alternative A reuses ADR-002's already-justified storage engine (no new infrastructure, no new
drift risk), directly matches the one reference implementation (HyperResearch) that has actually
shipped a working graph feature at this project's target scale, and keeps the door open to the
project's stated Neo4j ambition via the abstraction without paying its operational cost before it
is earned.

### Migration Path

1. Add an `edges`/`links` table (`source_id`, `target_id`, `relation_type`, `weight`, `provenance`)
   to ADR-002's SQLite schema; derive wikilink/citation edges automatically during vault sync.
2. Implement the `GraphStore` interface (neighbors, backlinks, `add_edge`, centrality/hubs) with the
   SQLite-backed implementation as the only implementation initially.
3. Expose `graph_neighbors`/`graph_hubs`-style MCP tools on the knowledge-server (ADR-001/ADR-004),
   mirroring HyperResearch's CLI surface.
4. Gate any entity-relationship (typed NER) extraction work behind a measured quality bar (an
   explicit spec plus an evaluation, mirroring Second Brain's eval-per-quality-bearing-component
   practice) before it is allowed to expand the schema.
5. Only when query patterns genuinely need multi-hop traversal the relational model cannot express
   reasonably, or a hosted/advanced tier needs graph algorithms at scale, implement a second
   `GraphStore` backend (embedded Kùzu first) behind the same interface, migrating data via an
   export/import job, not a rewrite.

### Future Evolution Path

The abstraction boundary defined in step 2 is the seam for Alternative B later. A future ADR should
revisit this decision once (1) real entity-extraction quality data exists, and (2) either query
latency or graph-algorithm needs measurably exceed what Alternative A plus on-demand NetworkX can
deliver.

---

*This ADR follows the [Chieko ADR process](README.md).*
