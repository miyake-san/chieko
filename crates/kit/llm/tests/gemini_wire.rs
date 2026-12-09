//! Wire fixtures do `GeminiAdapter` contra um servidor local.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{MockServer, Reply};
use kit_llm::{
    AuthScheme, Capabilities, CapabilityTable, ContentPart, FinishReason, GeminiAdapter, GeminiApi,
    HttpConfig, LlmEvent, LlmProvider, LlmRequest, ProviderError, Secret, ToolDefinition,
};
use serde_json::{Value, json};

const KEY: &str = "AIzaSyTEST0123456789abcdefghijk";

fn adapter(server: &MockServer, api: GeminiApi) -> GeminiAdapter {
    let mut cfg = HttpConfig::new(
        format!("{}/v1beta", server.base_url),
        Some(Secret::new(KEY)),
        AuthScheme::Header("x-goog-api-key".into()),
    );
    cfg.request_timeout = std::time::Duration::from_secs(5);
    cfg.idle_timeout = std::time::Duration::from_secs(5);
    GeminiAdapter::new("gemini", api, &cfg)
        .unwrap()
        .with_capabilities(CapabilityTable::new().declare(
            "gemini",
            "*",
            Capabilities::text_agent(),
        ))
}

fn tool_request() -> LlmRequest {
    let mut r = LlmRequest::user("gemini-test", "clima?");
    r.tools.push(ToolDefinition {
        name: "weather".into(),
        description: "".into(),
        input_schema: json!({"type":"object"}),
    });
    r
}

#[tokio::test]
async fn generate_content_complete_uses_header_key_not_url() {
    let body = json!({"candidates":[{"content":{"parts":[{"text":"pensei","thought":true},{"text":"Olá!"}]},"finishReason":"STOP"}],
        "usageMetadata":{"promptTokenCount":4,"candidatesTokenCount":2,"totalTokenCount":6,"thoughtsTokenCount":1},
        "modelVersion":"gemini-test-001","responseId":"r1"})
    .to_string();
    let server = MockServer::start(vec![Reply::json(200, &body)]).await;
    let resp = adapter(&server, GeminiApi::GenerateContent)
        .complete(LlmRequest::user("gemini-test", "oi"))
        .await
        .unwrap();
    assert_eq!(resp.text(), "Olá!");
    assert_eq!(resp.model.as_deref(), Some("gemini-test-001"));
    assert_eq!(resp.usage.unwrap().reasoning_tokens, Some(1));
    let rec = server.last();
    assert_eq!(rec.path, "/v1beta/models/gemini-test:generateContent");
    assert_eq!(rec.headers["x-goog-api-key"], KEY);
    assert!(!rec.path.contains("AIza") && !rec.path.contains("key="));
    let sent: Value = serde_json::from_str(&rec.body).unwrap();
    assert_eq!(
        sent["contents"][0],
        json!({"role":"user","parts":[{"text":"oi"}]})
    );
}

#[tokio::test]
async fn generate_content_stream_function_call_and_usage() {
    let sse = [
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Vou \"}]}}],\"responseId\":\"r1\",\"modelVersion\":\"g\"}\r\n\r\n",
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"name\":\"weather\",\"args\":{\"city\":\"Lima\"}}}]},\"finishReason\":\"STOP\"}],",
        "\"usageMetadata\":{\"promptTokenCount\":3,\"candidatesTokenCount\":1,\"totalTokenCount\":4}}\r\n\r\n",
    ];
    let server = MockServer::start(vec![Reply::sse(&sse)]).await;
    let resp = adapter(&server, GeminiApi::GenerateContent)
        .stream(tool_request())
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    assert_eq!(resp.text(), "Vou ");
    assert_eq!(resp.finish_reason, FinishReason::ToolCalls);
    assert_eq!(
        resp.output[1],
        ContentPart::ToolCall {
            id: "call_0".into(),
            name: "weather".into(),
            arguments: json!({"city":"Lima"})
        }
    );
    assert_eq!(resp.usage.unwrap().total_tokens, Some(4));
    assert_eq!(
        server.last().path,
        "/v1beta/models/gemini-test:streamGenerateContent?alt=sse"
    );
}

#[tokio::test]
async fn interactions_complete_function_call_step() {
    let body = json!({"id":"int_1","status":"requires_action","model":"gemini-test","created":"x",
        "steps":[{"type":"thought"},{"type":"model_output","content":[{"type":"text","text":"checando"}]},
                 {"type":"function_call","id":"fc1","name":"weather","arguments":{"city":"Oslo"}}],
        "usage":{"total_input_tokens":8,"total_output_tokens":3,"total_tokens":11}})
    .to_string();
    let server = MockServer::start(vec![Reply::json(200, &body)]).await;
    let resp = adapter(&server, GeminiApi::Interactions)
        .complete(tool_request())
        .await
        .unwrap();
    assert_eq!(resp.finish_reason, FinishReason::ToolCalls);
    assert_eq!(resp.text(), "checando");
    assert_eq!(
        resp.output[1],
        ContentPart::ToolCall {
            id: "fc1".into(),
            name: "weather".into(),
            arguments: json!({"city":"Oslo"})
        }
    );
    let rec = server.last();
    assert_eq!(rec.path, "/v1beta/interactions");
    assert_eq!(rec.headers["x-goog-api-key"], KEY);
    let sent: Value = serde_json::from_str(&rec.body).unwrap();
    assert_eq!(sent["input"], "clima?");
    assert_eq!(sent["tools"][0]["type"], "function");
}

