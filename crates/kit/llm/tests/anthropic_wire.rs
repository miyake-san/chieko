//! Wire fixtures do `AnthropicAdapter` contra um servidor local.
//!
//! Os payloads seguem os exemplos da documentação oficial lida em 2026-12-09
//! (`platform.claude.com/docs/en/api/messages`, `.../build-with-claude/streaming`,
//! `.../structured-outputs`, `.../api/errors`), mas foram escritos à mão: não são gravações de uma
//! chamada real.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{MockServer, Reply};
use kit_llm::{
    ANTHROPIC_VERSION, AnthropicAdapter, AuthScheme, Capabilities, CapabilityTable, ContentPart,
    EndpointPolicy, FinishReason, HttpConfig, LlmEvent, LlmProvider, LlmRequest, OutputFormat,
    ProviderError, Secret, ToolChoice, ToolDefinition,
};
use serde_json::{Value, json};

const KEY: &str = "sk-ant-api03-TEST0123456789abcdefSECRET";

fn config(server: &MockServer) -> HttpConfig {
    let mut cfg = AnthropicAdapter::preset_config(Secret::new(KEY));
    cfg.base_url = format!("{}/v1", server.base_url);
    cfg.policy = EndpointPolicy::loopback();
    cfg.request_timeout = std::time::Duration::from_secs(5);
    cfg.idle_timeout = std::time::Duration::from_secs(5);
    cfg
}

fn adapter(server: &MockServer) -> AnthropicAdapter {
    AnthropicAdapter::new("anthropic", &config(server))
        .unwrap()
        .with_capabilities(CapabilityTable::new().declare(
            "anthropic",
            "*",
            Capabilities::text_agent(),
        ))
}

fn tool_request() -> LlmRequest {
    let mut r = LlmRequest::user("claude-test", "Qual o clima em São Paulo?");
    r.tools.push(ToolDefinition {
        name: "get_weather".into(),
        description: "Clima atual".into(),
        input_schema: json!({"type":"object","properties":{"location":{"type":"string"}},"required":["location"]}),
    });
    r
}

#[test]
fn preset_points_to_official_endpoint_with_x_api_key() {
    let cfg = AnthropicAdapter::preset_config(Secret::new(KEY));
    assert_eq!(cfg.base_url, "https://api.anthropic.com/v1");
    assert_eq!(cfg.auth, AuthScheme::Header("x-api-key".into()));
    assert!(!format!("{cfg:?}").contains("TEST0123456789"));
    assert!(AnthropicAdapter::anthropic(Secret::new(KEY)).is_ok());
}

#[tokio::test]
async fn complete_sends_x_api_key_version_and_messages_body() {
    let body = json!({"id":"msg_01","type":"message","role":"assistant","model":"claude-test",
        "content":[{"type":"text","text":"Olá!"}],"stop_reason":"end_turn","stop_sequence":null,
        "usage":{"input_tokens":12,"output_tokens":3,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}})
    .to_string();
    let server = MockServer::start(vec![
        Reply::json(200, &body).header("request-id", "req_011"),
    ])
    .await;
    let mut req = LlmRequest::user("claude-test", "oi");
    req.temperature = Some(0.2);
    let resp = adapter(&server).complete(req).await.unwrap();
    assert_eq!(resp.text(), "Olá!");
    assert_eq!(resp.finish_reason, FinishReason::Stop);
    assert_eq!(resp.id.as_deref(), Some("msg_01"));
    assert_eq!(resp.provider_request_id.as_deref(), Some("req_011"));
    assert_eq!(resp.usage.unwrap().input_tokens, Some(12));

    let rec = server.last();
    assert_eq!(
        (rec.method.as_str(), rec.path.as_str()),
        ("POST", "/v1/messages")
    );
    assert_eq!(rec.headers["x-api-key"], KEY);
    assert!(
        !rec.headers.contains_key("authorization"),
        "Anthropic não usa Bearer"
    );
    assert_eq!(rec.headers["anthropic-version"], ANTHROPIC_VERSION);
    assert_eq!(rec.headers["content-type"], "application/json");
    let sent: Value = serde_json::from_str(&rec.body).unwrap();
    assert_eq!(
        sent,
        json!({"model":"claude-test","max_tokens":4096,"temperature":0.2_f32,
               "messages":[{"role":"user","content":[{"type":"text","text":"oi"}]}]})
    );
}

