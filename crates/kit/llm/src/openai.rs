//! Adapter para o wire OpenAI (Responses e Chat Completions).
//!
//! Serve OpenAI, OpenRouter, NVIDIA NIM, xAI (texto) e endpoints customizados, mas só enquanto as
//! capabilities declaradas permitirem: "compatível com OpenAI" não é especificação (ADR-014).
//! Perdas conhecidas: `Developer` vira `system` no Chat; `is_error` de `ToolResult` não tem destino;
//! áudio de entrada não é suportado; Chat envia `max_tokens`.

use serde_json::{Map, Value, json};

use crate::capabilities::{Capabilities, CapabilityTable};
use crate::error::ProviderError;
use crate::http::{AuthScheme, HttpConfig, SseDecoder, Transport};
use crate::ids::{ModelId, ProviderId};
use crate::models::{
    ModelInfo, ModelLister, Pager, parse_openai_models, parse_openrouter_models, query,
};
use crate::provider::{LlmEventStream, LlmProvider};
use crate::secret::{Secret, redact_text, sanitize_value};
use crate::sse::SseEvent;
use crate::types::{
    ContentPart, FinishReason, LlmEvent, LlmRequest, LlmResponse, Message, OutputFormat, Role,
    ToolChoice, Usage, parse_arguments,
};
use crate::util::{
    as_text, get_str, get_u64, media_url, merge_extra, unknown_fields, usage_or_none,
};

/// Qual API do wire OpenAI usar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAiApi {
    /// `POST /chat/completions`.
    ChatCompletions,
    /// `POST /responses`.
    Responses,
}

/// Provedores hospedados com preset de `base_url` (todos com `Authorization: Bearer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAiPreset {
    /// `https://api.openai.com/v1`.
    OpenAi,
    /// `https://openrouter.ai/api/v1`.
    OpenRouter,
    /// `https://integrate.api.nvidia.com/v1` (NIM hospedado; self-hosted usa `new`).
    NvidiaNim,
    /// `https://api.x.ai/v1`.
    Xai,
}

impl OpenAiPreset {
    /// Id de provider usado na tabela de capabilities.
    pub fn provider_id(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::OpenRouter => "openrouter",
            Self::NvidiaNim => "nvidia-nim",
            Self::Xai => "xai",
        }
    }

    /// URL base oficial.
    pub fn base_url(self) -> &'static str {
        match self {
            Self::OpenAi => "https://api.openai.com/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::NvidiaNim => "https://integrate.api.nvidia.com/v1",
            Self::Xai => "https://api.x.ai/v1",
        }
    }

    /// Configuração HTTP do preset (padrões de timeout/limite de [`HttpConfig::new`]).
    pub fn config(self, api_key: Secret) -> HttpConfig {
        HttpConfig::new(self.base_url(), Some(api_key), AuthScheme::Bearer)
    }

    /// Formato de listagem de modelos do preset (ADR-016).
    pub fn listing(self) -> OpenAiListing {
        match self {
            Self::OpenRouter => OpenAiListing::openrouter(),
            Self::OpenAi | Self::NvidiaNim | Self::Xai => OpenAiListing::Plain,
        }
    }
}

/// Como [`ModelLister::list_models`] lista modelos num endpoint OpenAI-wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpenAiListing {
    /// `GET {base}/models` numa página só, formato OpenAI (`data[].id`). Padrão de [`OpenAiWireAdapter::new`].
    #[default]
    Plain,
    /// OpenRouter: `GET {base}/models?limit={page_size}&offset={n}`, formato OpenRouter (preço,
    /// contexto, `supported_parameters`). Para quando a página vem com menos (ou mais) itens que
    /// `page_size`.
    OpenRouter {
        /// Itens por página (`limit`); documentado até 1000.
        page_size: u32,
    },
}

impl OpenAiListing {
    /// `page_size` padrão do OpenRouter (padrão documentado do endpoint).
    pub const OPENROUTER_PAGE_SIZE: u32 = 500;

    /// OpenRouter com [`Self::OPENROUTER_PAGE_SIZE`].
    pub fn openrouter() -> Self {
        Self::OpenRouter {
            page_size: Self::OPENROUTER_PAGE_SIZE,
        }
    }
}

/// Adapter OpenAI-wire.
#[derive(Debug, Clone)]
pub struct OpenAiWireAdapter {
    id: ProviderId,
    api: OpenAiApi,
    transport: Transport,
    capabilities: CapabilityTable,
    stream_usage: bool,
    listing: OpenAiListing,
}

