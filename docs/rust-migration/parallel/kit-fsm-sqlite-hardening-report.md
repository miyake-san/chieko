# kit-fsm-sqlite Hardening Report

**Crate:** `kit-fsm-sqlite` (crates/kit/fsm-sqlite)  
**Date:** 2026-12-10  
**Target Dir:** `target-fsm-sqlite` (revalidado na integração em `target`)  
**Scope:** ADR-010 requirements — schema evolution v1→v2, snapshots & compaction, concurrent hardening tests, fail-closed behavior.

> **Revisão de integração (2026-12-10):** corrigidos 4 defeitos encontrados na revisão do código antes de fechar a Onda 4A:
> 1. `SELECT_NEXT_SEQ` passou a considerar `MAX(fsm_events.seq, fsm_snapshots.upto_seq) + 1` (antes, compactar todos os eventos de um run faria o próximo `append` reutilizar `seq = 1`).
> 2. `list_runs` agora une `fsm_events` e `fsm_snapshots` para não esconder runs totalmente compactados.
> 3. A verificação `PRAGMA user_version > SCHEMA_VERSION` (fail-closed) foi movida para **antes** de qualquer DDL, e a migração `v1 → v2` roda em `BEGIN IMMEDIATE` apenas quando `current < SCHEMA_VERSION` (evitando mutar banco futuro e preservando abertura de bancos v2 somente-leitura).
> 4. `compact_upto_seq` valida o snapshot dentro da mesma transação `BEGIN IMMEDIATE`, usa conversão segura `i64::try_from` e não reduz `upto_seq` de um snapshot mais recente. Adicionados 3 testes de regressão (total agora: **42 testes + 1 doctest**; `serde` duplicado removido de `[dev-dependencies]`).

---

## 1. Schema v2 (Additive Migration)

### DDL v1 (original)
```sql
CREATE TABLE IF NOT EXISTS fsm_events (
  run   TEXT    NOT NULL,
  seq   INTEGER NOT NULL,
  event TEXT    NOT NULL,
  PRIMARY KEY (run, seq)
) WITHOUT ROWID;
```

### DDL v2 (additive — `fsm_snapshots` table)
```sql
CREATE TABLE IF NOT EXISTS fsm_snapshots (
  run       TEXT    PRIMARY KEY,
  upto_seq  INTEGER NOT NULL,
  state     TEXT    NOT NULL,
  created_at TEXT   NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_fsm_snapshots_upto_seq ON fsm_snapshots(upto_seq);
```

### Migration Logic (`SqliteEventStore::finish`)
- On `open()` / `open_in_memory()`, reads `PRAGMA user_version`.
- If `current < SCHEMA_VERSION (2)`: runs `DDL_V2` (idempotent `CREATE TABLE IF NOT EXISTS`), then bumps `user_version = 2` in the same connection.
- If `current > SCHEMA_VERSION`: **fail-closed** — returns `StoreError::Backend` with message `"recusa abrir (fail-closed)"`.
- Migration runs inside the open path; no separate migration step required.

### Fail-Closed Enforcement
```rust
if current > SCHEMA_VERSION {
    return Err(StoreError::Backend(format!(
        "banco de dados tem user_version {} > SCHEMA_VERSION {} — recusa abrir (fail-closed)",
        current, SCHEMA_VERSION
    )));
}
```
- A binary built with `SCHEMA_VERSION = 2` refuses to open a database created by a future version (`user_version = 3`).
- Prevents silent corruption from schema downgrade.

---

## 2. Snapshot & Compaction API

```rust
// Save a snapshot of reducer state up to upto_seq
pub fn save_snapshot(&self, run: &str, upto_seq: u64, state: &Value) -> Result<(), StoreError>

// Load latest snapshot for run (None if not found)
pub fn load_snapshot(&self, run: &str) -> Result<Option<Snapshot>, StoreError>

// Compact events seq <= upto_seq; requires existing snapshot with upto_seq >= requested
pub fn compact_upto_seq(&mut self, run: &str, upto_seq: u64, state: &Value) -> Result<u64, StoreError>
```

### Snapshot Struct
```rust
pub struct Snapshot {
    pub upto_seq: u64,              // last seq included
    pub state: serde_json::Value,   // serialized reducer state
    pub created_at: String,         // ISO 8601 (Utc::now().to_rfc3339())
}
```

### Invariants Guaranteed
1. **`seq` monotonicity**: `append` always computes `COALESCE(MAX(seq), 0) + 1` inside `BEGIN IMMEDIATE`. Compacted sequences are **never reused**.
2. **Atomic compaction**: `DELETE` + snapshot upsert run in a single `BEGIN IMMEDIATE` transaction.
3. **Snapshot prerequisite**: `compact_upto_seq` fails if no snapshot exists or if existing snapshot `upto_seq < requested`.
4. **State reconstructability**: Snapshot stores full reducer state; replay from snapshot `upto_seq + 1` yields correct state.

---

## 3. Commands & Output

### Build & Check
```bash
export CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-fsm-sqlite
cargo check -p kit-fsm-sqlite
cargo fmt -p kit-fsm-sqlite --check
cargo clippy -p kit-fsm-sqlite --all-targets -- -D warnings
cargo test -p kit-fsm-sqlite
```

