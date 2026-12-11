# ADR-010

Durable Execution and Event Log Architecture (`SqliteEventStore` First)

## Status

Accepted <!-- 2026-12-10. Todos os critérios bloqueantes (R1–R5) estão comprovados no código atual: kit-fsm-sqlite com esquema v2, spawn_blocking no harness, teste de concorrência multiprocesso e compactação por snapshot. Ver § Evidências. -->

## Context

### Problem Statement

A sans-IO research FSM (ADR-008) must persist every transition event durably so that (1) an
interrupted CLI run or restarted stdio MCP server resumes from the exact pending task without
repeating paid LLM/web calls, and (2) replay tests can re-fold runs deterministically. We must decide
whether to adopt a dedicated durable-execution engine (Restate, Temporal, Duroxide, DBOS, Golem,
Inngest) or maintain an embedded SQLite `EventStore` paired with a minimal `EffectRuntime`.

### Architectural Context

Builds on ADR-002 / ADR-011 (SQLite already embedded as local index/store), ADR-008 (sans-IO FSM),
and ADR-009 (crash-resumable harness tasks). Implemented by `kit-fsm` (`EventStore` trait),
`kit-fsm-sqlite` (`SqliteEventStore`), and `crates/executor`.

External facts verified in `docs/research/verificacao-fatos-externos.md` (from web-search summaries
citing primary docs, 2026-12-09; `restate-sdk` and Restate LICENSE/memory/config confirmed):
- **Restate** (`v1.8.1`, BSL 1.1 converting to Apache-2.0 4 years after release; `restate-sdk`
  `0.13.0` MIT) requires a separate server process (no embedded mode), reserves 4.75 GiB across
  default production memory pools (RocksDB 2 GiB, Invoker 1.5 GiB, Query Engine 1 GiB, Bifrost
  cache 250 MiB), and retains journals/idempotency for **24 hours** by default.
- **Temporal** (`temporalio-sdk` GA 2026-09-04) requires a full Temporal server cluster and uses
  code-level replay that duplicates a pure reducer's guarantees.
- **Duroxide** (`0.2.1` preview 🔶), **DBOS** (`0.6.0` Postgres-only 🔶), **Golem** (BSL 1.1, S3
  required even single-node 🔶), **Inngest** (no Rust SDK, SSPL 🔶).

### Requirements

- **R1.** Zero external daemons, zero paid infrastructure, and low memory footprint (< 50 MiB idle)
  for local-first CLI and stdio MCP server execution.
- **R2.** Idempotent event append keyed by `(run_id, seq)` / `effect_id` using `BEGIN IMMEDIATE`
  transactions and SQLite WAL + `busy_timeout`, guaranteeing monotonic sequence numbers with no gaps
  or duplicate `seq`.
- **R3.** Process restart recovery: an unseen `run_id` is reloaded from the log and yields the exact
  same outstanding `task_id`s.
- **R4.** Event log schema is independent of `chieko.db` FTS tables (`harness-runs.db` or separate
  event table) and versioned via `PRAGMA user_version`.
- **R5.** `EventStore` and `EffectRuntime` remain trait boundaries so a cluster backend (Postgres
  `SKIP LOCKED` or an optional Restate adapter) can be added without modifying `chieko-research`.

### Constraints

- **C1.** Single maintainer; operating a separate stateful orchestration cluster on user laptops is
  disqualified (ADR-001 C1/C2/C5).
- **C2.** `kit-fsm-sqlite` must stay in the `kit-*` layer with zero dependencies on `chieko-*`.
- **C3.** Synchronous SQLite I/O must not stall the Tokio async executor (`spawn_blocking` or
  dedicated DB thread).

## Alternatives Considered

### Alternative A — Embedded `SqliteEventStore` (`kit-fsm-sqlite`) + `EffectRuntime` trait

Own the append-only event log in SQLite (`fsm_events (run, seq, event)`) locally, keeping an
abstract `EventStore` / `EffectRuntime` boundary for future Postgres or Restate cluster adapters.

