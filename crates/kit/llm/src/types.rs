//! Tipos de domínio independentes de SDK. Todos `serde`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::ProviderError;
use crate::ids::ModelId;

/// Papel de uma mensagem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Instruções de sistema.
    System,
    /// Instruções do desenvolvedor (pode virar `system` conforme o adapter).
    Developer,
    /// Usuário.
    User,
    /// Assistente.
    Assistant,
    /// Resultado de ferramenta.
    Tool,
}

/// Origem de mídia (imagem/áudio): bytes em base64 ou URI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MediaSource {
    /// Conteúdo em base64 (sem prefixo `data:`).
    Base64 {
        /// Dados em base64.
        data: String,
    },
    /// URL/URI (o adapter decide se o provider aceita).
    Uri {
        /// URI.
        uri: String,
    },
}

/// Parte de conteúdo de uma mensagem.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    /// Texto.
    Text {
        /// Texto.
        text: String,
    },
    /// Imagem.
    Image {
        /// MIME (`image/png`…).
        mime: String,
        /// Origem.
        source: MediaSource,
    },
    /// Áudio.
    Audio {
        /// MIME.
        mime: String,
        /// Origem.
        source: MediaSource,
    },
    /// Chamada de ferramenta feita pelo modelo.
    ToolCall {
        /// Id da chamada.
        id: String,
        /// Nome da ferramenta.
        name: String,
        /// Argumentos já como JSON.
        arguments: Value,
    },
    /// Resultado de uma chamada.
    ToolResult {
        /// Id da chamada respondida.
        id: String,
        /// Nome da ferramenta (necessário para Gemini quando não deduzível do histórico).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Conteúdo textual do resultado.
        content: String,
        /// `true` se a ferramenta falhou.
        #[serde(default)]
        is_error: bool,
    },
}

impl ContentPart {
    /// Atalho para texto.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }
}

/// Mensagem do histórico.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Papel.
    pub role: Role,
    /// Conteúdo.
    pub content: Vec<ContentPart>,
    /// Nome opcional do autor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Message {
    /// Mensagem de texto simples.
    pub fn text(role: Role, text: impl Into<String>) -> Self {
        Self {
            role,
            content: vec![ContentPart::text(text)],
            name: None,
        }
    }
}

/// Ferramenta oferecida ao modelo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    /// Nome.
    pub name: String,
    /// Descrição.
    #[serde(default)]
    pub description: String,
    /// JSON Schema dos argumentos.
    pub input_schema: Value,
}

/// Política de escolha de ferramenta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolChoice {
    /// O modelo decide.
    Auto,
    /// Proíbe tools.
    None,
    /// Exige alguma tool.
    Required,
    /// Exige uma tool específica.
    Tool {
        /// Nome.
        name: String,
    },
}

/// Formato de saída pedido.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OutputFormat {
    /// Texto livre.
    #[default]
    Text,
    /// JSON qualquer (JSON mode).
    Json,
    /// JSON conforme schema.
    JsonSchema {
        /// Nome do schema.
        name: String,
        /// Schema.
        schema: Value,
        /// Modo estrito.
        #[serde(default)]
        strict: bool,
    },
}

/// Requisição normalizada.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LlmRequest {
    /// Modelo.
    pub model: ModelId,
    /// Histórico.
    pub messages: Vec<Message>,
    /// Ferramentas.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolDefinition>,
    /// Escolha de ferramenta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
    /// Formato de saída.
    #[serde(default)]
    pub output_format: OutputFormat,
    /// Temperatura.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// top_p.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    /// Teto de tokens de saída.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    /// Pede streaming (informativo; o método chamado — `complete` ou `stream` — manda).
    #[serde(default)]
    pub stream: bool,
    /// Metadados locais (correlation id etc.). NÃO são enviados ao provider.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
    /// Campos extras mesclados no corpo de topo da requisição (ex.: preferências de roteamento do
    /// OpenRouter). Não sobrescrevem campos gerados pelo adapter. Nunca coloque segredos aqui.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

