//! Fixtures dedicadas aos presets `openrouter`, `nvidia_nim` e `xai` do `OpenAiWireAdapter`.
//!
//! Cada teste usa a configuração REAL do preset ([`OpenAiPreset::config`]: auth, headers) e só troca
//! a `base_url` para o servidor local. Os corpos imitam traços conhecidos de cada provedor (campo
//! `provider` e custo no OpenRouter, `reasoning_content` no NIM, itens `reasoning` no xAI Responses),
//! mas foram escritos à mão a partir da pesquisa do repo: **não** são gravações de chamadas reais nem
//! foram conferidos hoje contra a documentação desses três provedores.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{MockServer, Reply};
use kit_llm::{
    AuthScheme, Capabilities, CapabilityTable, ContentPart, EndpointPolicy, FinishReason,
    HttpConfig, LlmEvent, LlmProvider, LlmRequest, OpenAiApi, OpenAiPreset, OpenAiWireAdapter,
    OutputFormat, Secret, ToolDefinition,
};
use serde_json::{Value, json};

fn local(preset: OpenAiPreset, server: &MockServer, key: &str) -> HttpConfig {
    let mut cfg = preset.config(Secret::new(key));
    cfg.base_url = format!("{}/v1", server.base_url);
    cfg.policy = EndpointPolicy::loopback();
    cfg.request_timeout = std::time::Duration::from_secs(5);
    cfg.idle_timeout = std::time::Duration::from_secs(5);
    cfg
}

fn caps(preset: OpenAiPreset) -> CapabilityTable {
    CapabilityTable::new().declare(preset.provider_id(), "*", Capabilities::text_agent())
}

#[test]
fn preset_base_urls_ids_and_auth() {
    for (preset, id, url) in [
        (OpenAiPreset::OpenAi, "openai", "https://api.openai.com/v1"),
        (
            OpenAiPreset::OpenRouter,
            "openrouter",
            "https://openrouter.ai/api/v1",
        ),
        (
            OpenAiPreset::NvidiaNim,
            "nvidia-nim",
            "https://integrate.api.nvidia.com/v1",
        ),
        (OpenAiPreset::Xai, "xai", "https://api.x.ai/v1"),
    ] {
        let cfg = preset.config(Secret::new("k-123456789012"));
        assert_eq!(
            (preset.provider_id(), cfg.base_url.as_str()),
            (id, url),
            "{preset:?}"
        );
        assert_eq!(cfg.auth, AuthScheme::Bearer);
        // URL pública HTTPS passa na guarda sem opt-in nenhum
        assert!(kit_llm::validate_base_url(url, &EndpointPolicy::default()).is_ok());
        let a = OpenAiWireAdapter::from_preset(
            preset,
            Secret::new("k-123456789012"),
            OpenAiApi::ChatCompletions,
        )
        .unwrap();
        assert_eq!(a.id().as_str(), id);
    }
    assert!(
        OpenAiWireAdapter::openrouter(Secret::new("k"), OpenAiApi::Responses, vec![]).is_ok()
            && OpenAiWireAdapter::nvidia_nim(Secret::new("k")).is_ok()
            && OpenAiWireAdapter::xai(Secret::new("k"), OpenAiApi::Responses).is_ok()
    );
}

#[tokio::test]
async fn openrouter_chat_attribution_headers_routing_extra_and_effective_model() {
    const KEY: &str = "sk-or-v1-TEST0123456789abcdef";
    let body = json!({"id":"gen-1733","provider":"Anthropic","model":"anthropic/claude-test-20261001",
        "object":"chat.completion","created":1733,
        "choices":[{"index":0,"logprobs":null,"finish_reason":"stop","native_finish_reason":"end_turn",
                    "message":{"role":"assistant","content":"Olá do roteador","refusal":null,"reasoning":null}}],
        "usage":{"prompt_tokens":9,"completion_tokens":4,"total_tokens":13,"cost":0.00012,
                 "prompt_tokens_details":{"cached_tokens":0},"completion_tokens_details":{"reasoning_tokens":0}}})
    .to_string();
    let server = MockServer::start(vec![Reply::json(200, &body)]).await;
    let mut cfg = local(OpenAiPreset::OpenRouter, &server, KEY);
    cfg.extra_headers = vec![
        ("HTTP-Referer".into(), "https://chieko.example".into()),
        ("X-Title".into(), "Chieko".into()),
    ];
    let a = OpenAiWireAdapter::new("openrouter", OpenAiApi::ChatCompletions, &cfg)
        .unwrap()
        .with_capabilities(caps(OpenAiPreset::OpenRouter));
    let mut req = LlmRequest::user("anthropic/claude-test", "oi");
    req.extra.insert(
        "provider".into(),
        json!({"order":["anthropic"],"allow_fallbacks":false,"data_collection":"deny"}),
    );
    req.extra
        .insert("models".into(), json!(["openai/gpt-test"]));
    let resp = a.complete(req).await.unwrap();
    assert_eq!(resp.text(), "Olá do roteador");
    assert_eq!(
        resp.model.as_deref(),
        Some("anthropic/claude-test-20261001"),
        "modelo efetivo, não o pedido"
    );
    assert_eq!(resp.extra.get("provider"), Some(&json!("Anthropic")));
    assert_eq!(resp.usage.unwrap().total_tokens, Some(13));
    let rec = server.last();
    assert_eq!(rec.path, "/v1/chat/completions");
    assert_eq!(rec.headers["authorization"], format!("Bearer {KEY}"));
    assert_eq!(rec.headers["http-referer"], "https://chieko.example");
    assert_eq!(rec.headers["x-title"], "Chieko");
    let sent: Value = serde_json::from_str(&rec.body).unwrap();
    assert_eq!(sent["provider"]["data_collection"], "deny");
    assert_eq!(sent["models"], json!(["openai/gpt-test"]));
    assert_eq!(sent["model"], "anthropic/claude-test");
}