impl OpenAiWireAdapter {
    /// Adapter genérico: serve qualquer endpoint compatível (base_url/headers/auth configuráveis).
    pub fn new(
        id: impl Into<ProviderId>,
        api: OpenAiApi,
        config: &HttpConfig,
    ) -> Result<Self, ProviderError> {
        Ok(Self {
            id: id.into(),
            api,
            transport: Transport::new(config)?,
            capabilities: CapabilityTable::new(),
            stream_usage: true,
            listing: OpenAiListing::Plain,
        })
    }

    /// Adapter de um preset: mesma `base_url`/auth/headers de [`OpenAiPreset::config`] e o formato
    /// de listagem de [`OpenAiPreset::listing`].
    pub fn from_preset(
        preset: OpenAiPreset,
        api_key: Secret,
        api: OpenAiApi,
    ) -> Result<Self, ProviderError> {
        Ok(
            Self::new(preset.provider_id(), api, &preset.config(api_key))?
                .with_listing(preset.listing()),
        )
    }

    /// `https://api.openai.com/v1`.
    pub fn openai(api_key: Secret, api: OpenAiApi) -> Result<Self, ProviderError> {
        Self::from_preset(OpenAiPreset::OpenAi, api_key, api)
    }

    /// `https://openrouter.ai/api/v1`. Headers de atribuição (`HTTP-Referer`, `X-Title`) são opcionais.
    pub fn openrouter(
        api_key: Secret,
        api: OpenAiApi,
        attribution: Vec<(String, String)>,
    ) -> Result<Self, ProviderError> {
        let mut config = OpenAiPreset::OpenRouter.config(api_key);
        config.extra_headers = attribution;
        Ok(
            Self::new(OpenAiPreset::OpenRouter.provider_id(), api, &config)?
                .with_listing(OpenAiPreset::OpenRouter.listing()),
        )
    }

    /// NVIDIA NIM hospedado (`https://integrate.api.nvidia.com/v1`), Chat Completions.
    pub fn nvidia_nim(api_key: Secret) -> Result<Self, ProviderError> {
        Self::from_preset(OpenAiPreset::NvidiaNim, api_key, OpenAiApi::ChatCompletions)
    }

    /// xAI texto (`https://api.x.ai/v1`). Voz (`/v1/tts`, `/v1/stt`) não é coberta.
    pub fn xai(api_key: Secret, api: OpenAiApi) -> Result<Self, ProviderError> {
        Self::from_preset(OpenAiPreset::Xai, api_key, api)
    }

    /// Define as capabilities por modelo. Sem isto tudo é `Unknown` e tools/JSON ficam bloqueados.
    #[must_use]
    pub fn with_capabilities(mut self, table: CapabilityTable) -> Self {
        self.capabilities = table;
        self
    }

    /// Envia `stream_options.include_usage` no Chat (padrão `true`); desligue para servidores que rejeitam.
    #[must_use]
    pub fn with_stream_usage(mut self, enabled: bool) -> Self {
        self.stream_usage = enabled;
        self
    }

    /// Formato de listagem de modelos (ex.: OpenRouter atrás de `new` com `base_url` própria).
    #[must_use]
    pub fn with_listing(mut self, listing: OpenAiListing) -> Self {
        self.listing = listing;
        self
    }

    /// `GET` de listagem; 404 = endpoint compatível sem listagem → `Unsupported("listing")`.
    async fn listing_get(&self, path_and_query: &str) -> Result<Value, ProviderError> {
        self.transport
            .get_json(path_and_query)
            .await
            .map_err(|e| match e {
                ProviderError::BadRequest { status: 404, .. } => {
                    ProviderError::Unsupported("listing".to_owned())
                }
                other => other,
            })
    }

    fn path(&self) -> &'static str {
        match self.api {
            OpenAiApi::ChatCompletions => "/chat/completions",
            OpenAiApi::Responses => "/responses",
        }
    }

    fn body(&self, request: &LlmRequest, streaming: bool) -> Result<Value, ProviderError> {
        match self.api {
            OpenAiApi::ChatCompletions => chat_body(request, streaming, self.stream_usage),
            OpenAiApi::Responses => responses_body(request, streaming),
        }
    }
}

