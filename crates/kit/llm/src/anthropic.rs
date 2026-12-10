//! Adapter Anthropic Messages (`POST /v1/messages`).
//!
//! Wire conferido em 2026-12-09 na documentação oficial (`platform.claude.com/docs/en/api/messages`,
//! `.../build-with-claude/structured-outputs`, `.../streaming`, `.../api/versioning`, `.../api/errors`;
//! partes das páginas só foram lidas por resumo — ver `kit-llm-report.md`):
//!
//! - Auth `x-api-key` ([`AuthScheme::Header`]) + `anthropic-version` (padrão
//!   [`ANTHROPIC_VERSION`], configurável). Nunca `Authorization: Bearer`.
//! - `system` no topo (array de blocos `text`); `messages[]` só com `user`/`assistant`; conteúdo em
//!   blocos `text`, `image` (`source` `base64`/`url`), `tool_use` e `tool_result`.
//! - Saída estruturada em `output_config.format = {type: "json_schema", schema}` (GA, sem header
//!   beta); todo objeto do schema precisa de `additionalProperties: false` — recusado antes da rede
//!   se faltar.
//! - Streaming SSE: `message_start`, `content_block_start/delta/stop`, `message_delta`,
//!   `message_stop`, `ping`, `error` (tipo lido de `data.type`, com `event:` como reserva).
//!
//! Perdas declaradas: `Developer` e `System` no meio do histórico vão para o `system` de topo;
//! áudio de entrada recusado; não há JSON mode sem schema (`OutputFormat::Json` recusado); blocos
//! `thinking` (e suas assinaturas) não são devolvidos no histórico — tool loops com *extended
//! thinking* não são suportados; `max_tokens` é obrigatório no wire e usa
//! [`AnthropicAdapter::with_default_max_tokens`] quando o pedido não define.

use serde_json::{Map, Value, json};

use crate::capabilities::{Capabilities, CapabilityTable};
use crate::error::ProviderError;
use crate::http::{AuthScheme, HttpConfig, SseDecoder, Transport};
use crate::ids::{ModelId, ProviderId};
use crate::models::{
    ANTHROPIC_PAGE_LIMIT, ModelInfo, ModelLister, Pager, parse_anthropic_page, query,
};
use crate::provider::{LlmEventStream, LlmProvider};
use crate::secret::{Secret, redact_text, sanitize_value};
use crate::sse::SseEvent;
use crate::types::{
    ContentPart, FinishReason, LlmEvent, LlmRequest, LlmResponse, MediaSource, OutputFormat, Role,
    ToolChoice, Usage,
};
use crate::util::{get_str, get_u64, merge_extra, unknown_fields, usage_or_none};

/// Valor padrão do header `anthropic-version` (exemplos da documentação em 2026-12-09).
pub const ANTHROPIC_VERSION: &str = "2026-10-21";

/// `max_tokens` usado quando o pedido não define `max_output_tokens`.
pub const DEFAULT_MAX_TOKENS: u32 = 4096;

/// Adapter Anthropic Messages.
#[derive(Debug, Clone)]
pub struct AnthropicAdapter {
    id: ProviderId,
    transport: Transport,
    capabilities: CapabilityTable,
    default_max_tokens: u32,
}

impl AnthropicAdapter {
    /// Adapter com configuração explícita. Envia `anthropic-version: ANTHROPIC_VERSION`, a menos que
    /// `config.extra_headers` já traga esse header. Use `AuthScheme::Header("x-api-key")`.
    pub fn new(id: impl Into<ProviderId>, config: &HttpConfig) -> Result<Self, ProviderError> {
        Ok(Self {
            id: id.into(),
            transport: Transport::new(config)?
                .with_default_header("anthropic-version", ANTHROPIC_VERSION)?,
            capabilities: CapabilityTable::new(),
            default_max_tokens: DEFAULT_MAX_TOKENS,
        })
    }

    /// Configuração do preset oficial (`https://api.anthropic.com/v1`, header `x-api-key`).
    pub fn preset_config(api_key: Secret) -> HttpConfig {
        HttpConfig::new(
            "https://api.anthropic.com/v1",
            Some(api_key),
            AuthScheme::Header("x-api-key".into()),
        )
    }

    /// API oficial da Anthropic.
    pub fn anthropic(api_key: Secret) -> Result<Self, ProviderError> {
        Self::new("anthropic", &Self::preset_config(api_key))
    }

