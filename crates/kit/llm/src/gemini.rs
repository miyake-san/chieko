//! Adapter Gemini: Interactions (`POST /v1beta/interactions`) e Generate Content
//! (`POST /v1beta/models/{model}:generateContent` / `:streamGenerateContent?alt=sse`).
//!
//! Auth por header `x-goog-api-key` (nunca na URL).
//!
//! Interactions conferido em 2026-12-09 na referência oficial (`ai.google.dev/api/interactions-api`
//! → `aistudio.google.com/api-reference/interactions-api`), parcialmente por resumo: ver
//! [`interactions_body`] e `kit-llm-report.md` para o que continua não verificado.
//! Eventos documentados: `interaction.created`, `interaction.status_update`, `step.start`,
//! `step.delta`, `step.stop`, `interaction.completed`, `error`, e `event: done` / `data: [DONE]`.
//! Os eventos são reconhecidos pelo campo `type` do JSON de `data:`, com `event:` como reserva.

use serde_json::{Map, Value, json};

use crate::capabilities::{Capabilities, CapabilityTable};
use crate::error::ProviderError;
use crate::http::{AuthScheme, HttpConfig, SseDecoder, Transport};
use crate::ids::{ModelId, ProviderId};
use crate::models::{GEMINI_PAGE_SIZE, ModelInfo, ModelLister, Pager, parse_gemini_page, query};
use crate::provider::{LlmEventStream, LlmProvider};
use crate::secret::{Secret, redact_text, sanitize_value};
use crate::sse::SseEvent;
use crate::types::{
    ContentPart, FinishReason, LlmEvent, LlmRequest, LlmResponse, MediaSource, OutputFormat, Role,
    ToolChoice, Usage,
};
use crate::util::{get_str, get_u64, merge_extra, unknown_fields, usage_or_none};

/// Qual API Gemini usar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeminiApi {
    /// `POST /interactions`.
    Interactions,
    /// `POST /models/{model}:generateContent`.
    GenerateContent,
}

/// Adapter Gemini.
#[derive(Debug, Clone)]
pub struct GeminiAdapter {
    id: ProviderId,
    api: GeminiApi,
    transport: Transport,
    capabilities: CapabilityTable,
}

impl GeminiAdapter {
    /// Adapter com configuração explícita (base_url de teste/proxy, headers como `Api-Revision`).
    pub fn new(
        id: impl Into<ProviderId>,
        api: GeminiApi,
        config: &HttpConfig,
    ) -> Result<Self, ProviderError> {
        Ok(Self {
            id: id.into(),
            api,
            transport: Transport::new(config)?,
            capabilities: CapabilityTable::new(),
        })
    }

    /// `https://generativelanguage.googleapis.com/v1beta` com `x-goog-api-key`.
    pub fn google(api_key: Secret, api: GeminiApi) -> Result<Self, ProviderError> {
        let config = HttpConfig::new(
            "https://generativelanguage.googleapis.com/v1beta",
            Some(api_key),
            AuthScheme::Header("x-goog-api-key".into()),
        );
        Self::new("gemini", api, &config)
    }

    /// Define capabilities por modelo (sem isto tudo é `Unknown`).
    #[must_use]
    pub fn with_capabilities(mut self, table: CapabilityTable) -> Self {
        self.capabilities = table;
        self
    }

    fn path(&self, model: &ModelId, streaming: bool) -> Result<String, ProviderError> {
        match self.api {
            GeminiApi::Interactions => Ok("/interactions".into()),
            GeminiApi::GenerateContent => {
                let name = model
                    .as_str()
                    .strip_prefix("models/")
                    .unwrap_or(model.as_str());
                if name.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                {
                    return Err(ProviderError::Config(
                        "nome de modelo inválido para Gemini".into(),
                    ));
                }
                Ok(if streaming {
                    format!("/models/{name}:streamGenerateContent?alt=sse")
                } else {
                    format!("/models/{name}:generateContent")
                })
            }
        }
    }

    fn body(&self, request: &LlmRequest, streaming: bool) -> Result<Value, ProviderError> {
        match self.api {
            GeminiApi::Interactions => interactions_body(request, streaming),
            GeminiApi::GenerateContent => generate_content_body(request),
        }
    }
}

