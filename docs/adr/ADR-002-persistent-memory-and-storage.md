# ADR-002

Persistent Memory and Storage Architecture

## Status

Proposed

## Context

### Problem Statement

Chieko must store raw ingested source documents/notes (the research vault), structured metadata
(tags, citations, provenance, quality scores), agent memory (episodic, semantic, conversational,
procedural), and vector embeddings for semantic search. The Second Brain reference architecture
solves this with a single Oracle AI Database (JSON Relational Duality + in-database embeddings +
AI Vector Search) — which this task explicitly forbids using. We must choose an open-source storage
architecture that captures the *patterns* worth keeping (shared memory, semantic search,
multi-layer memory, self-maintaining knowledge base) without the vendor dependency.

### Architectural Context

This ADR underpins ADR-003 (knowledge graph, which reads/writes the same store) and ADR-006
(source provenance and ingestion, which defines what gets written here and when). It assumes
ADR-001's modular multi-server topology: the storage layer must be shared across servers, not
private per-server state.

### Requirements

- **R1.** Full-text search over notes/sources (from HyperResearch's vault and Second Brain's
  hybrid search).
- **R2.** Vector/semantic search over notes and memory, with a pluggable embedding provider
  including a zero-API-key local/offline default (HyperResearch's `embed sync` with a `none`
  default; Second Brain's in-database ONNX model).
- **R3.** Structured metadata: tags, source URLs, timestamps, citations, provenance links, quality
  scores.
- **R4.** Multi-layer agent memory: at minimum episodic (raw run history) and semantic (consolidated
  facts), ideally also conversational and procedural, matching Second Brain's four-memory-type
  pattern.
- **R5.** Human-readable, portable, git-friendly canonical storage so users own their data outside
  any database (Markdown-first, per the vision, HyperResearch's "Markdown is truth, SQLite is
  cache," and the project's own "Markdown-first storage" requirement).
- **R6.** Rebuildable index: losing the database/index must never lose data — the search index must
  be reconstructible from canonical files (HyperResearch's `sync` guarantee).
- **R7.** Zero mandatory paid infrastructure; must run fully locally with open-source components.
- **R8.** A structurally enforced privacy/visibility mechanism equivalent to Second Brain's
  `visibility` column, applied wherever content-scope filtering matters — not by convention alone.
- **R9.** Must be consumable identically by multiple MCP servers and a CLI/web app concurrently
  (shared storage, not per-server private state), per ADR-001.

### Constraints

- **C1.** Single-maintainer OSS project, local-first, Python/`uv` stack already chosen.
- **C2.** Must not require Docker/heavy services for a basic "note + search" workflow, unlike
  Second Brain's docker-compose + Oracle-container requirement.
- **C3.** Must degrade gracefully with no embedding provider/API key — full-text search must always
  work; semantic search is an enhancement, mirroring HyperResearch's `none` default.
- **C4.** Must not preclude a good knowledge-graph solution (ADR-003).

## Alternatives Considered

### Alternative A — Markdown-first vault + SQLite index (+ `sqlite-vec`)

Notes/sources as `.md` files with YAML frontmatter (canonical, git-friendly); SQLite indexes
frontmatter, full text (FTS5), and optional vectors (`sqlite-vec`); agent memory as additional
SQLite tables (episodic/semantic/conversational/procedural), each carrying a `visibility` column
enforced by a shared data-access layer.

| Dimension | Assessment |
|---|---|
| Advantages | Zero external services — works with `pip`/`uv` alone; matches the vision's Markdown-first principle; strongest data-portability/ownership story (git-versionable vault); proven in production at this project's target scale (HyperResearch); trivial backup (copy a folder); FTS5 is mature and fast for single-user scale; `sqlite-vec` gives adequate ANN search for realistic personal/team vault sizes |
| Disadvantages | SQLite has real concurrency limits (single-writer; concurrent multi-user writes need care even with WAL mode); not ideal for a future hosted multi-tenant product without rework; lower vector-search ceiling than a purpose-built vector database at very large scale; the markdown⇄SQLite "duality" ergonomics must be hand-built and maintained, unlike Second Brain getting it for free from Oracle |
| Complexity | Low–Medium — well-trodden path; sync/reindex logic is the main custom code |
| Cost | $0 |
| Maintainability | High for solo/small teams; "delete db, resync" is a strong recovery story |
| Scalability | Good for single-user/small-team scale (the actual target persona); weak for many concurrent writers or huge (>1M note) corpora |
| Security considerations | Visibility/privacy filtering must be hand-enforced in a shared query layer — risk of a forgotten filter in a new query, the exact failure mode Second Brain's own contributor guide warns against |
| MCP compatibility | Excellent — this is the storage model already proven inside an MCP-adjacent tool (HyperResearch ships as a Claude Code skill/tool suite over exactly this vault) |
| GitHub Copilot compatibility | Excellent — plain files and SQLite need no special driver; a Copilot coding-agent session can read/grep the vault directly, unlike a remote-only database |

**Technical Risks:** Hand-rolled markdown⇄SQLite sync can drift under concurrent edits (a manual
file edit vs. a tool-driven write at the same time) unless file-watching and locking are designed
deliberately, not assumed.

**Operational Risks:** Corpus growth or concurrent multi-user access could outgrow this model with
no early warning unless scale is actively monitored.

### Alternative B — PostgreSQL + `pgvector` (+ optional Apache AGE) as system of record

Structured tables for notes, sources, citations, provenance, and memory types; `pgvector` columns
for embeddings; `tsvector` for full text; JSONB approximates "duality" ergonomics; Markdown becomes
a secondary, exported/imported representation.

| Dimension | Assessment |
|---|---|
| Advantages | Real concurrent multi-writer support (proper MVCC); one mature open-source engine covers structured data, full text, and vector search (closest open-source analogue to Second Brain's "one engine does everything"); strong path to a hosted multi-tenant product without re-architecting; huge ecosystem, self-hostable (no vendor lock-in); row-level security and roles give a *structurally* enforced privacy mechanism, directly answering Second Brain's own documented security lesson |
| Disadvantages | Requires running a database service even for a single quick note — heavier onboarding than Alternative A, contradicting the "just install and go" bar; canonical data now lives in the database, so Markdown-first becomes secondary/derived unless a robust two-way sync is built, risking the very drift Second Brain avoided only by making the database canonical (which conflicts with Chieko's explicit Markdown-first vision); `pgvector` ANN tuning (HNSW) is a specialized skill absent from Alternative A |
| Complexity | Medium–High — schema migrations, index tuning, connection pooling |
| Cost | $0 self-hosted; nonzero if a managed provider is used (avoidable, but a real cost-creep temptation) |
| Maintainability | Medium — one more service to run/upgrade/back up, but consolidates three concerns (relational, full text, vector) into one engine |
| Scalability | Very good — the best of the three for concurrent, multi-tenant, large-corpus growth |
| Security considerations | Best structural option (RLS, roles, TLS, mature auditing) if configured correctly; also the largest surface if misconfigured — a networked database is a bigger attack surface than a local file store |
| MCP compatibility | Good — plenty of Postgres MCP servers exist as prior art, but adds a runtime dependency (a reachable Postgres instance) every tool call now needs |
| GitHub Copilot compatibility | Good but conditional — a coding agent cannot casually "grep the vault" the way it can with plain files; requires DB tooling/credentials in whatever sandbox is inspecting the data |

**Technical Risks:** Two-way Markdown⇄Postgres sync (needed to honor the Markdown-first vision) is
a nontrivial subsystem in its own right, with real drift and conflict-resolution edge cases.

**Operational Risks:** Running, patching, and backing up a networked database is a mandatory
operational burden from day one, disproportionate to a solo user's actual need.

### Alternative C — Dedicated vector database alongside Markdown/SQLite (hybrid, best-of-breed)

Markdown-first vault + SQLite metadata (as in Alternative A) for text/structure, plus a separate
embedded or self-hosted vector database (e.g., Qdrant or Chroma) purely for high-scale semantic
search once corpus size outgrows `sqlite-vec`.

| Dimension | Assessment |
|---|---|
| Advantages | Best-in-class vector search (purpose-built ANN indexes, filtering, payload support) without moving the whole system onto a heavier relational engine; can run embedded/in-process locally or as a container at scale; preserves Alternative A's Markdown-first/portability story for the system of record; easy to swap embedding backends later since the vector layer is already isolated |
| Disadvantages | Two storage systems to keep in sync (SQLite metadata + vector store) instead of one, a new source of drift; still relies on Alternative A's SQLite for provenance, citations, and multi-layer memory, so this is really "Alternative A plus a better vector engine," not a fully independent option; a second dependency to install/update; the marginal benefit over `sqlite-vec` is only realized at a scale most individual/team users won't reach soon — a premature-optimization risk |
| Complexity | Medium — one extra subsystem, but each piece individually simple |
| Cost | $0 self-hosted/embedded; low if ever hosted as a managed service |
| Maintainability | Medium — two systems' upgrade/version compatibility must be tracked together |
| Scalability | Very good specifically for vector search; other dimensions inherit Alternative A's SQLite ceiling unless paired with Alternative B instead |
| Security considerations | Same hand-rolled visibility-filtering risk as Alternative A for the SQLite side; the vector store adds its own access-control surface (API keys/local socket) |
| MCP compatibility | Good — official Qdrant/Chroma MCP servers exist as prior art |
| GitHub Copilot compatibility | Same as Alternative A for the file/SQLite side; the vector store's binary/service is invisible to plain-file inspection, a minor friction scoped only to embeddings |

**Technical Risks:** Keeping two independently-versioned stores consistent (metadata vs. vectors)
is an ongoing engineering cost that grows with schema changes.

**Operational Risks:** A second running service (even if embedded) means a second thing that can
fail, need upgrading, or need a migration when swapped.

## Skeptical Review (Grill Me)

Is "Markdown-first" being treated as dogma rather than a scoped decision? It is a vision principle,
but not every future consumer wants files — a hosted, multi-tenant future (many users, a web UI) is
exactly what breaks Alternative A's model, which is precisely why Second Brain chose a database as
canonical. This ADR must be explicit that Alternative A optimizes for the *current*, stated persona
(local-first individual/small team) and defers, rather than solves, the multi-tenant case. Second,
sync drift in Alternative A is a real, underestimated risk: two representations of the truth
inevitably diverge under concurrent edits unless file-watching and locking are deliberately
engineered — "SQLite is cache" is a simple slogan that still requires real engineering (debounced
re-index, conflict resolution when a note is edited both via a tool and by hand at once). Third, the
"pluggable, zero-API-key" vector search default sounds free but a local embedding model still costs
CPU/RAM and adds a native-dependency install risk (platform wheels) — do not claim this is
trivially free; document the `none` fallback and the first-run friction honestly. Fourth, privacy
enforcement (R8) is only "free and structural" in Alternative B (row-level security); Alternatives A
and C both bet on disciplined, hand-written query helpers — a real, named risk, not a solved
problem, mitigated only by centralizing all reads through one data-access module plus a lint/test
rule forbidding raw queries outside it (directly modeled on Second Brain's own documented rule).
Fifth, all three options assume a single physical vault per install; if Chieko later wants "shared
team memory" (a vision-adjacent idea), Alternative A's single-SQLite-file model needs a redesign,
which should be flagged now even though out of scope for v1. Finally, on vendor lock-in: Postgres,
pgvector, Qdrant, and Chroma are all open source with no licensing lock-in — the real risk is
operational (who runs backups, who patches CVEs), not legal.

## Decision

### Recommended Option

**Alternative A** (Markdown-first vault + SQLite + `sqlite-vec`) for v1, explicitly scoped as "the
local-first tier," with Alternative C's vector-database swap identified as the first upgrade lever
when corpus scale or concurrency requires it, and Alternative B (Postgres) reserved as a deliberate
rearchitecture for a future hosted/multi-tenant tier rather than something adopted piecemeal now.

### Justification

Alternative A best matches the explicit vision requirements (Markdown-first, local-first,
vendor-agnostic, zero mandatory infra), has the lowest onboarding friction, directly reuses a
proven pattern from the mandated reference architecture (HyperResearch), and keeps the
"replace Oracle with open alternatives" mandate honest by not quietly reintroducing a heavy managed
database as the default path.

### Migration Path

1. Implement the vault (`knowledge-base` package): markdown/frontmatter read-write, SQLite schema
   (FTS5, core metadata, memory tables with `visibility`), and a full resync-from-markdown command
   — non-negotiable from day one, not deferred.
2. Add `sqlite-vec`-backed embeddings behind an `EmbeddingProvider` interface with a `none` default.
3. Centralize all reads/writes through one data-access module that enforces `visibility` filtering,
   with a lint rule or test asserting no other module touches the database directly.
4. When concurrency or corpus scale becomes a measured problem (not a speculative one), swap the
   embeddings backend to Alternative C (Qdrant/Chroma) behind the same `EmbeddingProvider`/search
   interface — no consumer code should need to change.
5. Only once a genuine hosted/multi-tenant requirement exists (a new ADR required), evaluate
   migrating the system of record to Alternative B (Postgres), with the vault export remaining the
   portability/backup format.

### Future Evolution Path

The `EmbeddingProvider` and storage-access interfaces defined above are the seams along which
Alternatives B and C become additive rather than disruptive. A future ADR should revisit this
decision once real usage telemetry (corpus size, concurrent users, hosted demand) exists, per the
SDD principle of not speculatively building for scale without evidence.

---

*This ADR follows the [Chieko ADR process](README.md).*
