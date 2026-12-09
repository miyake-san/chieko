# ADR-015

Exportable Memory (OKF v0.3 / Agent Skill / Brief) and Declarative Componentization

## Status

Proposed <!-- No implementation exists yet; required before the first Rust release per owner decision D7 = sim. OKF v0.3 is pre-1.0 and several KCL/WASI external details remain 🔶. -->

## Context

### Problem Statement

First, research iterations in Chieko produce verified findings that external coding harnesses
(Claude Code, Codex, Copilot) should be able to reuse across sessions in a portable, deterministic,
token-bounded format — without coupling Chieko to a single agent vendor or breaking replay. Second,
users need a declarative way to configure research policies, memory exports, and pluggable
classifiers/exporters that works identically in a single local binary and in a future Kubernetes
cluster.

### Architectural Context

Builds on ADR-002 / ADR-011 (Markdown-first vault), ADR-008 (sans-IO reducer emitting
`Effect::ExportMemory` at the end of each iteration), and ADR-010 (event log as source of truth).
Grounded in `docs/research/memoria-exportavel-okf.md`,
`docs/research/arquitetura-componentizada-k8s-kcl.md`, and `docs/research/verificacao-fatos-externos.md`
(2026-12-09).

Key external facts (`verificacao-fatos-externos.md`, via search summaries citing primary docs):
- **OKF v0.3** (Open Knowledge Format, moved to `open-knowledge-format/open-knowledge-format`,
  v0.3 announced 2026-11-18) is Markdown + YAML frontmatter with trust tiers (`unverified`,
  `machine-confirmed`, `human-reviewed`), `type` as the only strictly required concept field, and
  two breaking changes in v0.3 (bare paths resolve relative to containing file; only verifications at
  or after `generated.at` count toward trust tiers). **Pre-1.0 specification.**
- **Dapr precedent** proves KRM-style resources (`apiVersion/kind/metadata/spec/status`) can work
  identically in local self-hosted mode and on Kubernetes.
- **KCL** (CNCF Sandbox, `v0.13.3` confirmed; `v0.13.4` 🔶) and **WASI 0.3.0** (released
  2026-06-11, no 1.0 date yet) are evolving ecosystems.

### Requirements

- **R1.** Memory export is a **pure projection** `project(events[..=upto_seq]) -> render(projection)`
  triggered by `Effect::ExportMemory` on iteration completion: zero `Utc::now()`, zero LLM calls
  inside exporters, deterministic `BTreeMap` ordering, LF line endings, and skip-write when the
  input JCS SHA-256 is unchanged (atomic `tmp + fsync + rename` when changed).
- **R2.** Three built-in exporters render from the same `SessionProjection`:
  1. **OKF v0.3** (`OkfExporter`, canonical: `okf_version: "0.3"`, `type` present on every concept
     file, `generated.at` from synthesis event, `verified` populated after citation check so files
     export as `machine-confirmed`, promoted to `human-reviewed` via `chieko memory verify`);
  2. **Agent Skill (`SKILL.md`)** (`SkillExporter`, portable fallback across harnesses);
  3. **Brief** (`BriefExporter`, `< 9,000` characters for Claude Code `SessionStart` which truncates
     at 10,000).
- **R3.** External post-export hooks run after native exporters using exec-form (`command` + `args`,
  never shell), strict `timeoutSecs`, and explicit `envAllowlist` (never leaking BYOK keys), with
  outcomes logged as `Event::HookRan` so replay never re-runs hooks.
- **R4.** Declarative resource configuration adopts the Kubernetes Resource Model envelope
  (`apiVersion/kind/metadata/spec/status` + `conditions` with `observedGeneration`) natively in
  Rust/YAML/JSON — **without** requiring a Kubernetes API server, etcd, or KCL runtime.
- **R5.** **KCL** authoring/validation and **WASM plugins** (`wasm32-wasip2`, versioned WIT
  `chieko:plugins@0.1.0` for `classifier` and `memory-exporter`) are strictly **optional**
  (`kcl`/`wasm`/`k8s` Cargo features or external CLI), sandboxed by fuel/memory/timeout limits, and
  plugin outputs are recorded as `Event`s so upgrading a plugin never breaks replay.

