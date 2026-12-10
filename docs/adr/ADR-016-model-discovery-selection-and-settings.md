# ADR-016

Model Discovery, User Selection, and Layered Settings (`settings.json` + SQLite Catalog Cache)

## Status

Proposed <!-- 2026-12-10. Clarifies ADR-014 R2 (see "Relationship to other ADRs"). No implementation yet. -->

## Context

### Problem Statement

BYOK mode (ADR-009) now has a working executor path: `chieko_executor::byok::{LlmRouter, ByokRunner,
ByokProvider}` over `kit-llm` + `kit-router` (see
`docs/rust-migration/parallel/byok-wiring-report.md`). Nothing yet says **which models** a user
runs. Today the only option would be hard-coding model ids or reading ad hoc environment variables
(`env.example` reserves `*_API_KEY` names, and no binary reads them). Model ids change every few
months and differ per provider; users should not have to copy ids from vendor docs.

The owner asked for this flow (2026-12-10): **the provider API lists the available models, the user
picks from that list, and the choice is stored in a VS Code-style settings file or in SQLite.**

If this is not decided, every surface (CLI, web, a future desktop UI) will invent its own model
configuration, and secrets will drift into config files.

### Architectural Context

- **ADR-009** — BYOK is the opt-in mode; tool-first (harness) mode needs no keys and is unaffected.
- **ADR-011** — `chieko.db` is the data contract shared with the legacy Python code
  (`crates/store/src/schema.rs`, `PRAGMA user_version = 1`). Adding tables there changes that
  contract.
- **ADR-013** — secure by default: HTTPS, an SSRF guard, no secrets in logs, fail closed.
- **ADR-014** — `kit-llm` (`LlmProvider`, `Capabilities` with `Support::{Supported, Unsupported,
  Unknown}`, `CapabilityTable`) and `kit-router` (`ModelCandidate`, `RoutePolicy`). R2 says
  capabilities are "declared per `(provider, model)` — never inferred from provider name or
  `/models` alone".
- Existing config: `crates/core/src/config.rs` (`ChiekoConfig::from_env`, `CHIEKO_*` variables,
  defaults under `~/.chieko/`, deliberately **does not read `.env`**).
- Serde shapes already exist: `kit_llm::Capabilities` and `Support` (snake_case),
  `kit_router::{ModelCandidate, TaskKind, Locality, PrivacyClass}` (snake_case).

#### Verified facts about provider "list models" endpoints (primary pages, read 2026-12-10)

| Provider | Endpoint | Pagination | Useful fields per model | Status |
|---|---|---|---|---|
| OpenAI | `GET https://api.openai.com/v1/models`, `Authorization: Bearer` | none (`object: "list"`, `data`) | `id`, `created`, `owned_by`, `shutdown_date` — **no** limits, pricing or capabilities | confirmed (developers.openai.com reference) |
| Anthropic | `GET https://api.anthropic.com/v1/models`, `x-api-key` + `anthropic-version` | cursor: `after_id`/`before_id`/`limit` (1–1000, default 20); response `has_more`, `first_id`, `last_id`; `lifecycle[]` filter, retired excluded by default | `id`, `display_name`, `created_at`, `lifecycle`, `deprecated_at`, `retires_at`, `max_input_tokens`, `max_tokens`, `capabilities` (incl. `structured_outputs`, `image_input`, `thinking`…) — **no** pricing | confirmed (platform.claude.com/docs/en/api/models/list) |
| Gemini | `GET https://generativelanguage.googleapis.com/v1beta/models` | `pageSize` (default 50, max 1000), `pageToken`; response `nextPageToken` | `name` (`models/{id}`), `displayName`, `inputTokenLimit`, `outputTokenLimit`, `supportedGenerationMethods`, `thinking` — **no** pricing | confirmed (aistudio.google.com/api-reference/models/list-models). The page's example passes the key as `?key=`; the header form used by `GeminiAdapter` (`x-goog-api-key`) is **not confirmed for this endpoint** |
| OpenRouter | `GET https://openrouter.ai/api/v1/models` | `offset`/`limit` (default 500, max 1000); omitting both returns the full list | `id`, `name`, `context_length`, `pricing` (strings), `supported_parameters`, `architecture`, `top_provider.max_completion_tokens` | endpoint confirmed. The model schema was partly read from a summary of a long page, and the **pricing unit is not confirmed** |
| xAI | — | — | — | **not confirmed**: the current API reference page has no list-models section |
| NVIDIA NIM | `GET /v1/models` on the container ("List models currently loaded…") | not documented | not documented | self-hosted endpoint confirmed. Hosted `integrate.api.nvidia.com` listing, auth and fields **not confirmed** |

