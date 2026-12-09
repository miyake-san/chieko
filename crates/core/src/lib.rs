//! Tipos de domínio do Chieko. Base da pirâmide: não faz I/O de rede nem de banco.
//!
//! O contrato real aqui é de **serialização** (JSON no MCP/web, YAML/SQLite na persistência).
//! Veja `docs/rust-migration/handoff-02-core.md`.
//!
//! Itens mortos do Python **não** foram portados (D5): interfaces sem implementação, campos de
//! config sem consumidor, `embedding`, `Article`, `Entity`, `Relationship` (entram com a fase
//! que os consumir).

pub mod config;
pub mod models;
pub mod time;

pub use config::{ChiekoConfig, ConfigError};
pub use models::{KnowledgeItem, ResearchSession, ResearchSessionStatus, Source, Tag};
