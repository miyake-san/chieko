//! Descoberta de modelos (ADR-016 § Implementation Plan passo 1): parsers puros contra fixtures
//! locais e `ModelLister` dos 3 adapters contra o servidor de loopback (`common::MockServer`).
//!
//! As fixtures em `tests/fixtures/models/` foram **escritas à mão** a partir dos campos documentados
//! na ADR-016 (páginas primárias lidas em 2026-12-10) e dos formatos observados nos probes ao vivo
//! (`live_probe.rs`: Gemini `models[]`/`nextPageToken`, OpenRouter `pricing` em strings +
//! `top_provider`, NIM `created/id/object/owned_by`). Não são gravações de respostas reais e não
//! contêm chave alguma (ver `fixtures_contain_no_secrets`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use common::{MockServer, Reply};
use kit_llm::{
    AnthropicAdapter, AuthScheme, EndpointPolicy, GeminiAdapter, GeminiApi, HttpConfig, Lifecycle,
    MAX_MODELS, MAX_PAGES, ModelInfo, ModelLister, OpenAiApi, OpenAiListing, OpenAiPreset,
    OpenAiWireAdapter, ProviderError, Secret, Support, parse_anthropic_page, parse_gemini_page,
    parse_openai_models, parse_openrouter_models,
};
use serde_json::{Value, json};

const OPENAI: &str = include_str!("fixtures/models/openai.json");
const NIM: &str = include_str!("fixtures/models/nvidia_nim.json");
const OPENROUTER: &str = include_str!("fixtures/models/openrouter.json");
const ANTHROPIC_1: &str = include_str!("fixtures/models/anthropic_page1.json");
const ANTHROPIC_2: &str = include_str!("fixtures/models/anthropic_page2.json");
const GEMINI_1: &str = include_str!("fixtures/models/gemini_page1.json");
const GEMINI_2: &str = include_str!("fixtures/models/gemini_page2.json");

/// Chave de teste sem prefixo conhecido (`sk-`, `AIza`…): só a redação pelo transporte a pega.
const KEY: &str = "gwKeyPlain0123456789zz";

