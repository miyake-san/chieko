//! `chieko-settings`: configuração em camadas e catálogo de modelos (ADR-016).
//!
//! - [`schema`]: tipos (`Settings`, `ProviderSettings`, `ModelSettings`, `KeyRef`…),
//!   [`SettingsError`] e [`settings_json_schema`] (escrito à mão, sem `schemars`).
//! - [`load`]: leitura user → workspace com origem de cada valor; o arquivo de workspace que
//!   defina provider/endpoint é recusado (fail-closed, R5).
//! - [`write`]: edição restrita a `llm.models` no arquivo de usuário, atômica e com proteção
//!   otimista contra modificação concorrente.
//! - [`catalog`]: cache SQLite `models.db` (WAL, `user_version = 1`) que sobrevive a refresh
//!   falho.
//! - [`resolve`]: configurações + ambiente injetável → `Vec<ModelCandidate>`, `CapabilityTable`
//!   e [`ResolvedAdapter`] (`kit-llm`).
//!
//! **Nenhum segredo é armazenado**: chaves são referências `{"env": "NOME"}`, lidas só em
//! [`resolve`]; erros e `Debug` citam apenas o nome da variável.

pub mod catalog;
pub mod load;
pub mod resolve;
pub mod schema;
pub mod write;

pub use catalog::{
    CACHE_DIR_ENV, Catalog, CatalogFilter, CatalogModel, FetchStatus, SCHEMA_VERSION,
    default_cache_path,
};
pub use load::{
    EffectiveSettings, MAX_SETTINGS_BYTES, SETTINGS_PATH_ENV, load, load_layered,
    user_settings_path, workspace_settings_path,
};
pub use resolve::{
    EnvSource, MapEnv, ProcessEnv, ResolvedAdapter, build_adapter, build_adapters,
    capability_table, read_key, resolve_candidates,
};
pub use schema::{
    ApiKind, DEFAULT_CATALOG_TTL_HOURS, KeyRef, LlmSettings, ModelSettings, PresetName,
    ProviderKind, ProviderSettings, SCHEMA_ID, SettingOrigin, Settings, SettingsError,
    capability_names, settings_json_schema,
};
pub use write::{UserSettingsSnapshot, write_models};