impl LlmProvider for GeminiAdapter {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }

    fn capabilities(&self, model: &ModelId) -> Capabilities {
        self.capabilities.get(&self.id, model)
    }

    async fn complete(&self, request: LlmRequest) -> Result<LlmResponse, ProviderError> {
        self.capabilities(&request.model).check(&request, false)?;
        let path = self.path(&request.model, false)?;
        let body = self.body(&request, false)?;
        let response = self.transport.post(&path, &body).await?;
        let (value, request_id) = self.transport.read_json(response).await?;
        let mut parsed = match self.api {
            GeminiApi::Interactions => parse_interaction(&value)?,
            GeminiApi::GenerateContent => parse_generate_content(&value)?,
        };
        parsed.provider_request_id = request_id;
        Ok(parsed)
    }

    async fn stream(&self, request: LlmRequest) -> Result<LlmEventStream, ProviderError> {
        self.capabilities(&request.model).check(&request, true)?;
        let path = self.path(&request.model, true)?;
        let body = self.body(&request, true)?;
        let response = self.transport.post(&path, &body).await?;
        Ok(match self.api {
            GeminiApi::Interactions => self
                .transport
                .spawn_sse(response, InteractionsDecoder::default()),
            GeminiApi::GenerateContent => self
                .transport
                .spawn_sse(response, GenerateContentDecoder::default()),
        })
    }
}

/// `GET /models?pageSize=1000[&pageToken=…]` até `nextPageToken` ausente/vazio. A chave vai no
/// header `x-goog-api-key` (nunca `?key=` na URL), igual às outras chamadas do adapter.
impl ModelLister for GeminiAdapter {
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let mut pager = Pager::new();
        let size = GEMINI_PAGE_SIZE.to_string();
        let mut token: Option<String> = None;
        loop {
            let mut pairs = vec![("pageSize", size.as_str())];
            if let Some(cursor) = &token {
                pairs.push(("pageToken", cursor.as_str()));
            }
            let value = self
                .transport
                .get_json(&format!("/models?{}", query(&pairs)))
                .await?;
            let (page, next) = parse_gemini_page(&value)?;
            match pager.push_page(page, next)? {
                Some(cursor) => token = Some(cursor),
                None => break,
            }
        }
        Ok(pager.finish(&self.id, |s| self.transport.redact(s)))
    }
}

// ───────────────────────── Generate Content ─────────────────────────

fn media_part(mime: &str, source: &MediaSource) -> Value {
    match source {
        MediaSource::Base64 { data } => json!({"inlineData": {"mimeType": mime, "data": data}}),
        MediaSource::Uri { uri } => json!({"fileData": {"mimeType": mime, "fileUri": uri}}),
    }
}

pub(crate) fn generate_content_body(request: &LlmRequest) -> Result<Value, ProviderError> {
    let mut system_parts = Vec::new();
    let mut contents = Vec::new();
    let mut call_names: Vec<(String, String)> = Vec::new();
    for m in &request.messages {
        if matches!(m.role, Role::System | Role::Developer) {
            for part in &m.content {
                match part {
                    ContentPart::Text { text } => system_parts.push(json!({"text": text})),
                    _ => {
                        return Err(ProviderError::Unsupported(
                            "system/developer só aceita texto no Gemini".into(),
                        ));
                    }
                }
            }
            continue;
        }
        let role = if m.role == Role::Assistant {
            "model"
        } else {
            "user"
        };
        let mut parts = Vec::new();
        for part in &m.content {
            parts.push(match part {
                ContentPart::Text { text } => json!({"text": text}),
                ContentPart::Image { mime, source } | ContentPart::Audio { mime, source } => {
                    media_part(mime, source)
                }
                ContentPart::ToolCall {
                    id,
                    name,
                    arguments,
                } => {
                    call_names.push((id.clone(), name.clone()));
                    json!({"functionCall": {"name": name, "args": arguments}})
                }
                ContentPart::ToolResult {
                    id,
                    name,
                    content,
                    is_error,
                } => {
                    let name = name
                        .clone()
                        .or_else(|| {
                            call_names
                                .iter()
                                .find(|(i, _)| i == id)
                                .map(|(_, n)| n.clone())
                        })
                        .ok_or_else(|| {
                            ProviderError::Unsupported(
                                "tool_result sem nome: o Gemini exige o nome da função".into(),
                            )
                        })?;
                    let key = if *is_error { "error" } else { "result" };
                    json!({"functionResponse": {"name": name, "response": {key: content}}})
                }
            });
        }
        contents.push(json!({"role": role, "parts": parts}));
    }
    let mut body = Map::new();
    body.insert("contents".into(), Value::Array(contents));
    if !system_parts.is_empty() {
        body.insert("systemInstruction".into(), json!({"parts": system_parts}));
    }
    if !request.tools.is_empty() {
        let decls: Vec<Value> = request
            .tools
            .iter()
            .map(|t| json!({"name": t.name, "description": t.description, "parameters": t.input_schema}))
            .collect();
        body.insert("tools".into(), json!([{"functionDeclarations": decls}]));
    }
    if let Some(choice) = &request.tool_choice {
        let cfg = match choice {
            ToolChoice::Auto => json!({"mode": "AUTO"}),
            ToolChoice::None => json!({"mode": "NONE"}),
            ToolChoice::Required => json!({"mode": "ANY"}),
            ToolChoice::Tool { name } => json!({"mode": "ANY", "allowedFunctionNames": [name]}),
        };
        body.insert("toolConfig".into(), json!({"functionCallingConfig": cfg}));
    }
    let mut gcfg = Map::new();
    if let Some(t) = request.temperature {
        gcfg.insert("temperature".into(), json!(t));
    }
    if let Some(p) = request.top_p {
        gcfg.insert("topP".into(), json!(p));
    }
    if let Some(m) = request.max_output_tokens {
        gcfg.insert("maxOutputTokens".into(), json!(m));
    }
    match &request.output_format {
        OutputFormat::Text => {}
        OutputFormat::Json => {
            gcfg.insert("responseMimeType".into(), json!("application/json"));
        }
        OutputFormat::JsonSchema { schema, .. } => {
            gcfg.insert("responseMimeType".into(), json!("application/json"));
            gcfg.insert("responseJsonSchema".into(), schema.clone());
        }
    }
    if !gcfg.is_empty() {
        body.insert("generationConfig".into(), Value::Object(gcfg));
    }
    merge_extra(&mut body, &request.extra);
    Ok(Value::Object(body))
}

