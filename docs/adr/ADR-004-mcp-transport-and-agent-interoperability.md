# ADR-004

MCP Transport, Auth, and Cross-Agent Compatibility

## Status

Proposed

## Context

### Problem Statement

ADR-001 decided *how many* MCP servers exist and *how tools are grouped*. This ADR decides *how
each server is reached* and *by whom*: local stdio subprocess, local/remote HTTP, or both — and how
authentication works consistently across GitHub Copilot, Claude, Cursor, and ChatGPT, whose MCP
support differs (Copilot, Claude Code/Desktop, and Cursor commonly launch local stdio subprocesses;
ChatGPT's connector model favors a reachable remote HTTP endpoint). The project's own draft scope
already names "authentication abstraction" as an explicit requirement, meaning it must be designed
deliberately rather than assumed away.

### Architectural Context

Builds on ADR-001's server topology. Every server defined there must pick a transport/auth story
here. This decision is a prerequisite for ADR-005's workflows being invocable from any harness.

### Requirements

- **R1.** Must work with GitHub Copilot's MCP support (VS Code / Copilot coding agent), Claude
  (Desktop/Code), Cursor, and ChatGPT — without locking to a transport only some clients support.
- **R2.** Local-first usage must require zero authentication ceremony — a solo user on their laptop
  should not need to manage OAuth just to search their own notes.
- **R3.** A future hosted/team deployment must support real authentication/authorization, with a
  fail-closed default (never "fix" a refusing-to-start auth check with an anonymous-access escape
  hatch).
- **R4.** Tool/resource/prompt design must stay within agent-friendly limits (small, focused tool
  count per ADR-001); MCP "prompts" should be used for guided multi-step workflows, so behavior is
  consistent across Copilot, Claude, and Cursor.
- **R5.** Configuration must be discoverable/standard (a checked-in `.mcp.json`/`mcp.json`
  equivalent).
- **R6.** Must not require every MCP client integration to reimplement business logic — the same
  underlying packages (ADR-001) back every transport.

### Constraints

- **C1.** The MCP spec supports both stdio and Streamable HTTP transports, but not every harness
  supports both equally well or at the same spec version — track the spec, do not fork it.
- **C2.** Hosted HTTP mode requires solving auth (OAuth), nontrivial scope that must not be assumed
  free.
- **C3.** No mandatory paid infrastructure for the local path (same zero-budget constraint as prior
  ADRs).

## Alternatives Considered

### Alternative A — Local-only stdio transport (v1 scope)

Every server from ADR-001 runs as a local subprocess launched by the harness, configured via a
checked-in `.mcp.json`/`mcp.json`; no built-in auth (trust = "you can run a process on this
machine"); ChatGPT/hosted use is explicitly out of scope for now.

| Dimension | Assessment |
|---|---|
| Advantages | Simplest possible implementation (FastMCP's stdio mode is the default, least-code path); matches how the reference workshop repo itself ships (`.mcp.json` plus stdio servers); zero auth complexity to build or secure incorrectly; fastest to ship and validate core product value before investing in hosting; trivially satisfies R2, and R1 for Copilot/Claude/Cursor specifically |
| Disadvantages | Does not satisfy the ChatGPT/"future agent ecosystems" part of R1 today — an explicit, named gap versus the stated vision; no team/shared-memory story (each user's vault/process is local and isolated); the "authentication abstraction" requirement risks being skipped entirely rather than actually designed |
| Complexity | Low |
| Cost | $0 |
| Maintainability | High — least code, least surface |
| Scalability | Not applicable by design (single local user) |
| Security considerations | Smallest attack surface (no network listener at all); relies entirely on OS-level process/file permissions, appropriate for a local-only tool |
| MCP compatibility | Excellent for stdio-capable clients (Copilot, Claude Code/Desktop, Cursor); incompatible with HTTP-only clients (notably ChatGPT connectors) as currently scoped |
| GitHub Copilot compatibility | Excellent — exactly the pattern Copilot's MCP support expects today |

**Technical Risks:** "Authentication abstraction" may end up undesigned if it is never exercised by
a second implementation.

**Operational Risks:** No path to ChatGPT/hosted use without a later redesign if this is treated as
the permanent end state rather than a deliberate first phase.

### Alternative B — Dual-mode servers behind a pluggable `AuthProvider`

The same server code runs as stdio locally and as a local/hosted Streamable-HTTP server behind an
`AuthProvider` abstraction (no-op locally, real OAuth2/OIDC when hosted), using FastMCP's built-in
support for both transports and open standards rather than a specific vendor's SDK.

| Dimension | Assessment |
|---|---|
| Advantages | Fully satisfies R1, including ChatGPT and any future HTTP-based agent ecosystem, without maintaining two codebases; satisfies R3 (fail-closed hosted auth) while still satisfying R2 (no-op local auth); this *is* what "authentication abstraction" means; incremental adoption — ship stdio-only first (functionally equal to Alternative A), add the HTTP+auth adapter later without breaking anything, since it is additive |
| Disadvantages | More code paths to test (two transports × auth on/off); requires disciplined interface design so tool implementations never assume a transport, or the abstraction leaks; hosted mode reintroduces real operational cost/responsibility the moment anyone turns it on — deferred, not eliminated |
| Complexity | Medium — FastMCP supports both transports natively; the `AuthProvider` abstraction is the main new design surface |
| Cost | $0 while local-only; nonzero (a small VM/container) only if/when hosted mode is actually enabled — opt-in, not default |
| Maintainability | Medium — two transports to keep working, bounded by a clear interface contract |
| Scalability | Good — scales into a real team/hosted product without a rewrite, without forcing that complexity on day-one local users |
| Security considerations | Strong if the `AuthProvider` is fail-closed by default (the server refuses to start in "hosted" mode without valid auth config) and mutating tools can be disabled via a read-only mode/env flag |
| MCP compatibility | Excellent across the widest client set (stdio clients and HTTP/OAuth clients) |
| GitHub Copilot compatibility | Excellent — Copilot uses the stdio path today, and the same server is already ready if/when remote MCP scenarios matter |

**Technical Risks:** A thin `AuthProvider` with only a no-op implementation is an untested,
effectively dead abstraction until a second, real implementation exists.

**Operational Risks:** Hosted mode, once enabled, brings genuine ongoing responsibility (uptime,
certificate/OAuth client management) that must be resourced when it is turned on, not before.

### Alternative C — Hosted-HTTP-first

Ship primarily as a remote HTTP MCP service (self-hosted by the user, e.g., one container) with
OAuth from day one; local stdio mode is secondary or absent.

| Dimension | Assessment |
|---|---|
| Advantages | One deployment target to document and support well; naturally satisfies R1 fully for any HTTP-capable client, including ChatGPT; centralizes auth/allowlisting/rate-limiting/observability in one place; best fit if the ambition is closer to "your personal research server reachable from anywhere," matching Second Brain's own framing |
| Disadvantages | Directly contradicts the local-first/zero-mandatory-infra constraint carried through every prior ADR and the project's explicit local-first design principle; makes hosting/auth a day-one tax for every user, including the solo local user this project's stated persona centers on; much higher onboarding friction than Alternative A/B's "just run it"; largest security surface by default (an always-on network listener) even for users who never need multi-device/team access |
| Complexity | High relative to actual near-term need |
| Cost | Nonzero by default (an always-on host, even if minimal) — violates the zero-mandatory-infra constraint as the *default* path, not just as an opt-in |
| Maintainability | Medium — one deployment target, but that target's auth/TLS/uptime is now mandatory work from the start |
| Scalability | Very good, but solving for scale/multi-tenant before the local single-user experience is validated is a premature-optimization risk the reference workshop material explicitly warns against |
| Security considerations | Can be very strong (matches Alternative B's fail-closed model), but the stakes are higher from day one since it is always network-exposed |
| MCP compatibility | Excellent (broadest client support), at the cost of making that breadth mandatory rather than opt-in |
| GitHub Copilot compatibility | Works, but is a heavier-weight integration path for what is, for most Copilot users, a per-repo/per-workspace local tool need |

**Technical Risks:** Building a correct OAuth/allowlist flow well enough to trust as the *only*
access path is a substantial, security-critical engineering effort to get right on day one.

**Operational Risks:** An always-on, network-exposed service is mandatory infrastructure and a
mandatory security responsibility from the first release, disproportionate to a largely unvalidated
product at this stage.

## Skeptical Review (Grill Me)

Is ChatGPT support (part of R1) actually a near-term requirement, or an aspirational vision bullet?
If no concrete user demand exists yet, Alternative C's cost is being paid for a hypothetical client.
"Vision says ChatGPT" should not silently justify Alternative C's mandatory hosting tax — Alternative
B defers that cost until demand is real, the more defensible reading of "MCP-native agent
interoperability" as a capability rather than a mandated deployment default. Second,
"authentication abstraction" is easy to under-design: a thin `AuthProvider` interface with only one
real implementation (no-op) risks being an untested, dead abstraction. Alternative B should be
required to ship with at least two implementations (no-op plus one real OAuth2/OIDC provider)
before being called "done," specifically to avoid the "abstraction that only ever has one
implementation" smell. Third, "fail-closed" is only as good as its test coverage — an explicit
acceptance test ("the hosted server refuses to start with missing/invalid auth config") should be a
concrete, checkable spec, not just prose intent. Fourth, a hidden risk shared by *all* options for
the local path: stdio-launched local servers inherit the harness's OS user permissions with no
sandboxing by default — a compromised or malicious MCP tool (a supply-chain risk in a dependency)
has the same blast radius as the user running their editor. This should be named as an accepted
risk explicitly, mitigated by dependency pinning/lockfiles and the minimal per-server credential
scoping already established in ADR-001. Fifth, on vendor lock-in: choosing a specific OAuth
provider/SDK for Alternative B/C's real `AuthProvider` implementation is a smaller, separate
decision that deserves its own future ADR when hosted mode is actually built, not something to
pre-decide here.

## Decision

### Recommended Option

**Alternative B** (dual-mode: stdio by default, optional HTTP+auth adapter), with Alternative A as
the literal v1 shipping scope (stdio-only) and the HTTP/OAuth adapter explicitly deferred to a later
phase gated on real demand — build B's abstraction, ship A's scope first.

### Justification

This preserves every constraint validated in ADR-001/ADR-002 (zero mandatory infrastructure,
local-first), fully satisfies the stated cross-agent vision without paying for it before it is
needed, and avoids both Alternative A's silent capability gap (no path to HTTP clients at all) and
Alternative C's premature operational tax.

### Migration Path

1. Ship all ADR-001 servers as stdio-only (FastMCP default), with a checked-in example
   `mcp.json`/`.vscode/mcp.json` documenting Copilot/Claude/Cursor setup.
2. Design the `AuthProvider` interface and a transport-agnostic tool-registration pattern so tool
   implementations never branch on transport.
3. Ship a no-op `AuthProvider` (local mode) and write the acceptance test that a "hosted" mode
   configuration without a real provider fails closed at startup — turning the fail-closed principle
   into an enforced spec, not just documentation.
4. When real hosted/team demand exists, implement one real `AuthProvider` (OAuth2/OIDC) and the
   Streamable-HTTP transport adapter, reusing FastMCP's built-in support; add a read-only,
   env-gated mode for mutating tools.
5. Document a self-hosted deployment recipe (a single container) as the default hosted path, keeping
   any specific managed-hosting recommendation as an example, not a dependency.

### Future Evolution Path

Once hosted mode exists, ADR-001's deferred gateway alternative becomes attractive again as the
place to put cross-server auth/rate-limiting/tool-curation once there are multiple hosted servers to
front — revisit that deferred alternative at that time instead of re-deciding topology from scratch.

---

*This ADR follows the [Chieko ADR process](README.md).*
