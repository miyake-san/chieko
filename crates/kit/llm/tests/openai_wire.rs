//! Wire fixtures do `OpenAiWireAdapter` contra um servidor local.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{MockServer, Reply};
use kit_llm::{
    AuthScheme, Capabilities, CapabilityTable, ContentPart, EndpointPolicy, FinishReason,
    HttpConfig, LlmEvent, LlmProvider, LlmRequest, OpenAiApi, OpenAiWireAdapter, OutputFormat,
    ProviderError, Secret, ToolDefinition,
};
use serde_json::{Value, json};

const KEY: &str = "sk-test-0123456789abcdefSECRET";

fn adapter(server: &MockServer, api: OpenAiApi) -> OpenAiWireAdapter {
    let mut cfg = HttpConfig::new(
        format!("{}/v1", server.base_url),
        Some(Secret::new(KEY)),
        AuthScheme::Bearer,
    );
    cfg.extra_headers
        .push(("X-Title".into(), "kit-llm-test".into()));
    cfg.request_timeout = std::time::Duration::from_secs(5);
    cfg.idle_timeout = std::time::Duration::from_secs(5);
    cfg.policy = EndpointPolicy::loopback();
    OpenAiWireAdapter::new("local", api, &cfg)
        .unwrap()
        .with_capabilities(CapabilityTable::new().declare("local", "*", Capabilities::text_agent()))
}

fn tool_request() -> LlmRequest {
    let mut r = LlmRequest::user("m1", "clima em Paris?");
    r.tools.push(ToolDefinition {
        name: "weather".into(),
        description: "clima".into(),
        input_schema: json!({"type":"object","properties":{"city":{"type":"string"}}}),
    });
    r
}

async fn drain(mut s: kit_llm::LlmEventStream) -> Vec<Result<LlmEvent, ProviderError>> {
    let mut out = Vec::new();
    while let Some(i) = s.next().await {
        out.push(i);
    }
    out
}

