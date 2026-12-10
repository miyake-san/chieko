# Relatório — `Effect::ExportMemory` (ADR-008 + ADR-015)

> **Escopo autorizado:** apenas `crates/research/**`, `crates/executor/**` e este arquivo.
> Nenhum `git commit/push/stash/reset`. Não editei `Cargo.toml` da raiz, `MEMORY.md`,
> `crates/README.md`, `crates/kit/memory-export/**`, `crates/mcp-harness/**` nem outros crates.
> **Data:** 2026-12-09 · edition 2024 · sem `unsafe` · sem `unwrap/expect/panic/println!` fora de testes.
> **Build isolado:** `CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-export-memory`,
> sempre `-p chieko-research` / `-p chieko-executor` (e `-p chieko-mcp-harness` só para o gate de
> compatibilidade, em modo leitura).

## 1. Arquivos alterados/criados

| Arquivo | Mudança |
|---|---|
| `crates/research/src/machine.rs` | `Effect::ExportMemory(ExportOp)`, `Event::MemoryExported { files, written, projection_sha256 }`, `Event::Persisted` agora carrega `at` (relógio entra pelo evento), novo `ExportOp`, estado `persisted_at`/`export_error`, fluxo `Persisting → (Persist) → Persisted → (ExportMemory) → MemoryExported → Done`, accessors `completed_at()`/`export_error()`, 10 testes novos |
| `crates/research/src/lib.rs` | re-export de `ExportOp` |
| `crates/executor/src/export.rs` (**novo**, ~470 linhas) | porta `MemoryExportSink` (assíncrona, object-safe), `ExportReport`, `NoopMemoryExporter` (default), `BundleMemoryExporter` (projeção + OKF/Skill/Brief + `write_atomic_if_changed`), `OffThreadMemoryExporter`, `NativeExporter`, `HASH_FILE`, 4 testes |
| `crates/executor/src/driver.rs` | campo `exporter: Arc<dyn MemoryExportSink>` (default no-op), builder `with_memory_exporter(...)`, builder `with_clock(...)` (o relógio do executor entra no log), execução de `Effect::ExportMemory` em `run_own`, 11 testes novos |
| `crates/executor/src/lib.rs` | módulo `export` + re-exports públicos |
| `crates/executor/Cargo.toml` | `kit-memory-export = { path = "../kit/memory-export" }` (única dependência nova; nada externo) |
| `crates/executor/tests/byok.rs` | 2 testes novos (fluxo BYOK completo com bundle exportado; BYOK sem exporter) |

`git status` confirma: só esses arquivos (+ este relatório) foram tocados nesta área.

## 2. Alterações no reducer (`ResearchMachine`)

Fluxo (o `Persisting` continua sendo a fase até o fim):

```text
Synthesizing ──(Persisted{at})──▶ Persisting + [ExportMemory]
Persisting   ──(MemoryExported)──▶ Done
Persisting   ──(EffectFailed{ExportMemory})──▶ [ExportMemory] (retry ≤ max_retries)
                                              → ao esgotar: Done + export_error (NÃO-FATAL)
```

Pontos de projeto:

1. **Zero relógio no reducer.** `ExportOp` só carrega dados já gravados: `Started.at` (início) e
   `Persisted.at` (conclusão, escolhido pelo executor e registrado no log). Replay é fiel.
2. **Determinismo sob replay.** `persisted_at` é derivado do evento; `outstanding()` em
   `Phase::Persisting` devolve `[Persist]` enquanto `persisted_at.is_none()` e
   `[ExportMemory]` depois — logo, reabrir o log **não reexecuta a gravação** e reconstrói só a
   exportação pendente. `Run::pending()` continua refletindo os efeitos do último evento
   (`Persisted` → `ExportMemory`), então `effect_id` é estável.
3. **Duplicatas/fora de ordem continuam sendo erro** (sem gravar no log): segundo `Persisted`,
   `MemoryExported` antes de `Persisted`, `MemoryExported` depois de `Done`.
4. **Falha de export não derruba a pesquisa.** Erro → `EffectFailed` → retry até
   `cfg.max_retries` (mesmo efeito, mesma identidade). Esgotado: `Phase::Done` com
   `ResearchState::export_error()` preenchido; `report` permanece disponível (o `VaultPersister`
   já gravou). Alternativa descartada: `Phase::Failed` — perderia o resultado de uma pesquisa
   válida por causa de um bundle opcional.
5. `Effect::key()` do novo efeito é `"export-memory"`, então `attempt_of()` conta falhas só dele.

## 3. Alterações no executor