impl LlmRequest {
    /// Requisição mínima com uma mensagem de usuário.
    pub fn user(model: impl Into<ModelId>, text: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            messages: vec![Message::text(Role::User, text)],
            tools: Vec::new(),
            tool_choice: None,
            output_format: OutputFormat::Text,
            temperature: None,
            top_p: None,
            max_output_tokens: None,
            stream: false,
            metadata: BTreeMap::new(),
            extra: Map::new(),
        }
    }
}

/// Motivo de término.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    /// Fim natural.
    Stop,
    /// Limite de tokens.
    Length,
    /// O modelo pediu ferramentas.
    ToolCalls,
    /// Bloqueio de conteúdo.
    ContentFilter,
    /// Motivo desconhecido/ausente.
    #[default]
    Unknown,
    /// Valor do provider sem mapeamento.
    Other(String),
}

/// Uso de tokens.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Tokens de entrada.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    /// Tokens de saída.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Total.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    /// Tokens de raciocínio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    /// Tokens de entrada vindos de cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
}

/// Resposta completa normalizada.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LlmResponse {
    /// Id da resposta no provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Modelo efetivamente usado (relevante em roteadores como OpenRouter).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Saída: partes `Text` e `ToolCall`.
    pub output: Vec<ContentPart>,
    /// Motivo de término.
    pub finish_reason: FinishReason,
    /// Uso.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// Id de requisição do provider (header `x-request-id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_request_id: Option<String>,
    /// Campos desconhecidos do provider, sem segredos.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

