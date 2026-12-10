#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Probes reais (opt-in, `#[ignore]`) contra Gemini, OpenRouter e NVIDIA NIM usando chaves do
//! ambiente (`GEMINI_API_KEY`, `OPENROUTER_API_KEY`, `NVIDIA_API_KEY`). Nunca imprime segredos.

use std::time::Duration;

use kit_llm::{
    Capabilities, CapabilityTable, ContentPart, GeminiAdapter, GeminiApi, LlmEvent, LlmProvider,
    LlmRequest, Message, OpenAiApi, OpenAiWireAdapter, Role, Secret, Support, ToolChoice,
    ToolDefinition, redact_text,
};
use serde_json::{Value, json};

fn env_secret(name: &str) -> Option<(Secret, String)> {
    let raw = std::env::var(name).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some((Secret::new(trimmed.to_owned()), trimmed.to_owned()))
}

fn plain_http() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap()
}

fn redacted(s: &str, raw_key: &str) -> String {
    redact_text(s, &[raw_key])
}

async fn json_body(resp: reqwest::Response) -> (reqwest::StatusCode, Value) {
    let status = resp.status();
    let bytes = resp.bytes().await.unwrap();
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, body)
}

fn caps_with_tools() -> Capabilities {
    Capabilities {
        text_input: Support::Supported,
        text_output: Support::Supported,
        stream_text: Support::Supported,
        tool_calling: Support::Supported,
        stream_tool_args: Support::Supported,
        json_mode: Support::Supported,
        json_schema_strict: Support::Supported,
        ..Capabilities::unknown()
    }
}

fn echo_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_status".to_owned(),
        description: "Return health status for a named component.".to_owned(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "component": { "type": "string" }
            },
            "required": ["component"],
            "additionalProperties": false
        }),
    }
}