### 3.1 Porta

```rust
pub trait MemoryExportSink: Send + Sync {
    fn export(&self, run_id: &str, op: &ExportOp) -> Result<ExportReport, String>;
    fn export_boxed<'a>(&'a self, run_id: &'a str, op: &'a ExportOp)
        -> Pin<Box<dyn Future<Output = Result<ExportReport, String>> + Send + 'a>>; // default
}
```

Object-safe (`export_boxed` devolve `Pin<Box<dyn Future>>`) porque **não podia** haver novo
parâmetro genérico em `HarnessDriver<F, P, S>`: `crates/mcp-harness` declara
`type Driver<F> = HarnessDriver<Shared<F>, VaultPersister, RunStore>;` e
`ByokRunner` referencia `HarnessDriver<F, Pe, St>`; um 4º parâmetro com default quebraria a
inferência em `HarnessDriver::open(...)`. Com `Arc<dyn MemoryExportSink>` as assinaturas ficam
idênticas.

- **`NoopMemoryExporter`** (default em `open`/`open_async`/`from_log`): devolve
  `ExportReport::skipped()`; o driver emite `MemoryExported { files: 0, written: false }` e a
  pesquisa chega a `Done` exatamente como antes.
- **`BundleMemoryExporter`**: monta `started` + `iteration_completed` a partir do `ExportOp` e usa
  `kit_memory_export::project` (projeção oficial), renderiza OKF/Skill/Brief, grava com
  `write_atomic_if_changed(root, files, current_hash, new_hash)` e mantém o hash em
  `.chieko-projection-hash` (mesma convenção adotada no CLI). Repetir com a mesma projeção ⇒
  `written: false` e nada é tocado.
- **`OffThreadMemoryExporter<S>`**: envolve qualquer sink `Clone` e roda em `spawn_blocking`;
  `BundleMemoryExporter` já sobrescreve `export_boxed` com `spawn_blocking` (a renderização e o
  disco nunca rodam na thread do runtime).

### 3.2 Driver

`with_memory_exporter(exporter)` (opt-in) e `with_clock(clock)` (o instante de `Persisted.at`; o
default é `Utc::now`, e nos testes usamos um relógio fixo). `run_own` trata
`Effect::ExportMemory`: `Ok` → `MemoryExported`, `Err` → `EffectFailed` — **sem** tocar no que o
`Persister` gravou. `ExportMemory` não é tarefa do harness (`harness_tasks` devolve `None`), então
o harness nunca a vê.

## 4. Comandos executados e saída

```
export CARGO_TARGET_DIR=…/target-export-memory

cargo fmt -p chieko-research -p chieko-executor -- --check          → exit 0
cargo clippy -p chieko-research -p chieko-executor --all-targets -- -D warnings
                                                                    → 0 warnings / 0 errors
cargo test -p chieko-research
    unittests src/lib.rs (machine + reporter + collector + citations) → 39 passed; 0 failed
cargo test -p chieko-executor
    unittests src/lib.rs (driver/persist/export/byok-helpers)          → 39 passed; 0 failed
    tests/byok.rs                                                      → 23 passed; 0 failed
cargo test -p chieko-mcp-harness        (leitura; zero edições lá)     →  8 passed; 0 failed
```

Total nesta entrega: **39 (research) + 62 (executor) + 8 (harness) = 109 testes verdes**.

Testes novos, por requisito:

| Requisito | Teste |
|---|---|
| transições `Persisting → export → Done` | `persisted_emits_export_effect_before_done` |
| efeito determinístico (sem relógio) | `export_effect_carries_no_clock_and_is_deterministic` |
| replay **depois** de `MemoryExported` | `replay_after_memory_exported_is_done_without_pending_effects` |
| replay reconstrói só a exportação | `replay_reconstructs_the_pending_export_without_repeating_persist`, `replay_before_persist_still_emits_only_persist` |
| duplicatas/fora de ordem | `memory_exported_before_persisted_is_rejected`, `duplicate_persisted_is_rejected`, `duplicate_memory_exported_after_done_is_rejected` |
| retry + falha não-fatal | `export_failure_is_retried_with_the_same_effect_then_gives_up_non_fatally` |
| chave/identidade do efeito | `export_effect_key_and_outstanding_are_stable` |
| projeção pura determinística | `projection_is_deterministic_and_carries_the_logged_timestamps`, `projection_is_stable_across_runs_of_the_same_effect` |
| no-op default | `noop_never_writes`, `without_exporter_configuration_nothing_is_written` |
| execução off-thread | `off_thread_exporter_runs_on_a_blocking_thread` |
| idempotência por hash | `bundle_exporter_writes_files_and_is_idempotent`, `bundle_exporter_skips_when_projection_hash_is_unchanged` |
| falha preserva o relatório | `export_failure_retries_then_finishes_without_losing_the_report`, `exhausted_export_retries_finish_done_and_keep_the_persisted_report` |
| reabertura após queda no meio | `reopen_after_persist_replays_only_the_pending_export` |
| fluxo harness completo | `export_effect_uses_the_injected_clock_and_passes_the_report`, `full_run_harness_does_search_and_llm_executor_does_fetch_and_persist` (pré-existente, continua verde) |
| fluxo BYOK completo | `byok_full_flow_exports_memory_bundle_and_keeps_status_done`, `byok_without_exporter_keeps_the_previous_behaviour` |