Takeaway: listings range from "just ids" (OpenAI) to "ids + limits + declared capabilities"
(Anthropic), and some providers have no confirmed listing. **Manual model entry must be a
first-class path, not a fallback hack.**

### Requirements

- **R1.** A user can list the models each configured provider offers, using that provider's API,
  and pick one or more for BYOK use without typing ids from vendor docs.
- **R2.** Every provider also supports **manual entry** of a model id (providers without a listing
  endpoint, private deployments, ids not yet listed).
- **R3.** The user's choices persist across runs in a human-readable, diffable, hand-editable file
  with editor validation and autocompletion (JSON Schema), layered like VS Code: user scope, then
  workspace scope.
- **R4.** **No secret is ever stored** in the settings file or the catalog cache. Keys are
  referenced indirectly (`{"env": "OPENAI_API_KEY"}`). The cache stores redacted provider responses
  only.
- **R5.** Workspace-scope settings **cannot** change where a key is sent: provider definitions
  (`base_url`, key reference, loopback opt-in) are user-scope only. This blocks key exfiltration by
  a cloned repository, the same threat VS Code's Workspace Trust addresses.
- **R6.** Discovery results are cached locally with a fetch timestamp. Listing, filtering and
  selecting work offline from the cache. A failed refresh never deletes the previous catalog.
- **R7.** Capabilities stay explicit (ADR-014 R2). A capability the provider's own API declares
  per model (Anthropic `capabilities`, OpenRouter `supported_parameters`) may be **offered** at
  selection time. It becomes effective only when written into the settings file. Selected models
  without declarations stay `Unknown`, and BYOK then asks for plain text and extracts JSON, as it
  already does.
- **R8.** The selection maps deterministically to `kit_router::ModelCandidate`s: order in the list
  is priority, `tasks` restrict routing, locality is explicit, and costs come from settings or a
  confirmed catalog price.
- **R9.** Every value shown by `chieko models show` reports its source (default, user file,
  workspace file, CLI flag), as `git config --show-origin` does.
- **R10.** If a selected model disappears from a fresh listing, or the listing marks it deprecated
  or retired, the user gets a warning. The selection is never silently changed.

### Constraints

- **C1.** No secret in any file Chieko writes. Keys come only from the process environment for now.
  OS keychain support is a separate future decision.
- **C2.** Do not touch `chieko.db` or the ADR-011 schema. The catalog lives in its own SQLite file.
- **C3.** No live network in CI (ADR-014 C2). Listing parsers are tested with recorded, redacted
  fixtures. Pagination is tested with multi-page fixtures.
- **C4.** All listing calls go through the existing `kit-llm` transport: SSRF guard, response-size
  limit and redaction are reused, not re-implemented.
- **C5.** Do not enable `serde_json/preserve_order` workspace-wide. Feature unification would change
  serialization order in other crates and their golden tests.
- **C6.** Keep `kit-*` crates free of `chieko-*` dependencies (`scripts/check-kit-independence.sh`).
- **C7.** Rust conventions of the workspace: edition 2024, no `unsafe`, no
  `unwrap`/`expect`/`panic`/`println!` outside tests, and no `dyn` where an enum works.

## Alternatives Considered

### Alternative A — Layered `settings.json` (choices) + separate SQLite catalog cache (discovery)