    /// Define capabilities por modelo (sem isto tudo é `Unknown`).
    #[must_use]
    pub fn with_capabilities(mut self, table: CapabilityTable) -> Self {
        self.capabilities = table;
        self
    }

    /// `max_tokens` enviado quando o pedido não define `max_output_tokens`.
    #[must_use]
    pub fn with_default_max_tokens(mut self, max_tokens: u32) -> Self {
        self.default_max_tokens = max_tokens.max(1);
        self
    }
}

impl LlmProvider for AnthropicAdapter {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }

    fn capabilities(&self, model: &ModelId) -> Capabilities {
        self.capabilities.get(&self.id, model)
    }

    async fn complete(&self, request: LlmRequest) -> Result<LlmResponse, ProviderError> {
        self.capabilities(&request.model).check(&request, false)?;
        let body = messages_body(&request, false, self.default_max_tokens)?;
        let response = self.transport.post("/messages", &body).await?;
        let (value, request_id) = self.transport.read_json(response).await?;
        let mut parsed = parse_message(&value)?;
        parsed.provider_request_id = request_id;
        Ok(parsed)
    }

    async fn stream(&self, request: LlmRequest) -> Result<LlmEventStream, ProviderError> {
        self.capabilities(&request.model).check(&request, true)?;
        let body = messages_body(&request, true, self.default_max_tokens)?;
        let response = self.transport.post("/messages", &body).await?;
        Ok(self
            .transport
            .spawn_sse(response, MessagesDecoder::default()))
    }
}

/// `GET /models?limit=1000[&after_id=…]` enquanto `has_more = true` (cursor = `last_id`), com os
/// mesmos headers (`x-api-key`, `anthropic-version`) das mensagens.
impl ModelLister for AnthropicAdapter {
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let mut pager = Pager::new();
        let limit = ANTHROPIC_PAGE_LIMIT.to_string();
        let mut after: Option<String> = None;
        loop {
            let mut pairs = vec![("limit", limit.as_str())];
            if let Some(cursor) = &after {
                pairs.push(("after_id", cursor.as_str()));
            }
            let value = self
                .transport
                .get_json(&format!("/models?{}", query(&pairs)))
                .await?;
            let (page, next) = parse_anthropic_page(&value)?;
            match pager.push_page(page, next)? {
                Some(cursor) => after = Some(cursor),
                None => break,
            }
        }
        Ok(pager.finish(&self.id, |s| self.transport.redact(s)))
    }
}

// ───────────────────────── requisição ─────────────────────────

fn unsupported(msg: &str) -> ProviderError {
    ProviderError::Unsupported(msg.to_owned())
}