#[tokio::test]
async fn caller_can_pin_another_anthropic_version() {
    let server = MockServer::start(vec![Reply::json(
        200,
        "{\"content\":[],\"stop_reason\":\"end_turn\"}",
    )])
    .await;
    let mut cfg = config(&server);
    cfg.extra_headers
        .push(("anthropic-version".into(), "2023-06-01".into()));
    AnthropicAdapter::new("anthropic", &cfg)
        .unwrap()
        .complete(LlmRequest::user("m", "x"))
        .await
        .unwrap();
    assert_eq!(server.last().headers["anthropic-version"], "2023-06-01");
}

#[tokio::test]
async fn complete_tool_use_round_trip() {
    let body = json!({"id":"msg_02","type":"message","role":"assistant","model":"claude-test",
        "content":[{"type":"text","text":"Vou verificar."},
                   {"type":"tool_use","id":"toolu_01A","name":"get_weather","input":{"location":"São Paulo"}}],
        "stop_reason":"tool_use","usage":{"input_tokens":30,"output_tokens":20}})
    .to_string();
    let server = MockServer::start(vec![Reply::json(200, &body)]).await;
    let mut req = tool_request();
    req.tool_choice = Some(ToolChoice::Tool {
        name: "get_weather".into(),
    });
    let resp = adapter(&server).complete(req).await.unwrap();
    assert_eq!(resp.finish_reason, FinishReason::ToolCalls);
    assert_eq!(
        resp.output[1],
        ContentPart::ToolCall {
            id: "toolu_01A".into(),
            name: "get_weather".into(),
            arguments: json!({"location":"São Paulo"})
        }
    );
    let sent: Value = serde_json::from_str(&server.last().body).unwrap();
    assert_eq!(
        sent["tools"][0]["input_schema"]["required"],
        json!(["location"])
    );
    assert_eq!(
        sent["tool_choice"],
        json!({"type":"tool","name":"get_weather"})
    );
}

/// Sequência do guia oficial de streaming: texto, raciocínio (com assinatura), tool_use em
/// fragmentos `input_json_delta`, `ping`, `message_delta` com usage cumulativo e `message_stop`.
fn full_stream() -> Reply {
    let text_event = "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Vou consultar o clima de São Paulo.\"}}\n\n";
    // corta o evento no meio do `ã` (2 bytes em UTF-8): o parser precisa remontar
    let cut = text_event.find('ã').unwrap() + 1;
    let before = [
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1nZ\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[],\"model\":\"claude-test\",\"stop_reason\":null,\"stop_sequence\":null,\"usage\":{\"input_tokens\":25,\"output_tokens\":1,\"cache_read_input_tokens\":5}}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"Preciso do clima.\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"EqQBCgIYAhIM1gbcDa9GJwZA\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: ping\ndata: {\"type\": \"ping\"}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
    ];
    let after = [
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_01T1\",\"name\":\"get_weather\",\"input\":{}}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"location\\\": \\\"São\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\" Paulo\\\"}\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":2}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":89}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    ];
    let mut reply = Reply::sse(&before);
    reply.chunks.push(text_event.as_bytes()[..cut].to_vec());
    reply.chunks.push(text_event.as_bytes()[cut..].to_vec());
    reply
        .chunks
        .extend(after.iter().map(|c| c.as_bytes().to_vec()));
    reply
}