User choices live in JSON files: user scope at `~/.chieko/settings.json`, workspace scope at
`./.chieko/settings.json`, with a published JSON Schema. Provider listings live in a cache at
`~/.chieko/cache/models.db`. CLI commands refresh the cache and edit the settings.

| Dimension | Assessment |
|---|---|
| Advantages | Choices are reviewable, diffable and versionable. VS Code autocompletion and validation come from `$schema`. The cache is disposable and can hold hundreds of models (OpenRouter) without bloating config. Uses dependencies the workspace already has (`serde_json`, `rusqlite`) |
| Disadvantages | Two storage mechanisms. Plain `serde_json` rejects comments, and rewriting the file reorders keys alphabetically (C5) |
| Complexity | Medium: settings loader + merge, catalog store, 3–4 listing parsers, CLI commands |
| Cost | $0 |
| Maintainability | High: each piece is small and owned. Parsers are fixture-tested per provider |
| Scalability | Fine for thousands of models. Indexed SQLite queries for filtering |
| Security considerations | Indirect key references. Provider definitions are user-scope only (R5). The cache stores redacted data |
| MCP compatibility | Neutral: harness mode doesn't read model settings. A future MCP tool could expose a read-only catalog |
| GitHub Copilot compatibility | N/A (BYOK path) |

**Technical Risks:** listing payloads drift (mitigated by tolerant parsing that keeps unknown fields
in `extra`, plus fixtures). Key reordering on CLI rewrite annoys hand editors (mitigated by writing
only when the user runs an editing command, and documenting it).
**Operational Risks:** users edit the user file and the workspace file and get confused about
precedence (mitigated by R9).

### Alternative B — Everything in SQLite (choices and catalog), managed only through the CLI or web UI

| Dimension | Assessment |
|---|---|
| Advantages | One storage mechanism. Transactional updates. No parsing or merge code |
| Disadvantages | Choices are invisible and not diffable. No hand editing, no editor schema, no workspace layering. If done in `chieko.db`, it breaks C2/ADR-011 |
| Complexity | Low–medium |
| Cost | $0 |
| Maintainability | Medium: every change needs a CLI or UI path |
| Scalability | High |
| Security considerations | Same key indirection is possible. No workspace threat, because there is no workspace layer |
| MCP compatibility | Neutral |
| GitHub Copilot compatibility | N/A |

**Technical Risks:** schema migrations for user preferences. **Operational Risks:** support burden
("what is configured?" needs a command every time). It fails R3.

### Alternative C — Layered TOML settings (`toml_edit`) + SQLite catalog cache

The same split as A, but `settings.toml`, edited with `toml_edit`, which preserves comments and
formatting on programmatic rewrite.

| Dimension | Assessment |
|---|---|
| Advantages | Comments survive CLI edits. Idiomatic in the Rust ecosystem. `docs/research/llm-provider-compatibility-and-voice-roadmap.md` §4.4 already sketches TOML |
| Disadvantages | Not the VS Code style the owner asked for. Editor schema support exists (Taplo) but is less universal. Two new dependencies (`toml`, `toml_edit`) |
| Complexity | Medium (same as A) |
| Cost | $0 |
| Maintainability | High |
| Scalability | Same as A |
| Security considerations | Same as A |
| MCP compatibility | Neutral |
| GitHub Copilot compatibility | N/A |

**Technical Risks:** two TOML crates to keep aligned. **Operational Risks:** none beyond A.

### Alternative D — Curated model list shipped in the binary, no discovery

| Dimension | Assessment |
|---|---|
| Advantages | Capabilities and prices can be curated and tested. Works offline from day one |
| Disadvantages | Stale within weeks. Every new model needs a release. Cannot cover OpenRouter's hundreds of models or private deployments. Fails R1 |
| Complexity | Low |
| Cost | Ongoing maintainer time |
| Maintainability | Low (release treadmill) |
| Scalability | Poor |
| Security considerations | Smallest network surface |
| MCP compatibility | Neutral |
| GitHub Copilot compatibility | N/A |