/// Exige `additionalProperties: false` em todo objeto do schema (regra do structured output).
/// Devolve o JSON Pointer do primeiro objeto aberto.
pub(crate) fn find_open_object(schema: &Value, pointer: &str) -> Option<String> {
    let Value::Object(node) = schema else {
        return None;
    };
    let is_object = node.get("type").is_some_and(|t| {
        t == "object"
            || t.as_array()
                .is_some_and(|a| a.iter().any(|x| x == "object"))
    }) || node.contains_key("properties");
    if is_object && node.get("additionalProperties") != Some(&Value::Bool(false)) {
        return Some(if pointer.is_empty() {
            "/".to_owned()
        } else {
            pointer.to_owned()
        });
    }
    for key in ["properties", "$defs", "definitions", "patternProperties"] {
        if let Some(Value::Object(children)) = node.get(key) {
            for (name, child) in children {
                let p = format!(
                    "{pointer}/{key}/{}",
                    name.replace('~', "~0").replace('/', "~1")
                );
                if let Some(found) = find_open_object(child, &p) {
                    return Some(found);
                }
            }
        }
    }
    for key in ["items", "additionalItems", "not", "if", "then", "else"] {
        if let Some(child) = node.get(key)
            && let Some(found) = find_open_object(child, &format!("{pointer}/{key}"))
        {
            return Some(found);
        }
    }
    for key in ["anyOf", "allOf", "oneOf", "prefixItems"] {
        if let Some(Value::Array(children)) = node.get(key) {
            for (i, child) in children.iter().enumerate() {
                if let Some(found) = find_open_object(child, &format!("{pointer}/{key}/{i}")) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn content_block(part: &ContentPart, role: Role) -> Result<Option<Value>, ProviderError> {
    Ok(Some(match part {
        // A API recusa blocos de texto vazios (`minLength: 1`).
        ContentPart::Text { text } if text.is_empty() => return Ok(None),
        ContentPart::Text { text } => json!({"type": "text", "text": text}),
        ContentPart::Image { mime, source } => {
            let source = match source {
                MediaSource::Base64 { data } => {
                    json!({"type": "base64", "media_type": mime, "data": data})
                }
                MediaSource::Uri { uri } => json!({"type": "url", "url": uri}),
            };
            json!({"type": "image", "source": source})
        }
        ContentPart::Audio { .. } => {
            return Err(unsupported(
                "áudio de entrada não é suportado pela Anthropic Messages API",
            ));
        }
        ContentPart::ToolCall {
            id,
            name,
            arguments,
        } => {
            if role != Role::Assistant {
                return Err(unsupported("tool_call só é válido em mensagem assistant"));
            }
            json!({"type": "tool_use", "id": id, "name": name, "input": arguments})
        }
        ContentPart::ToolResult {
            id,
            content,
            is_error,
            ..
        } => {
            if !matches!(role, Role::Tool | Role::User) {
                return Err(unsupported("tool_result só é válido em mensagem tool/user"));
            }
            let mut block = json!({"type": "tool_result", "tool_use_id": id, "content": content});
            if *is_error {
                block["is_error"] = json!(true);
            }
            block
        }
    }))
}

pub(crate) fn messages_body(
    request: &LlmRequest,
    streaming: bool,
    default_max_tokens: u32,
) -> Result<Value, ProviderError> {
    let mut system = Vec::new();
    let mut messages: Vec<(&'static str, Vec<Value>)> = Vec::new();
    for m in &request.messages {
        if matches!(m.role, Role::System | Role::Developer) {
            for part in &m.content {
                match part {
                    ContentPart::Text { text } if text.is_empty() => {}
                    ContentPart::Text { text } => {
                        system.push(json!({"type": "text", "text": text}))
                    }
                    _ => return Err(unsupported("system/developer só aceita texto na Anthropic")),
                }
            }
            continue;
        }
        let wire_role = if m.role == Role::Assistant {
            "assistant"
        } else {
            "user"
        };
        let mut blocks = Vec::new();
        for part in &m.content {
            if let Some(block) = content_block(part, m.role)? {
                blocks.push(block);
            }
        }
        if blocks.is_empty() {
            continue;
        }
        // Turnos consecutivos do mesmo papel viram uma mensagem (ex.: vários tool_result).
        match messages.last_mut() {
            Some((role, existing)) if *role == wire_role => existing.extend(blocks),
            _ => messages.push((wire_role, blocks)),
        }
    }
    if messages.is_empty() {
        return Err(ProviderError::Config(
            "requisição sem mensagens user/assistant".into(),
        ));
    }
    let mut body = Map::new();
    body.insert("model".into(), json!(request.model.as_str()));
    body.insert(
        "max_tokens".into(),
        json!(request.max_output_tokens.unwrap_or(default_max_tokens)),
    );
    body.insert(
        "messages".into(),
        Value::Array(
            messages
                .into_iter()
                .map(|(role, content)| json!({"role": role, "content": content}))
                .collect(),
        ),
    );
    if !system.is_empty() {
        body.insert("system".into(), Value::Array(system));
    }
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|t| {
                let mut tool = json!({"name": t.name, "input_schema": t.input_schema});
                if !t.description.is_empty() {
                    tool["description"] = json!(t.description);
                }
                tool
            })
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    if let Some(choice) = &request.tool_choice {
        body.insert(
            "tool_choice".into(),
            match choice {
                ToolChoice::Auto => json!({"type": "auto"}),
                ToolChoice::None => json!({"type": "none"}),
                ToolChoice::Required => json!({"type": "any"}),
                ToolChoice::Tool { name } => json!({"type": "tool", "name": name}),
            },
        );
    }
    match &request.output_format {
        OutputFormat::Text => {}
        OutputFormat::Json => {
            return Err(unsupported(
                "a Anthropic não tem JSON mode sem schema; use OutputFormat::JsonSchema",
            ));
        }
        OutputFormat::JsonSchema { schema, .. } => {
            if let Some(at) = find_open_object(schema, "") {
                return Err(unsupported(&format!(
                    "structured output da Anthropic exige `additionalProperties: false` em todo \
                     objeto do schema (faltou em {at})"
                )));
            }
            body.insert(
                "output_config".into(),
                json!({"format": {"type": "json_schema", "schema": schema}}),
            );
        }
    }
    if let Some(t) = request.temperature {
        body.insert("temperature".into(), json!(t));
    }
    if let Some(p) = request.top_p {
        body.insert("top_p".into(), json!(p));
    }
    if streaming {
        body.insert("stream".into(), json!(true));
    }
    merge_extra(&mut body, &request.extra);
    Ok(Value::Object(body))
}

// ───────────────────────── resposta ─────────────────────────

fn map_stop_reason(reason: &str) -> FinishReason {
    match reason {
        "end_turn" | "stop_sequence" => FinishReason::Stop,
        "max_tokens" | "model_context_window_exceeded" => FinishReason::Length,
        "tool_use" => FinishReason::ToolCalls,
        "refusal" => FinishReason::ContentFilter,
        other => FinishReason::Other(other.to_owned()),
    }
}

fn anthropic_usage(value: &Value) -> Usage {
    Usage {
        input_tokens: get_u64(value, &["input_tokens"]),
        output_tokens: get_u64(value, &["output_tokens"]),
        total_tokens: None,
        reasoning_tokens: None,
        cached_input_tokens: get_u64(value, &["cache_read_input_tokens"]),
    }
}

fn error_from(value: &Value, fallback: &str) -> ProviderError {
    let err = value.get("error").unwrap_or(value);
    ProviderError::Provider {
        code: get_str(err, &["type"]).map(str::to_owned),
        message: redact_text(get_str(err, &["message"]).unwrap_or(fallback), &[])
            .chars()
            .take(500)
            .collect(),
    }
}

pub(crate) fn parse_message(value: &Value) -> Result<LlmResponse, ProviderError> {
    if get_str(value, &["type"]) == Some("error")
        || value.get("error").is_some_and(|e| !e.is_null())
    {
        return Err(error_from(value, "erro sem mensagem"));
    }
    let content = value
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::Protocol("resposta sem content".into()))?;
    let mut text = String::new();
    let mut calls = Vec::new();
    for block in content {
        match get_str(block, &["type"]) {
            Some("text") => text.push_str(get_str(block, &["text"]).unwrap_or("")),
            Some("tool_use") => {
                let name = get_str(block, &["name"])
                    .ok_or_else(|| ProviderError::Protocol("tool_use sem nome".into()))?;
                let id = get_str(block, &["id"])
                    .ok_or_else(|| ProviderError::Protocol("tool_use sem id".into()))?;
                calls.push(ContentPart::ToolCall {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    arguments: block.get("input").cloned().unwrap_or_else(|| json!({})),
                });
            }
            // `thinking`, `redacted_thinking`, blocos de server tools: fora do contrato normalizado.
            _ => {}
        }
    }
    let mut output = Vec::new();
    if !text.is_empty() {
        output.push(ContentPart::Text { text });
    }
    let has_tools = !calls.is_empty();
    output.extend(calls);
    let finish_reason = match get_str(value, &["stop_reason"]) {
        Some(reason) => map_stop_reason(reason),
        None if has_tools => FinishReason::ToolCalls,
        None => FinishReason::Unknown,
    };
    Ok(LlmResponse {
        id: get_str(value, &["id"]).map(str::to_owned),
        model: get_str(value, &["model"]).map(str::to_owned),
        output,
        finish_reason,
        usage: value
            .get("usage")
            .and_then(|u| usage_or_none(anthropic_usage(u))),
        provider_request_id: None,
        extra: unknown_fields(
            value,
            &[
                "id",
                "type",
                "role",
                "model",
                "content",
                "stop_reason",
                "stop_sequence",
                "usage",
            ],
        ),
    })
}

// ───────────────────────── streaming ─────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    Text,
    Tool(u32),
    Thinking,
    Other,
}

/// Decoder do SSE da Messages API.
#[derive(Debug, Default)]
pub(crate) struct MessagesDecoder {
    blocks: std::collections::BTreeMap<u64, Block>,
    tools: u32,
    usage: Usage,
    stop: Option<FinishReason>,
    completed: bool,
}

impl MessagesDecoder {
    fn merge_usage(&mut self, value: &Value) {
        let new = anthropic_usage(value);
        let u = &mut self.usage;
        u.input_tokens = new.input_tokens.or(u.input_tokens);
        // `message_delta.usage` é cumulativo: o último valor vence.
        u.output_tokens = new.output_tokens.or(u.output_tokens);
        u.cached_input_tokens = new.cached_input_tokens.or(u.cached_input_tokens);
    }
}

impl SseDecoder for MessagesDecoder {
    fn on_event(&mut self, event: &SseEvent) -> Result<Vec<LlmEvent>, ProviderError> {
        let data: Value = serde_json::from_str(&event.data)
            .map_err(|_| ProviderError::Protocol("evento SSE com data que não é JSON".into()))?;
        let kind = get_str(&data, &["type"])
            .or(event.event.as_deref())
            .unwrap_or("")
            .to_owned();
        let index = get_u64(&data, &["index"]).unwrap_or(0);
        Ok(match kind.as_str() {
            "message_start" => {
                let message = data.get("message").unwrap_or(&Value::Null);
                if let Some(u) = message.get("usage") {
                    self.merge_usage(u);
                }
                vec![LlmEvent::Started {
                    id: get_str(message, &["id"]).map(str::to_owned),
                    model: get_str(message, &["model"]).map(str::to_owned),
                }]
            }
            "content_block_start" => {
                let block = data.get("content_block").unwrap_or(&Value::Null);
                match get_str(block, &["type"]) {
                    Some("text") => {
                        self.blocks.insert(index, Block::Text);
                        get_str(block, &["text"])
                            .filter(|t| !t.is_empty())
                            .map(|t| LlmEvent::TextDelta { text: t.to_owned() })
                            .into_iter()
                            .collect()
                    }
                    Some("tool_use") => {
                        let call = self.tools;
                        self.tools += 1;
                        self.blocks.insert(index, Block::Tool(call));
                        // O `input` inicial é `{}`; os argumentos chegam em `input_json_delta`.
                        let initial = block
                            .get("input")
                            .filter(|i| i.as_object().is_some_and(|o| !o.is_empty()));
                        vec![LlmEvent::ToolCallDelta {
                            index: call,
                            id: get_str(block, &["id"]).map(str::to_owned),
                            name: get_str(block, &["name"]).map(str::to_owned),
                            arguments_delta: initial.map_or_else(String::new, Value::to_string),
                        }]
                    }
                    Some("thinking" | "redacted_thinking") => {
                        self.blocks.insert(index, Block::Thinking);
                        Vec::new()
                    }
                    _ => {
                        self.blocks.insert(index, Block::Other);
                        vec![LlmEvent::Other {
                            name: Some(kind),
                            data: sanitize_value(&data),
                        }]
                    }
                }
            }
            "content_block_delta" => {
                let delta = data.get("delta").unwrap_or(&Value::Null);
                match (get_str(delta, &["type"]), self.blocks.get(&index).copied()) {
                    (Some("text_delta"), _) => get_str(delta, &["text"])
                        .filter(|t| !t.is_empty())
                        .map(|t| LlmEvent::TextDelta { text: t.to_owned() })
                        .into_iter()
                        .collect(),
                    (Some("input_json_delta"), Some(Block::Tool(call))) => {
                        vec![LlmEvent::ToolCallDelta {
                            index: call,
                            id: None,
                            name: None,
                            arguments_delta: get_str(delta, &["partial_json"])
                                .unwrap_or("")
                                .to_owned(),
                        }]
                    }
                    (Some("input_json_delta"), _) => {
                        return Err(ProviderError::Protocol(
                            "input_json_delta para bloco que não é tool_use".into(),
                        ));
                    }
                    (Some("thinking_delta"), _) => get_str(delta, &["thinking"])
                        .filter(|t| !t.is_empty())
                        .map(|t| LlmEvent::ReasoningDelta { text: t.to_owned() })
                        .into_iter()
                        .collect(),
                    // Assinatura do raciocínio: opaca, nunca exposta.
                    (Some("signature_delta"), _) => Vec::new(),
                    _ => vec![LlmEvent::Other {
                        name: Some(kind),
                        data: sanitize_value(&data),
                    }],
                }
            }
            "content_block_stop" | "ping" => Vec::new(),
            "message_delta" => {
                if let Some(reason) = get_str(&data, &["delta", "stop_reason"]) {
                    self.stop = Some(map_stop_reason(reason));
                }
                if let Some(u) = data.get("usage") {
                    self.merge_usage(u);
                }
                Vec::new()
            }
            "message_stop" => {
                self.completed = true;
                let mut out: Vec<LlmEvent> = usage_or_none(std::mem::take(&mut self.usage))
                    .map(|usage| LlmEvent::Usage { usage })
                    .into_iter()
                    .collect();
                let finish_reason = match self.stop.take() {
                    Some(reason) => reason,
                    None if self.tools > 0 => FinishReason::ToolCalls,
                    None => FinishReason::Unknown,
                };
                out.push(LlmEvent::Completed { finish_reason });
                out
            }
            "error" => return Err(error_from(&data, "erro no stream")),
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
                "stream terminou antes de message_stop".into(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Message, ToolDefinition};

    fn closed_schema() -> Value {
        json!({"type":"object","additionalProperties":false,
            "properties":{"items":{"type":"array","items":{"type":"object","additionalProperties":false,"properties":{"n":{"type":"integer"}},"required":["n"]}}},
            "required":["items"]})
    }

    #[test]
    fn open_objects_are_found_with_pointer() {
        assert_eq!(find_open_object(&closed_schema(), ""), None);
        assert_eq!(
            find_open_object(&json!({"type":"object"}), ""),
            Some("/".into())
        );
        let nested = json!({"type":"object","additionalProperties":false,
            "properties":{"a/b":{"anyOf":[{"type":"string"},{"properties":{"x":{"type":"string"}}}]}}});
        assert_eq!(
            find_open_object(&nested, ""),
            Some("/properties/a~1b/anyOf/1".into())
        );
        let defs = json!({"$defs":{"P":{"type":["object","null"],"additionalProperties":true}}});
        assert_eq!(find_open_object(&defs, ""), Some("/$defs/P".into()));
    }

    #[test]
    fn body_maps_system_blocks_tools_and_merges_roles() {
        let mut r = LlmRequest::user("claude-x", "clima?");
        r.messages
            .insert(0, Message::text(Role::System, "seja breve"));
        r.messages.push(Message::text(Role::Developer, "pt-BR"));
        r.messages.push(Message {
            role: Role::Assistant,
            content: vec![
                ContentPart::text("vou ver"),
                ContentPart::ToolCall {
                    id: "toolu_1".into(),
                    name: "w".into(),
                    arguments: json!({"c":"Rio"}),
                },
                ContentPart::ToolCall {
                    id: "toolu_2".into(),
                    name: "w".into(),
                    arguments: json!({"c":"SP"}),
                },
            ],
            name: None,
        });
        for (id, err) in [("toolu_1", false), ("toolu_2", true)] {
            r.messages.push(Message {
                role: Role::Tool,
                content: vec![ContentPart::ToolResult {
                    id: id.into(),
                    name: None,
                    content: "ok".into(),
                    is_error: err,
                }],
                name: None,
            });
        }
        r.tools.push(ToolDefinition {
            name: "w".into(),
            description: "clima".into(),
            input_schema: json!({"type":"object"}),
        });
        r.tool_choice = Some(ToolChoice::Required);
        let b = messages_body(&r, true, 1000).unwrap();
        assert_eq!(b["max_tokens"], 1000);
        assert_eq!(b["stream"], true);
        assert_eq!(
            b["system"],
            json!([{"type":"text","text":"seja breve"},{"type":"text","text":"pt-BR"}])
        );
        let msgs = b["messages"].as_array().unwrap();
        assert_eq!(
            msgs.len(),
            3,
            "dois tool_result consecutivos viram uma mensagem"
        );
        assert_eq!(msgs[1]["role"], "assistant");
        assert_eq!(
            msgs[1]["content"][1],
            json!({"type":"tool_use","id":"toolu_1","name":"w","input":{"c":"Rio"}})
        );
        assert_eq!(msgs[2]["role"], "user");
        assert_eq!(
            msgs[2]["content"],
            json!([{"type":"tool_result","tool_use_id":"toolu_1","content":"ok"},
                   {"type":"tool_result","tool_use_id":"toolu_2","content":"ok","is_error":true}])
        );
        assert_eq!(
            b["tools"][0],
            json!({"name":"w","description":"clima","input_schema":{"type":"object"}})
        );
        assert_eq!(b["tool_choice"], json!({"type":"any"}));
        assert!(b.get("output_config").is_none());
    }

    #[test]
    fn structured_output_requires_closed_objects() {
        let mut r = LlmRequest::user("m", "x");
        r.output_format = OutputFormat::JsonSchema {
            name: "s".into(),
            schema: closed_schema(),
            strict: true,
        };
        let b = messages_body(&r, false, 10).unwrap();
        assert_eq!(
            b["output_config"],
            json!({"format":{"type":"json_schema","schema":closed_schema()}})
        );
        r.output_format = OutputFormat::JsonSchema {
            name: "s".into(),
            schema: json!({"type":"object","properties":{"a":{"type":"string"}}}),
            strict: true,
        };
        let e = messages_body(&r, false, 10).unwrap_err();
        assert!(matches!(&e, ProviderError::Unsupported(m) if m.contains("additionalProperties")));
        r.output_format = OutputFormat::Json;
        assert!(matches!(
            messages_body(&r, false, 10),
            Err(ProviderError::Unsupported(_))
        ));
    }

    #[test]
    fn images_audio_and_misplaced_parts() {
        let mut r = LlmRequest::user("m", "veja");
        r.messages[0].content.push(ContentPart::Image {
            mime: "image/png".into(),
            source: MediaSource::Base64 { data: "AAA".into() },
        });
        r.messages[0].content.push(ContentPart::Image {
            mime: "image/jpeg".into(),
            source: MediaSource::Uri {
                uri: "https://img.example/a.jpg".into(),
            },
        });
        let b = messages_body(&r, false, 10).unwrap();
        assert_eq!(
            b["messages"][0]["content"][1],
            json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":"AAA"}})
        );
        assert_eq!(
            b["messages"][0]["content"][2]["source"],
            json!({"type":"url","url":"https://img.example/a.jpg"})
        );
        r.messages[0].content.push(ContentPart::Audio {
            mime: "audio/wav".into(),
            source: MediaSource::Base64 { data: "A".into() },
        });
        assert!(messages_body(&r, false, 10).is_err());
        let mut r = LlmRequest::user("m", "x");
        r.messages[0].content.push(ContentPart::ToolCall {
            id: "a".into(),
            name: "f".into(),
            arguments: json!({}),
        });
        assert!(messages_body(&r, false, 10).is_err());
        let only_system = LlmRequest {
            messages: vec![Message::text(Role::System, "s")],
            ..LlmRequest::user("m", "")
        };
        assert!(messages_body(&only_system, false, 10).is_err());
    }

    #[test]
    fn parse_message_text_tools_and_stop_reasons() {
        let v = json!({"id":"msg_1","type":"message","role":"assistant","model":"claude-x",
            "content":[{"type":"thinking","thinking":"hm","signature":"sig"},{"type":"text","text":"Vou "},{"type":"text","text":"ver"},
                       {"type":"tool_use","id":"toolu_9","name":"w","input":{"c":"Rio"}}],
            "stop_reason":"tool_use","stop_sequence":null,
            "usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":3,"service_tier":"standard"},
            "container":null});
        let r = parse_message(&v).unwrap();
        assert_eq!(r.text(), "Vou ver");
        assert_eq!(r.finish_reason, FinishReason::ToolCalls);
        assert_eq!(r.tool_calls().len(), 1);
        let u = r.usage.unwrap();
        assert_eq!(
            (u.input_tokens, u.output_tokens, u.cached_input_tokens),
            (Some(10), Some(5), Some(3))
        );
        assert!(r.extra.contains_key("container"));
        for (reason, fr) in [
            ("end_turn", FinishReason::Stop),
            ("max_tokens", FinishReason::Length),
            ("refusal", FinishReason::ContentFilter),
            ("pause_turn", FinishReason::Other("pause_turn".into())),
        ] {
            let v = json!({"content":[],"stop_reason":reason});
            assert_eq!(parse_message(&v).unwrap().finish_reason, fr);
        }
        let err =
            json!({"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}});
        assert!(matches!(
            parse_message(&err),
            Err(ProviderError::Provider { code: Some(c), .. }) if c == "overloaded_error"
        ));
    }
}