impl LlmProvider for OpenAiWireAdapter {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }

    fn capabilities(&self, model: &ModelId) -> Capabilities {
        self.capabilities.get(&self.id, model)
    }

    async fn complete(&self, request: LlmRequest) -> Result<LlmResponse, ProviderError> {
        self.capabilities(&request.model).check(&request, false)?;
        let body = self.body(&request, false)?;
        let response = self.transport.post(self.path(), &body).await?;
        let (value, request_id) = self.transport.read_json(response).await?;
        let mut parsed = match self.api {
            OpenAiApi::ChatCompletions => parse_chat_response(&value)?,
            OpenAiApi::Responses => parse_responses_response(&value)?,
        };
        parsed.provider_request_id = request_id;
        Ok(parsed)
    }

    async fn stream(&self, request: LlmRequest) -> Result<LlmEventStream, ProviderError> {
        self.capabilities(&request.model).check(&request, true)?;
        let body = self.body(&request, true)?;
        let response = self.transport.post(self.path(), &body).await?;
        Ok(match self.api {
            OpenAiApi::ChatCompletions => {
                self.transport.spawn_sse(response, ChatDecoder::default())
            }
            OpenAiApi::Responses => self
                .transport
                .spawn_sse(response, ResponsesDecoder::default()),
        })
    }
}

impl ModelLister for OpenAiWireAdapter {
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let mut pager = Pager::new();
        match self.listing {
            OpenAiListing::Plain => {
                let value = self.listing_get("/models").await?;
                pager.push_page(parse_openai_models(&value)?, None)?;
            }
            OpenAiListing::OpenRouter { page_size } => {
                let size = page_size.max(1);
                let limit = size.to_string();
                let mut offset: u64 = 0;
                loop {
                    let path = format!(
                        "/models?{}",
                        query(&[("limit", &limit), ("offset", &offset.to_string())])
                    );
                    let value = self.listing_get(&path).await?;
                    let raw = value
                        .get("data")
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len) as u64;
                    let page = parse_openrouter_models(&value)?;
                    // Página "cheia" = pode haver mais; menos (ou mais, servidor ignorou `limit`) = fim.
                    let next = (raw == u64::from(size)).then(|| (offset + raw).to_string());
                    if pager.push_page(page, next)?.is_none() {
                        break;
                    }
                    offset += raw;
                }
            }
        }
        Ok(pager.finish(&self.id, |s| self.transport.redact(s)))
    }
}

// ───────────────────────── requisição ─────────────────────────

fn tool_choice_chat(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Auto => json!("auto"),
        ToolChoice::None => json!("none"),
        ToolChoice::Required => json!("required"),
        ToolChoice::Tool { name } => json!({"type": "function", "function": {"name": name}}),
    }
}

fn tool_choice_responses(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Tool { name } => json!({"type": "function", "name": name}),
        other => tool_choice_chat(other),
    }
}

fn invalid(msg: &str) -> ProviderError {
    ProviderError::Unsupported(msg.to_owned())
}

fn chat_user_content(parts: &[ContentPart]) -> Result<Value, ProviderError> {
    if let [only] = parts
        && let Some(text) = as_text(only)
    {
        return Ok(json!(text));
    }
    let mut out = Vec::new();
    for part in parts {
        out.push(match part {
            ContentPart::Text { text } => json!({"type": "text", "text": text}),
            ContentPart::Image { mime, source } => {
                json!({"type": "image_url", "image_url": {"url": media_url(mime, source)}})
            }
            ContentPart::Audio { .. } => {
                return Err(invalid(
                    "áudio de entrada não é suportado pelo adapter OpenAI-wire",
                ));
            }
            ContentPart::ToolCall { .. } | ContentPart::ToolResult { .. } => {
                return Err(invalid(
                    "tool_call/tool_result só são válidos em mensagens assistant/tool",
                ));
            }
        });
    }
    Ok(Value::Array(out))
}

fn chat_messages(messages: &[Message]) -> Result<Vec<Value>, ProviderError> {
    let mut out = Vec::new();
    for m in messages {
        match m.role {
            Role::System | Role::Developer | Role::User => {
                let role = if m.role == Role::User {
                    "user"
                } else {
                    "system"
                };
                let mut msg = json!({"role": role, "content": chat_user_content(&m.content)?});
                if let Some(name) = &m.name {
                    msg["name"] = json!(name);
                }
                out.push(msg);
            }
            Role::Assistant => {
                let mut text = String::new();
                let mut calls = Vec::new();
                for part in &m.content {
                    match part {
                        ContentPart::Text { text: t } => text.push_str(t),
                        ContentPart::ToolCall {
                            id,
                            name,
                            arguments,
                        } => calls.push(json!({
                            "id": id, "type": "function",
                            "function": {"name": name, "arguments": arguments.to_string()}
                        })),
                        _ => return Err(invalid("mensagem assistant só aceita texto e tool_call")),
                    }
                }
                let mut msg = json!({"role": "assistant", "content": if text.is_empty() && !calls.is_empty() { Value::Null } else { json!(text) }});
                if !calls.is_empty() {
                    msg["tool_calls"] = Value::Array(calls);
                }
                out.push(msg);
            }
            Role::Tool => {
                for part in &m.content {
                    let ContentPart::ToolResult { id, content, .. } = part else {
                        return Err(invalid("mensagem tool só aceita tool_result"));
                    };
                    out.push(json!({"role": "tool", "tool_call_id": id, "content": content}));
                }
            }
        }
    }
    Ok(out)
}