**Technical Risks:** wrong data presented as authoritative. **Operational Risks:** the release
cadence is tied to vendors. *Kept as a complement:* a small curated `CapabilityTable` may still
pre-declare capabilities for well-known models (an ADR-014 decision, not this one).

## Skeptical Review (Grill Me)

- **"Discovery proves availability, not capability."** OpenAI's listing returns only ids, so a
  listed model may not support the Chat/Responses API Chieko uses (embeddings, audio and moderation
  models appear in the same list). Mitigation: listing filters per provider (Gemini
  `supportedGenerationMethods` contains `generateContent`; OpenRouter `output_modalities` text). For
  OpenAI there is no reliable filter, so the picker shows everything, and `chieko models check` can
  send an optional, explicit one-token probe. That probe costs money and is never automatic.
- **Anthropic now declares capabilities in its listing. Does that violate ADR-014 R2?** R2 forbids
  *inference* ("from provider name or `/models` alone"). A field the vendor states for that exact
  model is a declaration, not an inference, but it is still remote data that can be wrong or change.
  Hence R7: it is offered at selection and written into the user's settings, where it becomes an
  explicit, reviewable declaration. This ADR records that clarification of R2.
- **Workspace settings are an exfiltration vector.** A malicious repo could ship
  `.chieko/settings.json` pointing `openai.base_url` at an attacker host, and the user's real
  `OPENAI_API_KEY` would be sent there. R5 makes provider definitions user-scope only, and the
  loader **fails closed** with an explicit error naming the offending key, rather than ignoring it.
  A workspace file may only pick among user-defined providers (`llm.models`, `llm.privacy`,
  `llm.budget_micros`, …).
- **The `{"env": NAME}` indirection can name any variable** (for example `AWS_SECRET_ACCESS_KEY`)
  and send it as an LLM key. The risk is accepted only because provider definitions are user-scope
  (R5): the user authored it. The value is never logged. Errors print the variable *name*, never the
  value.
- **Key-in-query for Gemini.** The listing page shows `?key=`. URLs end up in logs and proxies, so
  the implementation must send `x-goog-api-key`, as `GeminiAdapter` already does. If the fixture
  test shows the header is rejected for `models.list`, record that and redact the query in all error
  paths before using `?key=`.
- **Prices.** Only OpenRouter returns pricing, and its unit is not yet confirmed from the primary
  page. Converting a wrong unit would make `RoutePolicy` budgets wrong by orders of magnitude. Prices
  from the catalog are therefore **only suggestions** shown in the picker, and become effective only
  when written into settings. Without a price the budget cap has no effect for that model, and
  `models show` says so.
- **Rewriting JSON loses comments and reorders keys.** Plain `serde_json` cannot round-trip
  comments, and enabling `preserve_order` is excluded by C5. Accepted for v1: the CLI edits only the
  `llm.models` array of the **user** file, rewrites atomically, and refuses to write if the file
  changed since it was read. If comment preservation becomes a requirement, move to Alternative C
  (`toml_edit`) or add a comment-preserving JSONC editor. Both are explicit triggers below.
- **Cache staleness.** A model can be retired between refresh and use. The provider error at call
  time (404/400) is already handled by `classify` → `BadRequest` → abort. `chieko models check`
  surfaces it earlier (R10).
- **Pagination loops.** A buggy or hostile endpoint could return the same cursor forever. Listing is
  bounded by `MAX_PAGES = 20` and `MAX_MODELS = 5_000`, and a repeated cursor is an error.

## Decision

### Recommended Option

**Alternative A**, with these specifics:

**Files and precedence** (lowest to highest): built-in defaults < user file
(`$CHIEKO_SETTINGS_PATH`, else `~/.chieko/settings.json`) < workspace file
(`./.chieko/settings.json` in the current directory only, no walk-up) < CLI flags. Objects merge by
key. Arrays (`llm.models`) are **replaced**, not concatenated, as in VS Code. Strict JSON (no
comments) in v1. Keys are dotted top-level names, as in VS Code. Fields are snake_case, so they
reuse the existing serde types of `kit-llm`/`kit-router` without a mapping layer.