fn v(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn ids(models: &[ModelInfo]) -> Vec<&str> {
    models.iter().map(|m| m.id.as_str()).collect()
}

fn local(server: &MockServer, prefix: &str, auth: AuthScheme) -> HttpConfig {
    let mut cfg = HttpConfig::new(
        format!("{}{prefix}", server.base_url),
        Some(Secret::new(KEY)),
        auth,
    );
    cfg.policy = EndpointPolicy::loopback();
    cfg.request_timeout = Duration::from_secs(5);
    cfg.idle_timeout = Duration::from_secs(5);
    cfg
}

fn openai_at(server: &MockServer) -> OpenAiWireAdapter {
    OpenAiWireAdapter::new(
        "meu-openai",
        OpenAiApi::ChatCompletions,
        &local(server, "/v1", AuthScheme::Bearer),
    )
    .unwrap()
}

fn anthropic_at(server: &MockServer) -> AnthropicAdapter {
    let mut cfg = AnthropicAdapter::preset_config(Secret::new(KEY));
    cfg.base_url = format!("{}/v1", server.base_url);
    cfg.policy = EndpointPolicy::loopback();
    cfg.request_timeout = Duration::from_secs(5);
    AnthropicAdapter::new("anthropic", &cfg).unwrap()
}

fn gemini_at(server: &MockServer) -> GeminiAdapter {
    GeminiAdapter::new(
        "gemini",
        GeminiApi::Interactions,
        &local(
            server,
            "/v1beta",
            AuthScheme::Header("x-goog-api-key".into()),
        ),
    )
    .unwrap()
}

fn openrouter_at(server: &MockServer, page_size: u32) -> OpenAiWireAdapter {
    let mut cfg = OpenAiPreset::OpenRouter.config(Secret::new(KEY));
    cfg.base_url = format!("{}/api/v1", server.base_url);
    cfg.policy = EndpointPolicy::loopback();
    cfg.request_timeout = Duration::from_secs(5);
    OpenAiWireAdapter::new("openrouter", OpenAiApi::ChatCompletions, &cfg)
        .unwrap()
        .with_listing(OpenAiListing::OpenRouter { page_size })
}

fn gemini_page(names: &[&str], token: Option<&str>) -> String {
    let models: Vec<Value> = names
        .iter()
        .map(|n| json!({"name": format!("models/{n}"), "supportedGenerationMethods": ["generateContent"]}))
        .collect();
    let mut page = json!({ "models": models });
    if let Some(t) = token {
        page["nextPageToken"] = json!(t);
    }
    page.to_string()
}

fn openrouter_page(ids: &[&str]) -> String {
    let data: Vec<Value> = ids
        .iter()
        .map(|id| json!({"id": id, "architecture": {"output_modalities": ["text"]}}))
        .collect();
    json!({ "data": data }).to_string()
}

// ───────────────────────── parsers (sem rede) ─────────────────────────

#[test]
fn openai_fixture_keeps_valid_ids_and_marks_shutdown_as_deprecated() {
    let models = parse_openai_models(&v(OPENAI)).unwrap();
    // entrada sem id e id com caractere de controle são descartadas
    assert_eq!(
        ids(&models),
        [
            "gpt-example-1",
            "text-embedding-example",
            "gpt-example-legacy"
        ]
    );
    assert!(models.iter().all(|m| m.provider.as_str() == "openai"));
    // a listagem OpenAI não declara nada: tudo None/Unknown (ADR-014 R2)
    let first = &models[0];
    assert_eq!(first.context_window, None);
    assert_eq!(first.declared, kit_llm::Capabilities::unknown());
    assert_eq!(first.lifecycle, Lifecycle::Unknown);
    assert_eq!(first.extra["owned_by"], "system");
    assert!(!first.extra.contains_key("id"));
    assert_eq!(models[2].lifecycle, Lifecycle::Deprecated);
    assert_eq!(models[2].extra["shutdown_date"], "2027-01-15");
}

#[test]
fn nvidia_nim_fixture_uses_the_openai_parser() {
    let models = parse_openai_models(&v(NIM)).unwrap();
    assert_eq!(
        ids(&models),
        [
            "nvidia/riva-translate-4b-instruct-v2",
            "meta/llama-example-8b-instruct"
        ]
    );
    assert_eq!(models[0].extra["owned_by"], "nvidia");
}

#[test]
fn openrouter_fixture_maps_limits_price_hint_and_declared_capabilities() {
    let models = parse_openrouter_models(&v(OPENROUTER)).unwrap();
    // o modelo só-imagem na saída é descartado
    assert_eq!(
        ids(&models),
        ["vendor-a/model-chat", "vendor-b/model-free:free"]
    );
    let a = &models[0];
    assert_eq!(a.provider.as_str(), "openrouter");
    assert_eq!(a.display_name.as_deref(), Some("Vendor A: Model Chat"));
    assert_eq!(a.context_window, Some(131_072));
    assert_eq!(a.max_output_tokens, Some(16_384));
    // preço guardado como veio (strings), só como sugestão
    assert_eq!(
        a.price_hint,
        Some(
            json!({"prompt": "0.0000003", "completion": "0.0000015", "request": "0", "image": "0"})
        )
    );
    assert_eq!(a.declared.text_input, Support::Supported);
    assert_eq!(a.declared.image_input, Support::Supported);
    assert_eq!(a.declared.text_output, Support::Supported);
    assert_eq!(a.declared.tool_calling, Support::Supported);
    assert_eq!(a.declared.json_mode, Support::Supported);
    assert_eq!(a.declared.json_schema_strict, Support::Supported);
    assert_eq!(a.declared.audio_input, Support::Unknown);
    assert_eq!(a.extra["top_provider"]["max_completion_tokens"], 16_384);
    assert!(!a.extra.contains_key("pricing"));

    let free = &models[1];
    assert_eq!(free.max_output_tokens, None);
    // ausência em `supported_parameters` não vira `Unsupported`
    assert_eq!(free.declared.tool_calling, Support::Unknown);
    assert_eq!(free.declared.json_schema_strict, Support::Unknown);
}

#[test]
fn anthropic_pages_map_capabilities_lifecycle_and_cursor() {
    let (page1, next) = parse_anthropic_page(&v(ANTHROPIC_1)).unwrap();
    assert_eq!(next.as_deref(), Some("claude-example-haiku"));
    assert_eq!(ids(&page1), ["claude-example-opus", "claude-example-haiku"]);
    let opus = &page1[0];
    assert_eq!(opus.display_name.as_deref(), Some("Claude Example Opus"));
    assert_eq!(opus.context_window, Some(1_000_000));
    assert_eq!(opus.max_output_tokens, Some(128_000));
    assert_eq!(opus.lifecycle, Lifecycle::Active);
    assert_eq!(opus.declared.json_schema_strict, Support::Supported);
    assert_eq!(opus.declared.image_input, Support::Supported);
    // `thinking` não tem campo correspondente: só fica no `extra`
    assert_eq!(opus.declared.stream_reasoning, Support::Unknown);
    assert_eq!(
        opus.extra["capabilities"]["thinking"]["supported"],
        json!(true)
    );
    let haiku = &page1[1];
    assert_eq!(haiku.lifecycle, Lifecycle::Deprecated);
    assert_eq!(haiku.declared.json_schema_strict, Support::Unsupported);

    let (page2, next) = parse_anthropic_page(&v(ANTHROPIC_2)).unwrap();
    assert_eq!(next, None, "has_more = false encerra");
    // sem `lifecycle` textual, `deprecated_at` preenchido → Deprecated; sem `capabilities` → Unknown
    assert_eq!(page2[0].lifecycle, Lifecycle::Deprecated);
    assert_eq!(page2[0].declared, kit_llm::Capabilities::unknown());
}

#[test]
fn gemini_pages_strip_prefix_filter_methods_and_return_token() {
    let (page1, next) = parse_gemini_page(&v(GEMINI_1)).unwrap();
    assert_eq!(next.as_deref(), Some("Cg1wYWdlLXRva2VuLTE="));
    // `embedContent` sem `generateContent` é descartado; prefixo `models/` removido
    assert_eq!(ids(&page1), ["gemini-example-flash"]);
    let flash = &page1[0];
    assert_eq!(flash.provider.as_str(), "gemini");
    assert_eq!(flash.display_name.as_deref(), Some("Gemini Example Flash"));
    assert_eq!(flash.context_window, Some(1_048_576));
    assert_eq!(flash.max_output_tokens, Some(65_536));
    assert_eq!(flash.declared, kit_llm::Capabilities::unknown());
    assert_eq!(flash.extra["thinking"], json!(true));
    assert!(!flash.extra.contains_key("name"));

    let (page2, next) = parse_gemini_page(&v(GEMINI_2)).unwrap();
    assert_eq!(next, None, "nextPageToken ausente encerra");
    assert_eq!(ids(&page2), ["gemini-example-pro"]);

    // token vazio também encerra; `models` ausente = página vazia (proto3 omite listas vazias)
    let (empty, next) = parse_gemini_page(&json!({"nextPageToken": ""})).unwrap();
    assert!(empty.is_empty() && next.is_none());
    // sem `supportedGenerationMethods` o modelo é mantido; nome fora de `models/` é descartado
    let (kept, _) = parse_gemini_page(&json!({"models": [
        {"name": "models/sem-metodos"},
        {"name": "tunedModels/meu-ajuste"},
        {"name": "models/../escape"}
    ]}))
    .unwrap();
    assert_eq!(ids(&kept), ["sem-metodos"]);
}

#[test]
fn malformed_listings_are_protocol_errors() {
    let protocol = |r: Result<(), ProviderError>| matches!(r, Err(ProviderError::Protocol(_)));
    assert!(protocol(
        parse_openai_models(&json!({"object": "list"})).map(|_| ())
    ));
    assert!(protocol(
        parse_openrouter_models(&json!({"data": {}})).map(|_| ())
    ));
    assert!(protocol(
        parse_anthropic_page(&json!({"models": []})).map(|_| ())
    ));
    assert!(protocol(
        parse_anthropic_page(&json!({"data": [], "has_more": true})).map(|_| ())
    ));
    assert!(protocol(
        parse_anthropic_page(&json!({"data": [], "has_more": true, "last_id": ""})).map(|_| ())
    ));
    assert!(protocol(parse_gemini_page(&json!([])).map(|_| ())));
    assert!(protocol(
        parse_gemini_page(&json!({"models": {}})).map(|_| ())
    ));
    assert!(protocol(
        parse_gemini_page(&json!({"models": [], "nextPageToken": 7})).map(|_| ())
    ));
}

#[test]
fn model_info_round_trips_through_serde() {
    let models = parse_openrouter_models(&v(OPENROUTER)).unwrap();
    let text = serde_json::to_string(&models).unwrap();
    let back: Vec<ModelInfo> = serde_json::from_str(&text).unwrap();
    assert_eq!(back, models);
    assert!(text.contains(r#""lifecycle":"unknown""#));
}

#[test]
fn fixtures_contain_no_secrets() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/models");
    let mut seen = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for needle in [
            "sk-",
            "x-api-key",
            "?key=",
            "AIza",
            "nvapi-",
            "xai-",
            "Bearer",
        ] {
            assert!(
                !text.contains(needle),
                "{} contém {needle:?}",
                path.display()
            );
        }
        seen += 1;
    }
    assert_eq!(seen, 7, "fixtures esperadas em {dir}");
}

// ───────────────────────── wire (loopback) ─────────────────────────

#[tokio::test]
async fn openai_lists_with_authenticated_get_and_adapter_provider_id() {
    let server = MockServer::start(vec![Reply::json(200, OPENAI)]).await;
    let models = openai_at(&server).list_models().await.unwrap();
    assert_eq!(models.len(), 3);
    assert!(models.iter().all(|m| m.provider.as_str() == "meu-openai"));
    let req = server.last();
    assert_eq!(req.method, "GET");
    assert_eq!(req.path, "/v1/models");
    assert_eq!(req.headers["authorization"], format!("Bearer {KEY}"));
    assert!(!req.headers.contains_key("content-type"), "{req:?}");
    assert!(req.body.is_empty());
    assert_eq!(server.count(), 1);
}

#[tokio::test]
async fn nvidia_nim_preset_lists_with_plain_get() {
    let server = MockServer::start(vec![Reply::json(200, NIM)]).await;
    let mut cfg = OpenAiPreset::NvidiaNim.config(Secret::new(KEY));
    cfg.base_url = format!("{}/v1", server.base_url);
    cfg.policy = EndpointPolicy::loopback();
    let nim = OpenAiWireAdapter::new(
        OpenAiPreset::NvidiaNim.provider_id(),
        OpenAiApi::ChatCompletions,
        &cfg,
    )
    .unwrap()
    .with_listing(OpenAiPreset::NvidiaNim.listing());
    let models = nim.list_models().await.unwrap();
    assert_eq!(models.len(), 2);
    assert!(models.iter().all(|m| m.provider.as_str() == "nvidia-nim"));
    assert_eq!(server.last().path, "/v1/models");
}

#[test]
fn presets_choose_the_listing_format() {
    assert_eq!(
        OpenAiPreset::OpenRouter.listing(),
        OpenAiListing::openrouter()
    );
    assert_eq!(
        OpenAiListing::openrouter(),
        OpenAiListing::OpenRouter {
            page_size: OpenAiListing::OPENROUTER_PAGE_SIZE
        }
    );
    for p in [
        OpenAiPreset::OpenAi,
        OpenAiPreset::NvidiaNim,
        OpenAiPreset::Xai,
    ] {
        assert_eq!(p.listing(), OpenAiListing::Plain, "{p:?}");
    }
}

#[tokio::test]
async fn openrouter_paginates_by_offset_until_a_short_page() {
    let server = MockServer::start(vec![
        Reply::json(200, &openrouter_page(&["a/1", "a/2"])),
        Reply::json(200, &openrouter_page(&["a/3", "a/4"])),
        Reply::json(200, &openrouter_page(&["a/5"])),
    ])
    .await;
    let models = openrouter_at(&server, 2).list_models().await.unwrap();
    assert_eq!(ids(&models), ["a/1", "a/2", "a/3", "a/4", "a/5"]);
    assert!(models.iter().all(|m| m.provider.as_str() == "openrouter"));
    let paths: Vec<String> = server
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.path.clone())
        .collect();
    assert_eq!(
        paths,
        [
            "/api/v1/models?limit=2&offset=0",
            "/api/v1/models?limit=2&offset=2",
            "/api/v1/models?limit=2&offset=4"
        ]
    );
}

