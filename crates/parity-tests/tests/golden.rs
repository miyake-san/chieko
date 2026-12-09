#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
};

use chieko_core::{KnowledgeItem, ResearchSession};
use chieko_research::{CitationStyle, CitationTracker, ReportGenerator};
use chieko_store::{Db, Vault, markdown};
use chrono::{DateTime, Utc};
use kit_web_fetch::{ContentKind, FetchError, Fetched, Fetcher, extract_html};
use serde_json::{Value, json};
use url::Url;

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

#[test]
#[ignore = "FINDING-2: Rust frontmatter quoting and trailing newline differ from Python"]
fn markdown_storage_without_optional_fields_matches_python() {
    assert_markdown_case("without-summary-tags-sources");
}

#[test]
#[ignore = "FINDING-1: Rust MarkdownStorage emits richer source metadata than Python"]
fn markdown_storage_with_sources_is_documented_finding() {
    assert_markdown_case("with-summary-tags-sources");
}

fn assert_markdown_case(name: &str) {
    let input = case_json("markdown", name, "input");
    let mut item_value = input.clone();
    model_defaults(&mut item_value);
    item_value["created_at"] = json!(FIXED_NOW);
    item_value["updated_at"] = json!(FIXED_NOW);
    let item: KnowledgeItem = serde_json::from_value(item_value).unwrap();
    let expected = case_json("markdown", name, "expected");
    assert_eq!(markdown::render(&item), expected["text"].as_str().unwrap());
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