#[tokio::test]
async fn stream_text_thinking_tool_use_and_usage() {
    let server = MockServer::start(vec![full_stream()]).await;
    let mut stream = adapter(&server).stream(tool_request()).await.unwrap();
    let mut events = Vec::new();
    while let Some(item) = stream.next().await {
        events.push(item.unwrap());
    }
    assert_eq!(
        events[0],
        LlmEvent::Started {
            id: Some("msg_1nZ".into()),
            model: Some("claude-test".into())
        }
    );
    assert!(events.contains(&LlmEvent::ReasoningDelta {
        text: "Preciso do clima.".into()
    }));
    assert!(
        !format!("{events:?}").contains("EqQBCgIYAhIM"),
        "assinatura de raciocínio não vaza"
    );
    assert!(
        events.contains(&LlmEvent::Usage {
            usage: kit_llm::Usage {
                input_tokens: Some(25),
                output_tokens: Some(89),
                cached_input_tokens: Some(5),
                ..Default::default()
            }
        }),
        "usage cumulativo do message_delta vence o do message_start: {events:?}"
    );
    assert_eq!(
        events.last(),
        Some(&LlmEvent::Completed {
            finish_reason: FinishReason::ToolCalls
        })
    );
    let sent: Value = serde_json::from_str(&server.last().body).unwrap();
    assert_eq!(sent["stream"], true);

    let server = MockServer::start(vec![full_stream()]).await;
    let resp = adapter(&server)
        .stream(tool_request())
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    assert_eq!(resp.text(), "Vou consultar o clima de São Paulo.");
    assert_eq!(
        resp.output[1],
        ContentPart::ToolCall {
            id: "toolu_01T1".into(),
            name: "get_weather".into(),
            arguments: json!({"location":"São Paulo"})
        }
    );
}

