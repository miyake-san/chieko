# ADR-001

Modular Multi-Server MCP Platform Architecture

## Status

Proposed

## Context

### Problem Statement

Chieko's vision explicitly rejects being "just another MCP server": it must support knowledge
management, research workflows, article generation, and knowledge graphs, exposed to multiple
agent ecosystems (GitHub Copilot, Claude, Cursor, ChatGPT). We must decide the system's top-level
topology — how functionality is packaged, deployed, and exposed as MCP surface area — before any
package or server code is written, since this shapes every package boundary that follows.

### Architectural Context

This is the foundational topology decision for the whole platform. ADR-004 (MCP transport, auth,
and cross-agent compatibility) builds directly on whatever topology this ADR selects. ADR-002
(storage), ADR-003 (knowledge graph), and ADR-005 (orchestration) all assume a package/server
boundary that this ADR must define first.

### Requirements

- **R1.** Support independent evolution of knowledge-base, research-engine, article-generator, and
  knowledge-graph capabilities without forcing a single release train that tightly couples all of
  them.
- **R2.** Expose functionality to MCP clients (Copilot, Claude, Cursor, ChatGPT via connectors) as
  one or more MCP servers.
- **R3.** Support local-first, single-user usage (laptop, `pip`/`uv` install) today, with an
  optional hosted/multi-user deployment path later.
- **R4.** Keep implementation language/tooling consistent (Python 3.13+, `uv`) to avoid needless
  polyglot complexity for a v1.
  > **Amended 2026-12-09 by [ADR-007](ADR-007-rewrite-platform-in-rust.md) (Accepted):** the
  > implementation language is moving to **Rust** (Cargo workspace, one language). Python survives
  > only in `.legacy-python/` as a temporary parity oracle and is deleted at the end of the
  > migration. The intent of R4 — one consistent toolchain — is kept; only the language changes.
  > This amendment is in effect as of ADR-007's acceptance (2026-12-09). C4 below is amended the
  > same way.
- **R5.** New capabilities (a new MCP server, a new agent) must be addable without modifying
  unrelated modules, reflecting the vision's "modular platform, not just an MCP server" mandate.
- **R6.** Core knowledge/memory logic must be usable outside any single MCP server process (CLI,
  web app, batch jobs, future servers) — business logic must not be trapped inside a server
  handler.
- **R7.** CI/CD, testing, and dependency management must scale as more packages/servers are added.

### Constraints

- **C1.** Single maintainer / small core team initially; cannot afford heavy operational overhead
  (Kubernetes, service mesh) at this stage.
- **C2.** Must remain forkable/runnable by individual users on a laptop with zero paid
  infrastructure (local-first, vendor-agnostic design principle).
- **C3.** MCP servers are typically started as subprocesses (stdio) by the harness (Claude Code,
  Copilot, Cursor); process-per-server is the natural deployment unit for that transport.
- **C4.** The Python/`uv` workspace ecosystem supports a monorepo of multiple installable packages
  sharing a lockfile — already implied by the project's proposed `/apps`, `/packages`, `/mcp`
  layout. *(Amended by ADR-007, Accepted 2026-12-09: the equivalent is a Cargo workspace with
  `crates/`.)*
- **C5.** Budget baseline is $0; any option requiring paid infrastructure by default is disqualified
  for the core/local path.

## Alternatives Considered

### Alternative A — Monolithic single MCP server

All tools (research, knowledge, filesystem, obsidian, web-search) registered on one FastMCP
instance inside a single deployable package; any `packages/` split is logical only.