#[tokio::test]
async fn openrouter_full_page_counts_filtered_models_for_the_offset() {
    // a página 1 tem 2 itens brutos (1 só-imagem, descartado): ainda assim é "cheia"
    let page1 = json!({"data": [
        {"id": "a/1", "architecture": {"output_modalities": ["text"]}},
        {"id": "img/1", "architecture": {"output_modalities": ["image"]}}
    ]})
    .to_string();
    let server = MockServer::start(vec![
        Reply::json(200, &page1),
        Reply::json(200, &openrouter_page(&[])),
    ])
    .await;
    let models = openrouter_at(&server, 2).list_models().await.unwrap();
    assert_eq!(ids(&models), ["a/1"]);
    assert_eq!(server.count(), 2);
    assert_eq!(server.last().path, "/api/v1/models?limit=2&offset=2");
}

#[tokio::test]
async fn openrouter_server_ignoring_offset_is_an_error() {
    // o servidor devolve sempre a mesma página cheia: a paginação não avança
    let server = MockServer::start(vec![Reply::json(200, &openrouter_page(&["a/1", "a/2"]))]).await;
    let err = openrouter_at(&server, 2).list_models().await.unwrap_err();
    assert!(
        matches!(&err, ProviderError::Protocol(m) if m.contains("não avança")),
        "{err:?}"
    );
    assert_eq!(server.count(), 2);
}