### Constraints

- **C1.** Single local binary and $0/zero-cluster baseline (ADR-001 C2/C5): core startup must not
  require Kubernetes, `kube-rs`, KCL, or `wasmtime`.
- **C2.** OKF is pre-1.0: isolate its schema emission behind `OkfExporter`, pin `okf_version: "0.3"`,
  and validate emitted bundles in CI.
- **C3.** YAML 1.2 compliance: quote ambiguous scalars and emit `tags` as proper YAML lists (v0.3
  breaking clarification).

## Alternatives Considered

### Alternative A — Pure log-projected export (`OKF v0.3` / `SKILL.md` / `Brief`) + KRM-in-Rust/YAML with optional KCL & WASM

Native Rust `MemoryExporter` trait over `SessionProjection`, native KRM resource validation in Rust
using plain YAML/JSON, and opt-in Cargo features/adapters for KCL, WASM (`wasm32-wasip2`), and K8s.

| Dimension | Assessment |
|---|---|
| Advantages | Reproducible byte-for-byte in replay; interoperable with `okf-consume`, Agent Skills, and `SessionStart`; zero cluster bloat locally; clean upgrade path to K8s/WASM |
| Disadvantages | Must isolate against OKF pre-1.0 churn; KRM reconciliation loop adds some schema boilerplate |
| Complexity | Medium (built-in exporters are small pure Rust; WASM/KCL/K8s stay optional) |
| Cost | $0 |
| Maintainability | High — pure render functions tested via snapshot tests (`insta`/golden) |
| Scalability | Good locally and cleanly maps to Kubernetes CRDs/controllers (`kube`) later |
| Security considerations | Hooks use exec-form + `envAllowlist` (no shell injection, no key leaks); WASM plugins sandboxed |
| MCP compatibility | Exporters produce files harnesses consume out-of-band (`SKILL.md`, `SessionStart`, `okf-consume`) |
| GitHub Copilot compatibility | Agent Skills (`SKILL.md`) and Markdown work natively |

**Technical Risks:** OKF v0.3 schema drift before 1.0 (mitigated by isolating in `OkfExporter` +
CI validator); WASM `wasmtime` binary-size growth and WASI 0.3 churn (mitigated by opt-in feature).
**Operational Risks:** external hooks failing or timing out (mitigated by `onFailure: warn | pause`
and explicit `HookRan` event logging).

### Alternative B — Plain Chieko Markdown only (skip OKF / Skill / Brief)

Emit only vault notes and Markdown reports without structured OKF metadata, Agent Skills, or briefs.

| Dimension | Assessment |
|---|---|
| Advantages | Simplest; zero external spec risk |
| Disadvantages | Loses trust tiers (`machine-confirmed` vs `human-reviewed`), `stale_after`/`superseded_by` lifecycle, `okf-consume` plugin compatibility, and bounded `SessionStart` briefs |
| Complexity | Low |
| Cost | $0 |
| Maintainability | Easy |
| Scalability | Same |
| Security considerations | Same |
| MCP compatibility | Lower cross-session harness utility |
| GitHub Copilot compatibility | Misses `SKILL.md` discovery |

**Technical Risks:** ad-hoc prompt injection of unbounded vault notes. **Operational Risks:** poor
cross-session continuity.

### Alternative C — Mandatory Kubernetes + `kube-rs` + KCL + Wasmtime in the core

Make Kubernetes CRDs, embedded KCL evaluation, and Wasmtime mandatory for running Chieko.

| Dimension | Assessment |
|---|---|
| Advantages | One cluster-native runtime path |
| Disadvantages | Violates local-first / single-maintainer constraints; requires cluster/API server for a laptop CLI; pulls pre-1.0 WASI 0.3 and KCL MSRV/C-toolchain complexity into every build |
| Complexity | Very high |
| Cost | High infra and maintenance cost |
| Maintainability | Poor for a single maintainer |
| Scalability | Cluster-ready, laptop-hostile |
| Security considerations | Larger attack surface and dependencies |
| MCP compatibility | Poor stdio startup latency |
| GitHub Copilot compatibility | Poor local setup |

