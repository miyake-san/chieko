//! `kit-llm`: contrato agnóstico de provider LLM.
//!
//! - Tipos de domínio `serde` sem structs de SDK ([`LlmRequest`], [`LlmResponse`], [`LlmEvent`]…).
//! - [`Capabilities`] por `(provider, modelo)`, com estado `Unknown` que bloqueia recursos estritos.
//! - [`LlmProvider`] (`async fn` nativo, sem `dyn`) e [`ProviderError`] tipado (rate limit + `Retry-After`).
//! - [`SseParser`] incremental, que não assume nomes de evento.
//! - Adapters HTTP: [`OpenAiWireAdapter`] (Responses/Chat; OpenRouter, NIM, xAI texto, custom),
//!   [`GeminiAdapter`] (Interactions e Generate Content) e [`AnthropicAdapter`] (Messages).
//! - Guarda SSRF no transporte ([`EndpointPolicy`]): IP privado/loopback/link-local/metadata
//!   recusado por padrão, inclusive na resolução DNS; loopback e rede privada só por opt-in.
//!
//! Retry, fallback e roteamento NÃO estão aqui: pertencem ao router (ADR-014). Chaves ficam em
//! [`Secret`] e nunca aparecem em `Debug` ou nas mensagens de erro.
//! Este crate é genérico: não depende de nenhum `chieko-*`.

pub mod anthropic;
pub mod capabilities;
pub mod error;
pub mod gemini;
pub mod http;
pub mod ids;
pub mod openai;
pub mod provider;
pub mod secret;
pub mod sse;
pub mod types;
mod util;

pub use anthropic::{ANTHROPIC_VERSION, AnthropicAdapter};
pub use capabilities::{Capabilities, CapabilityEntry, CapabilityTable, Support};
pub use error::ProviderError;
pub use gemini::{GeminiAdapter, GeminiApi};
pub use http::{AuthScheme, EndpointPolicy, HttpConfig, validate_base_url};
pub use ids::{ModelId, ProviderId};
pub use openai::{OpenAiApi, OpenAiPreset, OpenAiWireAdapter};
pub use provider::{LlmEventStream, LlmProvider};
pub use secret::{Secret, redact_text, sanitize_value};
pub use sse::{SseEvent, SseParser};
pub use types::{
    ContentPart, FinishReason, LlmEvent, LlmRequest, LlmResponse, MediaSource, Message,
    OutputFormat, ResponseBuilder, Role, ToolChoice, ToolDefinition, Usage,
};