#[tokio::test]
async fn anthropic_follows_after_id_while_has_more() {
    let server = MockServer::start(vec![
        Reply::json(200, ANTHROPIC_1),
        Reply::json(200, ANTHROPIC_2),
    ])
    .await;
    let models = anthropic_at(&server).list_models().await.unwrap();
    assert_eq!(
        ids(&models),
        [
            "claude-example-opus",
            "claude-example-haiku",
            "claude-example-legacy"
        ]
    );
    let reqs = server.requests.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2, "has_more = false encerra");
    assert_eq!(reqs[0].path, "/v1/models?limit=1000");
    assert_eq!(
        reqs[1].path,
        "/v1/models?limit=1000&after_id=claude-example-haiku"
    );
    for r in &reqs {
        assert_eq!(r.method, "GET");
        assert_eq!(r.headers["x-api-key"], KEY);
        assert_eq!(r.headers["anthropic-version"], kit_llm::ANTHROPIC_VERSION);
        assert!(!r.headers.contains_key("authorization"));
        assert!(!r.headers.contains_key("content-type"));
    }
}

#[tokio::test]
async fn gemini_follows_page_token_with_header_auth_only() {
    let server =
        MockServer::start(vec![Reply::json(200, GEMINI_1), Reply::json(200, GEMINI_2)]).await;
    let models = gemini_at(&server).list_models().await.unwrap();
    assert_eq!(ids(&models), ["gemini-example-flash", "gemini-example-pro"]);
    let reqs = server.requests.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2, "nextPageToken ausente encerra");
    assert_eq!(reqs[0].path, "/v1beta/models?pageSize=1000");
    // token codificado na query (`=` → `%3D`)
    assert_eq!(
        reqs[1].path,
        "/v1beta/models?pageSize=1000&pageToken=Cg1wYWdlLXRva2VuLTE%3D"
    );
    for r in &reqs {
        assert_eq!(r.headers["x-goog-api-key"], KEY);
        assert!(!r.path.contains("key="), "chave na URL: {}", r.path);
        assert!(!r.path.contains(KEY));
    }
}