```json
{
  "$schema": "https://chieko.local/schemas/settings-v1.json",
  "llm.providers": {
    "anthropic":  { "kind": "anthropic", "api_key": { "env": "ANTHROPIC_API_KEY" } },
    "openrouter": { "kind": "openai", "preset": "openrouter", "api_key": { "env": "OPENROUTER_API_KEY" } },
    "local":      { "kind": "openai", "api": "chat_completions", "base_url": "http://127.0.0.1:1234/v1",
                    "allow_loopback": true, "locality": "local" }
  },
  "llm.models": [
    { "id": "main",  "provider": "anthropic", "model": "claude-sonnet-5-5", "tasks": ["deep", "judge"],
      "capabilities": { "json_schema_strict": "supported" } },
    { "id": "quick", "provider": "anthropic", "model": "claude-haiku-5-5",  "tasks": ["quick"] },
    { "id": "spare", "provider": "openrouter", "model": "<id-from-catalog>", "tasks": ["quick", "deep"],
      "input_cost_per_1k_micros": 300, "output_cost_per_1k_micros": 1500 }
  ],
  "llm.privacy": "any",
  "llm.budget_micros": 2000000,
  "llm.max_output_tokens": 4096,
  "llm.catalog.ttl_hours": 24
}
```

- `$schema`: the loader ignores it. `chieko settings schema` writes the schema file locally, and the
  user points `$schema` at that path. No network fetch is needed (the URL above is a placeholder id).
- **User-scope-only keys:** `llm.providers` (whole object). The workspace file is rejected if it
  contains it.
- Each `llm.models[]` entry maps to `ModelCandidate`:
  - `priority` = index in the array.
  - `locality` comes from the entry, else from the provider. There is **no default**, matching
    `kit_router::Locality`.
  - `context_window` comes from the entry, else from the catalog, else it is a configuration error.
  - `capabilities` goes into the provider's `CapabilityTable`.

**Catalog cache:** `~/.chieko/cache/models.db` (or `$CHIEKO_CACHE_DIR/models.db`), separate from
`chieko.db` (C2):

```sql
CREATE TABLE IF NOT EXISTS catalog_fetch (
  provider_id TEXT PRIMARY KEY, fetched_at TEXT NOT NULL, ok INTEGER NOT NULL,
  error TEXT, model_count INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS catalog_models (
  provider_id TEXT NOT NULL, model_id TEXT NOT NULL, display_name TEXT,
  context_window INTEGER, max_output_tokens INTEGER, lifecycle TEXT NOT NULL DEFAULT 'unknown',
  declared_capabilities TEXT NOT NULL DEFAULT '{}',  -- JSON, kit_llm::Capabilities shape
  price_hint TEXT,                                   -- JSON as returned, never used for routing
  extra TEXT NOT NULL DEFAULT '{}',                  -- remaining fields, redacted
  fetched_at TEXT NOT NULL,
  PRIMARY KEY (provider_id, model_id));
-- PRAGMA user_version = 1
```

A refresh replaces one provider's rows inside a single transaction, and only on success. A failure
updates `catalog_fetch` (`ok = 0`, `error`) and keeps the old rows (R6).

**Discovery contract** in `kit-llm` (no `chieko-*` dependency, C6):

```rust
pub struct ModelInfo {
    pub provider: ProviderId,
    pub id: ModelId,                    // Gemini: "models/" prefix stripped
    pub display_name: Option<String>,
    pub context_window: Option<u32>,    // Anthropic max_input_tokens, Gemini inputTokenLimit, OpenRouter context_length
    pub max_output_tokens: Option<u32>, // Anthropic max_tokens, Gemini outputTokenLimit, OpenRouter top_provider.max_completion_tokens
    pub lifecycle: Lifecycle,           // Active | Deprecated | Retired | Unknown
    pub declared: Capabilities,         // only fields the API states; everything else Unknown
    pub price_hint: Option<serde_json::Value>,
    pub extra: serde_json::Map<String, serde_json::Value>,
}

pub trait ModelLister {
    fn list_models(&self) -> impl Future<Output = Result<Vec<ModelInfo>, ProviderError>> + Send;
}
```