pub(crate) fn chat_body(
    request: &LlmRequest,
    streaming: bool,
    stream_usage: bool,
) -> Result<Value, ProviderError> {
    let mut body = Map::new();
    body.insert("model".into(), json!(request.model.as_str()));
    body.insert(
        "messages".into(),
        Value::Array(chat_messages(&request.messages)?),
    );
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.input_schema}}))
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    if let Some(choice) = &request.tool_choice {
        body.insert("tool_choice".into(), tool_choice_chat(choice));
    }
    match &request.output_format {
        OutputFormat::Text => {}
        OutputFormat::Json => {
            body.insert("response_format".into(), json!({"type": "json_object"}));
        }
        OutputFormat::JsonSchema {
            name,
            schema,
            strict,
        } => {
            body.insert(
                "response_format".into(),
                json!({"type": "json_schema", "json_schema": {"name": name, "schema": schema, "strict": strict}}),
            );
        }
    }
    if let Some(t) = request.temperature {
        body.insert("temperature".into(), json!(t));
    }
    if let Some(p) = request.top_p {
        body.insert("top_p".into(), json!(p));
    }
    if let Some(m) = request.max_output_tokens {
        body.insert("max_tokens".into(), json!(m));
    }
    if streaming {
        body.insert("stream".into(), json!(true));
        if stream_usage {
            body.insert("stream_options".into(), json!({"include_usage": true}));
        }
    }
    merge_extra(&mut body, &request.extra);
    Ok(Value::Object(body))
}

fn responses_input(messages: &[Message]) -> Result<Vec<Value>, ProviderError> {
    let mut out = Vec::new();
    for m in messages {
        let role = match m.role {
            Role::System => "system",
            Role::Developer => "developer",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        };
        let text_kind = if m.role == Role::Assistant {
            "output_text"
        } else {
            "input_text"
        };
        let mut content = Vec::new();
        let flush = |content: &mut Vec<Value>, out: &mut Vec<Value>| {
            if !content.is_empty() {
                out.push(json!({"role": role, "content": std::mem::take(content)}));
            }
        };
        for part in &m.content {
            match part {
                ContentPart::Text { text } => {
                    content.push(json!({"type": text_kind, "text": text}))
                }
                ContentPart::Image { mime, source } => content
                    .push(json!({"type": "input_image", "image_url": media_url(mime, source)})),
                ContentPart::Audio { .. } => {
                    return Err(invalid(
                        "áudio de entrada não é suportado pelo adapter OpenAI-wire",
                    ));
                }
                ContentPart::ToolCall {
                    id,
                    name,
                    arguments,
                } => {
                    flush(&mut content, &mut out);
                    out.push(json!({"type": "function_call", "call_id": id, "name": name, "arguments": arguments.to_string()}));
                }
                ContentPart::ToolResult {
                    id,
                    content: result,
                    ..
                } => {
                    flush(&mut content, &mut out);
                    out.push(
                        json!({"type": "function_call_output", "call_id": id, "output": result}),
                    );
                }
            }
        }
        flush(&mut content, &mut out);
    }
    Ok(out)
}

pub(crate) fn responses_body(
    request: &LlmRequest,
    streaming: bool,
) -> Result<Value, ProviderError> {
    let mut body = Map::new();
    body.insert("model".into(), json!(request.model.as_str()));
    body.insert(
        "input".into(),
        Value::Array(responses_input(&request.messages)?),
    );
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|t| json!({"type": "function", "name": t.name, "description": t.description, "parameters": t.input_schema}))
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    if let Some(choice) = &request.tool_choice {
        body.insert("tool_choice".into(), tool_choice_responses(choice));
    }
    match &request.output_format {
        OutputFormat::Text => {}
        OutputFormat::Json => {
            body.insert("text".into(), json!({"format": {"type": "json_object"}}));
        }
        OutputFormat::JsonSchema {
            name,
            schema,
            strict,
        } => {
            body.insert("text".into(), json!({"format": {"type": "json_schema", "name": name, "schema": schema, "strict": strict}}));
        }
    }
    if let Some(t) = request.temperature {
        body.insert("temperature".into(), json!(t));
    }
    if let Some(p) = request.top_p {
        body.insert("top_p".into(), json!(p));
    }
    if let Some(m) = request.max_output_tokens {
        body.insert("max_output_tokens".into(), json!(m));
    }
    if streaming {
        body.insert("stream".into(), json!(true));
    }
    merge_extra(&mut body, &request.extra);
    Ok(Value::Object(body))
}