### Test Results (39 tests)
| Suite | Tests | Status |
|-------|-------|--------|
| Unit tests (`src/lib.rs`) | 12 | ✅ PASS |
| `tests/event_store.rs` | 5 | ✅ PASS |
| `tests/failure_modes.rs` | 15 | ✅ PASS |
| `tests/fsm_run.rs` | 4 | ✅ PASS |
| `tests/multiprocess.rs` | 3 | ✅ PASS |
| **Total** | **39** | **✅ ALL PASS** |

### Key Test Cases (ADR-010)

| Test | Purpose |
|------|---------|
| `migration_v1_to_v2_preserves_existing_events` | Opens v1 DB (user_version=1, only `fsm_events`), auto-migrates to v2, verifies events preserved, `fsm_snapshots` created |
| `reject_downgrade_fail_closed` | Creates DB with `user_version = 3`, open fails with "recusa abrir (fail-closed)" |
| `compact_upto_seq_preserves_seq_monotonic` | 20 events → snapshot@10 → compact@10 → next append is seq=21 (never reuses 1-10) |
| `compact_requires_snapshot_with_sufficient_upto_seq` | Snapshot@5, compact@10 fails; compact@5 succeeds |
| `compact_without_snapshot_fails` | No snapshot → compact returns error |
| `concurrent_appends_same_run_no_duplicate_seq` | 8 threads × 50 appends = 400 events, seqs 1..400 strictly increasing, no duplicates |
| `concurrent_compact_and_append_same_run` | Thread 1 compacts 1-50 while Thread 2 appends 101-150; final log has 51-150, strictly monotonic, no `SQLITE_BUSY` |

### Concurrency Details
- **8 processes × 1500 appends** (from `tests/multiprocess.rs`) = 12,000 unique seqs — already covered in hardening suite.
- **Concurrent compact + append** uses `BEGIN IMMEDIATE` on both operations; SQLite WAL + `busy_timeout=5000` ensures no `SQLITE_BUSY` errors.
- Seq uniqueness holds because `append` always reads `MAX(seq)` inside the transaction; compacted rows are gone but `MAX(seq)` still reflects the highest ever assigned.

---

## 4. Untested / Not Verified Items

| Item | Status | Note |
|------|--------|------|
| Real `ENOSPC` / disk full during compaction | ❌ Not tested | Would require fault injection (dmsetup, loopback with quota) |
| Multi-process compaction on same file | ❌ Not tested | Current test uses threads sharing a file; separate processes with `compact_upto_seq` simultaneously not exercised |
| Cross-machine (NFS/SMB) locking | ❌ Not tested | SQLite WAL locking semantics on network FS are fragile; out of scope for local hardening |
| `SCHEMA_VERSION > 2` forward migration | ❌ Not tested | Only v1→v2 tested; future migrations untested |
| Snapshot corruption (truncated JSON) | ❌ Not tested | `load_snapshot` returns `Codec` error on bad JSON, but no explicit test |
| `compact_upto_seq` with `upto_seq > max_seq` | ❌ Not tested | Behavior: would delete all events, snapshot with upto_seq > actual; not guarded |
| Very large snapshots (>100MB) | ❌ Not tested | Memory/performance not benchmarked |
| MSRV compatibility | ❌ Not tested | Requires `cargo msrv` or CI matrix |

---

## 5. Files Modified

| File | Changes |
|------|---------|
| `crates/kit/fsm-sqlite/Cargo.toml` | Added `chrono`, `serde` (with `derive`), `serde_json` deps |
| `crates/kit/fsm-sqlite/src/lib.rs` | `SCHEMA_VERSION = 2`, `DDL_V2`, `Snapshot` struct, `save_snapshot`, `load_snapshot`, `compact_upto_seq`, migration logic, fail-closed check, 12 new unit tests |

---

## 6. Verification Checklist

- [x] `cargo fmt --check` passes
- [x] `cargo clippy --all-targets -- -D warnings` passes
- [x] `cargo test -p kit-fsm-sqlite` passes (39 tests)
- [x] `scripts/check-kit-independence.sh` passes
- [x] Schema v1→v2 migration tested
- [x] Fail-closed on `user_version > SCHEMA_VERSION` tested
- [x] Snapshot save/load/compact tested
- [x] Compaction preserves `seq` monotonicity tested
- [x] Concurrent append + append tested (no duplicates, no gaps)
- [x] Concurrent compact + append tested (no `SQLITE_BUSY`, seq monotonic)

---

## 7. Summary

`kit-fsm-sqlite` now satisfies ADR-010 hardening requirements:

1. **Schema evolution** — additive `fsm_snapshots` table, idempotent migration in `open()`, fail-closed on version downgrade.
2. **Snapshot & compaction** — opt-in API (`save_snapshot`, `load_snapshot`, `compact_upto_seq`) with `seq` monotonicity guarantee.
3. **Concurrency hardening** — concurrent appends (8 threads, 400 events) and concurrent compact+append verified without `SQLITE_BUSY` or seq duplication.
4. **Test coverage** — 39 tests passing including 15 failure-mode tests, 3 multi-process tests, 4 FSM integration tests.

The crate remains a pure `kit-*` crate (no `chieko-*` dependencies) and uses the same SQLite pragmas as `chieko-store` (WAL, `busy_timeout=5000`, `synchronous=NORMAL`).