The trait is implemented for `OpenAiWireAdapter` (`GET {base}/models`; OpenRouter offset paging),
`AnthropicAdapter` (cursor paging via `after_id = last_id` while `has_more`) and `GeminiAdapter`
(`pageToken`, filtered by `supportedGenerationMethods`). `ByokProvider` delegates. xAI and hosted
NIM go through the OpenAI-wire path. If they return 404, the error is reported as
`ProviderError::Unsupported("listing")`, and the user is pointed to manual entry (R2).

**CLI** (`chieko models …`):

| Command | Effect |
|---|---|
| `refresh [--provider ID]` | Lists via the API and updates the cache. Prints count and failures per provider |
| `list [--provider ID] [--filter TEXT] [--include-retired]` | Reads the cache only (no network) |
| `select` | Interactive numbered picker on a TTY (no new dependency). Non-TTY requires flags. Writes `llm.models` in the user file |
| `add PROVIDER MODEL --id ID --tasks quick,deep [--locality …]` | Manual entry (R2). Writes the user file |
| `remove ID` | Removes an entry. Writes the user file |
| `show` | Effective merged settings with the source of each value (R9); key references are shown as names |
| `check [--probe]` | Compares the selection with the cache (missing, deprecated, retired: R10). `--probe` sends one minimal request per selected model, explicitly and at a cost |
| `chieko settings schema [--out PATH]` | Writes the JSON Schema for editor validation |

### Justification

Alternative A is the only option that meets R1–R10 without new dependencies and without touching
the ADR-011 contract. It matches the owner's request for VS Code style. It separates data with
different lifecycles: small, user-authored, long-lived choices versus large, machine-fetched,
disposable listings. C was a close second: it wins on comment preservation and is the named
migration target if that becomes a requirement.

### Relationship to other ADRs

- **Clarifies ADR-014 R2:** a capability declared by the provider's API *for that exact model* may
  be proposed to the user. It becomes effective only once written into user settings. Inference from
  provider name or id patterns remains forbidden.
- **ADR-009:** affects BYOK only. Harness mode reads none of this.
- **ADR-011:** untouched (separate cache file).
- **ADR-013:** R4/R5 and the fail-closed workspace rule implement its defaults for this surface.
- Out of scope here: logging `RouteDecision`/`RouteTrace` into the event log (ADR-010/014 follow-up).

### Non-goals

- Storing keys anywhere, OS keychain integration, or loading `.env` files.
- Migrating existing `CHIEKO_*` environment configuration into `settings.json`.
- Web UI or desktop UI for selection (they should reuse the same crate API later).
- Automatic capability probing, automatic model switching, or "pick the best model for me".
- Remote or shared (team) settings.

### Implementation Plan

1. **`crates/kit/llm`**: add `src/models.rs` with `ModelInfo`, `Lifecycle`, `ModelLister`, and
   per-adapter parsers as pure functions (`parse_openai_models(&Value)`,
   `parse_anthropic_page(&Value) -> (Vec<ModelInfo>, Option<String>)`, `parse_gemini_page`,
   `parse_openrouter_models`). Implement `ModelLister` on the three adapters using the existing
   `Transport`: GET support, SSRF guard, size limit, redaction. Enforce `MAX_PAGES`/`MAX_MODELS` and
   detect repeated cursors. Tests: one recorded, redacted fixture per provider in
   `crates/kit/llm/tests/fixtures/models/`, multi-page fixtures for Anthropic and Gemini, a
   repeated-cursor test, and a "no key in error text" test.