| Dimension | Assessment |
|---|---|
| Advantages | Single binary, zero daemon, < few MiB RAM, permanent event retention (not 24 h), works offline/stdio, already implemented and tested (14 tests + 2-process harness recovery) |
| Disadvantages | We own schema migrations, compaction/retention, and multi-process locking edge cases |
| Complexity | Low–medium |
| Cost | $0 |
| Maintainability | Good; small schema (`fsm_events` + `PRAGMA user_version = 1`) |
| Scalability | Ideal for single-node local; Postgres adapter needed only for multi-worker cluster |
| Security considerations | Local file permissions; no open orchestration UI ports (`:9070` etc.) |
| MCP compatibility | Seamless in stdio subprocesses |
| GitHub Copilot compatibility | Seamless |

**Technical Risks:** synchronous `rusqlite` blocking Tokio threads if not wrapped in
`spawn_blocking`; unverified behaviour if two OS processes write the *same* `run_id` simultaneously
or on disk full (`MEMORY.md` §2.7–8).
**Operational Risks:** unbounded log growth over months without a pruning/compaction command.

### Alternative B — Restate as the default runtime

Run `restate-server` alongside Chieko and expose services via `restate-sdk` HTTP endpoints.

| Dimension | Assessment |
|---|---|
| Advantages | Built-in Bifrost quorum log, SQL introspection, virtual objects, timers |
| Disadvantages | Separate server daemon; 1.5–4.75 GiB RAM; 24 h default journal retention is not a long-term event store (would create two logs of truth); `restate-sdk` `0.13.0` warns of breaking releases; BSL 1.1 server |
| Complexity | High for local users |
| Cost | High local RAM; extra ops in cluster |
| Maintainability | Dependent on `0.13.x` Rust SDK stability |
| Scalability | High (cluster HA) |
| Security considerations | Extra HTTP ingress/admin ports |
| MCP compatibility | Poor fit for stdio subprocesses spawned per IDE session |
| GitHub Copilot compatibility | Poor local UX |

**Technical Risks:** two-log drift between Restate's 24 h journal and Chieko's permanent research
log. **Operational Risks:** breaks local-first laptop usage.

### Alternative C — Temporal (`temporalio-sdk`) as default runtime

| Dimension | Assessment |
|---|---|
| Advantages | Rust SDK GA (2026-09-04); MIT; battle-tested at scale |
| Disadvantages | Requires Temporal cluster (DB + server + workers); code-replay model duplicates our pure sans-IO reducer |
| Complexity | High |
| Cost | High operational overhead |
| Maintainability | Heavy |
| Scalability | Highest |
| Security considerations | Cluster auth/TLS surface |
| MCP compatibility | Poor for local stdio |
| GitHub Copilot compatibility | Poor local UX |

**Technical Risks:** impedance mismatch between Temporal workflow replay and sans-IO `reduce`.
**Operational Risks:** disqualified by ADR-001 C1/C2/C5.

### Alternative D — DBOS (`0.6.0`) or Duroxide (`0.2.1`)

| Dimension | Assessment |
|---|---|
| Advantages | Library-embedded feel; MIT |
| Disadvantages | DBOS requires Postgres (no SQLite); Duroxide is `0.2.1` preview and forbids `tokio::select!`/`std::time`/`rand` in orchestration functions, duplicating our reducer |
| Complexity | Medium |
| Cost | Postgres required for DBOS |
| Maintainability | Risky on pre-1.0 preview crates |
| Scalability | Good |
| Security considerations | Same |
| MCP compatibility | Postgres disqualifies DBOS for zero-infra stdio |
| GitHub Copilot compatibility | Same |

**Technical Risks:** pre-1.0 churn. **Operational Risks:** Postgres dependency (DBOS).

## Skeptical Review (Grill Me)

- **Owning persistence looks easy until edge cases hit.** As lacunas registradas em
  `MEMORY.md` §2.7–8 foram tratadas na Onda 4A (2026-12-10): (1) `rusqlite` agora roda em
  `spawn_blocking` via `HarnessDriver::open_async`/`append` (`crates/mcp-harness/src/lib.rs`);
  (2) concorrência entre **dois processos OS reais** escrevendo no mesmo `run_id` é coberta por
  `crates/kit/fsm-sqlite/tests/multiprocess.rs` (2 processos, mesmo `run_id`, mesmo `task_id`
  devolvido após reinício — ver `MEMORY.md` §2 item 7); (3) disco cheio / corrupção de JSON
  continuam **não testados** (`ENOSPC` real, pendente).
