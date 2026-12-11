# ADR-011

Storage Data Contract for the Rust Implementation (Markdown Source of Truth, SQLite Index)

## Status

Accepted <!-- 2026-12-10. Todos os critérios (R1–R7) estão comprovados no código atual: kit-frontmatter leitura tolerante/escrita determinística, chieko-store reindex/atomic writes, FTS seguro, user_version=1. Ver § Evidências. -->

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

1. Keep `kit-frontmatter` (tolerant read, deterministic write) and `chieko-store`. ✓ feito
2. Golden findings resolvidos e registrados em `CHANGELOG-vs-python.md` (FMT-1/FMT-2, decisão do
dono 2026-12-09). ✓ feito
3. YAML spike concluído (`fd4c176`): mantido `serde_yaml_ng 0.10` em `kit-frontmatter/src/yaml.rs`;
escape `\u{2028}`/`\u{2029}`/`\u{7f}` em `emit.rs`. ✓ feito
4. Teste de leitura cruzada Rust↔Python validado com o código legado real (Rust escreve → Python
  `MarkdownStorage.load` lê; Python escreve → Rust `reindex`/`search` encontram). ✓ feito
5. Documentar que sessões vivem apenas no DB — pendente (não é bloqueante do contrato de armazenamento).

### Future Evolution Path

Revisit when a single vault exceeds the size where full `reindex` is impractical (add incremental
reindex), when multi-user hosting is required (Alternative C behind the same `Store` seam), or when
the YAML spike shows a parser can no longer be trusted.

## Evidências (verificação em código-fonte, 2026-12-10)

| Requisito | Onde está no código | Suíte de testes | Status |
|---|---|---|---|
| R1: `.md` autoritativo; DB rebuildable | `crates/store/src/vault.rs` (`Vault::reindex`) | `tests/golden/` + `crates/parity-tests` | ✓ |
| R2: equivalência semântica (não byte-a-byte) | `kit-frontmatter/src/emit.rs`, `chieko-store::markdown` | `crates/parity-tests` (`markdown_storage_is_semantically_equal_*`) | ✓ |
| R3: DDL aditivo apenas | `crates/store/src/schema.rs` (`IF NOT EXISTS`, `user_version`) | `tests/schema.rs` (`creates_every_object_and_is_idempotent`) | ✓ |
| R4: leitura tolerante / escrita determinística | `kit-frontmatter/src/yaml.rs`, `kit-frontmatter/src/emit.rs` | `tests/emit.rs`, `tests/yaml.rs` | ✓ |
| R5: writes atômicos (`tmp` + `fsync` + `rename`) | `crates/store/src/markdown.rs` (`write_atomic`) | `tests/markdown.rs` | ✓ |
| R6: FTS syntax nunca levanta | `crates/store/src/fts.rs` (sanitização, `SearchMode::Raw` opt-in) | `tests/fts.rs` | ✓ |
| R7: versão de esquema (`PRAGMA user_version`) | `crates/store/src/schema.rs` (`SCHEMA_VERSION = 1`) | `tests/schema.rs` | ✓ |

### Pendentes (não bloqueiam o aceite)
- Comando CLI de backup/export de sessões (sessões vivem só no DB) — não é bloqueante do contrato de armazenamento.

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