impl LlmResponse {
    /// Texto concatenado das partes `Text`.
    pub fn text(&self) -> String {
        self.output
            .iter()
            .filter_map(|p| match p {
                ContentPart::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// Chamadas de ferramenta, na ordem.
    pub fn tool_calls(&self) -> Vec<&ContentPart> {
        self.output
            .iter()
            .filter(|p| matches!(p, ContentPart::ToolCall { .. }))
            .collect()
    }
}

/// Evento de streaming normalizado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LlmEvent {
    /// Início da resposta.
    Started {
        /// Id no provider.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Modelo.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    /// Trecho de texto.
    TextDelta {
        /// Texto.
        text: String,
    },
    /// Trecho de raciocínio (resumo) exposto pelo provider.
    ReasoningDelta {
        /// Texto.
        text: String,
    },
    /// Fragmento de chamada de ferramenta; `index` agrupa os fragmentos.
    ToolCallDelta {
        /// Índice da chamada.
        index: u32,
        /// Id (normalmente só no primeiro fragmento).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Nome (idem).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Pedaço do JSON de argumentos.
        arguments_delta: String,
    },
    /// Uso de tokens.
    Usage {
        /// Uso.
        usage: Usage,
    },
    /// Fim da resposta.
    Completed {
        /// Motivo.
        finish_reason: FinishReason,
    },
    /// Evento não mapeado, preservado (sem segredos).
    Other {
        /// Tipo/nome do evento.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Dados sanitizados.
        data: Value,
    },
}

#[derive(Debug, Default)]
struct PendingCall {
    id: Option<String>,
    name: Option<String>,
    args: String,
}

/// Monta um [`LlmResponse`] a partir de eventos (usado por `LlmEventStream::collect`).
#[derive(Debug, Default)]
pub struct ResponseBuilder {
    response: LlmResponse,
    text: String,
    calls: BTreeMap<u32, PendingCall>,
}

impl ResponseBuilder {
    /// Builder vazio.
    pub fn new() -> Self {
        Self::default()
    }

    /// Incorpora um evento.
    pub fn push(&mut self, event: LlmEvent) {
        match event {
            LlmEvent::Started { id, model } => {
                self.response.id = id.or(self.response.id.take());
                self.response.model = model.or(self.response.model.take());
            }
            LlmEvent::TextDelta { text } => self.text.push_str(&text),
            LlmEvent::ReasoningDelta { .. } | LlmEvent::Other { .. } => {}
            LlmEvent::ToolCallDelta {
                index,
                id,
                name,
                arguments_delta,
            } => {
                let call = self.calls.entry(index).or_default();
                call.id = id.or(call.id.take());
                call.name = name.or(call.name.take());
                call.args.push_str(&arguments_delta);
            }
            LlmEvent::Usage { usage } => self.response.usage = Some(usage),
            LlmEvent::Completed { finish_reason } => self.response.finish_reason = finish_reason,
        }
    }

    /// Finaliza; erro se algum JSON de argumentos for inválido ou faltar nome de tool.
    pub fn finish(mut self) -> Result<LlmResponse, ProviderError> {
        if !self.text.is_empty() {
            self.response
                .output
                .push(ContentPart::Text { text: self.text });
        }
        for (index, call) in self.calls {
            let name = call
                .name
                .ok_or_else(|| ProviderError::Protocol(format!("tool call {index} sem nome")))?;
            let arguments = parse_arguments(&call.args)?;
            let id = call.id.unwrap_or_else(|| format!("call_{index}"));
            self.response.output.push(ContentPart::ToolCall {
                id,
                name,
                arguments,
            });
        }
        Ok(self.response)
    }
}

/// Converte a string de argumentos de uma tool em JSON (`""` vira `{}`).
pub(crate) fn parse_arguments(raw: &str) -> Result<Value, ProviderError> {
    if raw.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_str(raw)
        .map_err(|_| ProviderError::Protocol("argumentos de tool call não são JSON válido".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_roundtrip_and_defaults() {
        let mut req = LlmRequest::user("m", "oi");
        req.extra.insert("provider".into(), json!({"order": ["a"]}));
        req.output_format = OutputFormat::JsonSchema {
            name: "s".into(),
            schema: json!({"type":"object"}),
            strict: true,
        };
        let s = serde_json::to_string(&req).unwrap();
        assert_eq!(serde_json::from_str::<LlmRequest>(&s).unwrap(), req);
        let minimal: LlmRequest = serde_json::from_str(r#"{"model":"m","messages":[]}"#).unwrap();
        assert_eq!(minimal.output_format, OutputFormat::Text);
    }

    #[test]
    fn content_part_wire_shape_is_stable() {
        let v = serde_json::to_value(ContentPart::ToolCall {
            id: "1".into(),
            name: "f".into(),
            arguments: json!({"a":1}),
        })
        .unwrap();
        assert_eq!(
            v,
            json!({"type":"tool_call","id":"1","name":"f","arguments":{"a":1}})
        );
        let v = serde_json::to_value(LlmEvent::TextDelta { text: "x".into() }).unwrap();
        assert_eq!(v, json!({"type":"text_delta","text":"x"}));
        assert_eq!(
            serde_json::to_value(FinishReason::Other("z".into())).unwrap(),
            json!({"other":"z"})
        );
    }

    #[test]
    fn builder_assembles_fragmented_tool_calls() {
        let mut b = ResponseBuilder::new();
        b.push(LlmEvent::Started {
            id: Some("r1".into()),
            model: Some("m".into()),
        });
        b.push(LlmEvent::TextDelta { text: "a".into() });
        b.push(LlmEvent::TextDelta { text: "b".into() });
        for (id, name, frag) in [(Some("c1"), Some("f"), "{\"x\":"), (None, None, "1}")] {
            b.push(LlmEvent::ToolCallDelta {
                index: 0,
                id: id.map(Into::into),
                name: name.map(Into::into),
                arguments_delta: frag.into(),
            });
        }
        b.push(LlmEvent::Completed {
            finish_reason: FinishReason::ToolCalls,
        });
        let r = b.finish().unwrap();
        assert_eq!(r.text(), "ab");
        assert_eq!(r.tool_calls().len(), 1);
        assert_eq!(
            r.output[1],
            ContentPart::ToolCall {
                id: "c1".into(),
                name: "f".into(),
                arguments: json!({"x":1})
            }
        );
        assert_eq!(r.finish_reason, FinishReason::ToolCalls);
    }

    #[test]
    fn builder_rejects_invalid_arguments() {
        let mut b = ResponseBuilder::new();
        b.push(LlmEvent::ToolCallDelta {
            index: 0,
            id: None,
            name: Some("f".into()),
            arguments_delta: "{bad".into(),
        });
        assert!(b.finish().is_err());
    }
}