// ───────────────────────── resposta não-stream ─────────────────────────

fn map_chat_finish(reason: &str) -> FinishReason {
    match reason {
        "stop" => FinishReason::Stop,
        "length" => FinishReason::Length,
        "tool_calls" | "function_call" => FinishReason::ToolCalls,
        "content_filter" => FinishReason::ContentFilter,
        other => FinishReason::Other(other.to_owned()),
    }
}

fn chat_usage(value: &Value) -> Option<Usage> {
    usage_or_none(Usage {
        input_tokens: get_u64(value, &["prompt_tokens"]),
        output_tokens: get_u64(value, &["completion_tokens"]),
        total_tokens: get_u64(value, &["total_tokens"]),
        reasoning_tokens: get_u64(value, &["completion_tokens_details", "reasoning_tokens"]),
        cached_input_tokens: get_u64(value, &["prompt_tokens_details", "cached_tokens"]),
    })
}

fn responses_usage(value: &Value) -> Option<Usage> {
    usage_or_none(Usage {
        input_tokens: get_u64(value, &["input_tokens"]),
        output_tokens: get_u64(value, &["output_tokens"]),
        total_tokens: get_u64(value, &["total_tokens"]),
        reasoning_tokens: get_u64(value, &["output_tokens_details", "reasoning_tokens"]),
        cached_input_tokens: get_u64(value, &["input_tokens_details", "cached_tokens"]),
    })
}

fn embedded_error(value: &Value) -> Option<ProviderError> {
    let err = value.get("error").filter(|e| !e.is_null())?;
    let message = get_str(err, &["message"])
        .or_else(|| err.as_str())
        .unwrap_or("erro sem mensagem");
    let code = err
        .get("code")
        .map(|c| c.as_str().map_or_else(|| c.to_string(), str::to_owned));
    Some(ProviderError::Provider {
        code,
        message: redact_text(message, &[]).chars().take(500).collect(),
    })
}

pub(crate) fn parse_chat_response(value: &Value) -> Result<LlmResponse, ProviderError> {
    if let Some(err) = embedded_error(value) {
        return Err(err);
    }
    let choice = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .ok_or_else(|| ProviderError::Protocol("resposta sem choices".into()))?;
    let message = choice
        .get("message")
        .ok_or_else(|| ProviderError::Protocol("choice sem message".into()))?;
    let mut output = Vec::new();
    if let Some(text) = message
        .get("content")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
    {
        output.push(ContentPart::Text {
            text: text.to_owned(),
        });
    }
    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
        for (i, call) in calls.iter().enumerate() {
            let name = get_str(call, &["function", "name"])
                .ok_or_else(|| ProviderError::Protocol("tool_call sem nome".into()))?;
            let args = get_str(call, &["function", "arguments"]).unwrap_or("");
            output.push(ContentPart::ToolCall {
                id: get_str(call, &["id"]).map_or_else(|| format!("call_{i}"), str::to_owned),
                name: name.to_owned(),
                arguments: parse_arguments(args)?,
            });
        }
    }
    let finish_reason = choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .map_or(FinishReason::Unknown, map_chat_finish);
    Ok(LlmResponse {
        id: get_str(value, &["id"]).map(str::to_owned),
        model: get_str(value, &["model"]).map(str::to_owned),
        output,
        finish_reason,
        usage: value.get("usage").and_then(chat_usage),
        provider_request_id: None,
        extra: unknown_fields(
            value,
            &["id", "model", "choices", "usage", "object", "created"],
        ),
    })
}

