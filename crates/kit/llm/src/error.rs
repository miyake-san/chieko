//! Erros tipados de provider.

use std::time::Duration;

/// Falha ao falar com um provider. Mensagens já vêm sem segredos.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    /// Configuração local inválida (URL, header, modelo).
    #[error("configuração inválida: {0}")]
    Config(String),
    /// A requisição pede algo que o adapter/modelo não declara suportar (capability ausente ou `Unknown`).
    #[error("não suportado: {0}")]
    Unsupported(String),
    /// 401/403.
    #[error("autenticação recusada (HTTP {status}): {message}")]
    Auth {
        /// Status HTTP.
        status: u16,
        /// Mensagem redigida.
        message: String,
    },
    /// 429 (ou equivalente), com `Retry-After` quando informado em segundos.
    #[error("rate limit (HTTP {status}), retry_after={retry_after:?}: {message}")]
    RateLimited {
        /// Status HTTP.
        status: u16,
        /// Espera pedida pelo servidor (apenas formato em segundos; HTTP-date vira `None`).
        retry_after: Option<Duration>,
        /// Mensagem redigida.
        message: String,
    },
    /// Outros 4xx: requisição rejeitada (schema, modelo inexistente…). Não repetir.
    #[error("requisição rejeitada (HTTP {status}): {message}")]
    BadRequest {
        /// Status HTTP.
        status: u16,
        /// Mensagem redigida.
        message: String,
    },
    /// 5xx.
    #[error("erro do servidor (HTTP {status}): {message}")]
    Server {
        /// Status HTTP.
        status: u16,
        /// Mensagem redigida.
        message: String,
    },
    /// Destino recusado pela guarda SSRF (IP privado/loopback/link-local/metadata sem opt-in).
    /// Não é retryável: repetir dá o mesmo resultado.
    #[error("destino bloqueado: {0}")]
    Blocked(String),
    /// Falha de rede/TLS/desconexão.
    #[error("falha de transporte: {0}")]
    Transport(String),
    /// Tempo esgotado (conexão, primeiro byte, ocioso no stream ou total).
    #[error("timeout: {0}")]
    Timeout(String),
    /// Resposta que não segue o protocolo esperado (JSON inválido, stream truncado…).
    #[error("resposta inválida: {0}")]
    Protocol(String),
    /// Erro informado pelo provider dentro do stream/corpo 200.
    #[error("erro do provider: {message}")]
    Provider {
        /// Código do provider, se houver.
        code: Option<String>,
        /// Mensagem redigida.
        message: String,
    },
}

impl ProviderError {
    /// Candidato a retry (timeout, transporte, 408/429/5xx). A política de retry pertence ao router,
    /// não ao adapter (ver ADR-014).
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::RateLimited { .. }
            | Self::Server { .. }
            | Self::Transport(_)
            | Self::Timeout(_) => true,
            Self::BadRequest { status, .. } => *status == 408,
            _ => false,
        }
    }

    /// `Retry-After` pedido pelo servidor, se houver.
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RateLimited { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}
