//! Timeouts, limite de corpo e guarda SSRF exercitados pela API pública, contra servidor local.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use common::{MockServer, Reply};
use kit_llm::{
    AnthropicAdapter, AuthScheme, EndpointPolicy, GeminiAdapter, GeminiApi, HttpConfig, LlmEvent,
    LlmProvider, LlmRequest, OpenAiApi, OpenAiWireAdapter, ProviderError,
};

fn cfg(server: &MockServer) -> HttpConfig {
    let mut c = HttpConfig::new(format!("{}/v1", server.base_url), None, AuthScheme::None);
    c.policy = EndpointPolicy::loopback();
    c
}

fn chat(c: &HttpConfig) -> OpenAiWireAdapter {
    OpenAiWireAdapter::new("local", OpenAiApi::ChatCompletions, c).unwrap()
}

#[tokio::test]
async fn request_timeout_before_first_byte() {
    let server = MockServer::start(vec![
        Reply::json(200, "{\"choices\":[]}").delayed(Duration::from_secs(3)),
    ])
    .await;
    let mut c = cfg(&server);
    c.request_timeout = Duration::from_millis(200);
    let started = Instant::now();
    let e = chat(&c)
        .complete(LlmRequest::user("m", "x"))
        .await
        .unwrap_err();
    assert!(matches!(e, ProviderError::Timeout(_)), "{e:?}");
    assert!(e.is_retryable());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "não esperou o servidor"
    );
}

#[tokio::test]
async fn idle_stream_timeout_is_typed_error_after_partial_output() {
    let mut reply = Reply::sse(&[
        "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"b\"}}]}\n\n",
    ]);
    reply.pause = Duration::from_secs(2); // silêncio maior que o idle_timeout
    let server = MockServer::start(vec![reply]).await;
    let mut c = cfg(&server);
    c.idle_timeout = Duration::from_millis(200);
    let mut s = chat(&c).stream(LlmRequest::user("m", "x")).await.unwrap();
    let mut items = Vec::new();
    while let Some(i) = s.next().await {
        items.push(i);
    }
    assert!(
        items
            .iter()
            .any(|i| matches!(i, Ok(LlmEvent::TextDelta { text }) if text == "a"))
    );
    assert!(
        matches!(items.last(), Some(Err(ProviderError::Timeout(_)))),
        "{items:?}"
    );
}

#[tokio::test]
async fn body_over_limit_declared_by_content_length() {
    let big = format!(
        "{{\"choices\":[{{\"message\":{{\"content\":\"{}\"}}}}]}}",
        "x".repeat(4096)
    );
    let server = MockServer::start(vec![Reply::json(200, &big)]).await;
    let mut c = cfg(&server);
    c.max_body_bytes = 1024;
    let e = chat(&c)
        .complete(LlmRequest::user("m", "x"))
        .await
        .unwrap_err();
    assert!(
        matches!(&e, ProviderError::Protocol(m) if m.contains("excede")),
        "{e:?}"
    );
}

#[tokio::test]
async fn body_over_limit_without_content_length_is_cut_while_streaming() {
    // `pause > 0` faz o mock omitir `content-length`: só a contagem durante a leitura protege.
    let chunk = "y".repeat(600);
    let parts = [
        "{\"choices\":[{\"message\":{\"content\":\"",
        &chunk,
        &chunk,
        "\"}}]}",
    ];
    let mut reply = Reply::sse(&parts);
    reply.headers = vec![("content-type".into(), "application/json".into())];
    reply.pause = Duration::from_millis(1);
    let server = MockServer::start(vec![reply]).await;
    let mut c = cfg(&server);
    c.max_body_bytes = 1024;
    let e = chat(&c)
        .complete(LlmRequest::user("m", "x"))
        .await
        .unwrap_err();
    assert!(
        matches!(&e, ProviderError::Protocol(m) if m.contains("excede")),
        "{e:?}"
    );

    // o mesmo corpo, com limite folgado, é aceito (prova que o teste não passa por acaso)
    let mut reply = Reply::sse(&parts);
    reply.headers = vec![("content-type".into(), "application/json".into())];
    reply.pause = Duration::from_millis(1);
    let server = MockServer::start(vec![reply]).await;
    let mut c = cfg(&server);
    c.max_body_bytes = 4096;
    let r = chat(&c).complete(LlmRequest::user("m", "x")).await.unwrap();
    assert_eq!(r.text().len(), 1200);
}

#[tokio::test]
async fn every_adapter_refuses_loopback_without_opt_in_and_private_literals_always() {
    let server = MockServer::start(vec![Reply::json(200, "{}")]).await;
    let closed = HttpConfig::new(format!("{}/v1", server.base_url), None, AuthScheme::None);
    assert!(matches!(
        OpenAiWireAdapter::new("x", OpenAiApi::Responses, &closed),
        Err(ProviderError::Blocked(_))
    ));
    assert!(matches!(
        GeminiAdapter::new("x", GeminiApi::Interactions, &closed),
        Err(ProviderError::Blocked(_))
    ));
    assert!(matches!(
        AnthropicAdapter::new("x", &closed),
        Err(ProviderError::Blocked(_))
    ));
    for url in [
        "http://10.0.0.8:8000/v1",
        "https://192.168.0.2/v1",
        "http://169.254.169.254/latest",
        "https://[fd00::2]/v1",
    ] {
        let mut c = HttpConfig::new(url, None, AuthScheme::None);
        c.policy = EndpointPolicy {
            allow_http_hosts: vec!["10.0.0.8".into(), "169.254.169.254".into()],
            ..EndpointPolicy::loopback()
        };
        assert!(
            matches!(
                OpenAiWireAdapter::new("x", OpenAiApi::ChatCompletions, &c),
                Err(ProviderError::Blocked(_))
            ),
            "{url}"
        );
    }
    assert_eq!(server.count(), 0);
}