pub(crate) fn parse_responses_response(value: &Value) -> Result<LlmResponse, ProviderError> {
    if let Some(err) = embedded_error(value) {
        return Err(err);
    }
    let status = get_str(value, &["status"]).unwrap_or("completed");
    if status == "failed" {
        return Err(ProviderError::Provider {
            code: None,
            message: "resposta com status failed".into(),
        });
    }
    let mut output = Vec::new();
    for item in value
        .get("output")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match get_str(item, &["type"]) {
            Some("message") => {
                for c in item
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let (Some("output_text"), Some(text)) =
                        (get_str(c, &["type"]), get_str(c, &["text"]))
                    {
                        output.push(ContentPart::Text {
                            text: text.to_owned(),
                        });
                    }
                }
            }
            Some("function_call") => {
                let name = get_str(item, &["name"])
                    .ok_or_else(|| ProviderError::Protocol("function_call sem nome".into()))?;
                let id = get_str(item, &["call_id"])
                    .or_else(|| get_str(item, &["id"]))
                    .unwrap_or("call");
                output.push(ContentPart::ToolCall {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    arguments: parse_arguments(get_str(item, &["arguments"]).unwrap_or(""))?,
                });
            }
            _ => {}
        }
    }
    let has_tools = output
        .iter()
        .any(|p| matches!(p, ContentPart::ToolCall { .. }));
    let finish_reason = match (status, get_str(value, &["incomplete_details", "reason"])) {
        ("incomplete", Some("max_output_tokens")) => FinishReason::Length,
        ("incomplete", Some("content_filter")) => FinishReason::ContentFilter,
        ("incomplete", Some(other)) => FinishReason::Other(other.to_owned()),
        (_, _) if has_tools => FinishReason::ToolCalls,
        ("completed", _) => FinishReason::Stop,
        (other, _) => FinishReason::Other(other.to_owned()),
    };
    Ok(LlmResponse {
        id: get_str(value, &["id"]).map(str::to_owned),
        model: get_str(value, &["model"]).map(str::to_owned),
        output,
        finish_reason,
        usage: value.get("usage").and_then(responses_usage),
        provider_request_id: None,
        extra: unknown_fields(
            value,
            &[
                "id",
                "model",
                "output",
                "usage",
                "object",
                "status",
                "created_at",
                "incomplete_details",
            ],
        ),
    })
}

// ───────────────────────── streaming ─────────────────────────

fn parse_data(event: &SseEvent) -> Result<Value, ProviderError> {
    serde_json::from_str(&event.data)
        .map_err(|_| ProviderError::Protocol("evento SSE com data que não é JSON".into()))
}

/// Chat Completions: `data: {chunk}` … `data: [DONE]`.
#[derive(Debug, Default)]
pub(crate) struct ChatDecoder {
    started: bool,
    finish: Option<FinishReason>,
    done: bool,
}

impl SseDecoder for ChatDecoder {
    fn on_event(&mut self, event: &SseEvent) -> Result<Vec<LlmEvent>, ProviderError> {
        if event.data.trim() == "[DONE]" {
            self.done = true;
            return Ok(vec![LlmEvent::Completed {
                finish_reason: self.finish.take().unwrap_or_default(),
            }]);
        }
        let chunk = parse_data(event)?;
        if let Some(err) = embedded_error(&chunk) {
            return Err(err);
        }
        let mut out = Vec::new();
        if !self.started {
            self.started = true;
            out.push(LlmEvent::Started {
                id: get_str(&chunk, &["id"]).map(str::to_owned),
                model: get_str(&chunk, &["model"]).map(str::to_owned),
            });
        }
        if let Some(choice) = chunk
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|c| c.first())
        {
            let delta = choice.get("delta").unwrap_or(&Value::Null);
            if let Some(text) = get_str(delta, &["content"]).filter(|t| !t.is_empty()) {
                out.push(LlmEvent::TextDelta {
                    text: text.to_owned(),
                });
            }
            if let Some(text) = get_str(delta, &["reasoning_content"])
                .or_else(|| get_str(delta, &["reasoning"]))
                .filter(|t| !t.is_empty())
            {
                out.push(LlmEvent::ReasoningDelta {
                    text: text.to_owned(),
                });
            }
            for (pos, call) in delta
                .get("tool_calls")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
            {
                let index = call
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(pos as u64);
                out.push(LlmEvent::ToolCallDelta {
                    index: u32::try_from(index).unwrap_or(u32::MAX),
                    id: get_str(call, &["id"]).map(str::to_owned),
                    name: get_str(call, &["function", "name"]).map(str::to_owned),
                    arguments_delta: get_str(call, &["function", "arguments"])
                        .unwrap_or("")
                        .to_owned(),
                });
            }
            if let Some(reason) = get_str(choice, &["finish_reason"]) {
                self.finish = Some(map_chat_finish(reason));
            }
        }
        if let Some(usage) = chunk.get("usage").and_then(chat_usage) {
            out.push(LlmEvent::Usage { usage });
        }
        Ok(out)
    }

    fn on_end(&mut self) -> Result<Vec<LlmEvent>, ProviderError> {
        if self.done {
            return Ok(Vec::new());
        }
        match self.finish.take() {
            // Servidor fechou sem `[DONE]` mas informou o motivo: aceita.
            Some(finish_reason) => Ok(vec![LlmEvent::Completed { finish_reason }]),
            None => Err(ProviderError::Protocol(
                "stream terminou sem [DONE] nem finish_reason".into(),
            )),
        }
    }
}

