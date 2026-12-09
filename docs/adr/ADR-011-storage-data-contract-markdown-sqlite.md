# ADR-011

Storage Data Contract for the Rust Implementation (Markdown Source of Truth, SQLite Index)

## Status

Proposed <!-- Refines ADR-002 for the Rust port; does not supersede it. -->

## Context

### Problem Statement

ADR-002 fixes the storage model, but the Rust port has to pin down details ADR-002 left implicit,
because Python and Rust must read each other's data during the migration (ADR-007 R1): what exactly
is the contract, what "equal" means, how YAML is parsed/emitted, how SQLite is shared, and what
happens when the database is lost. Reading the Python code was not enough: the golden corpus showed
real differences.

### Architectural Context

ADR-002: Markdown vault is the system of record; SQLite (FTS5) is a rebuildable index plus session
tables. Implemented in `kit-frontmatter`, `chieko-store` (vault, FTS, sessions, `reindex`). Oracle:
`tests/golden/` (+ `FINDINGS.md`), compared by `crates/parity-tests`.

### Requirements

- **R1.** The `.md` file is authoritative; the DB can be deleted and rebuilt with `reindex`
  (ADR-002 calls this non-negotiable; the Python code had none — KB-3).
- **R2.** Compatibility is **semantic equivalence**, not byte equality: same top-level keys and
  values; Rust may add keys that Python ignores (only `sources[*]` may gain `id`, `source_type`,
  `accessed_at`).
- **R3.** DDL is additive-only while both implementations coexist: no column removed or renamed.
- **R4.** Frontmatter reading is tolerant (unquoted YAML dates, scalar `tags`); writing is
  deterministic and quotes every ambiguous string (dates, UUIDs, YAML 1.1 words such as `yes`/`n`).
- **R5.** Writes are atomic (`tmp + fsync + rename`) and tag merges/deletes rewrite the Markdown,
  not only the DB (KB-7, KB-12).
- **R6.** FTS queries from users never raise on syntax (`foo-bar`, `C++`); a raw mode is opt-in (KB-1).
- **R7.** The schema carries a version (`PRAGMA user_version`) for future migrations (KB-11).

### Constraints

- **C1.** Python does not use WAL; two concurrent writers on one DB are forbidden (cut over per server).
- **C2.** The YAML backend (`serde_yaml_ng`) was provisional until Spike 0.6
  (`docs/rust-migration/parallel/spikes-report.md`, `fd4c176`). The spike measured `serde_yaml_ng`
  `0.10.0`, `serde_norway` `0.9.42`, and `saphyr` `0.4.1` across 47 cases + depth stress tests and
  recommends **keeping `serde_yaml_ng 0.10`** (`saphyr` suffers `SIGABRT` stack overflow on block
  nesting ≥ 10,000, while `serde_norway` behaves identically to `serde_yaml_ng`), provided
  `kit-frontmatter` escapes `\u{2028}`/`\u{7f}` in `emit.rs`.
- **C3.** No behaviour of the Python implementation may be asserted from reading the code alone:
  either a golden case runs it, or a recorded two-way run backs the claim (as with FMT-1/FMT-2).

## Alternatives Considered

### Alternative A — Markdown authoritative, SQLite as rebuildable index (ADR-002 as written)

| Dimension | Assessment |
|---|---|
| Advantages | Human/Obsidian-editable truth; DB loss is recoverable; matches existing vaults |
| Disadvantages | Two representations to keep consistent; reindex cost grows with vault size |
| Complexity | Medium (consistency rules, atomic writes) |
| Cost | $0 |
| Maintainability | Good; contract is small and testable |
| Scalability | Good for single-user vaults; reindex is linear |
| Security considerations | File paths must go through `safe_join` (ADR-013) |
| MCP compatibility | Neutral |
| GitHub Copilot compatibility | Neutral; plain files are agent-friendly |

**Technical Risks:** YAML library divergence breaks existing vaults. **Operational Risks:** hand-edited
files that are not valid UUID-named notes (skipped by `reindex`, reported).

### Alternative B — SQLite authoritative, Markdown as export

| Dimension | Assessment |
|---|---|
| Advantages | Transactions, constraints, simple queries |
| Disadvantages | Breaks Obsidian-compatibility and every existing vault; loses the "Markdown-first" vision |
| Complexity | Low code, high migration |
| Cost | $0 |
| Maintainability | Simpler |
| Scalability | Better |
| Security considerations | Fewer path surfaces |
| MCP compatibility | Neutral |
| GitHub Copilot compatibility | Worse: agents cannot read the vault directly |

