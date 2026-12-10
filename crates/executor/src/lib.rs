//! Executor da pesquisa em **modo harness** (a LLM e a busca ficam com o agente que chama).
//!
//! ```text
//! harness ── start ──▶ HarnessDriver ──▶ Status::Waiting{tasks}
//!    ▲                      │  roda sozinho: Fetch (guard SSRF) e Persist
//!    └── submit(task_id) ───┘  o resto (Search, CallLlm) vira Task para o harness
//! ```
//!
//! O estado vive no log de eventos (`kit_fsm::EventStore`): reabrir o driver devolve as mesmas
//! tarefas com os mesmos ids. Veja `docs/research/ldr-rust-fsm-byok-vs-tool-classificador.md`.
//!
//! Exportação de memória (ADR-015): [`Effect::ExportMemory`] vai para a porta
//! [`MemoryExportSink`] — [`NoopMemoryExporter`] por padrão, [`BundleMemoryExporter`] quando o
//! driver é configurado com [`HarnessDriver::with_memory_exporter`].
//!
//! Modo **BYOK** ([`byok`]): o mesmo driver, mas as tarefas `Llm` são resolvidas por um
//! [`kit_llm::LlmProvider`] escolhido pelo [`kit_router::RoutePolicy`] (com cooldown/fallback), e
//! as `Search` por um [`byok::Searcher`]. A `ResearchMachine` não muda.

pub mod byok;
mod driver;
mod export;
mod persist;
mod task;

pub use driver::{ExecError, HarnessDriver, MAX_EVIDENCE_CHARS};
pub use export::{
    BundleMemoryExporter, ExportReport, HASH_FILE, MemoryExportSink, NativeExporter,
    NoopMemoryExporter, OffThreadMemoryExporter, export_blocking,
};
pub use persist::{OffThread, Persister, VaultPersister, item_id, persist_off_thread};
pub use task::{Status, Submission, Task, task_id};