#[tokio::test]
#[ignore = "requer chaves reais no ambiente e acesso à rede"]
async fn probe_gemini_live() {
    let Some((secret, raw_key)) = env_secret("GEMINI_API_KEY") else {
        println!("[gemini] GEMINI_API_KEY ausente — pulando");
        return;
    };

    // 1. Verificar GET /v1beta/models usando header x-goog-api-key (ADR-016 questão em aberto)
    let client = plain_http();
    let list_resp = client
        .get("https://generativelanguage.googleapis.com/v1beta/models?pageSize=100")
        .header("x-goog-api-key", &raw_key)
        .send()
        .await
        .unwrap();
    let (list_status, list_body) = json_body(list_resp).await;
    assert!(
        list_status.is_success(),
        "GET /v1beta/models com x-goog-api-key falhou ({list_status}): {}",
        redacted(&list_body.to_string(), &raw_key)
    );
    let models = list_body["models"].as_array().expect("campo models[]");
    println!(
        "[gemini] GET /v1beta/models com x-goog-api-key: status={list_status}, page_count={}, has_nextPageToken={}",
        models.len(),
        list_body.get("nextPageToken").is_some()
    );
    if let Some(first) = models.first()
        && let Some(obj) = first.as_object()
    {
        let keys: Vec<&String> = obj.keys().collect();
        println!("[gemini] campos do 1o modelo: {keys:?}");
    }

    let mut candidates: Vec<String> = models
        .iter()
        .filter(|m| {
            m["supportedGenerationMethods"]
                .as_array()
                .is_some_and(|arr| arr.iter().any(|v| v == "generateContent"))
        })
        .filter_map(|m| m["name"].as_str())
        .map(|n| n.strip_prefix("models/").unwrap_or(n).to_owned())
        .filter(|n| {
            n.contains("flash")
                && !n.contains("thinking")
                && !n.contains("tts")
                && !n.contains("image")
                && !n.contains("audio")
                && !n.contains("live")
        })
        .collect();
    candidates.sort_by_key(|n| match n.as_str() {
        "gemini-3.5-flash-lite" => 0,
        "gemini-3.5-flash" => 1,
        "gemini-2.5-flash-lite" => 2,
        "gemini-2.5-flash" => 3,
        _ if !n.contains("latest") && !n.contains("preview") && !n.contains("exp") => 4,
        _ if !n.contains("latest") => 5,
        _ => 6,
    });
    assert!(
        !candidates.is_empty(),
        "nenhum modelo gemini flash encontrado"
    );
    println!(
        "[gemini] candidatos ordenados (top 5): {:?}",
        &candidates[..candidates.len().min(5)]
    );

    // 2. GenerateContent complete + stream (com fallback caso algum modelo retorne 503)
    let mut chosen_model = None;
    let mut gc_res_ok = None;
    for cand in &candidates {
        let table = CapabilityTable::new().declare("gemini", cand.as_str(), caps_with_tools());
        let gc = GeminiAdapter::google(secret.clone(), GeminiApi::GenerateContent)
            .unwrap()
            .with_capabilities(table);
        let mut req = LlmRequest::user(cand.as_str(), "Reply with exactly: OK");
        req.max_output_tokens = Some(16);
        req.temperature = Some(0.0);
        match gc.complete(req).await {
            Ok(res) => {
                chosen_model = Some(cand.clone());
                gc_res_ok = Some(res);
                break;
            }
            Err(err) => {
                println!(
                    "[gemini] candidato {cand} falhou em GenerateContent ({}); tentando próximo...",
                    redacted(&err.to_string(), &raw_key)
                );
            }
        }
    }
    let chosen_model = chosen_model.expect("algum modelo gemini flash disponível sem 503");
    let gc_res = gc_res_ok.expect("resultado GenerateContent");
    println!("[gemini] modelo escolhido para testes: {chosen_model}");

    let table = CapabilityTable::new().declare("gemini", chosen_model.as_str(), caps_with_tools());
    let gc = GeminiAdapter::google(secret.clone(), GeminiApi::GenerateContent)
        .unwrap()
        .with_capabilities(table.clone());
    println!(
        "[gemini/generateContent] complete: finish={:?}, usage={:?}, text={:?}",
        gc_res.finish_reason,
        gc_res.usage,
        gc_res.text()
    );

    let mut gc_stream_req = LlmRequest::user(chosen_model.as_str(), "Say: hi");
    gc_stream_req.max_output_tokens = Some(16);
    let mut stream = gc
        .stream(gc_stream_req)
        .await
        .expect("GenerateContent stream");
    let mut gc_events = Vec::new();
    while let Some(ev) = stream.next().await {
        let ev = ev.expect("stream event");
        gc_events.push(event_kind(&ev));
    }
    println!("[gemini/generateContent] stream events: {gc_events:?}");

    // 3. Interactions API: complete + stream + multi-turn Step[] com user_input & function_result
    let inter = GeminiAdapter::google(secret, GeminiApi::Interactions)
        .unwrap()
        .with_capabilities(table);

    let mut int_req = LlmRequest::user(chosen_model.as_str(), "Reply with exactly one word: PONG");
    int_req.max_output_tokens = Some(128);
    int_req.temperature = Some(0.0);
    match inter.complete(int_req).await {
        Ok(res) => println!(
            "[gemini/interactions] complete OK (incl. temperature=0.0): finish={:?}, usage={:?}, extra_keys={:?}, text={:?}",
            res.finish_reason,
            res.usage,
            res.extra.keys().collect::<Vec<_>>(),
            res.text()
        ),
        Err(err) => println!(
            "[gemini/interactions] complete FALHOU: {}",
            redacted(&err.to_string(), &raw_key)
        ),
    }

    let mut int_stream_req = LlmRequest::user(chosen_model.as_str(), "Reply with: hello");
    int_stream_req.max_output_tokens = Some(128);
    match inter.stream(int_stream_req).await {
        Ok(mut s) => {
            let mut evs = Vec::new();
            while let Some(ev) = s.next().await {
                match ev {
                    Ok(e) => evs.push(event_kind(&e)),
                    Err(e) => {
                        println!(
                            "[gemini/interactions] erro no stream: {}",
                            redacted(&e.to_string(), &raw_key)
                        );
                        break;
                    }
                }
            }
            println!("[gemini/interactions] stream events: {evs:?}");
        }
        Err(err) => println!(
            "[gemini/interactions] stream FALHOU: {}",
            redacted(&err.to_string(), &raw_key)
        ),
    }

    // Multi-turn Step[] test (`user_input` + `function_call` + `function_result`)
    let mut tool_req = LlmRequest {
        model: chosen_model.clone().into(),
        messages: vec![
            Message::text(Role::User, "Check component store status using get_status."),
            Message {
                role: Role::Assistant,
                content: vec![ContentPart::ToolCall {
                    id: "call_1".to_owned(),
                    name: "get_status".to_owned(),
                    arguments: json!({ "component": "store" }),
                }],
                name: None,
            },
            Message {
                role: Role::Tool,
                content: vec![ContentPart::ToolResult {
                    id: "call_1".to_owned(),
                    name: Some("get_status".to_owned()),
                    content: "healthy".to_owned(),
                    is_error: false,
                }],
                name: None,
            },
        ],
        tools: vec![echo_tool()],
        tool_choice: Some(ToolChoice::Auto),
        output_format: kit_llm::OutputFormat::Text,
        temperature: None,
        top_p: None,
        max_output_tokens: Some(64),
        stream: false,
        metadata: Default::default(),
        extra: Default::default(),
    };
    tool_req.temperature = Some(0.1);
    match inter.complete(tool_req).await {
        Ok(res) => println!(
            "[gemini/interactions] multi-turn Step[] + user_input + function_result OK: finish={:?}, text={:?}",
            res.finish_reason,
            res.text()
        ),
        Err(err) => println!(
            "[gemini/interactions] multi-turn Step[] FALHOU: {}",
            redacted(&err.to_string(), &raw_key)
        ),
    }
}