#[tokio::test]
async fn repeated_cursor_is_an_error_for_gemini_and_anthropic() {
    let server = MockServer::start(vec![
        Reply::json(200, &gemini_page(&["m-1"], Some("t1"))),
        Reply::json(200, &gemini_page(&["m-2"], Some("t1"))),
    ])
    .await;
    let err = gemini_at(&server).list_models().await.unwrap_err();
    assert!(
        matches!(&err, ProviderError::Protocol(m) if m.contains("cursor de paginação repetido")),
        "{err:?}"
    );
    assert_eq!(server.count(), 2);

    let page =
        |id: &str| json!({"data": [{"id": id}], "has_more": true, "last_id": "mesmo"}).to_string();
    let server = MockServer::start(vec![
        Reply::json(200, &page("c-1")),
        Reply::json(200, &page("c-2")),
    ])
    .await;
    let err = anthropic_at(&server).list_models().await.unwrap_err();
    assert!(
        matches!(&err, ProviderError::Protocol(m) if m.contains("repetido")),
        "{err:?}"
    );
    assert_eq!(server.count(), 2);
}

#[tokio::test]
async fn max_pages_is_enforced() {
    // MAX_PAGES páginas, a última sem token: passa
    let ok: Vec<Reply> = (1..=MAX_PAGES)
        .map(|i| {
            let token = (i < MAX_PAGES).then(|| format!("t{i}"));
            Reply::json(200, &gemini_page(&[&format!("m-{i}")], token.as_deref()))
        })
        .collect();
    let server = MockServer::start(ok).await;
    let models = gemini_at(&server).list_models().await.unwrap();
    assert_eq!(models.len(), MAX_PAGES);
    assert_eq!(server.count(), MAX_PAGES);

    // a página MAX_PAGES ainda traz token: erro, sem buscar a página seguinte
    let too_many: Vec<Reply> = (1..=MAX_PAGES + 1)
        .map(|i| {
            Reply::json(
                200,
                &gemini_page(&[&format!("m-{i}")], Some(&format!("t{i}"))),
            )
        })
        .collect();
    let server = MockServer::start(too_many).await;
    let err = gemini_at(&server).list_models().await.unwrap_err();
    assert!(
        matches!(&err, ProviderError::Protocol(m) if m.contains("MAX_PAGES")),
        "{err:?}"
    );
    assert_eq!(server.count(), MAX_PAGES);
}

