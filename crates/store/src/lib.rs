//! Persistência do Chieko: **Markdown = verdade**, **SQLite (WAL + FTS5) = índice reconstruível**.
//!
//! - [`Vault`]: fachada de itens de conhecimento (arquivo → índice) com `reindex` (KB-3).
//! - [`SessionRepo`]: sessões de pesquisa, mutações atômicas (RE-1).
//! - [`Db`]: conexão única por processo (WAL, `busy_timeout`), compartilhável entre os dois.
//! - [`schema`]: DDL literal compatível com o `chieko.db` do Python.
//!
//! API **síncrona**; servidores `async` envolvem as chamadas em `spawn_blocking` (D-core-1).
//! Contrato e defeitos corrigidos: `docs/rust-migration/handoff-03-knowledge-base.md`.

pub mod db;
pub mod error;
pub mod fts;
pub mod markdown;
pub mod schema;
pub mod sessions;
pub mod vault;

pub use db::Db;
pub use error::{Result, StoreError};
pub use fts::SearchMode;
pub use markdown::MarkdownStorage;
pub use sessions::SessionRepo;
pub use vault::{ReindexReport, Vault};