#[tokio::test]
async fn interactions_stream_text_args_status_and_done() {
    // o nome em `event:` é irrelevante (aqui propositalmente trocado); vale `data.type`
    let sse = [
        "event: x\ndata: {\"type\":\"interaction.created\",\"interaction\":{\"id\":\"i1\",\"model\":\"g\"}}\n\n",
        "data: {\"type\":\"step.start\",\"index\":0,\"step\":{\"type\":\"model_output\"}}\n\n",
        "data: {\"type\":\"step.delta\",\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"Olá\"}}\n\n",
        "data: {\"type\":\"step.delta\",\"index\":0,\"delta\":{\"type\":\"thought_summary\",\"text\":\"hmm\"}}\n\n",
        "data: {\"type\":\"step.stop\",\"index\":0}\n\n",
        "data: {\"type\":\"step.start\",\"index\":1,\"step\":{\"type\":\"function_call\",\"id\":\"fc1\",\"name\":\"weather\"}}\n\n",
        "data: {\"type\":\"step.delta\",\"index\":1,\"delta\":{\"arguments_delta\":\"{\\\"city\\\":\"}}\n\n",
        "data: {\"type\":\"step.delta\",\"index\":1,\"delta\":{\"arguments_delta\":\"\\\"Oslo\\\"}\"}}\n\n",
        "data: {\"type\":\"step.stop\",\"index\":1}\n\n",
        "data: {\"type\":\"interaction.status_update\",\"status\":\"in_progress\"}\n\n",
        "data: {\"type\":\"interaction.completed\",\"interaction\":{\"status\":\"requires_action\",\"usage\":{\"total_input_tokens\":2,\"total_output_tokens\":5,\"total_tokens\":7}}}\n\n",
        "data: [DONE]\n\n",
    ];
    let server = MockServer::start(vec![Reply::sse(&sse)]).await;
    let mut stream = adapter(&server, GeminiApi::Interactions)
        .stream(tool_request())
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Some(item) = stream.next().await {
        events.push(item.unwrap());
    }
    assert!(events.contains(&LlmEvent::ReasoningDelta { text: "hmm".into() }));
    assert!(events.iter().any(
        |e| matches!(e, LlmEvent::Other { name: Some(n), .. } if n == "interaction.status_update")
    ));
    assert_eq!(
        events.last(),
        Some(&LlmEvent::Completed {
            finish_reason: FinishReason::ToolCalls
        })
    );
    let sent: Value = serde_json::from_str(&server.last().body).unwrap();
    assert_eq!(sent["stream"], true);

    let server = MockServer::start(vec![Reply::sse(&sse)]).await;
    let resp = adapter(&server, GeminiApi::Interactions)
        .stream(tool_request())
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    assert_eq!(resp.text(), "Olá");
    assert_eq!(
        resp.output[1],
        ContentPart::ToolCall {
            id: "fc1".into(),
            name: "weather".into(),
            arguments: json!({"city":"Oslo"})
        }
    );
    assert_eq!(resp.usage.unwrap().total_tokens, Some(7));
}

#[tokio::test]
async fn interactions_stream_without_completion_is_an_error() {
    let server = MockServer::start(vec![Reply::sse(&["data: {\"type\":\"step.delta\",\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"a\"}}\n\ndata: [DONE]\n\n"])]).await;
    let r = adapter(&server, GeminiApi::Interactions)
        .stream(LlmRequest::user("g", "x"))
        .await
        .unwrap()
        .collect()
        .await;
    assert!(matches!(r, Err(ProviderError::Protocol(_))));
}

#[tokio::test]
async fn errors_rate_limit_auth_and_key_redaction() {
    let leaky = format!(
        "{{\"error\":{{\"message\":\"API key not valid: {KEY}\",\"status\":\"INVALID_ARGUMENT\"}}}}"
    );
    let server = MockServer::start(vec![
        Reply::json(
            429,
            "{\"error\":{\"message\":\"quota\",\"status\":\"RESOURCE_EXHAUSTED\"}}",
        )
        .header("Retry-After", "3"),
        Reply::json(403, &leaky),
        Reply::json(
            200,
            "{\"candidates\":[],\"promptFeedback\":{\"blockReason\":\"SAFETY\"}}",
        ),
    ])
    .await;
    let a = adapter(&server, GeminiApi::GenerateContent);
    let req = || LlmRequest::user("gemini-test", "x");
    let e = a.complete(req()).await.unwrap_err();
    assert_eq!(e.retry_after(), Some(std::time::Duration::from_secs(3)));
    let e = a.complete(req()).await.unwrap_err();
    assert!(matches!(e, ProviderError::Auth { status: 403, .. }));
    assert!(!format!("{e} {e:?}").contains("TEST0123456789"));
    let r = a.complete(req()).await.unwrap();
    assert_eq!(r.finish_reason, FinishReason::ContentFilter);
    assert!(!format!("{a:?}").contains("TEST0123456789"));
}

#[tokio::test]
async fn invalid_model_name_never_reaches_the_network() {
    let server = MockServer::start(vec![Reply::json(200, "{}")]).await;
    let e = adapter(&server, GeminiApi::GenerateContent)
        .complete(LlmRequest::user("x/../admin", "oi"))
        .await
        .unwrap_err();
    assert!(matches!(e, ProviderError::Config(_)));
    assert_eq!(server.count(), 0);
}