2. **New crate `crates/settings` (`chieko-settings`)**, depending on `kit-llm`, `kit-router`,
   `serde`, `serde_json`, `rusqlite` and `thiserror`:
   - `schema.rs`: types `Settings`, `ProviderSettings`, `ModelSettings`, `KeyRef { env }`, and JSON
     Schema generation, hand-written as a `serde_json::Value` to avoid a new `schemars` dependency.
   - `load.rs`: read user, then workspace, then merge with origins. Reject `llm.providers` in
     workspace scope with `SettingsError::WorkspaceForbidden { key }`.
   - `write.rs`: edit only `llm.models` in the user file. Atomic write (temp file in the same
     directory + rename). Refuse if the content hash changed since load.
   - `catalog.rs`: the cache DB (schema above), `refresh(provider_id, Vec<ModelInfo>)` in one
     transaction, `record_failure`, `query(filter)`.
   - `resolve.rs`: settings + env → `Vec<ModelCandidate>` + per-provider `CapabilityTable` + adapter
     construction (`ByokProvider`). Reads `std::env::var(name)` only here. Errors name the variable,
     never the value.

   Tests: merge precedence, array replacement, workspace rejection, atomic write under a concurrent
   change, candidate mapping (priority = index, explicit locality, missing `context_window` error),
   and catalog refresh failure keeping old rows.
3. **`crates/executor`**: no change in API. `chieko-settings` builds `LlmRouter<ByokProvider>` with
   the existing builders (`with_candidate`, `with_privacy`, `with_budget_micros`,
   `with_max_output_tokens`).
4. **`crates/cli`**: the `models` and `settings schema` subcommands above, plus a `--byok` research
   path that loads settings and runs `ByokRunner`. CLI tests use a temp `HOME`/`CHIEKO_SETTINGS_PATH`
   and a pre-filled cache (no network).
5. **Docs**: update `env.example` (keys stay in env; models move to settings), `crates/README.md`,
   `MEMORY.md`, and the ADR index. Add `docs/settings.md` with the schema reference.
6. **Owner verification (manual, real keys):** run `chieko models refresh` against
   Anthropic/OpenAI/Gemini/OpenRouter. Record redacted fixtures from those responses. Confirm the
   OpenRouter pricing unit and the Gemini header auth on `models.list`.

### Verification

- [ ] `cargo test -p kit-llm`: each listing parser passes against its recorded fixture. Pagination
      stops at `has_more = false` / missing `nextPageToken`. Repeated cursor → error.
      `MAX_PAGES`/`MAX_MODELS` enforced.
- [ ] No test or fixture contains a real key. `grep` for `sk-`, `x-api-key:` values and `?key=` in
      fixtures returns nothing.
- [ ] `cargo test -p chieko-settings`: a workspace file containing `llm.providers` fails with an
      error naming the key. User + workspace merge order and array replacement are covered.
- [ ] Catalog: a failed refresh leaves the previous rows intact, and `catalog_fetch.ok = 0` records
      the error.
- [ ] Mapping: the same settings always produce the same `Vec<ModelCandidate>` (ordering =
      priority). Missing locality or context window → explicit error.
- [ ] `chieko models list` works with the network disabled once the cache exists.
- [ ] `chieko models show` prints the origin of every effective value, and key references as names
      only.
- [ ] `scripts/check-kit-independence.sh` stays OK. `serde_json` features unchanged.
- [ ] Manual (owner): one real `refresh` per provider with keys from the environment. Pricing unit
      and Gemini header auth confirmed and recorded in `docs/research/verificacao-fatos-externos.md`.

### Future Evolution Path

- **Move to Alternative C (`toml_edit`) or a JSONC editor** if users ask for comments that survive
  CLI edits, or if hand-edited files get reordered too often.
- **Add OS keychain key references** (`{"keychain": "chieko/openai"}`) through a separate ADR when
  env-only keys become a support issue.
- **Expose the catalog through a read-only MCP tool or the web UI** once the CLI flow is stable.
- **Curated capability defaults** (`CapabilityTable` shipped in `kit-llm`) if the `Unknown`-by-default
  experience is too degraded for common models. That is an ADR-014 decision.

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