/// Responses: o tipo vem em `data.type` (não dependemos do campo `event:`).
#[derive(Debug, Default)]
pub(crate) struct ResponsesDecoder {
    completed: bool,
    saw_tool: bool,
}

impl SseDecoder for ResponsesDecoder {
    fn on_event(&mut self, event: &SseEvent) -> Result<Vec<LlmEvent>, ProviderError> {
        if event.data.trim() == "[DONE]" {
            return Ok(Vec::new());
        }
        let data = parse_data(event)?;
        let kind = get_str(&data, &["type"])
            .or(event.event.as_deref())
            .unwrap_or("")
            .to_owned();
        let delta_text = || {
            get_str(&data, &["delta"])
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        let index =
            u32::try_from(get_u64(&data, &["output_index"]).unwrap_or(0)).unwrap_or(u32::MAX);
        Ok(match kind.as_str() {
            "response.created" => vec![LlmEvent::Started {
                id: get_str(&data, &["response", "id"]).map(str::to_owned),
                model: get_str(&data, &["response", "model"]).map(str::to_owned),
            }],
            "response.output_text.delta" => delta_text()
                .map(|text| LlmEvent::TextDelta { text })
                .into_iter()
                .collect(),
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                delta_text()
                    .map(|text| LlmEvent::ReasoningDelta { text })
                    .into_iter()
                    .collect()
            }
            "response.output_item.added"
                if get_str(&data, &["item", "type"]) == Some("function_call") =>
            {
                self.saw_tool = true;
                vec![LlmEvent::ToolCallDelta {
                    index,
                    id: get_str(&data, &["item", "call_id"])
                        .or_else(|| get_str(&data, &["item", "id"]))
                        .map(str::to_owned),
                    name: get_str(&data, &["item", "name"]).map(str::to_owned),
                    arguments_delta: String::new(),
                }]
            }
            "response.function_call_arguments.delta" => vec![LlmEvent::ToolCallDelta {
                index,
                id: None,
                name: None,
                arguments_delta: get_str(&data, &["delta"]).unwrap_or("").to_owned(),
            }],
            "response.completed" | "response.incomplete" => {
                self.completed = true;
                let response = data.get("response").unwrap_or(&Value::Null);
                let mut out: Vec<LlmEvent> = response
                    .get("usage")
                    .and_then(responses_usage)
                    .map(|usage| LlmEvent::Usage { usage })
                    .into_iter()
                    .collect();
                let finish_reason = match get_str(response, &["incomplete_details", "reason"]) {
                    Some("max_output_tokens") => FinishReason::Length,
                    Some("content_filter") => FinishReason::ContentFilter,
                    Some(other) => FinishReason::Other(other.to_owned()),
                    None if self.saw_tool => FinishReason::ToolCalls,
                    None => FinishReason::Stop,
                };
                out.push(LlmEvent::Completed { finish_reason });
                out
            }
            "response.failed" => {
                let message =
                    get_str(&data, &["response", "error", "message"]).unwrap_or("resposta falhou");
                return Err(ProviderError::Provider {
                    code: get_str(&data, &["response", "error", "code"]).map(str::to_owned),
                    message: redact_text(message, &[]).chars().take(500).collect(),
                });
            }
            "error" => {
                let message = get_str(&data, &["message"]).unwrap_or("erro no stream");
                return Err(ProviderError::Provider {
                    code: get_str(&data, &["code"]).map(str::to_owned),
                    message: redact_text(message, &[]).chars().take(500).collect(),
                });
            }
            _ => vec![LlmEvent::Other {
                name: (!kind.is_empty()).then_some(kind),
                data: sanitize_value(&data),
            }],
        })
    }

