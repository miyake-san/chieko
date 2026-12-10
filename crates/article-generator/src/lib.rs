//! Gerador determinístico de artigos Markdown a partir de [`chieko_core::KnowledgeItem`].
//!
//! Porta `packages/article-generator` (`docs/rust-migration/handoff-06-article-generator.md`) sem
//! I/O nem dependência de relógio implícito (`now` injetado). Implementa a alternativa pura em Rust
//! recomendada em `D-ag-2` (sem motor Jinja em runtime, preservando saída equivalente aos cinco
//! templates originais com ordem determinística de tags e escape seguro de títulos no frontmatter).

mod generator;
mod model;
mod templates;

pub use generator::{ArticleGenerator, generate_outline};
pub use model::{Article, ArticleError, ArticleType};