#[tokio::test]
async fn stream_error_event_truncation_and_unknown_events() {
    let server = MockServer::start(vec![Reply::sse(&[
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m\",\"model\":\"c\",\"usage\":{\"input_tokens\":1}}}\n\n",
        "event: error\ndata: {\"type\": \"error\", \"error\": {\"type\": \"overloaded_error\", \"message\": \"Overloaded\"}}\n\n",
    ])])
    .await;
    let r = adapter(&server)
        .stream(LlmRequest::user("c", "x"))
        .await
        .unwrap()
        .collect()
        .await;
    assert!(
        matches!(&r, Err(ProviderError::Provider { code: Some(c), .. }) if c == "overloaded_error"),
        "{r:?}"
    );

    // sem `message_stop`: erro de protocolo, nunca resposta "completa"
    let server = MockServer::start(vec![Reply::sse(&[
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m\"}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"a\"}}\n\n",
    ])])
    .await;
    let r = adapter(&server)
        .stream(LlmRequest::user("c", "x"))
        .await
        .unwrap()
        .collect()
        .await;
    assert!(matches!(r, Err(ProviderError::Protocol(_))));

    // evento novo de um bloco desconhecido: preservado em `Other`, sanitizado
    let server = MockServer::start(vec![Reply::sse(&[
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m\"}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"server_tool_use\",\"id\":\"srv\",\"x-api-key\":\"sk-ant-leakleakleakleak\"}}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    ])])
    .await;
    let mut s = adapter(&server)
        .stream(LlmRequest::user("c", "x"))
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Some(e) = s.next().await {
        events.push(e.unwrap());
    }
    let shown = format!("{events:?}");
    assert!(shown.contains("server_tool_use") && !shown.contains("leakleak"));
    assert_eq!(
        events.last(),
        Some(&LlmEvent::Completed {
            finish_reason: FinishReason::Stop
        })
    );
}

#[tokio::test]
async fn structured_output_goes_to_output_config_and_open_schema_never_hits_the_network() {
    let schema = json!({"type":"object","additionalProperties":false,
        "properties":{"name":{"type":"string"},"tags":{"type":"array","items":{"type":"string"}}},
        "required":["name","tags"]});
    let server = MockServer::start(vec![Reply::json(
        200,
        "{\"content\":[{\"type\":\"text\",\"text\":\"{\\\"name\\\":\\\"a\\\",\\\"tags\\\":[]}\"}],\"stop_reason\":\"end_turn\"}",
    )])
    .await;
    let a = adapter(&server);
    let mut req = LlmRequest::user("claude-test", "extraia");
    req.output_format = OutputFormat::JsonSchema {
        name: "contato".into(),
        schema: schema.clone(),
        strict: true,
    };
    let resp = a.complete(req.clone()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&resp.text()).unwrap()["name"],
        "a"
    );
    let rec = server.last();
    assert!(
        !rec.headers.contains_key("anthropic-beta"),
        "GA: sem header beta"
    );
    let sent: Value = serde_json::from_str(&rec.body).unwrap();
    assert_eq!(
        sent["output_config"],
        json!({"format":{"type":"json_schema","schema":schema}})
    );
    assert!(sent.get("output_format").is_none());

    req.output_format = OutputFormat::JsonSchema {
        name: "contato".into(),
        schema: json!({"type":"object","properties":{"name":{"type":"string"}}}),
        strict: true,
    };
    let e = a.complete(req).await.unwrap_err();
    assert!(matches!(e, ProviderError::Unsupported(ref m) if m.contains("additionalProperties")));
    assert_eq!(server.count(), 1, "schema aberto não sai da máquina");
}

#[tokio::test]
async fn capabilities_unknown_block_tools_before_io() {
    let server = MockServer::start(vec![Reply::json(200, "{}")]).await;
    let bare = AnthropicAdapter::new("anthropic", &config(&server)).unwrap();
    assert!(matches!(
        bare.complete(tool_request()).await,
        Err(ProviderError::Unsupported(_))
    ));
    assert_eq!(server.count(), 0);
}

#[tokio::test]
async fn http_errors_are_classified_and_x_api_key_is_redacted() {
    let leaky = format!(
        "{{\"type\":\"error\",\"error\":{{\"type\":\"authentication_error\",\"message\":\"invalid x-api-key {KEY}\"}},\"request_id\":\"req_1\"}}"
    );
    let server = MockServer::start(vec![
        Reply::json(
            429,
            "{\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\",\"message\":\"slow\"}}",
        )
        .header("retry-after", "11"),
        Reply::json(
            529,
            "{\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}",
        ),
        Reply::json(401, &leaky),
        Reply::json(
            400,
            "{\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"max_tokens: required\"}}",
        ),
    ])
    .await;
    let a = adapter(&server);
    let req = || LlmRequest::user("claude-test", "x");

    let e = a.complete(req()).await.unwrap_err();
    assert!(matches!(e, ProviderError::RateLimited { status: 429, .. }));
    assert_eq!(e.retry_after(), Some(std::time::Duration::from_secs(11)));

    let e = a.complete(req()).await.unwrap_err();
    assert!(
        matches!(e, ProviderError::Server { status: 529, ref message } if message == "Overloaded")
    );
    assert!(e.is_retryable());

    let e = a.complete(req()).await.unwrap_err();
    assert!(matches!(e, ProviderError::Auth { status: 401, .. }));
    let shown = format!("{e} | {e:?}");
    assert!(!shown.contains("TEST0123456789"), "chave vazou: {shown}");
    assert!(shown.contains("[REDACTED]"));

    let e = a.complete(req()).await.unwrap_err();
    assert!(matches!(e, ProviderError::BadRequest { status: 400, .. }) && !e.is_retryable());

    let dbg = format!("{a:?}");
    assert!(!dbg.contains("TEST0123456789"), "Debug vazou: {dbg}");
}

/// Chave sem prefixo reconhecível (gateway/proxy Anthropic-compatível): só a lista explícita de
/// segredos do transporte a protege — o redator por padrão (`sk-`, `Bearer`…) não a reconheceria.
#[tokio::test]
async fn x_api_key_without_known_prefix_is_redacted_from_errors() {
    const PLAIN: &str = "gwKey0123456789plainvalue";
    let echo = format!(
        "{{\"type\":\"error\",\"error\":{{\"type\":\"authentication_error\",\"message\":\"x-api-key={PLAIN} inválida\"}}}}"
    );
    let server = MockServer::start(vec![Reply::json(401, &echo)]).await;
    let mut cfg = config(&server);
    cfg.api_key = Some(kit_llm::Secret::new(PLAIN));
    let a = AnthropicAdapter::new("gw", &cfg).unwrap();
    let e = a.complete(LlmRequest::user("m", "x")).await.unwrap_err();
    assert_eq!(server.last().headers["x-api-key"], PLAIN);
    let shown = format!("{e} | {e:?}");
    assert!(!shown.contains("plainvalue"), "chave vazou: {shown}");
    assert!(!format!("{a:?}").contains("plainvalue"));
}