**Technical Risks:** one-way data migration. **Operational Risks:** DB corruption is data loss.

### Alternative C — Postgres (+ vector extension) as the store

| Dimension | Assessment |
|---|---|
| Advantages | Concurrency, scaling, server-side search |
| Disadvantages | Requires a server; violates local-first/zero-infra |
| Complexity | High |
| Cost | Operational |
| Maintainability | Heavier |
| Scalability | Best |
| Security considerations | Network credentials and attack surface |
| MCP compatibility | Neutral |
| GitHub Copilot compatibility | Neutral |

**Technical Risks:** disqualified by ADR-001 C2/C5 for the local path. **Operational Risks:** hosting.
(Kept as a future cluster option, not for this migration.)

## Skeptical Review (Grill Me)

- **"Semantic equivalence" can hide data loss.** It is only safe because both directions are tested
  (Rust reads Python output, Python reads Rust output). The two findings the golden suite raised were
  resolved on 2026-12-09 and **accepted as contract**: **FMT-1** (double quotes, quoted UUID/dates,
  trailing `\n`) and **FMT-2** (extra `id`/`source_type`/`accessed_at` in `sources`). They are now
  asserted by `crates/parity-tests` as semantic equivalence rather than byte equality — the same
  contract R2 states. Keep that test mutation-checked: a byte-only comparison would re-open the
  question, and a looser one would hide a real future divergence.
- **Additive `sources[*]` fields are a bet that Python tolerates them.** It was verified twice on
  2026-12-09: a file written by Rust was loaded by the legacy `MarkdownStorage`, and a vault written
  by Python was reindexed and searched by the Rust store. Keep that check in CI (or regenerate it)
  rather than trusting the note; it is the only evidence that the bet holds.
- **YAML is the highest-risk dependency.** `serde_yaml` is archived upstream (verified 2026-12-09:
  the `dtolnay/serde-yaml` repository is archived); `serde_yaml_ng` 0.10 was chosen provisionally.
  The other candidates are `serde_norway` 0.9 and `saphyr` 0.4 (the latter advertises YAML 1.2
  compliance). Each parses YAML 1.1/1.2 differently, and the OKF research doc
  (`docs/research/memoria-exportavel-okf.md`) lists **YAML 1.2** as the target format, so a parser
  with YAML 1.1 semantics may already diverge at the edges (`yes`/`n`, sexagesimals, octal). Decide
  by spike, with the real frontmatter suite, not by popularity.
- **WAL + a non-WAL Python writer.** WAL changes the file layout (`-wal`/`-shm`); a Python process
  opening the same DB later is fine, but a *simultaneous* Python writer is not. The rule is
  procedural (per-server cutover), not enforced by code — add a startup check if it bites.
- **`reindex` is a safety net, not a backup.** Session tables are not derivable from Markdown; losing
  `chieko.db` loses sessions. State this to users or back sessions up.

## Decision

### Recommended Option

**Alternative A**, with R1–R7 as the Rust-side contract, enforced by `crates/parity-tests` and the
golden corpus in CI.

### Justification

It is the only option compatible with existing vaults, Obsidian, local-first and the per-server
cutover. B and C are future options for different products.

### Migration Path

1. Keep `kit-frontmatter` (tolerant read, deterministic write) and `chieko-store` as implemented.
2. Resolve the two golden findings; record the outcome in `CHANGELOG-vs-python.md`.
3. ~~Run the YAML parser spike~~ **Done (`fd4c176`, `spikes-report.md`):** keep `serde_yaml_ng 0.10`
   behind `kit-frontmatter/src/yaml.rs` and fix unescaped `\u{2028}`/`\u{2029}`/`\u{7f}` in `emit.rs`.
4. Add the cross-read test (Rust↔Python) to CI while `.legacy-python/` exists.
5. Document that sessions live only in the DB; add an export/backup command if desired.

### Future Evolution Path

Revisit when a single vault exceeds the size where full `reindex` is impractical (add incremental
reindex), when multi-user hosting is required (Alternative C behind the same `Store` seam), or when
the YAML spike shows a parser can no longer be trusted.

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