#[tokio::test]
#[ignore = "requer chaves reais no ambiente e acesso à rede"]
async fn probe_openrouter_live() {
    let Some((secret, raw_key)) = env_secret("OPENROUTER_API_KEY") else {
        println!("[openrouter] OPENROUTER_API_KEY ausente — pulando");
        return;
    };

    let client = plain_http();
    let list_resp = client
        .get("https://openrouter.ai/api/v1/models")
        .bearer_auth(&raw_key)
        .send()
        .await
        .unwrap();
    let (status, body) = json_body(list_resp).await;
    assert!(
        status.is_success(),
        "GET /api/v1/models falhou ({status}): {}",
        redacted(&body.to_string(), &raw_key)
    );
    let data = body["data"].as_array().expect("data[]");
    println!(
        "[openrouter] GET /api/v1/models: status={status}, count={}",
        data.len()
    );
    if let Some(sample) = data.iter().find(|m| {
        m["id"]
            .as_str()
            .is_some_and(|id| id == "openai/gpt-4o-mini" || id.ends_with(":free"))
    }) {
        println!(
            "[openrouter] amostra: id={}, context_length={}, pricing={}, top_provider={}",
            sample["id"], sample["context_length"], sample["pricing"], sample["top_provider"]
        );
    }

    let free_model = data
        .iter()
        .filter(|m| {
            m["architecture"]["output_modalities"]
                .as_array()
                .is_none_or(|a| a.iter().any(|v| v == "text"))
        })
        .filter_map(|m| m["id"].as_str())
        .find(|id| id.ends_with(":free") && !id.contains("router"))
        .map(str::to_owned);

    let Some(model) = free_model else {
        println!("[openrouter] nenhum modelo :free encontrado na listagem — pulando chat");
        return;
    };
    println!("[openrouter] modelo :free escolhido: {model}");

    let table = CapabilityTable::new().declare("openrouter", model.as_str(), caps_with_tools());
    let adapter = OpenAiWireAdapter::openrouter(secret, OpenAiApi::ChatCompletions, Vec::new())
        .unwrap()
        .with_capabilities(table);

    let mut req = LlmRequest::user(model.as_str(), "Reply with one word: OK");
    req.max_output_tokens = Some(32);
    match adapter.complete(req).await {
        Ok(res) => println!(
            "[openrouter/chat] complete OK: model={:?}, finish={:?}, usage={:?}, extra_keys={:?}, text={:?}",
            res.model,
            res.finish_reason,
            res.usage,
            res.extra.keys().collect::<Vec<_>>(),
            res.text()
        ),
        Err(err) => println!(
            "[openrouter/chat] complete FALHOU: {}",
            redacted(&err.to_string(), &raw_key)
        ),
    }

    let mut sreq = LlmRequest::user(model.as_str(), "Reply with one word: HI");
    sreq.max_output_tokens = Some(32);
    match adapter.stream(sreq).await {
        Ok(mut s) => {
            let mut evs = Vec::new();
            while let Some(ev) = s.next().await {
                match ev {
                    Ok(e) => evs.push(event_kind(&e)),
                    Err(e) => {
                        println!(
                            "[openrouter/chat] stream error: {}",
                            redacted(&e.to_string(), &raw_key)
                        );
                        break;
                    }
                }
            }
            println!("[openrouter/chat] stream events: {evs:?}");
        }
        Err(err) => println!(
            "[openrouter/chat] stream FALHOU: {}",
            redacted(&err.to_string(), &raw_key)
        ),
    }
}