#[tokio::test]
async fn openrouter_stream_with_comment_keepalives_and_midstream_error() {
    // OpenRouter manda comentários SSE (`: OPENROUTER PROCESSING`) como keep-alive.
    let sse = [
        ": OPENROUTER PROCESSING\n\n",
        "data: {\"id\":\"gen-2\",\"model\":\"x/y\",\"provider\":\"X\",\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"par\"}}]}\n\n",
        ": OPENROUTER PROCESSING\n\n",
        "data: {\"id\":\"gen-2\",\"choices\":[{\"delta\":{\"content\":\"cial\"},\"finish_reason\":\"error\"}],\"error\":{\"code\":502,\"message\":\"upstream caiu\"}}\n\n",
    ];
    let server = MockServer::start(vec![Reply::sse(&sse)]).await;
    let a = OpenAiWireAdapter::new(
        "openrouter",
        OpenAiApi::ChatCompletions,
        &local(OpenAiPreset::OpenRouter, &server, "sk-or-v1-x"),
    )
    .unwrap();
    let mut s = a.stream(LlmRequest::user("x/y", "oi")).await.unwrap();
    let mut items = Vec::new();
    while let Some(i) = s.next().await {
        items.push(i);
    }
    assert!(items[0].is_ok() && items[1].is_ok(), "{items:?}");
    assert!(
        matches!(items.last(), Some(Err(kit_llm::ProviderError::Provider { code: Some(c), .. })) if c == "502"),
        "{items:?}"
    );
}

#[tokio::test]
async fn nvidia_nim_chat_stream_reasoning_content_tool_call_without_stream_usage() {
    const KEY: &str = "nvapi-TEST0123456789abcdefghij";
    let sse = [
        "data: {\"id\":\"chatcmpl-nim\",\"object\":\"chat.completion.chunk\",\"model\":\"meta/llama-test\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":null,\"reasoning_content\":\"analisando\"},\"logprobs\":null,\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl-nim\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"chatcmpl-tool-abc\",\"type\":\"function\",\"function\":{\"name\":\"weather\",\"arguments\":\"{\\\"city\\\": \\\"Lima\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl-nim\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\",\"stop_reason\":128008}]}\n\n",
        "data: [DONE]\n\n",
    ];
    let server = MockServer::start(vec![Reply::sse(&sse)]).await;
    let a = OpenAiWireAdapter::new(
        "nvidia-nim",
        OpenAiApi::ChatCompletions,
        &local(OpenAiPreset::NvidiaNim, &server, KEY),
    )
    .unwrap()
    .with_capabilities(caps(OpenAiPreset::NvidiaNim))
    // NIM/vLLM antigos rejeitam `stream_options`: o preset permite desligar
    .with_stream_usage(false);
    let mut req = LlmRequest::user("meta/llama-test", "clima em Lima?");
    req.tools.push(ToolDefinition {
        name: "weather".into(),
        description: "clima".into(),
        input_schema: json!({"type":"object","properties":{"city":{"type":"string"}}}),
    });
    let mut s = a.stream(req).await.unwrap();
    let mut events = Vec::new();
    while let Some(e) = s.next().await {
        events.push(e.unwrap());
    }
    assert!(events.contains(&LlmEvent::ReasoningDelta {
        text: "analisando".into()
    }));
    let mut b = kit_llm::ResponseBuilder::new();
    for e in events {
        b.push(e);
    }
    let resp = b.finish().unwrap();
    assert_eq!(resp.finish_reason, FinishReason::ToolCalls);
    assert_eq!(
        resp.output,
        vec![ContentPart::ToolCall {
            id: "chatcmpl-tool-abc".into(),
            name: "weather".into(),
            arguments: json!({"city":"Lima"})
        }]
    );
    let rec = server.last();
    assert_eq!(rec.headers["authorization"], format!("Bearer {KEY}"));
    let sent: Value = serde_json::from_str(&rec.body).unwrap();
    assert!(sent.get("stream_options").is_none());
    assert_eq!(sent["tools"][0]["type"], "function");
}