fn map_gemini_finish(reason: &str) -> FinishReason {
    match reason {
        "STOP" => FinishReason::Stop,
        "MAX_TOKENS" => FinishReason::Length,
        "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" | "IMAGE_SAFETY" => {
            FinishReason::ContentFilter
        }
        other => FinishReason::Other(other.to_owned()),
    }
}

fn usage_metadata(value: &Value) -> Option<Usage> {
    usage_or_none(Usage {
        input_tokens: get_u64(value, &["promptTokenCount"]),
        output_tokens: get_u64(value, &["candidatesTokenCount"]),
        total_tokens: get_u64(value, &["totalTokenCount"]),
        reasoning_tokens: get_u64(value, &["thoughtsTokenCount"]),
        cached_input_tokens: get_u64(value, &["cachedContentTokenCount"]),
    })
}

fn embedded_error(value: &Value) -> Option<ProviderError> {
    let err = value.get("error").filter(|e| !e.is_null())?;
    Some(ProviderError::Provider {
        code: get_str(err, &["status"])
            .map(str::to_owned)
            .or_else(|| err.get("code").map(Value::to_string)),
        message: redact_text(
            get_str(err, &["message"]).unwrap_or("erro sem mensagem"),
            &[],
        )
        .chars()
        .take(500)
        .collect(),
    })
}

pub(crate) fn parse_generate_content(value: &Value) -> Result<LlmResponse, ProviderError> {
    if let Some(err) = embedded_error(value) {
        return Err(err);
    }
    let candidate = value
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|c| c.first());
    let mut output = Vec::new();
    let mut text = String::new();
    if let Some(candidate) = candidate {
        for (i, part) in candidate
            .pointer("/content/parts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(fc) = part.get("functionCall") {
                let name = get_str(fc, &["name"])
                    .ok_or_else(|| ProviderError::Protocol("functionCall sem nome".into()))?;
                output.push(ContentPart::ToolCall {
                    id: get_str(fc, &["id"]).map_or_else(|| format!("call_{i}"), str::to_owned),
                    name: name.to_owned(),
                    arguments: fc.get("args").cloned().unwrap_or_else(|| json!({})),
                });
            } else if part.get("thought").and_then(Value::as_bool) != Some(true)
                && let Some(t) = get_str(part, &["text"])
            {
                text.push_str(t);
            }
        }
    }
    if !text.is_empty() {
        output.insert(0, ContentPart::Text { text });
    }
    let has_tools = output
        .iter()
        .any(|p| matches!(p, ContentPart::ToolCall { .. }));
    let finish_reason = if has_tools {
        FinishReason::ToolCalls
    } else if let Some(reason) = candidate.and_then(|c| get_str(c, &["finishReason"])) {
        map_gemini_finish(reason)
    } else if get_str(value, &["promptFeedback", "blockReason"]).is_some() {
        FinishReason::ContentFilter
    } else {
        FinishReason::Unknown
    };
    Ok(LlmResponse {
        id: get_str(value, &["responseId"]).map(str::to_owned),
        model: get_str(value, &["modelVersion"]).map(str::to_owned),
        output,
        finish_reason,
        usage: value.get("usageMetadata").and_then(usage_metadata),
        provider_request_id: None,
        extra: unknown_fields(
            value,
            &["candidates", "usageMetadata", "modelVersion", "responseId"],
        ),
    })
}