| Dimension | Assessment |
|---|---|
| Advantages | Simplest to run (`chieko serve`); one process; simplest auth/config; trivial to debug; minimal CI matrix |
| Disadvantages | Directly contradicts the "not just another MCP server" vision; unbounded tool growth causes agent tool-selection degradation ("context rot" — past ~10–20 tools, LLMs degrade at tool selection, per the reference workshop); a bug in one domain (e.g., a hung web-search fetch) takes down knowledge search too; cannot version or scale sub-domains independently; coarse blast radius for credentials/permissions |
| Complexity | Low initially, rising sharply as tools accumulate |
| Cost | Lowest infra cost; $0 locally |
| Maintainability | Degrades as tool count grows |
| Scalability | Poor — one process is one bottleneck; cannot scale web-search fetch workers independently from knowledge search |
| Security considerations | Coarse-grained; a single compromised tool exposes every capability the process holds |
| MCP compatibility | High short-term (one `.mcp.json` entry), poor long-term due to tool-count-driven context rot |
| GitHub Copilot compatibility | Works out of the box with Copilot's MCP support, but inherits the same context-rot risk in Copilot's own tool selection |

**Technical Risks:** Tool registry becomes a single sprawling module; no natural seam for
per-domain testing or ownership.

**Operational Risks:** One process crash removes all capabilities at once; on-call/debugging has
no domain isolation.

### Alternative B — Modular multi-server platform (domain-oriented servers over shared core libraries)

Shared packages (`packages/core`, `knowledge-base`, `research-engine`, `article-generator`,
`knowledge-graph`) consumed by independent, domain-scoped MCP servers (`mcp/research-server`,
`mcp/knowledge-server`, `mcp/web-search-server`, `mcp/filesystem-server`, `mcp/obsidian-server`),
each kept intentionally small in tool count.

| Dimension | Assessment |
|---|---|
| Advantages | Matches the vision's explicit "modular platform" mandate; each server stays under the tool-count sweet spot; independent versioning/release per server; smaller credential blast radius; business logic in `packages/*` is reusable by the CLI, web app, and future servers (R6); validated at small scale by the reference workshop's own two-server design |
| Disadvantages | More moving parts to install/configure (multiple `.mcp.json` entries); requires shared-core discipline — an unstable `packages/core` breaks every server at once; cross-server workflows (research → article) need an explicit hand-off contract; more CI jobs/lint targets |
| Complexity | Medium — bounded by `uv` workspace tooling and a shared "MCP server template" |
| Cost | Still $0 locally; marginally higher CI minutes, negligible |
| Maintainability | High — clear ownership boundaries per package/server |
| Scalability | Good — servers can be deployed/scaled independently later (e.g., web-search-server as a remote service while others stay local) |
| Security considerations | Finer-grained credential scoping per server (only filesystem-server touches local disk; only web-search-server holds a search API key) |
| MCP compatibility | Excellent and durable — small per-server tool lists are the most-cited mitigation for agent tool-selection degradation across all reference sources |
| GitHub Copilot compatibility | Excellent — Copilot's MCP config supports multiple servers per workspace; users enable only the servers they need |

**Technical Risks:** A leaky or unstable `packages/core` abstraction distributes one monolith's
bugs across five processes instead of fixing the root cause; nothing structurally prevents any one
server from silently growing past its tool budget over time.

**Operational Risks:** Coordinating dependency/security patches across multiple servers requires a
single lockfile discipline; without it, a CVE fix in a shared package can lag in some servers.

### Alternative C — Single gateway MCP server fronting internal domain services

One external MCP endpoint that proxies/aggregates independent internal domain services (in-process
modules or internal RPC), service-mesh style.

| Dimension | Assessment |
|---|---|
| Advantages | External simplicity (agents see one server); centralizes cross-cutting concerns (auth, rate limiting, telemetry, tool curation); natural home for a future hosted, multi-tenant deployment |
| Disadvantages | The gateway becomes a critical-path single point of failure and a nontrivial piece of software to build correctly (essentially a bespoke API gateway); still exposes a large aggregate tool surface unless the gateway does active tool curation, otherwise reintroducing Alternative A's context-rot risk behind a facade; premature for a pre-v1, single-maintainer project; nontrivial operational cost if hosted |
| Complexity | High — requires an internal service-discovery/RPC layer plus tool-curation logic |
| Cost | Low locally, nontrivial if hosted (always-on process, TLS, auth infra) |
| Maintainability | Medium — one more architectural layer; failure modes are harder to trace (gateway vs. backend) |
| Scalability | Very good for a future hosted, multi-tenant product; overkill for local-first v1 |
| Security considerations | Best-in-class *if* built correctly (single hardened ingress, centralized authz), but the gateway is now the highest-value attack target |
| MCP compatibility | Good externally if paired with active tool curation; otherwise same degradation risk as Alternative A |
| GitHub Copilot compatibility | Good, identical integration effort to Alternative A; internal complexity is invisible to Copilot |