**Technical Risks:** blocked on external KCL/WASI churn. **Operational Risks:** unusable without cluster.

## Skeptical Review (Grill Me)

- **OKF is pre-1.0 and already broke compatibility twice in v0.3.** Pin `okf_version: "0.3"`,
  remember that `type` is the **only strictly required field** on every OKF concept file (a gap in
  the initial `memoria-exportavel-okf.md` draft caught by `verificacao-fatos-externos.md`), and
  validate outputs in CI against `SPEC.md`. Also watch out for the unrelated `sokf` crate
  (Elastic-2.0, unverified 🔶).
- **Several external details in the underlying research remain 🔶** (from `verificacao-fatos-externos.md`):
  exact license file of the `open-knowledge-format` spec repo (bundle licensing Apache-2.0 is cited,
  repo `LICENSE` not opened), `okf` CLI crate exact version (`0.3.x`/`0.4.x`), `okf-consume` support
  specifically in Codex, `KCL v0.13.4` vs `v0.13.3`, and the claim about Cursor becoming "Grok Build".
  Re-verify on primary pages before relying on `okf` CLI crate or KCL `export --target=rust`.
- **Keep KRM and WASM honest — don't over-abstract early.** Start with plain YAML/JSON deserialized
  into typed Rust `MemoryExport` / `ResearchPolicy` configs and the three native Rust exporters
  (`OkfExporter`, `SkillExporter`, `BriefExporter`). Add `wasmtime` (`wasm32-wasip2`), KCL, and
  `kube` controllers only when an actual third-party plugin or cluster deployment exists.
- **`iter-NNN.md` immutability vs. `summary.md`/`index.md` regeneration.** Recomputing `summary.md`
  and `index.md` purely from the event log prevents drift, while keeping `iter-NNN.md` immutable
  preserves per-iteration provenance.

## Decision

### Recommended Option

**Alternative A** — pure log-projected memory export (`OkfExporter` pinned to `0.3`, `SkillExporter`,
`BriefExporter`) + KRM-shaped YAML/JSON config natively in Rust, keeping KCL evaluation, WASM
plugins (`wasm32-wasip2`), and `kube` cluster controllers as strictly optional features.

### Justification

It delivers portable, deterministic cross-session memory for Claude Code/Copilot/Codex without
locking Chieko into an unstable pre-1.0 spec or bloating the local binary with Kubernetes, KCL,
or Wasmtime before they are needed.

### Migration Path

1. Verify `open-knowledge-format/open-knowledge-format` `SPEC.md` and `LICENSE` directly (closing
   O2/O6/O7 in `verificacao-fatos-externos.md`).
2. Implement `SessionProjection` + `MemoryExporter` trait + `OkfExporter` (`type` required,
   `okf_version: "0.3"`), `SkillExporter`, and `BriefExporter` (`< 9,000` chars) with snapshot tests.
3. Add `Effect::ExportMemory` / `Event::MemoryExported` to `chieko-research::machine` and
   `chieko-executor`, plus `chieko memory verify --by human:<id>`.
4. Add `MemoryExport` config (YAML/JSON in KRM envelope) and exec-form external hooks with
   `envAllowlist` and timeout.
5. Add optional Cargo features (`kcl`, `wasm`, `k8s`) only after core release parity + Phase 6
   native exporters pass end-to-end tests.

### Future Evolution Path

If OKF stabilizes at `1.0` with breaking schema changes, add an `OkfV1Exporter` alongside
`OkfV03Exporter` behind `MemoryExporter` without touching `SessionProjection`. If third-party
classifiers/exporters materialize, enable the `wasm` feature using versioned WIT directories
(`wit/since_v0.1.0`) modeled on Zed extensions.

---

*This ADR follows the [Chieko ADR process](README.md). See [ADR-000](ADR-000-adopt-architecture-decision-records.md)
for the methodology (Specification-Driven Development + Grill Me review) this template encodes.*