#[tokio::test]
async fn chat_complete_sends_auth_headers_and_parses() {
    let body = json!({"id":"c1","model":"m1","system_fingerprint":"fp","choices":[{"message":{"content":"Oi!"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}})
    .to_string();
    let server = MockServer::start(vec![
        Reply::json(200, &body).header("x-request-id", "req_42"),
    ])
    .await;
    let resp = adapter(&server, OpenAiApi::ChatCompletions)
        .complete(LlmRequest::user("m1", "oi"))
        .await
        .unwrap();
    assert_eq!(resp.text(), "Oi!");
    assert_eq!(resp.provider_request_id.as_deref(), Some("req_42"));
    assert_eq!(resp.usage.unwrap().total_tokens, Some(7));
    assert_eq!(resp.extra.get("system_fingerprint"), Some(&json!("fp")));
    let rec = server.last();
    assert_eq!(
        (rec.method.as_str(), rec.path.as_str()),
        ("POST", "/v1/chat/completions")
    );
    assert_eq!(rec.headers["authorization"], format!("Bearer {KEY}"));
    assert_eq!(rec.headers["x-title"], "kit-llm-test");
    let sent: Value = serde_json::from_str(&rec.body).unwrap();
    assert_eq!(sent["messages"][0], json!({"role":"user","content":"oi"}));
    assert!(sent.get("stream").is_none());
}

#[tokio::test]
async fn chat_stream_text_usage_and_done() {
    // eventos cortados no meio de linhas e de caracteres UTF-8
    let sse = [
        "data: {\"id\":\"c1\",\"model\":\"m1\",\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"Ol",
        "\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"á \"}}]}\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"mundo\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":4,\"total_tokens\":7}}\n\ndata: [DONE]\n\n",
    ];
    let server = MockServer::start(vec![Reply::sse(&sse)]).await;
    let stream = adapter(&server, OpenAiApi::ChatCompletions)
        .stream(LlmRequest::user("m1", "oi"))
        .await
        .unwrap();
    let events: Vec<LlmEvent> = drain(stream)
        .await
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert!(matches!(events[0], LlmEvent::Started { .. }));
    let text: String = events
        .iter()
        .filter_map(|e| {
            if let LlmEvent::TextDelta { text } = e {
                Some(text.as_str())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(text, "Olá mundo");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, LlmEvent::Usage { usage } if usage.total_tokens == Some(7)))
    );
    assert_eq!(
        events.last(),
        Some(&LlmEvent::Completed {
            finish_reason: FinishReason::Stop
        })
    );
    let sent: Value = serde_json::from_str(&server.last().body).unwrap();
    assert_eq!(sent["stream"], true);
    assert_eq!(sent["stream_options"]["include_usage"], true);
}

#[tokio::test]
async fn chat_stream_tool_call_fragments_are_assembled() {
    let sse = [
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"weather\",\"arguments\":\"\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"ci\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"ty\\\":\\\"Paris\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n",
    ];
    let server = MockServer::start(vec![Reply::sse(&sse)]).await;
    let resp = adapter(&server, OpenAiApi::ChatCompletions)
        .stream(tool_request())
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    assert_eq!(resp.finish_reason, FinishReason::ToolCalls);
    assert_eq!(
        resp.output,
        vec![ContentPart::ToolCall {
            id: "call_1".into(),
            name: "weather".into(),
            arguments: json!({"city":"Paris"})
        }]
    );
}

#[tokio::test]
async fn tools_blocked_when_capability_unknown() {
    let server = MockServer::start(vec![Reply::json(200, "{}")]).await;
    let mut cfg = HttpConfig::new(format!("{}/v1", server.base_url), None, AuthScheme::None);
    cfg.policy = EndpointPolicy::loopback();
    let bare = OpenAiWireAdapter::new("local", OpenAiApi::ChatCompletions, &cfg).unwrap();
    let err = bare.complete(tool_request()).await.unwrap_err();
    assert!(matches!(err, ProviderError::Unsupported(_)));
    let mut r = LlmRequest::user("m", "x");
    r.output_format = OutputFormat::Json;
    assert!(matches!(
        bare.complete(r).await,
        Err(ProviderError::Unsupported(_))
    ));
    assert_eq!(server.count(), 0, "nada deve ser enviado");
}

#[tokio::test]
async fn responses_complete_with_function_call() {
    let body = json!({"id":"resp_1","model":"m1","status":"completed","service_tier":"default",
        "output":[{"type":"reasoning","summary":[]},{"type":"function_call","call_id":"call_9","name":"weather","arguments":"{\"city\":\"Rio\"}"}],
        "usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15,"output_tokens_details":{"reasoning_tokens":2}}})
    .to_string();
    let server = MockServer::start(vec![Reply::json(200, &body)]).await;
    let resp = adapter(&server, OpenAiApi::Responses)
        .complete(tool_request())
        .await
        .unwrap();
    assert_eq!(resp.finish_reason, FinishReason::ToolCalls);
    assert_eq!(
        resp.output,
        vec![ContentPart::ToolCall {
            id: "call_9".into(),
            name: "weather".into(),
            arguments: json!({"city":"Rio"})
        }]
    );
    assert_eq!(resp.usage.unwrap().reasoning_tokens, Some(2));
    assert_eq!(resp.extra.get("service_tier"), Some(&json!("default")));
    let rec = server.last();
    assert_eq!(rec.path, "/v1/responses");
    let sent: Value = serde_json::from_str(&rec.body).unwrap();
    assert_eq!(sent["tools"][0]["name"], "weather");
}

#[tokio::test]
async fn responses_stream_uses_data_type_not_event_name() {
    // `event:` com nomes arbitrários: o parser/decoder não pode depender deles
    let sse = [
        "event: foo\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"r1\",\"model\":\"m1\"}}\n\n",
        "event: bar\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"Oi\"}\n\n",
        "data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"pensando\"}\n\n",
        "data: {\"type\":\"response.vendor.novidade\",\"x\":1,\"api_key\":\"sk-leakleakleakleakleak\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":1,\"output_tokens\":2,\"total_tokens\":3}}}\n\n",
    ];
    let server = MockServer::start(vec![Reply::sse(&sse)]).await;
    let events: Vec<LlmEvent> = drain(
        adapter(&server, OpenAiApi::Responses)
            .stream(LlmRequest::user("m1", "oi"))
            .await
            .unwrap(),
    )
    .await
    .into_iter()
    .map(Result::unwrap)
    .collect();
    assert!(events.contains(&LlmEvent::TextDelta { text: "Oi".into() }));
    assert!(events.contains(&LlmEvent::ReasoningDelta {
        text: "pensando".into()
    }));
    let other = events
        .iter()
        .find_map(|e| {
            if let LlmEvent::Other { data, .. } = e {
                Some(data)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(other["x"], 1);
    assert!(
        other.get("api_key").is_none(),
        "extra não pode carregar segredos"
    );
    assert_eq!(
        events.last(),
        Some(&LlmEvent::Completed {
            finish_reason: FinishReason::Stop
        })
    );
}

#[tokio::test]
async fn responses_stream_function_call_arguments() {
    let sse = [
        "data: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"call_id\":\"c7\",\"name\":\"weather\"}}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"delta\":\"{\\\"city\\\":\"}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"delta\":\"\\\"Roma\\\"}\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{}}\n\n",
    ];
    let server = MockServer::start(vec![Reply::sse(&sse)]).await;
    let resp = adapter(&server, OpenAiApi::Responses)
        .stream(tool_request())
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    assert_eq!(
        resp.output,
        vec![ContentPart::ToolCall {
            id: "c7".into(),
            name: "weather".into(),
            arguments: json!({"city":"Roma"})
        }]
    );
    assert_eq!(resp.finish_reason, FinishReason::ToolCalls);
}

#[tokio::test]
async fn stream_truncated_and_midstream_errors_are_typed() {
    let server = MockServer::start(vec![Reply::sse(&[
        "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n",
    ])])
    .await;
    let items = drain(
        adapter(&server, OpenAiApi::ChatCompletions)
            .stream(LlmRequest::user("m1", "x"))
            .await
            .unwrap(),
    )
    .await;
    assert!(matches!(
        items.last(),
        Some(Err(ProviderError::Protocol(_)))
    ));

    let server = MockServer::start(vec![Reply::sse(&[
        "data: {\"type\":\"error\",\"code\":\"overloaded\",\"message\":\"tente depois\"}\n\n",
    ])])
    .await;
    let items = drain(
        adapter(&server, OpenAiApi::Responses)
            .stream(LlmRequest::user("m1", "x"))
            .await
            .unwrap(),
    )
    .await;
    assert!(matches!(
        items.last(),
        Some(Err(ProviderError::Provider { .. }))
    ));
}

#[tokio::test]
async fn http_errors_are_classified_with_retry_after_and_redaction() {
    let err_body = format!("{{\"error\":{{\"message\":\"chave inválida {KEY} Bearer {KEY}\"}}}}");
    let server = MockServer::start(vec![
        Reply::json(429, "{\"error\":{\"message\":\"slow down\"}}").header("retry-after", "7"),
        Reply::json(401, &err_body),
        Reply::json(400, "{\"error\":{\"message\":\"schema inválido\"}}"),
        Reply::json(503, "indisponível"),
        Reply::json(302, ""),
    ])
    .await;
    let a = adapter(&server, OpenAiApi::ChatCompletions);
    let req = || LlmRequest::user("m1", "x");

    let e = a.complete(req()).await.unwrap_err();
    assert!(e.is_retryable());
    assert_eq!(e.retry_after(), Some(std::time::Duration::from_secs(7)));
    assert!(matches!(e, ProviderError::RateLimited { status: 429, .. }));

    let e = a.complete(req()).await.unwrap_err();
    assert!(matches!(e, ProviderError::Auth { status: 401, .. }));
    let shown = format!("{e} | {e:?}");
    assert!(!shown.contains("0123456789abcdef"), "chave vazou: {shown}");

    let e = a.complete(req()).await.unwrap_err();
    assert!(matches!(e, ProviderError::BadRequest { status: 400, .. }) && !e.is_retryable());

    let e = a.complete(req()).await.unwrap_err();
    assert!(matches!(e, ProviderError::Server { status: 503, .. }) && e.is_retryable());

    let e = a.complete(req()).await.unwrap_err();
    assert!(
        matches!(e, ProviderError::Protocol(_)),
        "redirect não é seguido: {e:?}"
    );
}

#[tokio::test]
async fn adapter_debug_never_contains_the_key() {
    let server = MockServer::start(vec![Reply::json(200, "{}")]).await;
    let a = adapter(&server, OpenAiApi::Responses);
    let dbg = format!("{a:?}");
    assert!(!dbg.contains("0123456789abcdef") && !dbg.contains("kit-llm-test"));
}

#[tokio::test]
async fn dropping_the_stream_stops_the_task() {
    let sse: Vec<String> = (0..200)
        .map(|i| format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{i}\"}}}}]}}\n\n"))
        .collect();
    let refs: Vec<&str> = sse.iter().map(String::as_str).collect();
    let server = MockServer::start(vec![Reply::sse(&refs)]).await;
    let mut s = adapter(&server, OpenAiApi::ChatCompletions)
        .stream(LlmRequest::user("m1", "x"))
        .await
        .unwrap();
    assert!(s.next().await.is_some());
    drop(s); // não deve travar nem entrar em pânico
}
