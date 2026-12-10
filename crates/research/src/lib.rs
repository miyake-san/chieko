//! Motor de pesquisa **determinístico**: citações, relatório e coleta de fontes.
//!
//! Sem I/O próprio: a coleta usa a porta [`kit_web_fetch::Fetcher`] e a persistência de sessões
//! fica em `chieko-store::SessionRepo`. O relógio é sempre injetado, então relatórios são
//! reproduzíveis (golden/snapshots). Contrato: `docs/rust-migration/handoff-05-research-engine.md`.

mod citations;
mod collector;
mod machine;
mod reporter;

pub use citations::{CitationStyle, CitationTracker};
pub use collector::SourceCollector;
pub use machine::{
    Effect, Event, Evidence, ExportOp, GapCheck, Hit, LlmRequest, PersistOp, Phase, ResearchConfig,
    ResearchError, ResearchMachine, ResearchState, Synthesis,
};
pub use reporter::ReportGenerator;
