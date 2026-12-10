#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::{
    future::Future,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use chieko_core::{
    ChiekoConfig, KnowledgeItem, ResearchSession, ResearchSessionStatus, Source, Tag,
};
use chieko_research::{CitationStyle, CitationTracker, ReportGenerator};
use chieko_store::{Db, Vault, markdown};
use chrono::{DateTime, Utc};
use clap::Parser;
use kit_web_fetch::{ContentKind, FetchError, Fetched, Fetcher, extract_html};
use serde_json::{Value, json};
use tower::ServiceExt;
use url::Url;
use uuid::Uuid;

const FIXED_NOW: &str = "2025-03-09T14:05:59+00:00";
const FIXED_UUID: &str = "00000000-0000-4000-8000-000000000001";

fn golden_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden")
}

fn read_text(relative: &str) -> String {
    std::fs::read_to_string(golden_root().join(relative)).unwrap()
}

fn read_json(relative: &str) -> Value {
    serde_json::from_str(&read_text(relative)).unwrap()
}

fn manifest() -> Value {
    read_json("MANIFEST.json")
}

fn case(area: &str, name: &str) -> Value {
    manifest()["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["area"] == area && candidate["case"] == name)
        .cloned()
        .unwrap_or_else(|| panic!("caso ausente: {area}/{name}"))
}

fn case_json(area: &str, name: &str, field: &str) -> Value {
    let entry = case(area, name);
    let path = entry[field].as_str().unwrap();
    read_json(path)
}

fn fixed_now() -> DateTime<Utc> {
    FIXED_NOW.parse().unwrap()
}

fn normalize_report_clock(text: &str) -> String {
    text.lines()
        .map(|line| {
            if line.starts_with("> Generated:") {
                "> Generated: <NOW>".to_owned()
            } else if line.starts_with("## 20") {
                "## <NOTE_TIMESTAMP>".to_owned()
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn replace_recursive(value: &mut Value, old: &str, new: &str) {
    match value {
        Value::String(text) => *text = text.replace(old, new),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| replace_recursive(item, old, new)),
        Value::Object(map) => map
            .values_mut()
            .for_each(|item| replace_recursive(item, old, new)),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn tag_objects(value: &mut Value) {
    if let Some(tags) = value.get_mut("tags").and_then(Value::as_array_mut) {
        for tag in tags {
            if let Some(name) = tag.as_str() {
                *tag = json!({"name": name});
            }
        }
    }
}

fn model_defaults(value: &mut Value) {
    tag_objects(value);
    if let Some(sources) = value.get_mut("sources").and_then(Value::as_array_mut) {
        for source in sources {
            if let Some(object) = source.as_object_mut() {
                object
                    .entry("accessed_at")
                    .or_insert_with(|| json!(FIXED_NOW));
            }
        }
    }
}

fn report_output(input: &Value) -> Value {
    let mut input = input.clone();
    tag_objects(&mut input);
    let session: ResearchSession = serde_json::from_value(input).unwrap();
    json!({
        "generate": ReportGenerator.generate(&session, fixed_now()),
        "summary": ReportGenerator.generate_summary(&session),
    })
}

#[test]
fn manifest_has_frozen_revision_and_all_expected_files() {
    let value = manifest();
    assert_eq!(value["format"], 1);
    assert!(
        value["git_head"]
            .as_str()
            .is_some_and(|head| head.len() == 40)
    );
    assert_eq!(
        value["legacy_uv_lock_sha256"].as_str().map(str::len),
        Some(64)
    );
    for entry in value["cases"].as_array().unwrap() {
        let input = entry["input"].as_str().unwrap();
        let expected = entry["expected"].as_str().unwrap();
        assert!(
            golden_root().join(input).is_file(),
            "input ausente: {input}"
        );
        assert!(
            golden_root().join(expected).is_file(),
            "expected ausente: {expected}"
        );
        let expectation = entry["expect"].as_str().unwrap();
        assert!(expectation == "identical" || expectation.starts_with("diverges:"));
    }
}

#[test]
fn reports_match_python_for_identical_cases() {
    for name in [
        "session-empty",
        "session-notes",
        "session-unicode",
        "session-many-sources",
    ] {
        let entry = case("report", name);
        let input_path = entry["input"].as_str().unwrap();
        let input = read_json(input_path);
        assert_eq!(
            report_output(&input),
            case_json("report", name, "expected"),
            "report/{name}"
        );
    }
}

#[test]
fn report_re12_documents_the_rust_fix() {
    let entry = case("report", "session-author-spaces");
    let input = read_json(entry["input"].as_str().unwrap());
    let expected = case_json("report", "session-author-spaces", "expected");
    let mut input = input;
    tag_objects(&mut input);
    let session: ResearchSession = serde_json::from_value(input).unwrap();
    let report = ReportGenerator.generate(&session, fixed_now());
    assert_eq!(expected["generate_error"]["error_type"], "IndexError");
    assert!(report.contains("Título válido"));
    assert_eq!(
        ReportGenerator.generate_summary(&session),
        expected["summary"]
    );
}

#[test]
fn citation_styles_match_python() {
    let input = case_json("citations", "all-styles", "input");
    let mut tracker = CitationTracker::new();
    let mut keys = Vec::new();
    for source in input["sources"].as_array().unwrap() {
        let source = serde_json::from_value(source.clone()).unwrap();
        keys.push(tracker.add_source(&source));
    }
    let actual = json!({
        "keys": keys,
        "apa": tracker.format_bibliography(CitationStyle::Apa),
        "plain": tracker.format_bibliography(CitationStyle::Plain),
        "unknown_style": tracker.format_bibliography(CitationStyle::parse("mla")),
        "source_count": tracker.list_sources().count(),
    });
    assert_eq!(actual, case_json("citations", "all-styles", "expected"));
}

// FINDING-1/2 (decidido pelo dono em 2026-12-09): o `.md` do Rust NÃO precisa ser byte a byte
// igual ao do Python. O contrato é de equivalência semântica — o que importa é cada lado ler o
// que o outro escreveu (verificado com o código legado real). Diferenças aceitas:
//   * estilo YAML (aspas duplas, UUID/datas sempre entre aspas) e `\n` final no arquivo;
//   * cada entrada de `sources` leva campos a mais: `id`, `source_type`, `accessed_at`.
// Fora isso, o conjunto de chaves de topo e todos os valores devem ser iguais.

#[test]
fn markdown_storage_is_semantically_equal_to_python_without_optional_fields() {
    assert_markdown_equivalent("without-summary-tags-sources");
}

#[test]
fn markdown_storage_is_semantically_equal_to_python_with_additive_source_fields() {
    assert_markdown_equivalent("with-summary-tags-sources");
}

/// Campos que o Rust acrescenta a cada fonte gravada (formato aditivo aceito).
const ADDITIVE_SOURCE_FIELDS: [&str; 3] = ["id", "source_type", "accessed_at"];

fn assert_markdown_equivalent(name: &str) {
    let input = case_json("markdown", name, "input");
    let mut item_value = input.clone();
    model_defaults(&mut item_value);
    item_value["created_at"] = json!(FIXED_NOW);
    item_value["updated_at"] = json!(FIXED_NOW);
    let item: KnowledgeItem = serde_json::from_value(item_value).unwrap();
    let expected = case_json("markdown", name, "expected");

    let rust = kit_frontmatter::parse(&markdown::render(&item)).unwrap();
    let python = kit_frontmatter::parse(expected["text"].as_str().unwrap()).unwrap();

    assert_eq!(rust.body, python.body, "corpo");
    let keys =
        |m: &serde_json::Map<String, serde_json::Value>| m.keys().cloned().collect::<Vec<_>>();
    assert_eq!(
        keys(&rust.meta),
        keys(&python.meta),
        "conjunto de chaves de topo"
    );

    for (key, python_value) in &python.meta {
        let rust_value = &rust.meta[key];
        if key == "sources" {
            assert_sources_additive(rust_value, python_value);
        } else {
            assert_eq!(rust_value, python_value, "campo {key}");
        }
    }
}

/// Mesmas fontes, na mesma ordem; no Rust cada uma pode ter só os campos aditivos a mais.
fn assert_sources_additive(rust: &serde_json::Value, python: &serde_json::Value) {
    let (rust, python) = (rust.as_array().unwrap(), python.as_array().unwrap());
    assert_eq!(rust.len(), python.len(), "quantidade de fontes");
    for (r, p) in rust.iter().zip(python) {
        let (r, p) = (r.as_object().unwrap(), p.as_object().unwrap());
        for (key, value) in p {
            assert_eq!(&r[key], value, "fonte.{key}");
        }
        let extras: Vec<&str> = r
            .keys()
            .map(String::as_str)
            .filter(|k| !p.contains_key(*k))
            .collect();
        for extra in &extras {
            assert!(
                ADDITIVE_SOURCE_FIELDS.contains(extra),
                "campo extra não previsto: {extra}"
            );
        }
        if !p.is_empty() {
            for field in ADDITIVE_SOURCE_FIELDS {
                assert!(r.contains_key(field), "o Rust deve gravar {field}");
            }
        }
    }
}

#[test]
fn html_extraction_matches_python_for_identical_fixtures() {
    for name in ["article", "without-main", "dropped-elements"] {
        let input = case_json("extract", name, "input");
        let url = Url::parse(input["url"].as_str().unwrap()).unwrap();
        let actual = extract_html(input["html"].as_str().unwrap(), &url);
        let expected = case_json("extract", name, "expected");
        assert_eq!(actual.title, expected["title"]);
        assert_eq!(
            actual.author,
            expected["author"].as_str().map(str::to_owned)
        );
        assert_eq!(actual.text, expected["text"]);
    }
}

#[test]
fn html_fragment_re11_asserts_the_documented_rust_behavior() {
    let input = case_json("extract", "fragment-without-body", "input");
    let url = Url::parse(input["url"].as_str().unwrap()).unwrap();
    let actual = extract_html(input["html"].as_str().unwrap(), &url);
    let python = case_json("extract", "fragment-without-body", "expected");
    assert_eq!(python["text"], "");
    assert_eq!(actual.text, "Fragmento sem body");
}

#[derive(Debug, Clone)]
struct GoldenFetcher;

impl Fetcher for GoldenFetcher {
    fn fetch(&self, url: &str) -> impl Future<Output = Result<Fetched, FetchError>> + Send {
        let parsed = Url::parse(url).map_err(|error| FetchError::InvalidUrl(error.to_string()));
        async move {
            Ok(Fetched {
                url: parsed?,
                kind: ContentKind::Html,
                body: "<html><head><title>Servidor local</title></head><body><main><p>Conteudo local</p></main></body></html>".to_owned(),
            })
        }
    }
}

fn expected_tool_text(entry: &Value) -> &str {
    entry["output"][0]["text"].as_str().unwrap()
}

fn canonical_tool_pair(
    name: &str,
    actual: &str,
    expected: &str,
    actual_id: Option<&str>,
) -> (Value, Value) {
    let actual_is_json = actual.trim_start().starts_with(['{', '[']);
    let expected_is_json = expected.trim_start().starts_with(['{', '[']);
    if actual_is_json && expected_is_json {
        let mut actual_value: Value = serde_json::from_str(actual).unwrap();
        let mut expected_value: Value = serde_json::from_str(expected).unwrap();
        if let Some(id) = actual_id {
            replace_recursive(&mut actual_value, id, FIXED_UUID);
        }
        if name == "fetch_page" {
            actual_value["url"] = json!("<LOCAL_WEB_SERVER>/article");
            actual_value["accessed_at"] = json!("<NOW>");
            expected_value["url"] = json!("<LOCAL_WEB_SERVER>/article");
            expected_value["accessed_at"] = json!("<NOW>");
        }
        (actual_value, expected_value)
    } else {
        let actual = actual_id
            .map(|id| actual.replace(id, FIXED_UUID))
            .unwrap_or_else(|| actual.to_owned());
        let expected = expected.to_owned();
        (
            json!(normalize_report_clock(&actual)),
            json!(normalize_report_clock(&expected)),
        )
    }
}

fn substitute_id(value: &mut Value, actual_id: Option<&str>) {
    if let Some(id) = actual_id {
        replace_recursive(value, FIXED_UUID, id);
    }
}

fn expected_mcp_case(name: &str) -> Value {
    case_json("mcp", name, "expected")
}

#[tokio::test]
async fn mcp_knowledge_matches_python() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::open(&dir.path().join("vault"), &dir.path().join("knowledge.db")).unwrap();
    let input = case_json("mcp", "knowledge", "input");
    let expected = expected_mcp_case("knowledge");
    let mut actual_id = None;
    let mut actual_outputs = Vec::new();
    for call in input["calls"].as_array().unwrap() {
        let name = call["name"].as_str().unwrap();
        let mut args = call["arguments"].clone();
        substitute_id(&mut args, actual_id.as_deref());
        let output = chieko_mcp_knowledge::dispatch(&vault, name, args).unwrap();
        if name == "add_knowledge" {
            let value: Value = serde_json::from_str(output.as_str()).unwrap();
            actual_id = value["id"].as_str().map(str::to_owned);
        }
        actual_outputs.push((name.to_owned(), output.as_str().to_owned()));
    }
    assert_mcp_outputs(&actual_outputs, &expected, actual_id.as_deref());
}

#[tokio::test]
async fn mcp_research_matches_python() {
    let dir = tempfile::tempdir().unwrap();
    let repo = chieko_store::SessionRepo::new(Arc::new(
        Db::open(&dir.path().join("research.db")).unwrap(),
    ));
    let handler = chieko_mcp_research::ResearchHandler::new(repo, GoldenFetcher);
    let input = case_json("mcp", "research", "input");
    let expected = expected_mcp_case("research");
    let mut actual_id = None;
    let mut actual_outputs = Vec::new();
    for call in input["calls"].as_array().unwrap() {
        let name = call["name"].as_str().unwrap();
        let mut args = call["arguments"].clone();
        substitute_id(&mut args, actual_id.as_deref());
        let output = kit_mcp_call(&handler, name, args).await.unwrap();
        if name == "create_research_session" {
            let value: Value = serde_json::from_str(output.as_str()).unwrap();
            actual_id = value["session_id"].as_str().map(str::to_owned);
        }
        actual_outputs.push((name.to_owned(), output.as_str().to_owned()));
    }
    assert_mcp_outputs(&actual_outputs, &expected, actual_id.as_deref());
}

async fn kit_mcp_call<H: kit_mcp::ToolHandler>(
    handler: &H,
    name: &str,
    args: Value,
) -> Result<kit_mcp::ToolOutput, kit_mcp::ToolError> {
    handler.call(name, args).await
}

#[tokio::test]
async fn mcp_web_search_matches_python_with_local_fake_fetcher() {
    let handler = chieko_mcp_web_search::WebHandler::new(GoldenFetcher);
    let expected = expected_mcp_case("web-search");
    let output = kit_mcp_call(
        &handler,
        "fetch_page",
        json!({"url": "https://example.test/article"}),
    )
    .await
    .unwrap();
    let actual = vec![("fetch_page".to_owned(), output.as_str().to_owned())];
    assert_mcp_outputs(&actual, &expected, None);
}

/// RE-7 com a política padrão: o legado (pós-hotfix 0.8) e o Rust recusam um servidor em loopback.
/// O texto do erro difere (`diverges:RE-7`); o que se afirma é a **recusa** e que o Rust nem
/// chega a conectar ao socket.
#[tokio::test]
async fn mcp_web_search_refuses_private_host_by_default_like_python_re7() {
    let input = case_json("mcp", "web-search-private-blocked", "input");
    assert_eq!(
        input["calls"][0]["arguments"]["url"],
        "<LOCAL_WEB_SERVER>/article"
    );
    let expected = expected_mcp_case("web-search-private-blocked");
    let python_text = expected_tool_text(&expected[0]);
    assert!(
        python_text.contains("\"error\"") && python_text.contains("non-public address"),
        "o legado deveria recusar o loopback: {python_text}"
    );
    assert!(!python_text.contains("Servidor local"));

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let fetcher = kit_web_fetch::HttpFetcher::new(kit_web_fetch::FetchPolicy::default()).unwrap();
    let handler = chieko_mcp_web_search::WebHandler::new(fetcher);
    let output = kit_mcp_call(
        &handler,
        "fetch_page",
        json!({"url": format!("http://{addr}/article")}),
    )
    .await
    .unwrap();
    // Mesmo contrato do legado (D-mcp-2): `{"error": "..."}` como texto, sem `isError`.
    let rust: Value = serde_json::from_str(output.as_str()).unwrap();
    let python: Value = serde_json::from_str(python_text).unwrap();
    assert!(
        rust["error"].as_str().is_some_and(|m| !m.is_empty()),
        "o Rust deveria recusar o loopback com a política padrão: {rust}"
    );
    assert_eq!(
        rust.as_object().map(|o| o.keys().collect::<Vec<_>>()),
        python.as_object().map(|o| o.keys().collect::<Vec<_>>()),
        "mesma forma de resposta (só a chave `error`)"
    );
    assert!(!output.as_str().contains("Servidor local"));
    assert!(
        matches!(listener.accept(), Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "o Rust não pode ter aberto conexão com o destino bloqueado"
    );
}

#[test]
fn mcp_filesystem_matches_python() {
    let dir = tempfile::tempdir().unwrap();
    let handler = chieko_mcp_filesystem::FsHandler::new(dir.path()).unwrap();
    let input = case_json("mcp", "filesystem", "input");
    let expected = expected_mcp_case("filesystem");
    let mut actual_outputs = Vec::new();
    for call in input["calls"].as_array().unwrap() {
        let name = call["name"].as_str().unwrap();
        let output = handler.dispatch(name, call["arguments"].clone()).unwrap();
        actual_outputs.push((name.to_owned(), output.as_str().to_owned()));
    }
    assert_mcp_outputs(&actual_outputs, &expected, None);
}

#[test]
fn mcp_obsidian_mcp8_uses_relative_search_paths() {
    let dir = tempfile::tempdir().unwrap();
    let handler = chieko_mcp_obsidian::ObsidianHandler::new(dir.path()).unwrap();
    handler
        .dispatch(
            "write_vault_note",
            json!({"filename":"nota.md","content":"Corpo"}),
        )
        .unwrap();
    let output = handler
        .dispatch("search_vault", json!({"query":"corpo"}))
        .unwrap();
    let value: Value = serde_json::from_str(output.as_str()).unwrap();
    assert_eq!(value, json!([{"name":"nota.md","path":"nota.md"}]));
    let python = expected_mcp_case("obsidian");
    assert_eq!(
        expected_tool_text(&python[2]),
        "[{\"name\": \"nota.md\", \"path\": \"<VAULT>/nota.md\"}]"
    );
}

fn assert_mcp_outputs(actual: &[(String, String)], expected: &Value, actual_id: Option<&str>) {
    let entries = expected.as_array().unwrap();
    assert_eq!(actual.len(), entries.len());
    for ((actual_name, actual_text), expected_entry) in actual.iter().zip(entries) {
        let expected_name = expected_entry["name"].as_str().unwrap();
        assert_eq!(actual_name, expected_name);
        let expected_text = expected_tool_text(expected_entry);
        let (actual_value, expected_value) =
            canonical_tool_pair(actual_name, actual_text, expected_text, actual_id);
        assert_eq!(actual_value, expected_value, "MCP case {actual_name}");
    }
}

/// Extrai de uma tabela renderizada (Rich ou comfy-table) o título e as células por linha,
/// ignorando bordas, separadores, preenchimento e centralização.
fn table_cells(output: &str) -> (String, Vec<Vec<String>>) {
    const VERTICAL: [char; 3] = ['│', '┃', '┆'];
    let mut title = String::new();
    let mut rows = Vec::new();
    for line in output.lines() {
        if line.contains(VERTICAL) {
            let mut cells: Vec<String> = line
                .split(VERTICAL)
                .map(|cell| cell.trim().to_owned())
                .collect();
            // bordas esquerda/direita geram fragmentos vazios nas pontas
            if cells.first().is_some_and(String::is_empty) {
                cells.remove(0);
            }
            if cells.last().is_some_and(String::is_empty) {
                cells.pop();
            }
            rows.push(cells);
        } else if !line.trim().is_empty() && line.chars().any(|c| c.is_alphanumeric()) {
            title = line.trim().to_owned();
        }
    }
    (title, rows)
}

fn fixed_uuid_number(number: u32) -> Uuid {
    Uuid::parse_str(&format!("00000000-0000-4000-8000-{number:012}")).unwrap()
}

fn item_from_golden(value: &Value) -> KnowledgeItem {
    let mut value = value.clone();
    tag_objects(&mut value);
    value["created_at"] = json!(FIXED_NOW);
    value["updated_at"] = json!(FIXED_NOW);
    serde_json::from_value(value).unwrap()
}

#[test]
fn fts_normal_queries_compare_id_sets_and_hostile_queries_are_sanitized() {
    let input = case_json("search", "normal-rust", "input");
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::open(&dir.path().join("vault"), &dir.path().join("knowledge.db")).unwrap();
    for item in input["items"].as_array().unwrap() {
        vault.add_item(&item_from_golden(item)).unwrap();
    }
    for name in ["normal-rust", "normal-multi-term"] {
        let input = case_json("search", name, "input");
        let expected = case_json("search", name, "expected");
        let actual: std::collections::BTreeSet<String> = vault
            .search(
                input["query"].as_str().unwrap(),
                input["limit"].as_u64().unwrap() as usize,
            )
            .unwrap()
            .into_iter()
            .map(|item| item.id.to_string())
            .collect();
        let expected: std::collections::BTreeSet<String> = expected["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(actual, expected, "search/{name}; KB-2 não compara a ordem");
    }
    for name in [
        "hostile-cpp",
        "hostile-hyphen",
        "hostile-open-quote",
        "hostile-and",
    ] {
        let input = case_json("search", name, "input");
        let result = vault.search(input["query"].as_str().unwrap(), 10);
        assert!(
            result.is_ok(),
            "KB-1: a busca Rust sanitiza {}",
            input["query"]
        );
        let expected = case_json("search", name, "expected");
        assert_eq!(expected["error"]["error_type"], "OperationalError");
    }
}

#[tokio::test]
async fn tag_crud_matches_python_or_documents_kb_fixes() {
    let create_input = case_json("tags", "create-list", "input");
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::open(&dir.path().join("vault"), &dir.path().join("knowledge.db")).unwrap();
    for tag in create_input["tags"].as_array().unwrap() {
        vault
            .create_tag(&serde_json::from_value(tag.clone()).unwrap())
            .unwrap();
    }
    assert_eq!(
        serde_json::to_value(vault.list_tags().unwrap()).unwrap(),
        case_json("tags", "create-list", "expected")["tags"]
    );

    let item = item_from_golden(&json!({
        "id": fixed_uuid_number(511).to_string(),
        "title": "Tagged",
        "content": "tagged content",
        "tags": [{"name":"source"},{"name":"target"}]
    }));
    vault.add_item(&item).unwrap();
    vault.create_tag(&Tag::new("target")).unwrap();
    vault.create_tag(&Tag::new("source")).unwrap();
    let merged = vault.merge_tags("source", "target").unwrap();
    assert_eq!(merged.name, "target");
    assert!(
        vault
            .get_item(fixed_uuid_number(511))
            .unwrap()
            .unwrap()
            .tag_names()
            .eq(["target"].into_iter())
    );
    assert!(vault.delete_tag("target").unwrap());
    assert!(
        vault
            .get_item(fixed_uuid_number(511))
            .unwrap()
            .unwrap()
            .tags
            .is_empty()
    );

    let unregistered_dir = tempfile::tempdir().unwrap();
    let unregistered_vault = Vault::open(
        &unregistered_dir.path().join("vault"),
        &unregistered_dir.path().join("knowledge.db"),
    )
    .unwrap();
    let unregistered = item_from_golden(&json!({
        "id": fixed_uuid_number(512).to_string(),
        "title": "Sem cadastro",
        "content": "tag em uso",
        "tags": [{"name":"implicit"}]
    }));
    unregistered_vault.add_item(&unregistered).unwrap();
    let names: Vec<String> = unregistered_vault
        .list_tags()
        .unwrap()
        .into_iter()
        .map(|tag| tag.name)
        .collect();
    assert_eq!(names, vec!["implicit"]); // KB-8
    assert_eq!(
        case_json("tags", "unregistered-in-use", "expected")["tags"],
        json!([])
    );
    assert_eq!(
        case_json("tags", "merge-delete", "expected")["deleted"],
        true
    );
}

fn session_for_golden() -> ResearchSession {
    let mut session = ResearchSession::new("Sessão de paridade");
    session.id = fixed_uuid_number(1);
    session.description = Some("descrição".to_owned());
    session.tags = vec![Tag::new("rust")];
    session.created_at = fixed_now();
    session.updated_at = fixed_now();
    session
}

fn source_for_golden() -> Source {
    Source {
        id: fixed_uuid_number(522),
        url: Some("https://example.test/source".to_owned()),
        title: "Fonte fixa".to_owned(),
        author: None,
        published_at: None,
        accessed_at: fixed_now(),
        source_type: "web".to_owned(),
        raw_content: None,
        metadata: serde_json::Map::new(),
    }
}

#[test]
fn sessions_mutations_match_python_and_invalid_updates_are_explicit() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("research.db")).unwrap());
    let repo = chieko_store::SessionRepo::new(Arc::clone(&db));
    let session = session_for_golden();
    repo.save(&session).unwrap();
    let added_source = repo
        .add_source(session.id, source_for_golden(), fixed_now())
        .unwrap();
    let added_note = repo.add_note(session.id, "Nota fixa", fixed_now()).unwrap();
    let complete = repo.complete(session.id, fixed_now()).unwrap();
    let listed = repo.list(None).unwrap();
    let actual = json!({
        "created": session,
        "add_source": added_source,
        "add_note": added_note,
        "complete": complete,
        "list": listed,
    });
    assert_eq!(actual, case_json("sessions", "mutations", "expected"));

    let missing = fixed_uuid_number(523);
    let result = repo.set_status(missing, ResearchSessionStatus::Completed, fixed_now());
    assert!(
        result.is_err(),
        "RE-5: update de sessão inexistente não faz upsert"
    );
    assert_eq!(
        case_json("sessions", "update-missing", "expected")["updated"]["id"],
        missing.to_string()
    );

    db.with(|conn| {
        conn.execute(
            "INSERT INTO research_sessions (id,title,status,created_at,updated_at) VALUES (?1,?2,?3,?4,?5)",
            rusqlite::params![fixed_uuid_number(524).to_string(), "Status ruim", "unknown", FIXED_NOW, FIXED_NOW],
        )?;
        Ok(())
    })
    .unwrap();
    let recovered = repo.get(fixed_uuid_number(524)).unwrap().unwrap();
    assert_eq!(recovered.status, ResearchSessionStatus::Archived); // RE-4
    assert_eq!(
        case_json("sessions", "invalid-status", "expected")["error"]["error_type"],
        "ValueError"
    );
}

fn cli_config(dir: &tempfile::TempDir) -> ChiekoConfig {
    ChiekoConfig {
        vault_path: dir.path().join("vault"),
        db_path: dir.path().join("chieko.db"),
        obsidian_vault_path: None,
        read_only: false,
        allow_private_hosts: false,
    }
}

fn run_cli_case(dir: &tempfile::TempDir, args: &[&str]) -> (i32, String) {
    let cli =
        chieko_cli::Cli::try_parse_from(std::iter::once("chieko").chain(args.iter().copied()))
            .unwrap();
    let mut output = Vec::new();
    match chieko_cli::run(&cli, &cli_config(dir), &mut output, fixed_now()) {
        Ok(()) => (0, String::from_utf8(output).unwrap()),
        Err(error) => (1, format!("error: {error}\n")),
    }
}

fn normalize_cli_id(text: &str, actual: &str) -> String {
    text.replace(actual, FIXED_UUID)
        .replace(&actual[..8], "00000000")
}

#[test]
fn cli_commands_match_python_and_keep_documented_rich_differences() {
    let expected = case_json("cli", "knowledge-basic", "expected");
    let dir = tempfile::tempdir().unwrap();
    let (add_code, add_output) = run_cli_case(
        &dir,
        &[
            "knowledge",
            "add",
            "Nota",
            "Rust content",
            "--tags",
            "rust",
            "-t",
            "systems",
        ],
    );
    let actual_id = add_output
        .split('(')
        .nth(1)
        .and_then(|part| part.split(')').next())
        .unwrap();
    assert_eq!(add_code, expected["calls"][0]["exit_code"]);
    assert_eq!(
        normalize_cli_id(&add_output, actual_id),
        expected["calls"][0]["output"]
    );
    let (search_code, search_output) = run_cli_case(&dir, &["knowledge", "search", "missing"]);
    assert_eq!(search_code, 0);
    assert_eq!(search_output, expected["calls"][1]["output"]);
    let list_dir = tempfile::tempdir().unwrap();
    let list_vault = Vault::open(
        &list_dir.path().join("vault"),
        &list_dir.path().join("chieko.db"),
    )
    .unwrap();
    list_vault
        .add_item(&item_from_golden(&json!({
            "id": FIXED_UUID,
            "title": "Nota",
            "content": "Rust content",
            "tags": [{"name": "rust"}, {"name": "systems"}]
        })))
        .unwrap();
    let (list_code, list_output) = run_cli_case(&list_dir, &["knowledge", "list"]);
    assert_eq!(list_code, 0);
    // FINDING-3a: bordas/centralização diferem (Rich vs comfy-table), o CONTEÚDO não.
    let (rust_title, rust_rows) = table_cells(&list_output);
    let (python_title, python_rows) = table_cells(expected["calls"][2]["output"].as_str().unwrap());
    assert_eq!(rust_title, python_title);
    assert_eq!(rust_rows, python_rows);
    assert_eq!(
        python_rows,
        vec![
            vec!["ID", "Title", "Updated"],
            vec!["00000000", "Nota", "2025-03-09"],
        ]
    );

    let expected_research = case_json("cli", "research-basic", "expected");
    let research_dir = tempfile::tempdir().unwrap();
    let (new_code, new_output) = run_cli_case(
        &research_dir,
        &["research", "new", "Sessão", "--description", "Descrição"],
    );
    let session_id = new_output
        .split("ID: ")
        .nth(1)
        .and_then(|part| part.trim().split('\n').next())
        .unwrap();
    assert_eq!(new_code, 0);
    assert_eq!(
        normalize_cli_id(&new_output, session_id),
        expected_research["calls"][0]["output"]
    );
    let (report_code, report_output) =
        run_cli_case(&research_dir, &["research", "report", session_id]);
    assert_eq!(report_code, 0);
    assert_eq!(
        normalize_cli_id(&report_output, session_id),
        expected_research["calls"][1]["output"]
    );
    let list_expected = case_json("cli", "research-list", "expected");
    let empty_research_dir = tempfile::tempdir().unwrap();
    let (research_list_code, research_list_output) =
        run_cli_case(&empty_research_dir, &["research", "list"]);
    assert_eq!(research_list_code, 0);
    // FINDING-3b resolvido: `chieko research list` vazio agora imprime a mesma mensagem do legado.
    assert_eq!(
        research_list_output,
        list_expected["calls"][0]["output"].as_str().unwrap()
    );

    let rich_dir = tempfile::tempdir().unwrap();
    let (_, rich_output) = run_cli_case(
        &rich_dir,
        &["knowledge", "add", "[bold]literal[/bold]", "corpo"],
    );
    assert!(rich_output.contains("[bold]literal[/bold]")); // CLI-1
    assert!(
        !case_json("cli", "rich-markup", "expected")["calls"][0]["output"]
            .as_str()
            .unwrap()
            .contains("[bold]")
    );

    let wrap = case_json("cli", "report-wrap", "expected");
    let wrap_dir = tempfile::tempdir().unwrap();
    let (_, wrap_new_output) = run_cli_case(
        &wrap_dir,
        &["research", "new", "[bold]Título Título[/bold]"],
    );
    let wrap_id = wrap_new_output
        .split("ID: ")
        .nth(1)
        .and_then(|part| part.trim().split('\n').next())
        .unwrap();
    let (_, rust_report) = run_cli_case(&wrap_dir, &["research", "report", wrap_id]);
    // CLI-2: Rich pode interpretar/remover markup e quebrar linhas; Rust mantém o relatório bruto.
    assert_ne!(rust_report, wrap["calls"][1]["output"].as_str().unwrap());

    let missing_expected = case_json("cli", "missing-session", "expected");
    let missing_dir = tempfile::tempdir().unwrap();
    let (missing_code, missing_output) = run_cli_case(
        &missing_dir,
        &["research", "report", "00000000-0000-4000-8000-000000000599"],
    );
    assert_ne!(
        missing_code,
        missing_expected["calls"][0]["exit_code"].as_i64().unwrap() as i32
    ); // CLI-3
    assert!(missing_output.contains("not found"));
}

async fn web_request(
    app: &mut axum::Router,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let method: axum::http::Method = method.parse().unwrap();
    let mut request = Request::builder().method(method).uri(path);
    let body = match body {
        Some(value) => {
            request = request.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    let value = if bytes.is_empty() {
        json!("")
    } else {
        serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes)))
    };
    (status, value)
}

fn normalize_web_value(value: &mut Value, actual_id: Option<&str>) {
    if let Some(id) = actual_id {
        replace_recursive(value, id, "<ID>");
    }
    replace_recursive(value, &fixed_uuid_number(1).to_string(), "<ID>");
    replace_web_times(value);
}

fn replace_web_times(value: &mut Value) {
    match value {
        Value::String(text) => {
            if DateTime::parse_from_rfc3339(text).is_ok() {
                *text = "<NOW>".to_owned();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(replace_web_times),
        Value::Object(map) => map.values_mut().for_each(replace_web_times),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

#[tokio::test]
async fn web_six_routes_match_python_after_clock_and_id_normalization() {
    let dir = tempfile::tempdir().unwrap();
    let vault =
        Arc::new(Vault::open(&dir.path().join("vault"), &dir.path().join("web.db")).unwrap());
    let mut app = chieko_web::router(chieko_web::AppState::new(vault, None));
    let input = case_json("web", "six-routes", "input");
    let expected = case_json("web", "six-routes", "expected");
    let mut actual_id = None;
    for (index, call) in expected["calls"].as_array().unwrap().iter().enumerate() {
        let method = call["method"].as_str().unwrap();
        let mut path = call["path"].as_str().unwrap().to_owned();
        if let Some(id) = actual_id.as_deref() {
            path = path.replace(&fixed_uuid_number(701).to_string(), id);
        }
        let body = input["calls"][index].get("json").cloned();
        let (status, mut actual) = web_request(&mut app, method, &path, body).await;
        if method == "POST" {
            actual_id = actual["id"].as_str().map(str::to_owned);
        }
        let mut expected_json = call["json"].clone();
        normalize_web_value(&mut actual, actual_id.as_deref());
        normalize_web_value(&mut expected_json, actual_id.as_deref());
        assert_eq!(
            u64::from(status.as_u16()),
            call["status"].as_u64().unwrap(),
            "web call {index}: actual={actual}"
        );
        assert_eq!(actual, expected_json, "web call {index}");
    }
}

#[tokio::test]
async fn web_3_and_web_4_use_documented_rust_validation() {
    let dir = tempfile::tempdir().unwrap();
    let vault =
        Arc::new(Vault::open(&dir.path().join("vault"), &dir.path().join("web.db")).unwrap());
    let mut app = chieko_web::router(chieko_web::AppState::new(vault, None));
    for query in ["C++", "foo-bar", "%22aberta", "AND"] {
        let (status, _) = web_request(
            &mut app,
            "GET",
            &format!("/knowledge/search?q={query}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "WEB-3 {query}");
    }
    for path in [
        "/knowledge?limit=0",
        "/knowledge?limit=101",
        "/knowledge/search?q=x&limit=0",
        "/knowledge/not-a-uuid",
    ] {
        let (status, body) = web_request(&mut app, "GET", path, None).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "WEB-4 {path}");
        assert!(body["detail"].is_string());
    }
    let (status, _) = web_request(&mut app, "GET", "/knowledge?offset=-1", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "WEB-4 offset");
}

fn rust_tool_list(tools: &[kit_mcp::ToolSpec]) -> Value {
    Value::Array(
        tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "inputSchema": serde_json::from_str::<Value>(tool.input_schema).unwrap(),
                })
            })
            .collect(),
    )
}

#[test]
fn mcp_tools_list_snapshots_match_python_for_all_five_servers() {
    let servers = [
        ("knowledge", rust_tool_list(chieko_mcp_knowledge::TOOLS)),
        ("research", rust_tool_list(chieko_mcp_research::TOOLS)),
        ("web-search", rust_tool_list(chieko_mcp_web_search::TOOLS)),
        ("filesystem", rust_tool_list(chieko_mcp_filesystem::TOOLS)),
        ("obsidian", rust_tool_list(chieko_mcp_obsidian::TOOLS)),
    ];
    for (name, actual) in servers {
        assert_eq!(
            actual,
            case_json("tools-list", name, "expected"),
            "tools-list/{name}"
        );
    }
}

fn stdio_target_dir() -> PathBuf {
    Path::new(
        &std::env::var("CHIEKO_GOLDEN_TARGET_DIR").unwrap_or_else(|_| "target-golden2".to_owned()),
    )
    .to_path_buf()
}

fn run_stdio(binary: &str, root: &Path, call_name: &str, arguments: Value) -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(stdio_target_dir())
        .join("debug")
        .join(binary);
    let mut child = Command::new(&path)
        .env("CHIEKO_VAULT_PATH", root.join("vault"))
        .env("CHIEKO_DB_PATH", root.join("chieko.db"))
        .env("CHIEKO_ALLOW_PRIVATE_HOSTS", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| {
            panic!(
                "não foi possível iniciar {} em {}: {error}",
                binary,
                path.display()
            )
        });
    let messages = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"golden","version":"1"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":call_name,"arguments":arguments}}),
    ];
    {
        let stdin = child.stdin.as_mut().unwrap();
        for message in messages {
            writeln!(stdin, "{}", message).unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{binary}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn real_mcp_stdio_runs_initialize_tools_list_and_call() {
    let cases = [
        ("knowledge", "chieko-knowledge-server", "list_knowledge"),
        (
            "research",
            "chieko-research-server",
            "list_research_sessions",
        ),
        ("web-search", "chieko-web-search-server", "fetch_page"),
        ("filesystem", "chieko-filesystem-server", "list_files"),
        ("obsidian", "chieko-obsidian-server", "list_vault_notes"),
    ];
    for (name, binary, call_name) in cases {
        let dir = tempfile::tempdir().unwrap();
        let input = case_json("stdio", name, "input");
        let arguments = input["tools_call"]["arguments"].clone();
        let responses = run_stdio(binary, dir.path(), call_name, arguments);
        assert_eq!(responses.len(), 3, "stdio/{name}");
        assert_eq!(responses[0]["id"], 1);
        assert!(responses[0]["result"]["protocolVersion"].is_string());
        let actual_tools: Vec<Value> = responses[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| json!({"name":tool["name"],"description":tool["description"],"inputSchema":tool["inputSchema"]}))
            .collect();
        assert_eq!(
            Value::Array(actual_tools),
            case_json("tools-list", name, "expected")
        );
        let expected = case_json("stdio", name, "expected");
        let actual_text = responses[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap();
        let expected_text = expected["call"]["output"][0]["text"].as_str().unwrap();
        if name == "web-search" {
            assert!(actual_text.contains("error") || actual_text.contains("inválida"));
            assert!(expected_text.contains("error"));
        } else {
            let (actual, expected) =
                canonical_tool_pair(call_name, actual_text, expected_text, None);
            assert_eq!(actual, expected, "stdio/{name} tools/call");
        }
    }
}

#[test]
#[ignore = "FINDING-3"]
fn cli_table_renderer_is_not_byte_identical_to_rich() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::open(&dir.path().join("vault"), &dir.path().join("chieko.db")).unwrap();
    vault
        .add_item(&item_from_golden(&json!({
            "id": FIXED_UUID,
            "title": "Nota",
            "content": "Rust content"
        })))
        .unwrap();
    let (_, actual) = run_cli_case(&dir, &["knowledge", "list"]);
    let expected_value = case_json("cli", "knowledge-basic", "expected");
    let expected = expected_value["calls"][2]["output"].as_str().unwrap();
    assert_eq!(actual, expected);
}