#[tokio::test]
#[ignore = "requer chaves reais no ambiente e acesso à rede"]
async fn probe_nvidia_nim_live() {
    let Some((secret, raw_key)) = env_secret("NVIDIA_API_KEY") else {
        println!("[nvidia-nim] NVIDIA_API_KEY ausente — pulando");
        return;
    };

    let client = plain_http();
    let list_resp = client
        .get("https://integrate.api.nvidia.com/v1/models")
        .bearer_auth(&raw_key)
        .send()
        .await
        .unwrap();
    let (status, body) = json_body(list_resp).await;
    assert!(
        status.is_success(),
        "GET integrate.api.nvidia.com/v1/models falhou ({status}): {}",
        redacted(&body.to_string(), &raw_key)
    );
    let data = body["data"].as_array().expect("data[]");
    println!(
        "[nvidia-nim] GET /v1/models: status={status}, count={}",
        data.len()
    );
    if let Some(first) = data.first()
        && let Some(obj) = first.as_object()
    {
        let keys: Vec<&String> = obj.keys().collect();
        println!(
            "[nvidia-nim] campos do 1o modelo: {keys:?}, sample_id={}",
            first["id"]
        );
    }

    let model = data
        .iter()
        .filter_map(|m| m["id"].as_str())
        .find(|id| id.contains("llama-3.1-8b-instruct") || id.contains("llama-3.3-70b-instruct"))
        .or_else(|| {
            data.iter()
                .filter_map(|m| m["id"].as_str())
                .find(|id| id.contains("instruct"))
        })
        .expect("algum modelo instruct")
        .to_owned();
    println!("[nvidia-nim] modelo escolhido: {model}");

    let table = CapabilityTable::new().declare("nvidia-nim", model.as_str(), caps_with_tools());
    let adapter = OpenAiWireAdapter::nvidia_nim(secret)
        .unwrap()
        .with_capabilities(table);

    let mut req = LlmRequest::user(model.as_str(), "Reply with one word: OK");
    req.max_output_tokens = Some(16);
    match adapter.complete(req).await {
        Ok(res) => println!(
            "[nvidia-nim/chat] complete OK: model={:?}, finish={:?}, usage={:?}, text={:?}",
            res.model,
            res.finish_reason,
            res.usage,
            res.text()
        ),
        Err(err) => println!(
            "[nvidia-nim/chat] complete FALHOU: {}",
            redacted(&err.to_string(), &raw_key)
        ),
    }

    let mut sreq = LlmRequest::user(model.as_str(), "Reply with one word: HI");
    sreq.max_output_tokens = Some(16);
    match adapter.stream(sreq).await {
        Ok(mut s) => {
            let mut evs = Vec::new();
            while let Some(ev) = s.next().await {
                match ev {
                    Ok(e) => evs.push(event_kind(&e)),
                    Err(e) => {
                        println!(
                            "[nvidia-nim/chat] stream error: {}",
                            redacted(&e.to_string(), &raw_key)
                        );
                        break;
                    }
                }
            }
            println!("[nvidia-nim/chat] stream (with stream_usage=true) events: {evs:?}");
        }
        Err(err) => println!(
            "[nvidia-nim/chat] stream (with stream_usage=true) FALHOU: {}",
            redacted(&err.to_string(), &raw_key)
        ),
    }
}

fn event_kind(ev: &LlmEvent) -> String {
    match ev {
        LlmEvent::Started { .. } => "Started".to_owned(),
        LlmEvent::TextDelta { text } => {
            format!("TextDelta({})", text.chars().take(12).collect::<String>())
        }
        LlmEvent::ReasoningDelta { .. } => "ReasoningDelta".to_owned(),
        LlmEvent::ToolCallDelta { index, .. } => format!("ToolCallDelta({index})"),
        LlmEvent::Usage { .. } => "Usage".to_owned(),
        LlmEvent::Completed { finish_reason } => format!("Completed({finish_reason:?})"),
        LlmEvent::Other { name, .. } => format!("Other({name:?})"),
    }
}