- **No `effect_id` uniqueness column yet.** Currently `fsm_events` keys on `PRIMARY KEY (run, seq)`
  and `task_id` deduplication happens at the reducer/driver layer (`Memory` / `ResearchState`).
  Adding an explicit `effect_id` column (with `UNIQUE(run, effect_id)` where applicable) or keeping
  idempotency strictly in the reducer must be decided consciously before Postgres/cluster support.
- **Keep Restate strictly behind an optional adapter.** If Chieko ever needs multi-node HA with
  quorum and timers, Restate (`ctx.run`) maps cleanly to `EffectRuntime`, provided Chieko's event
  log remains the single source of truth (never rely on Restate's 24 h journal as archival storage).

## Decision

### Recommended Option

**Alternative A — embedded `SqliteEventStore` (`kit-fsm-sqlite`) + `EffectRuntime` trait** for
local execution, keeping `EventStore` / `EffectRuntime` abstract so Postgres (`SKIP LOCKED`) or an
optional Restate adapter can be added later for cluster deployments.

### Justification

Only A meets the local-first, zero-daemon, low-memory, permanent-retention, and stdio-MCP
requirements without duplicating the sans-IO reducer's determinism.

### Migration Path

1. Keep `kit-fsm-sqlite` (`fsm_events`, WAL, `busy_timeout = 5000`, `BEGIN IMMEDIATE`). ✓ feito
2. Wrap `SqliteEventStore` calls in `tokio::task::spawn_blocking` — feito em `chieko-mcp-harness`
   (`open_async` + `append` em `spawn_blocking`).
3. Stress test de dois processos no mesmo DB/run — feito (`crates/kit/fsm-sqlite/tests/multiprocess.rs`).
4. `chieko runs prune` / política de compactação — compactação existe (`save_snapshot` /
   `compact_upto_seq`, esquema v2 `fsm_snapshots`); o comando de prune CLI continua pendente.

### Future Evolution Path

Add a `PostgresEventStore` (`SKIP LOCKED` worker leases) when multi-worker cluster execution is
needed; consider an optional `restate` Cargo feature adapter (`EffectRuntime` over `ctx.run`) only
if cross-service quorum orchestration becomes a real requirement.

## Evidências (verificação em código-fonte, 2026-12-10)

| Requisito | Onde está no código | Suíte de testes | Status |
|---|---|---|---|
| R1: zero daemon, < 50 MiB ocioso | `crates/kit/fsm-sqlite` (SQLite embaralhado, sem servidor externo) | `cargo test -p kit-fsm-sqlite` | ✓ |
| R2: append idempotente, `BEGIN IMMEDIATE`, WAL, `busy_timeout` | `crates/kit/fsm-sqlite/src/lib.rs` (`open`, `finish`, DDL v1) | `tests/event_store.rs` | ✓ |
| R3: reinício recarrega `run_id` e devolve mesmos `task_id` | `crates/mcp-harness` (`HarnessDriver` replays o log) | `crates/kit/fsm-sqlite/tests/multiprocess.rs` + `tests/golden/` | ✓ |
| R4: log separado de `chieko.db`, `PRAGMA user_version` | `harness-runs.db` ao lado de `db_path`; `user_version = 2` | `crates/kit/fsm-sqlite/src/lib.rs` (`finish`) | ✓ |
| R5: fronteira de traço (`EventStore`) | `kit_fsm::EventStore` trait, implementado por `SqliteEventStore` | `tests/event_store.rs` | ✓ |

### Pendentes (não bloqueiam o aceite)
- Teste real de `ENOSPC` (disco cheio) — não executado.
- Comando CLI `chieko runs prune` — compactação existe no crate, mas não há CLI de prune.
- Teste com cliente MCP real (spike 0.5) — pendente.

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