/// `:streamGenerateContent?alt=sse`: cada `data:` é um `GenerateContentResponse` parcial; não há `[DONE]`.
#[derive(Debug, Default)]
pub(crate) struct GenerateContentDecoder {
    started: bool,
    finish: Option<FinishReason>,
    usage: Option<Usage>,
    calls: u32,
}

impl SseDecoder for GenerateContentDecoder {
    fn on_event(&mut self, event: &SseEvent) -> Result<Vec<LlmEvent>, ProviderError> {
        if event.data.trim() == "[DONE]" {
            return Ok(Vec::new());
        }
        let chunk: Value = serde_json::from_str(&event.data)
            .map_err(|_| ProviderError::Protocol("evento SSE com data que não é JSON".into()))?;
        if let Some(err) = embedded_error(&chunk) {
            return Err(err);
        }
        let mut out = Vec::new();
        if !self.started {
            self.started = true;
            out.push(LlmEvent::Started {
                id: get_str(&chunk, &["responseId"]).map(str::to_owned),
                model: get_str(&chunk, &["modelVersion"]).map(str::to_owned),
            });
        }
        if let Some(candidate) = chunk
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|c| c.first())
        {
            for part in candidate
                .pointer("/content/parts")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(fc) = part.get("functionCall") {
                    let index = self.calls;
                    self.calls += 1;
                    out.push(LlmEvent::ToolCallDelta {
                        index,
                        id: Some(
                            get_str(fc, &["id"])
                                .map_or_else(|| format!("call_{index}"), str::to_owned),
                        ),
                        name: get_str(fc, &["name"]).map(str::to_owned),
                        arguments_delta: fc
                            .get("args")
                            .map_or_else(|| "{}".to_owned(), Value::to_string),
                    });
                } else if let Some(text) = get_str(part, &["text"]).filter(|t| !t.is_empty()) {
                    if part.get("thought").and_then(Value::as_bool) == Some(true) {
                        out.push(LlmEvent::ReasoningDelta {
                            text: text.to_owned(),
                        });
                    } else {
                        out.push(LlmEvent::TextDelta {
                            text: text.to_owned(),
                        });
                    }
                }
            }
            if let Some(reason) = get_str(candidate, &["finishReason"]) {
                self.finish = Some(map_gemini_finish(reason));
            }
        } else if get_str(&chunk, &["promptFeedback", "blockReason"]).is_some() {
            self.finish = Some(FinishReason::ContentFilter);
        }
        if let Some(usage) = chunk.get("usageMetadata").and_then(usage_metadata) {
            self.usage = Some(usage);
        }
        Ok(out)
    }

    fn on_end(&mut self) -> Result<Vec<LlmEvent>, ProviderError> {
        let Some(mut finish_reason) = self.finish.take() else {
            return Err(ProviderError::Protocol(
                "stream terminou sem finishReason".into(),
            ));
        };
        if self.calls > 0 && finish_reason == FinishReason::Stop {
            finish_reason = FinishReason::ToolCalls;
        }
        let mut out: Vec<LlmEvent> = self
            .usage
            .take()
            .map(|usage| LlmEvent::Usage { usage })
            .into_iter()
            .collect();
        out.push(LlmEvent::Completed { finish_reason });
        Ok(out)
    }
}

// ───────────────────────── Interactions ─────────────────────────

fn interaction_content(part: &ContentPart) -> Option<Value> {
    match part {
        ContentPart::Text { text } => Some(json!({"type": "text", "text": text})),
        ContentPart::Image { mime, source } | ContentPart::Audio { mime, source } => {
            let kind = if matches!(part, ContentPart::Image { .. }) {
                "image"
            } else {
                "audio"
            };
            Some(match source {
                MediaSource::Base64 { data } => {
                    json!({"type": kind, "mime_type": mime, "data": data})
                }
                MediaSource::Uri { uri } => json!({"type": kind, "mime_type": mime, "uri": uri}),
            })
        }
        ContentPart::ToolCall { .. } | ContentPart::ToolResult { .. } => None,
    }
}