#[tokio::test]
async fn max_models_is_enforced() {
    let listing = |n: usize| {
        let data: Vec<Value> = (0..n).map(|i| json!({"id": format!("m-{i}")})).collect();
        json!({"object": "list", "data": data}).to_string()
    };
    let server = MockServer::start(vec![Reply::json(200, &listing(MAX_MODELS))]).await;
    assert_eq!(
        openai_at(&server).list_models().await.unwrap().len(),
        MAX_MODELS
    );

    let server = MockServer::start(vec![Reply::json(200, &listing(MAX_MODELS + 1))]).await;
    let err = openai_at(&server).list_models().await.unwrap_err();
    assert!(
        matches!(&err, ProviderError::Protocol(m) if m.contains("MAX_MODELS")),
        "{err:?}"
    );
}

#[tokio::test]
async fn openai_compatible_404_is_unsupported_listing() {
    let server = MockServer::start(vec![Reply::json(
        404,
        r#"{"error":{"message":"Not found","type":"invalid_request_error"}}"#,
    )])
    .await;
    let mut cfg = OpenAiPreset::Xai.config(Secret::new(KEY));
    cfg.base_url = format!("{}/v1", server.base_url);
    cfg.policy = EndpointPolicy::loopback();
    let xai = OpenAiWireAdapter::new("xai", OpenAiApi::Responses, &cfg).unwrap();
    let err = xai.list_models().await.unwrap_err();
    assert!(
        matches!(&err, ProviderError::Unsupported(m) if m == "listing"),
        "{err:?}"
    );
    assert!(!err.is_retryable());
}

