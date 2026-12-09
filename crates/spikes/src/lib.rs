//! Spikes das ADRs 011 (YAML, 0.6) e 012 (`rmcp` + stdio, 0.5). Código descartável: nenhum outro
//! crate depende deste. Resultados em `docs/rust-migration/parallel/spikes-report.md`.

pub mod emit_check;
pub mod mcp;
pub mod yaml;