/// Corpo de `POST /interactions` (conferido em `aistudio.google.com/api-reference/interactions-api`,
/// 2026-12-09):
///
/// - `input`: `string` | `Content[]` | `Step[]`. Só turnos de usuário → string (um texto) ou
///   `Content[]`. Histórico com respostas/tools → `Step[]` com `model_output`, `function_call`
///   (`id`/`name`/`arguments`) e `function_result` (`call_id`/`name`/`result: Content[]`/`is_error`).
///   **Não verificado**: o nome do tipo do step de usuário (usamos `"user_input"`, pois a referência
///   só cita `UserInputStep`). Prefira `previous_interaction_id` (via `extra`) em tool loops.
/// - `system_instruction` string; `generation_config.max_output_tokens`; `generation_config.tool_choice`
///   (`auto`/`any`/`none`); `response_format` no topo (`{type:"text", mime_type, schema}`).
///   **Não verificado**: `temperature`/`top_p` dentro de `generation_config` (ausentes do trecho lido).
pub(crate) fn interactions_body(
    request: &LlmRequest,
    streaming: bool,
) -> Result<Value, ProviderError> {
    let tool_choice = match &request.tool_choice {
        None => None,
        Some(ToolChoice::Auto) => Some("auto"),
        Some(ToolChoice::None) => Some("none"),
        Some(ToolChoice::Required) => Some("any"),
        Some(ToolChoice::Tool { .. }) => {
            return Err(ProviderError::Unsupported(
                "tool_choice com ferramenta específica (allowed_tools) em Interactions não \
                 verificado; use `extra`"
                    .into(),
            ));
        }
    };
    let only_user = request.messages.iter().all(|m| {
        matches!(m.role, Role::System | Role::Developer | Role::User)
            && m.content.iter().all(|p| interaction_content(p).is_some())
    });
    let mut system = Vec::new();
    let mut user_content = Vec::new();
    let mut steps = Vec::new();
    for m in &request.messages {
        if matches!(m.role, Role::System | Role::Developer) {
            for part in &m.content {
                match part {
                    ContentPart::Text { text } => system.push(text.clone()),
                    _ => {
                        return Err(ProviderError::Unsupported(
                            "system/developer só aceita texto no Gemini".into(),
                        ));
                    }
                }
            }
            continue;
        }
        if only_user {
            user_content.extend(m.content.iter().filter_map(interaction_content));
            continue;
        }
        let step_type = if m.role == Role::Assistant {
            "model_output"
        } else {
            "user_input"
        };
        let mut content = Vec::new();
        let flush = |content: &mut Vec<Value>, steps: &mut Vec<Value>| {
            if !content.is_empty() {
                steps.push(json!({"type": step_type, "content": std::mem::take(content)}));
            }
        };
        for part in &m.content {
            match part {
                ContentPart::ToolCall {
                    id,
                    name,
                    arguments,
                } => {
                    flush(&mut content, &mut steps);
                    steps.push(json!({"type": "function_call", "id": id, "name": name, "arguments": arguments}));
                }
                ContentPart::ToolResult {
                    id,
                    name,
                    content: result,
                    is_error,
                } => {
                    flush(&mut content, &mut steps);
                    let mut step = json!({"type": "function_result", "call_id": id,
                        "result": [{"type": "text", "text": result}]});
                    if let Some(name) = name {
                        step["name"] = json!(name);
                    }
                    if *is_error {
                        step["is_error"] = json!(true);
                    }
                    steps.push(step);
                }
                other => content.extend(interaction_content(other)),
            }
        }
        flush(&mut content, &mut steps);
    }
    let input = if only_user {
        match user_content.as_slice() {
            [only] if only["type"] == "text" => only["text"].clone(),
            _ => Value::Array(user_content),
        }
    } else {
        Value::Array(steps)
    };
    let mut body = Map::new();
    body.insert("model".into(), json!(request.model.as_str()));
    body.insert("input".into(), input);
    match &request.output_format {
        OutputFormat::Text => {}
        OutputFormat::Json => {
            body.insert(
                "response_format".into(),
                json!({"type": "text", "mime_type": "application/json"}),
            );
        }
        OutputFormat::JsonSchema { schema, .. } => {
            body.insert(
                "response_format".into(),
                json!({"type": "text", "mime_type": "application/json", "schema": schema}),
            );
        }
    }
    if !system.is_empty() {
        body.insert("system_instruction".into(), json!(system.join("\n")));
    }
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|t| json!({"type": "function", "name": t.name, "description": t.description, "parameters": t.input_schema}))
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    let mut gcfg = Map::new();
    if let Some(t) = request.temperature {
        gcfg.insert("temperature".into(), json!(t));
    }
    if let Some(p) = request.top_p {
        gcfg.insert("top_p".into(), json!(p));
    }
    if let Some(m) = request.max_output_tokens {
        gcfg.insert("max_output_tokens".into(), json!(m));
    }
    if let Some(choice) = tool_choice {
        gcfg.insert("tool_choice".into(), json!(choice));
    }
    if !gcfg.is_empty() {
        body.insert("generation_config".into(), Value::Object(gcfg));
    }
    if streaming {
        body.insert("stream".into(), json!(true));
    }
    merge_extra(&mut body, &request.extra);
    Ok(Value::Object(body))
}