## 5. Decisões tomadas

1. **`Persisted` ganhou `at`** (relógio injetado) em vez de o reducer inventar `completed_at`.
2. **Exportação não é fase nova**: `Phase::Persisting` cobre gravar e exportar, controlado por
   `persisted_at` (mantém `Phase::Done`/`Failed`/`Idle` e todos os matches do harness).
3. **Falha de export é não-fatal** (retry limitado → `Done` + `export_error`).
4. **Porta como trait object** no driver (não parâmetro genérico) para não quebrar
   `chieko-mcp-harness`/`ByokRunner` — validado rodando os testes do harness.
5. **Relatório entra como `finding-1`**: a FSM não modela achados individuais; a projeção usa o
   mapeamento oficial do `kit-memory-export` com `confidence: "high"` e citações `s-1..s-n`.
6. **Relógio do executor injetável** (`with_clock`), default `Utc::now`.

## 6. O que NÃO foi feito / não verificado

- **Achados por finding**: só existe um `finding-1` (relatório completo). Uma exportação fiel por
  achado exige que a `Synthesis`/estado carreguem achados — mudança de contrato da LLM, fora do
  escopo. Consequência: `OkfExporter` recebe um único conceito por pesquisa.
- **`human-reviewed` via `chieko memory verify`** não foi integrado ao executor: a verificação
  humana é gravada pelo CLI (`crates/cli`, de outro agente) e **não** é relida aqui. O bundle
  exportado pelo executor sai sempre `machine-confirmed`.
- **Hooks externos / `HookRan`** (ADR-015 R3) não foram ligados ao efeito.
- **`Effect::ExportMemory` em `crates/mcp-harness`**: o harness constrói o driver sem exporter
  (default no-op), então rodar pelo harness **não grava bundle**. Ligar isso lá exigiria editar
  `crates/mcp-harness` (proibido) ou uma flag de config nova.
- **Sem teste de concorrência** entre dois processos exportando o mesmo bundle; a escrita é atômica
  e o skip é por hash, mas não há lock.
- **Sem validação `okf validate`** externa (não há crate/binário `okf` disponível).
- **`cargo test --workspace`** não rodado (proibido). Também não rodei `crates/parity-tests`.
- **Janela de workspace quebrado por outro agente**: `crates/kit/fsm-sqlite` ficou com erros de
  compilação (13 → 5 → 0, depois quebrou de novo e voltou) enquanto eu trabalhava, e
  `crates/graph/src` chegou a estar vazio; esperei e repeti. O `cargo test -p chieko-mcp-harness`
  deu **8 passed / 0 failed em duas execuções completas** (a última depois de o `kit-fsm-sqlite`
  voltar a compilar). Registro apenas o que foi executado de fato — nenhuma edição minha nesses
  crates.
- **`NoopMemoryExporter` + `Status`**: `Status::Done` não foi estendido com o resultado da
  exportação (evitaria quebrar serialização do harness); o detalhe fica no log
  (`Event::MemoryExported`) e em `ResearchState::export_error()`.

## 7. Pendências

1. Modelar achados na FSM (ou aceitar `Synthesis.findings`) para exportar um conceito OKF por
   achado, com `verified` por finding.
2. Reler as verificações humanas do CLI para promover para `human-reviewed` no executor.
3. Ligar `HookConfig`/`envAllowlist` (exec-form, timeout) ao fim da exportação e registrar
   `HookRan`.
4. Configuração (`ChiekoConfig`) para raiz do bundle/licença, em vez de `with_*` no código.
5. Lock/atomicidade do sidecar de hash sob exportações concorrentes.
6. Teste de integração exportando com o binário `chieko-harness-server` (fora do escopo deste
   prompt, que mandou não editar `crates/mcp-harness`).