#[tokio::test]
async fn non_404_errors_keep_their_type() {
    let server = MockServer::start(vec![
        Reply::json(429, r#"{"error":{"message":"slow down"}}"#).header("retry-after", "3"),
    ])
    .await;
    let err = openai_at(&server).list_models().await.unwrap_err();
    assert!(
        matches!(err, ProviderError::RateLimited { status: 429, retry_after: Some(d), .. } if d == Duration::from_secs(3)),
        "{err:?}"
    );
    let server = MockServer::start(vec![Reply::json(404, r#"{"error":"nope"}"#)]).await;
    // fora do wire OpenAI um 404 continua `BadRequest` (endpoint com listagem documentada)
    let err = gemini_at(&server).list_models().await.unwrap_err();
    assert!(
        matches!(err, ProviderError::BadRequest { status: 404, .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn the_key_never_appears_in_errors_or_results() {
    let echo_401 = format!(r#"{{"error":{{"message":"invalid key {KEY}"}}}}"#);
    let checks: Vec<(&str, Result<Vec<ModelInfo>, ProviderError>)> = vec![
        (
            "openai",
            openai_at(&MockServer::start(vec![Reply::json(401, &echo_401)]).await)
                .list_models()
                .await,
        ),
        (
            "anthropic",
            anthropic_at(&MockServer::start(vec![Reply::json(401, &echo_401)]).await)
                .list_models()
                .await,
        ),
        (
            "gemini",
            gemini_at(&MockServer::start(vec![Reply::json(403, &echo_401)]).await)
                .list_models()
                .await,
        ),
    ];
    for (name, result) in checks {
        let err = result.unwrap_err();
        assert!(matches!(err, ProviderError::Auth { .. }), "{name}: {err:?}");
        let text = format!("{err} {err:?}");
        assert!(!text.contains(KEY), "{name}: chave vazou: {text}");
    }

    // 200 cujo corpo ecoa a chave (servidor hostil): o id com a chave some, o resto é redigido
    let hostile = json!({"object": "list", "data": [
        {"id": "m-ok", "owned_by": format!("dono {KEY}"), "meta": {KEY: [KEY]}},
        {"id": format!("m-{KEY}")}
    ]})
    .to_string();
    let server = MockServer::start(vec![Reply::json(200, &hostile)]).await;
    let models = openai_at(&server).list_models().await.unwrap();
    assert_eq!(ids(&models), ["m-ok"]);
    let dump = format!("{} {models:?}", serde_json::to_string(&models).unwrap());
    assert!(!dump.contains(KEY), "chave vazou no resultado: {dump}");

    let hostile = json!({"models": [{
        "name": "models/g-ok",
        "displayName": format!("Nome {KEY}"),
        "description": format!("eco {KEY}")
    }]})
    .to_string();
    let server = MockServer::start(vec![Reply::json(200, &hostile)]).await;
    let models = gemini_at(&server).list_models().await.unwrap();
    assert_eq!(ids(&models), ["g-ok"]);
    let dump = format!("{models:?}");
    assert!(!dump.contains(KEY), "chave vazou no resultado: {dump}");
}

#[tokio::test]
async fn listing_body_over_the_limit_is_refused() {
    let server = MockServer::start(vec![Reply::json(200, OPENROUTER)]).await;
    let mut cfg = local(&server, "/v1", AuthScheme::Bearer);
    cfg.max_body_bytes = 256;
    let adapter = OpenAiWireAdapter::new("x", OpenAiApi::ChatCompletions, &cfg).unwrap();
    let err = adapter.list_models().await.unwrap_err();
    assert!(
        matches!(&err, ProviderError::Protocol(m) if m.contains("excede o limite")),
        "{err:?}"
    );
}

#[tokio::test]
async fn listing_times_out_on_a_slow_server() {
    let server = MockServer::start(vec![
        Reply::json(200, OPENAI).delayed(Duration::from_secs(3)),
    ])
    .await;
    let mut cfg = local(&server, "/v1", AuthScheme::Bearer);
    cfg.request_timeout = Duration::from_millis(200);
    let adapter = OpenAiWireAdapter::new("x", OpenAiApi::ChatCompletions, &cfg).unwrap();
    let started = std::time::Instant::now();
    let err = adapter.list_models().await.unwrap_err();
    assert!(matches!(err, ProviderError::Timeout(_)), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(2));
}