fn first_u64(value: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|k| get_u64(value, &[k]))
}

fn interaction_usage(value: &Value) -> Option<Usage> {
    usage_or_none(Usage {
        input_tokens: first_u64(value, &["total_input_tokens", "input_tokens"]),
        output_tokens: first_u64(value, &["total_output_tokens", "output_tokens"]),
        total_tokens: first_u64(value, &["total_tokens"]),
        reasoning_tokens: first_u64(value, &["total_thought_tokens", "thought_tokens"]),
        cached_input_tokens: first_u64(value, &["total_cached_tokens", "cached_tokens"]),
    })
}

fn interaction_finish(status: Option<&str>, has_tools: bool) -> FinishReason {
    match status {
        Some("requires_action") => FinishReason::ToolCalls,
        _ if has_tools => FinishReason::ToolCalls,
        Some("completed") | None => FinishReason::Stop,
        Some(other) => FinishReason::Other(other.to_owned()),
    }
}

pub(crate) fn parse_interaction(value: &Value) -> Result<LlmResponse, ProviderError> {
    if let Some(err) = embedded_error(value) {
        return Err(err);
    }
    let status = get_str(value, &["status"]);
    if matches!(status, Some("failed" | "cancelled")) {
        return Err(ProviderError::Provider {
            code: status.map(str::to_owned),
            message: "interação não concluída".into(),
        });
    }
    let steps = value
        .get("steps")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::Protocol("resposta sem steps".into()))?;
    let mut output = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        match get_str(step, &["type"]) {
            Some("model_output") => {
                for c in step
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let (Some("text"), Some(text)) =
                        (get_str(c, &["type"]), get_str(c, &["text"]))
                    {
                        output.push(ContentPart::Text {
                            text: text.to_owned(),
                        });
                    }
                }
            }
            Some("function_call") => {
                let name = get_str(step, &["name"])
                    .ok_or_else(|| ProviderError::Protocol("function_call sem nome".into()))?;
                output.push(ContentPart::ToolCall {
                    id: get_str(step, &["id"]).map_or_else(|| format!("call_{i}"), str::to_owned),
                    name: name.to_owned(),
                    arguments: step.get("arguments").cloned().unwrap_or_else(|| json!({})),
                });
            }
            _ => {}
        }
    }
    let has_tools = output
        .iter()
        .any(|p| matches!(p, ContentPart::ToolCall { .. }));
    Ok(LlmResponse {
        id: get_str(value, &["id"]).map(str::to_owned),
        model: get_str(value, &["model"]).map(str::to_owned),
        output,
        finish_reason: interaction_finish(status, has_tools),
        usage: value.get("usage").and_then(interaction_usage),
        provider_request_id: None,
        extra: unknown_fields(
            value,
            &["id", "model", "steps", "usage", "status", "object"],
        ),
    })
}

/// SSE de Interactions: `interaction.*`, `step.start/delta/stop`, `[DONE]`.
#[derive(Debug, Default)]
pub(crate) struct InteractionsDecoder {
    completed: bool,
    saw_tool: bool,
}

impl InteractionsDecoder {
    fn error(data: &Value, fallback: &str) -> ProviderError {
        let message = get_str(data, &["error", "message"])
            .or_else(|| get_str(data, &["message"]))
            .unwrap_or(fallback);
        ProviderError::Provider {
            code: get_str(data, &["error", "code"])
                .or_else(|| get_str(data, &["code"]))
                .map(str::to_owned),
            message: redact_text(message, &[]).chars().take(500).collect(),
        }
    }
}