**Technical Risks:** Building a correct, secure gateway/RPC layer is a substantial engineering
project in its own right, with its own bug class independent of the domains it fronts.

**Operational Risks:** The gateway is a single point of failure for the entire platform; hosting it
reintroduces mandatory infrastructure cost this stage of the project cannot justify.

## Skeptical Review (Grill Me)

"More servers = better" is not a free assumption: if `packages/core` is an unstable or leaky
abstraction, Alternative B just distributes one monolith's bugs across five processes with more
deployment overhead, not less risk. Mitigation must be explicit — strict semantic versioning of
`packages/core` and contract tests between packages and servers, not just "split it up and hope."
Second, nothing in Alternative B *structurally* enforces the "stay under ~10–20 tools per server"
guardrail; without a CI check counting tools per server, Alternative B can silently regress into
five copies of Alternative A's problem. Third, the project's own draft scope (five MCP servers:
research, knowledge, web-search, filesystem, obsidian) should not be rubber-stamped by this ADR —
`filesystem-server` and `obsidian-server` overlap heavily, since an Obsidian vault *is* a filesystem
structure; shipping both from day one is speculative scope that should be trimmed until real demand
justifies a dedicated Obsidian server. Fourth, on vendor lock-in: none of the three options lock
into a proprietary vendor by themselves — the risk lives entirely in what each server depends on
(a specific vector DB, a specific LLM SDK), which is deferred to ADR-002/ADR-004, not resolved
here. Fifth, on cost: Alternative B's "still $0" claim only holds while nothing needs to run 24/7;
the moment one server needs a scheduled job (ingestion, wiki compilation), cost stops being zero
and Alternative C's tradeoffs reappear — so Alternative B should explicitly plan a later,
constrained move toward Alternative C rather than pretend hosting is permanently out of scope.

## Decision

### Recommended Option

**Alternative B** — modular multi-server platform, with a CI-enforced per-server tool budget and a
deliberately deferred, opt-in path toward a thin gateway (Alternative C) for a future hosted,
multi-tenant tier.

### Justification

Alternative B is the only option that satisfies the vision's explicit rejection of "just another
MCP server," matches the project's already-proposed repository layout, stays within the
zero-budget/local-first/single-maintainer constraints, and structurally protects agent
tool-selection quality — the single most concrete, evidenced risk named across all three reference
sources.

### Migration Path

1. Ship `packages/core` plus one server (`mcp/knowledge-server`) first as a walking skeleton, to
   validate the shared-core contract before multiplying servers.
2. Add `mcp/research-server`, reusing `packages/research-engine`, with contract tests against
   `packages/core`'s public interfaces.
3. Introduce the CI tool-count guardrail before adding a third server.
4. Defer `mcp/web-search-server`, `mcp/filesystem-server`, and `mcp/obsidian-server` until each has
   a concrete workflow requirement (write the spec/ADR-linked issue first, per SDD); consider
   folding Obsidian support into `filesystem-server` plus a `knowledge-base` export adapter instead
   of a standalone server.
5. Only once a hosted/multi-tenant requirement is real (see ADR-004), introduce a gateway
   (Alternative C) in front of the existing servers rather than rewriting them.

### Future Evolution Path

As usage grows, revisit whether servers should split further (e.g., `web-search-server` outgrowing
into fetch/crawl vs. academic-API sub-tools) or consolidate. The gateway (Alternative C) becomes the
natural home for authn/z, rate limiting, and tool curation once hosted multi-user support is
prioritized — see ADR-004, which builds directly on this ADR's outcome.

---

*This ADR follows the [Chieko ADR process](README.md).*
