//! Erros do store.

use std::path::PathBuf;

use uuid::Uuid;

/// Falhas de persistência.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Erro do SQLite.
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Erro de I/O em um arquivo.
    #[error("{path}: {source}")]
    Io {
        /// Arquivo/diretório envolvido.
        path: PathBuf,
        /// Erro original.
        #[source]
        source: std::io::Error,
    },
    /// JSON inválido numa coluna `*_json`.
    #[error("JSON inválido em {column}: {source}")]
    Json {
        /// Coluna de origem.
        column: &'static str,
        /// Erro do `serde_json`.
        #[source]
        source: serde_json::Error,
    },
    /// Arquivo Markdown que não pôde ser interpretado (só **esse** arquivo falha).
    #[error("{path}: {reason}")]
    Parse {
        /// Arquivo.
        path: PathBuf,
        /// Motivo.
        reason: String,
    },
    /// Registro inexistente (ex.: `update` de algo que não existe — RE-5).
    #[error("{kind} {id} não encontrado")]
    NotFound {
        /// Tipo do registro.
        kind: &'static str,
        /// Identificador.
        id: Uuid,
    },
}

impl StoreError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

/// Resultado do store.
pub type Result<T, E = StoreError> = std::result::Result<T, E>;