impl SseDecoder for InteractionsDecoder {
    fn on_event(&mut self, event: &SseEvent) -> Result<Vec<LlmEvent>, ProviderError> {
        if event.data.trim() == "[DONE]" {
            return Ok(Vec::new());
        }
        let data: Value = serde_json::from_str(&event.data)
            .map_err(|_| ProviderError::Protocol("evento SSE com data que não é JSON".into()))?;
        let kind = get_str(&data, &["type"])
            .or(event.event.as_deref())
            .unwrap_or("")
            .to_owned();
        let index = u32::try_from(get_u64(&data, &["index"]).unwrap_or(0)).unwrap_or(u32::MAX);
        Ok(match kind.as_str() {
            "interaction.created" | "interaction.start" => vec![LlmEvent::Started {
                id: get_str(&data, &["interaction", "id"]).map(str::to_owned),
                model: get_str(&data, &["interaction", "model"]).map(str::to_owned),
            }],
            "step.start" if get_str(&data, &["step", "type"]) == Some("function_call") => {
                self.saw_tool = true;
                let args = data
                    .pointer("/step/arguments")
                    .filter(|a| a.as_object().is_some_and(|o| !o.is_empty()));
                vec![LlmEvent::ToolCallDelta {
                    index,
                    id: get_str(&data, &["step", "id"]).map(str::to_owned),
                    name: get_str(&data, &["step", "name"]).map(str::to_owned),
                    arguments_delta: args.map_or_else(String::new, Value::to_string),
                }]
            }
            "step.start" | "step.stop" => Vec::new(),
            "step.delta" => {
                let delta = data.get("delta").unwrap_or(&Value::Null);
                // Documentado: `{"type":"arguments_delta","arguments":"<pedaço de JSON>"}`.
                // Reserva: chave `arguments_delta` (formato que este adapter assumia antes).
                let args = match get_str(delta, &["type"]) {
                    Some("arguments_delta") => get_str(delta, &["arguments"]),
                    _ => get_str(delta, &["arguments_delta"]),
                };
                if let Some(args) = args {
                    self.saw_tool = true;
                    vec![LlmEvent::ToolCallDelta {
                        index,
                        id: None,
                        name: None,
                        arguments_delta: args.to_owned(),
                    }]
                } else {
                    match get_str(delta, &["type"]) {
                        Some("text") => get_str(delta, &["text"])
                            .filter(|t| !t.is_empty())
                            .map(|t| LlmEvent::TextDelta { text: t.to_owned() })
                            .into_iter()
                            .collect(),
                        Some("thought_summary" | "thought") => get_str(delta, &["content"])
                            .or_else(|| get_str(delta, &["content", "text"]))
                            .or_else(|| get_str(delta, &["text"]))
                            .filter(|t| !t.is_empty())
                            .map(|t| LlmEvent::ReasoningDelta { text: t.to_owned() })
                            .into_iter()
                            .collect(),
                        // Assinatura opaca do raciocínio: nunca exposta.
                        Some("thought_signature") => Vec::new(),
                        _ => vec![LlmEvent::Other {
                            name: Some(kind),
                            data: sanitize_value(&data),
                        }],
                    }
                }
            }
            "interaction.completed" | "interaction.complete" => {
                self.completed = true;
                let interaction = data.get("interaction").unwrap_or(&Value::Null);
                let mut out: Vec<LlmEvent> = interaction
                    .get("usage")
                    .and_then(interaction_usage)
                    .map(|usage| LlmEvent::Usage { usage })
                    .into_iter()
                    .collect();
                out.push(LlmEvent::Completed {
                    finish_reason: interaction_finish(
                        get_str(interaction, &["status"]),
                        self.saw_tool,
                    ),
                });
                out
            }
            "interaction.failed" | "error" => return Err(Self::error(&data, "interação falhou")),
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
                "stream terminou antes de interaction.completed".into(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Message, ToolDefinition};

    #[test]
    fn generate_content_body_maps_roles_tools_and_results() {
        let mut r = LlmRequest::user("gemini-x", "oi");
        r.messages
            .insert(0, Message::text(Role::System, "seja breve"));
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
        r.tools.push(ToolDefinition {
            name: "f".into(),
            description: "d".into(),
            input_schema: json!({"type":"object"}),
        });
        r.tool_choice = Some(ToolChoice::Required);
        r.output_format = OutputFormat::Json;
        let b = generate_content_body(&r).unwrap();
        assert_eq!(b["systemInstruction"]["parts"][0]["text"], "seja breve");
        assert_eq!(b["contents"][1]["role"], "model");
        assert_eq!(
            b["contents"][2]["parts"][0]["functionResponse"],
            json!({"name":"f","response":{"result":"ok"}})
        );
        assert_eq!(b["toolConfig"]["functionCallingConfig"]["mode"], "ANY");
        assert_eq!(
            b["generationConfig"]["responseMimeType"],
            "application/json"
        );
    }

    #[test]
    fn tool_result_without_known_name_is_refused() {
        let mut r = LlmRequest::user("m", "x");
        r.messages.push(Message {
            role: Role::Tool,
            content: vec![ContentPart::ToolResult {
                id: "zz".into(),
                name: None,
                content: "ok".into(),
                is_error: false,
            }],
            name: None,
        });
        assert!(generate_content_body(&r).is_err());
    }

    #[test]
    fn interactions_single_text_is_plain_string_and_structured_output_is_response_format() {
        let b = interactions_body(&LlmRequest::user("m", "oi"), true).unwrap();
        assert_eq!(b["input"], "oi");
        assert_eq!(b["stream"], true);
        let mut r = LlmRequest::user("m", "oi");
        r.output_format = OutputFormat::Json;
        r.tool_choice = Some(ToolChoice::Required);
        let b = interactions_body(&r, false).unwrap();
        assert_eq!(
            b["response_format"],
            json!({"type":"text","mime_type":"application/json"})
        );
        assert_eq!(b["generation_config"]["tool_choice"], "any");
        r.output_format = OutputFormat::JsonSchema {
            name: "s".into(),
            schema: json!({"type":"object"}),
            strict: true,
        };
        let b = interactions_body(&r, false).unwrap();
        assert_eq!(b["response_format"]["schema"], json!({"type":"object"}));
        r.tool_choice = Some(ToolChoice::Tool { name: "f".into() });
        assert!(matches!(
            interactions_body(&r, false),
            Err(ProviderError::Unsupported(_))
        ));
    }

    #[test]
    fn interactions_multimodal_user_turn_is_content_array_and_history_is_steps() {
        let mut r = LlmRequest::user("m", "o que é isto?");
        r.messages[0].content.push(ContentPart::Image {
            mime: "image/png".into(),
            source: MediaSource::Base64 { data: "AA".into() },
        });
        r.messages
            .insert(0, Message::text(Role::System, "seja breve"));
        let b = interactions_body(&r, false).unwrap();
        assert_eq!(b["system_instruction"], "seja breve");
        assert_eq!(
            b["input"],
            json!([{"type":"text","text":"o que é isto?"},{"type":"image","mime_type":"image/png","data":"AA"}])
        );

        let mut r = LlmRequest::user("m", "clima?");
        r.messages.push(Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: "call_1".into(),
                name: "w".into(),
                arguments: json!({"c":"Rio"}),
            }],
            name: None,
        });
        r.messages.push(Message {
            role: Role::Tool,
            content: vec![ContentPart::ToolResult {
                id: "call_1".into(),
                name: Some("w".into()),
                content: "{\"t\":30}".into(),
                is_error: false,
            }],
            name: None,
        });
        let b = interactions_body(&r, false).unwrap();
        assert_eq!(
            b["input"],
            json!([
                {"type":"user_input","content":[{"type":"text","text":"clima?"}]},
                {"type":"function_call","id":"call_1","name":"w","arguments":{"c":"Rio"}},
                {"type":"function_result","call_id":"call_1","name":"w","result":[{"type":"text","text":"{\"t\":30}"}]}
            ])
        );
    }

    #[test]
    fn model_path_is_validated() {
        let mut cfg = HttpConfig::new("http://127.0.0.1:1/v1beta", None, AuthScheme::None);
        cfg.policy = crate::http::EndpointPolicy::loopback();
        let a = GeminiAdapter::new("g", GeminiApi::GenerateContent, &cfg).unwrap();
        assert_eq!(
            a.path(&ModelId::new("models/gemini-2.0"), false).unwrap(),
            "/models/gemini-2.0:generateContent"
        );
        assert!(a.path(&ModelId::new("x/../../admin"), false).is_err());
        assert!(a.path(&ModelId::new("x?key=1"), true).is_err());
    }

    #[test]
    fn parse_interaction_function_call() {
        let v = json!({"id":"i1","status":"requires_action","model":"m","steps":[{"type":"function_call","id":"c","name":"f","arguments":{"x":1}}],"usage":{"total_input_tokens":2,"total_output_tokens":3}});
        let r = parse_interaction(&v).unwrap();
        assert_eq!(r.finish_reason, FinishReason::ToolCalls);
        assert_eq!(r.usage.unwrap().output_tokens, Some(3));
    }
}