#[tokio::test]
async fn nvidia_nim_400_for_unsupported_parameter_is_bad_request() {
    let server = MockServer::start(vec![Reply::json(
        400,
        "{\"object\":\"error\",\"message\":\"stream_options is not supported\",\"type\":\"BadRequestError\",\"code\":400}",
    )])
    .await;
    let a = OpenAiWireAdapter::new(
        "nvidia-nim",
        OpenAiApi::ChatCompletions,
        &local(OpenAiPreset::NvidiaNim, &server, "nvapi-x"),
    )
    .unwrap();
    let Err(e) = a.stream(LlmRequest::user("m", "x")).await else {
        panic!("400 deveria falhar antes de abrir o stream");
    };
    assert!(
        matches!(&e, kit_llm::ProviderError::BadRequest { status: 400, message } if message.contains("stream_options")),
        "{e:?}"
    );
}

#[tokio::test]
async fn xai_responses_reasoning_item_structured_output_and_usage() {
    const KEY: &str = "xai-TEST0123456789abcdefghijkl";
    let body = json!({"id":"resp_x1","object":"response","created_at":1733,"model":"grok-test","status":"completed",
        "output":[
            {"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"pensando"}],"status":"completed"},
            {"type":"message","id":"msg_1","role":"assistant","status":"completed",
             "content":[{"type":"output_text","text":"{\"ok\":true}","annotations":[],"logprobs":[]}]}],
        "usage":{"input_tokens":21,"input_tokens_details":{"cached_tokens":16},"output_tokens":9,
                 "output_tokens_details":{"reasoning_tokens":5},"total_tokens":30,"num_sources_used":0},
        "reasoning":{"effort":"low","summary":"detailed"},"store":true})
    .to_string();
    let server = MockServer::start(vec![Reply::json(200, &body)]).await;
    let a = OpenAiWireAdapter::new(
        "xai",
        OpenAiApi::Responses,
        &local(OpenAiPreset::Xai, &server, KEY),
    )
    .unwrap()
    .with_capabilities(caps(OpenAiPreset::Xai));
    let mut req = LlmRequest::user("grok-test", "responda JSON");
    req.output_format = OutputFormat::JsonSchema {
        name: "ok".into(),
        schema: json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
        strict: true,
    };
    let resp = a.complete(req).await.unwrap();
    assert_eq!(resp.text(), "{\"ok\":true}");
    assert_eq!(resp.finish_reason, FinishReason::Stop);
    let u = resp.usage.unwrap();
    assert_eq!(
        (u.cached_input_tokens, u.reasoning_tokens, u.total_tokens),
        (Some(16), Some(5), Some(30))
    );
    assert_eq!(resp.extra.get("store"), Some(&json!(true)));
    let rec = server.last();
    assert_eq!(rec.path, "/v1/responses");
    assert_eq!(rec.headers["authorization"], format!("Bearer {KEY}"));
    let sent: Value = serde_json::from_str(&rec.body).unwrap();
    assert_eq!(sent["text"]["format"]["type"], "json_schema");
    assert_eq!(sent["text"]["format"]["strict"], true);
    assert!(!format!("{a:?}").contains("TEST0123456789"));
}

#[tokio::test]
async fn xai_responses_stream_text_and_completed() {
    let sse = [
        "event: response.created\ndata: {\"type\":\"response.created\",\"sequence_number\":0,\"response\":{\"id\":\"resp_x2\",\"model\":\"grok-test\",\"status\":\"in_progress\"}}\n\n",
        "event: response.reasoning_summary_text.delta\ndata: {\"type\":\"response.reasoning_summary_text.delta\",\"sequence_number\":1,\"delta\":\"hm\"}\n\n",
        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"sequence_number\":2,\"output_index\":1,\"content_index\":0,\"delta\":\"Oi\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"sequence_number\":3,\"response\":{\"id\":\"resp_x2\",\"status\":\"completed\",\"usage\":{\"input_tokens\":3,\"output_tokens\":1,\"total_tokens\":4}}}\n\n",
    ];
    let server = MockServer::start(vec![Reply::sse(&sse)]).await;
    let resp = OpenAiWireAdapter::new(
        "xai",
        OpenAiApi::Responses,
        &local(OpenAiPreset::Xai, &server, "xai-x"),
    )
    .unwrap()
    .stream(LlmRequest::user("grok-test", "oi"))
    .await
    .unwrap()
    .collect()
    .await
    .unwrap();
    assert_eq!(resp.text(), "Oi");
    assert_eq!(resp.id.as_deref(), Some("resp_x2"));
    assert_eq!(resp.usage.unwrap().total_tokens, Some(4));
}
