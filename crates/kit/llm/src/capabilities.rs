//! Capabilities declaradas por `(provider, modelo)`. Nunca inferidas pelo nome do provider.

use serde::{Deserialize, Serialize};

use crate::error::ProviderError;
use crate::ids::{ModelId, ProviderId};
use crate::types::{ContentPart, LlmRequest, OutputFormat};

/// Estado de uma capability. `Unknown` é válido e bloqueia features estritas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    /// Confirmado por configuração explícita ou fixture.
    Supported,
    /// Confirmadamente ausente.
    Unsupported,
    /// Não declarado (padrão).
    #[default]
    Unknown,
}

impl Support {
    /// `true` só para `Supported`.
    pub fn is_supported(self) -> bool {
        self == Self::Supported
    }
}

/// Matriz de capabilities de um modelo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    /// Entrada de texto.
    pub text_input: Support,
    /// Entrada de imagem.
    pub image_input: Support,
    /// Entrada de áudio.
    pub audio_input: Support,
    /// Saída de texto.
    pub text_output: Support,
    /// Saída de áudio.
    pub audio_output: Support,
    /// Streaming de texto.
    pub stream_text: Support,
    /// Streaming de raciocínio.
    pub stream_reasoning: Support,
    /// Streaming de argumentos de tool.
    pub stream_tool_args: Support,
    /// Tool/function calling.
    pub tool_calling: Support,
    /// Tools em paralelo.
    pub parallel_tools: Support,
    /// Schema estrito de tools.
    pub strict_tool_schema: Support,
    /// JSON mode.
    pub json_mode: Support,
    /// JSON Schema estrito na saída.
    pub json_schema_strict: Support,
    /// Embeddings.
    pub embeddings: Support,
    /// Transcrição (STT).
    pub transcription: Support,
    /// Síntese de voz (TTS).
    pub speech_synthesis: Support,
    /// Áudio em tempo real.
    pub realtime_audio: Support,
    /// Tools server-side.
    pub server_tools: Support,
    /// MCP remoto repassado ao provider.
    pub mcp_passthrough: Support,
    /// Conversas com estado no servidor.
    pub stateful_conversations: Support,
}

impl Capabilities {
    /// Tudo `Unknown`.
    pub fn unknown() -> Self {
        Self::default()
    }

    /// Recusa a requisição se ela usa um recurso que não está `Supported` (ADR-014: `Unknown` bloqueia
    /// tools, JSON mode/schema e mídia; streaming só é bloqueado se `Unsupported`).
    pub fn check(&self, request: &LlmRequest, streaming: bool) -> Result<(), ProviderError> {
        let need = |ok: bool, what: &str| {
            if ok {
                Ok(())
            } else {
                Err(ProviderError::Unsupported(format!(
                    "{what} não declarado como suportado para o modelo {}",
                    request.model
                )))
            }
        };
        if !request.tools.is_empty() {
            need(self.tool_calling.is_supported(), "tool_calling")?;
        }
        match request.output_format {
            OutputFormat::Text => {}
            OutputFormat::Json => need(self.json_mode.is_supported(), "json_mode")?,
            OutputFormat::JsonSchema { .. } => {
                need(self.json_schema_strict.is_supported(), "json_schema_strict")?
            }
        }
        for part in request.messages.iter().flat_map(|m| m.content.iter()) {
            match part {
                ContentPart::Image { .. } => need(self.image_input.is_supported(), "image_input")?,
                ContentPart::Audio { .. } => need(self.audio_input.is_supported(), "audio_input")?,
                _ => {}
            }
        }
        if streaming && self.stream_text == Support::Unsupported {
            return Err(ProviderError::Unsupported(format!(
                "stream_text não suportado pelo modelo {}",
                request.model
            )));
        }
        Ok(())
    }

    /// Texto + streaming de texto + tools + JSON/JSON Schema declarados `Supported`.
    /// Atalho para testes e configuração do usuário; só use após validar o modelo.
    pub fn text_agent() -> Self {
        Self {
            text_input: Support::Supported,
            text_output: Support::Supported,
            stream_text: Support::Supported,
            stream_tool_args: Support::Supported,
            tool_calling: Support::Supported,
            json_mode: Support::Supported,
            json_schema_strict: Support::Supported,
            ..Self::default()
        }
    }
}

/// Uma linha da tabela.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityEntry {
    /// Provider.
    pub provider: ProviderId,
    /// Modelo; `"*"` vale para qualquer modelo do provider sem entrada exata.
    pub model: ModelId,
    /// Capabilities declaradas.
    pub capabilities: Capabilities,
}

/// Tabela `(provider, model) → Capabilities`. Serializável (vetor de entradas).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityTable {
    entries: Vec<CapabilityEntry>,
}

impl CapabilityTable {
    /// Tabela vazia (tudo `Unknown`).
    pub fn new() -> Self {
        Self::default()
    }

    /// Declara (ou substitui) a entrada de um modelo.
    pub fn declare(
        mut self,
        provider: impl Into<ProviderId>,
        model: impl Into<ModelId>,
        capabilities: Capabilities,
    ) -> Self {
        let (provider, model) = (provider.into(), model.into());
        self.entries
            .retain(|e| !(e.provider == provider && e.model == model));
        self.entries.push(CapabilityEntry {
            provider,
            model,
            capabilities,
        });
        self
    }

    /// Capabilities do par: entrada exata, depois `"*"`, senão tudo `Unknown`.
    pub fn get(&self, provider: &ProviderId, model: &ModelId) -> Capabilities {
        let find = |m: &str| {
            self.entries
                .iter()
                .find(|e| &e.provider == provider && e.model.as_str() == m)
                .map(|e| e.capabilities)
        };
        find(model.as_str())
            .or_else(|| find("*"))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_by_default_and_wildcard_fallback() {
        let p = ProviderId::new("x");
        let t = CapabilityTable::new()
            .declare("x", "*", Capabilities::text_agent())
            .declare(
                "x",
                "special",
                Capabilities {
                    tool_calling: Support::Unsupported,
                    ..Capabilities::text_agent()
                },
            );
        assert_eq!(
            t.get(&p, &ModelId::new("other")).tool_calling,
            Support::Supported
        );
        assert_eq!(
            t.get(&p, &ModelId::new("special")).tool_calling,
            Support::Unsupported
        );
        assert_eq!(
            t.get(&ProviderId::new("y"), &ModelId::new("other")),
            Capabilities::unknown()
        );
    }

    #[test]
    fn serde_roundtrip_keeps_unknown_default() {
        let t = CapabilityTable::new().declare("x", "m", Capabilities::text_agent());
        let json = serde_json::to_string(&t).unwrap();
        let back: CapabilityTable = serde_json::from_str(&json).unwrap();
        assert_eq!(t, back);
        let c: Capabilities = serde_json::from_str(r#"{"tool_calling":"supported"}"#).unwrap();
        assert_eq!(c.json_mode, Support::Unknown);
    }
}