    fn on_end(&mut self) -> Result<Vec<LlmEvent>, ProviderError> {
        if self.completed {
            Ok(Vec::new())
        } else {
            Err(ProviderError::Protocol(
                "stream terminou antes de response.completed".into(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ToolDefinition;

    fn req_with_tool() -> LlmRequest {
        let mut r = LlmRequest::user("m", "oi");
        r.tools.push(ToolDefinition {
            name: "f".into(),
            description: "d".into(),
            input_schema: json!({"type":"object"}),
        });
        r.tool_choice = Some(ToolChoice::Tool { name: "f".into() });
        r.messages.push(Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: "c1".into(),
                name: "f".into(),
                arguments: json!({"a":1}),
            }],
            name: None,
        });
        r.messages.push(Message {
            role: Role::Tool,
            content: vec![ContentPart::ToolResult {
                id: "c1".into(),
                name: None,
                content: "ok".into(),
                is_error: false,
            }],
            name: None,
        });
        r.extra.insert("provider".into(), json!({"order": ["x"]}));
        r.extra.insert("model".into(), json!("não-sobrescreve"));
        r
    }

    #[test]
    fn chat_body_shape() {
        let b = chat_body(&req_with_tool(), true, true).unwrap();
        assert_eq!(b["model"], "m");
        assert_eq!(b["stream"], true);
        assert_eq!(b["stream_options"]["include_usage"], true);
        assert_eq!(
            b["tools"][0]["function"]["parameters"],
            json!({"type":"object"})
        );
        assert_eq!(
            b["tool_choice"],
            json!({"type":"function","function":{"name":"f"}})
        );
        assert_eq!(b["messages"][1]["content"], Value::Null);
        assert_eq!(
            b["messages"][1]["tool_calls"][0]["function"]["arguments"],
            "{\"a\":1}"
        );
        assert_eq!(
            b["messages"][2],
            json!({"role":"tool","tool_call_id":"c1","content":"ok"})
        );
        assert_eq!(b["provider"], json!({"order":["x"]}));
        assert_eq!(b["model"], "m");
    }

    #[test]
    fn responses_body_shape() {
        let mut r = req_with_tool();
        r.output_format = OutputFormat::JsonSchema {
            name: "s".into(),
            schema: json!({"type":"object"}),
            strict: true,
        };
        r.max_output_tokens = Some(50);
        let b = responses_body(&r, false).unwrap();
        assert!(b.get("stream").is_none());
        assert_eq!(b["max_output_tokens"], 50);
        assert_eq!(b["text"]["format"]["strict"], true);
        assert_eq!(
            b["input"][0]["content"][0],
            json!({"type":"input_text","text":"oi"})
        );
        assert_eq!(
            b["input"][1],
            json!({"type":"function_call","call_id":"c1","name":"f","arguments":"{\"a\":1}"})
        );
        assert_eq!(
            b["input"][2],
            json!({"type":"function_call_output","call_id":"c1","output":"ok"})
        );
        assert_eq!(b["tool_choice"], json!({"type":"function","name":"f"}));
    }

    #[test]
    fn audio_input_is_refused() {
        let mut r = LlmRequest::user("m", "x");
        r.messages[0].content.push(ContentPart::Audio {
            mime: "audio/wav".into(),
            source: crate::types::MediaSource::Base64 { data: "AA".into() },
        });
        assert!(matches!(
            chat_body(&r, false, true),
            Err(ProviderError::Unsupported(_))
        ));
    }

    #[test]
    fn chat_response_parses_and_keeps_safe_extra() {
        let v = json!({"id":"r","model":"m","object":"chat.completion","system_fingerprint":"fp","api_key":"sk-leakleakleakleak",
            "choices":[{"message":{"content":"olá","tool_calls":[{"id":"c","function":{"name":"f","arguments":"{\"x\":2}"}}]},"finish_reason":"tool_calls"}],
            "usage":{"prompt_tokens":3,"completion_tokens":4,"total_tokens":7,"completion_tokens_details":{"reasoning_tokens":1}}});
        let r = parse_chat_response(&v).unwrap();
        assert_eq!(r.text(), "olá");
        assert_eq!(r.finish_reason, FinishReason::ToolCalls);
        assert_eq!(r.usage.as_ref().unwrap().reasoning_tokens, Some(1));
        assert_eq!(r.extra.get("system_fingerprint"), Some(&json!("fp")));
        assert!(!r.extra.contains_key("api_key"));
    }

    #[test]
    fn responses_response_incomplete_maps_to_length() {
        let v = json!({"id":"r","status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},
            "output":[{"type":"message","content":[{"type":"output_text","text":"parc"}]}]});
        assert_eq!(
            parse_responses_response(&v).unwrap().finish_reason,
            FinishReason::Length
        );
    }

    #[test]
    fn embedded_error_in_200_body() {
        let v = json!({"error":{"message":"quota esgotada","code":429}});
        assert!(matches!(
            parse_chat_response(&v),
            Err(ProviderError::Provider { .. })
        ));
    }
}
