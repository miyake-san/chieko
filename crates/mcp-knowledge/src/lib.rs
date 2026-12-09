//! Servidor MCP do vault. Contrato de tools: `docs/rust-migration/handoff-07-mcp-servers.md` §3.1.
//!
//! `dispatch` é síncrono (SQLite é síncrono — D-core-1) e testável sem runtime; o handler só o
//! envolve em `spawn_blocking`.

use std::sync::Arc;

use chieko_core::{ChiekoConfig, KnowledgeItem, Tag};
use chieko_store::Vault;
use kit_mcp::{Server, ServerInfo, ToolError, ToolHandler, ToolOutput, ToolSpec, parse_args};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

/// Tools do servidor (nomes, descrições e schemas idênticos ao servidor Python).
pub const TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "add_knowledge",
        description: "Add a knowledge item to the Chieko vault.",
        input_schema: r#"{"type":"object","properties":{"title":{"type":"string"},"content":{"type":"string"},"summary":{"type":"string"},"tags":{"type":"array","items":{"type":"string"}}},"required":["title","content"]}"#,
        mutating: true,
    },
    ToolSpec {
        name: "search_knowledge",
        description: "Full-text search the Chieko knowledge vault.",
        input_schema: r#"{"type":"object","properties":{"query":{"type":"string"},"limit":{"type":"integer","default":10}},"required":["query"]}"#,
        mutating: false,
    },
    ToolSpec {
        name: "get_knowledge",
        description: "Get a specific knowledge item by ID.",
        input_schema: r#"{"type":"object","properties":{"item_id":{"type":"string"}},"required":["item_id"]}"#,
        mutating: false,
    },
    ToolSpec {
        name: "list_knowledge",
        description: "List knowledge items with optional pagination.",
        input_schema: r#"{"type":"object","properties":{"offset":{"type":"integer","default":0},"limit":{"type":"integer","default":20}}}"#,
        mutating: false,
    },
];

/// Identidade do servidor (mesmo nome do Python).
pub const INFO: ServerInfo = ServerInfo {
    name: "chieko-knowledge-server",
    version: env!("CARGO_PKG_VERSION"),
};

#[derive(Deserialize)]
struct AddArgs {
    title: String,
    content: String,
    summary: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
struct SearchArgs {
    query: String,
    #[serde(default = "ten")]
    limit: usize,
}

#[derive(Deserialize)]
struct GetArgs {
    item_id: String,
}

#[derive(Deserialize)]
struct ListArgs {
    #[serde(default)]
    offset: usize,
    #[serde(default = "twenty")]
    limit: usize,
}

fn ten() -> usize {
    10
}

fn twenty() -> usize {
    20
}

/// Executa uma tool contra o vault.
///
/// # Errors
///
/// [`ToolError`] para argumentos inválidos ou falha do store. "Não encontrado" é **texto**, não
/// erro (paridade, D-mcp-2).
pub fn dispatch(vault: &Vault, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
    match name {
        "add_knowledge" => {
            let a: AddArgs = parse_args(args)?;
            let mut item = KnowledgeItem::new(a.title, a.content);
            item.summary = a.summary;
            item.tags = a.tags.into_iter().map(Tag::new).collect();
            vault.add_item(&item).map_err(ToolError::failed)?;
            ToolOutput::json(&json!({"id": item.id.to_string(), "title": item.title}))
        }
        "search_knowledge" => {
            let a: SearchArgs = parse_args(args)?;
            let items = vault.search(&a.query, a.limit).map_err(ToolError::failed)?;
            let rows: Vec<Value> = items
                .iter()
                .map(|i| json!({"id": i.id.to_string(), "title": i.title, "summary": i.summary}))
                .collect();
            ToolOutput::json(&rows)
        }
        "get_knowledge" => {
            let a: GetArgs = parse_args(args)?;
            let id = Uuid::parse_str(&a.item_id)
                .map_err(|e| ToolError::InvalidArguments(format!("item_id: {e}")))?;
            match vault.get_item(id).map_err(ToolError::failed)? {
                None => Ok(ToolOutput::text("Item not found.")),
                Some(item) => ToolOutput::json(&json!({
                    "id": item.id.to_string(),
                    "title": item.title,
                    "content": item.content,
                    "tags": item.tag_names().collect::<Vec<_>>(),
                })),
            }
        }
        "list_knowledge" => {
            let a: ListArgs = parse_args(args)?;
            let items = vault
                .list_items(a.offset, a.limit)
                .map_err(ToolError::failed)?;
            let rows: Vec<Value> = items
                .iter()
                .map(|i| json!({"id": i.id.to_string(), "title": i.title}))
                .collect();
            ToolOutput::json(&rows)
        }
        other => Ok(ToolOutput::text(format!("Unknown tool: {other}"))),
    }
}

/// Handler assíncrono: leva o trabalho síncrono do store para `spawn_blocking`.
#[derive(Debug, Clone)]
pub struct KnowledgeHandler {
    vault: Arc<Vault>,
}

impl KnowledgeHandler {
    /// Cria o handler.
    #[must_use]
    pub fn new(vault: Arc<Vault>) -> Self {
        Self { vault }
    }
}

impl ToolHandler for KnowledgeHandler {
    async fn call(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
        let vault = Arc::clone(&self.vault);
        let name = name.to_owned();
        kit_mcp::blocking(move || dispatch(&vault, &name, args)).await
    }
}

/// Monta o servidor a partir de uma configuração.
///
/// # Errors
///
/// Falhas ao criar diretórios ou abrir o vault/banco.
pub fn build(
    config: &ChiekoConfig,
) -> Result<Server<KnowledgeHandler>, Box<dyn std::error::Error + Send + Sync>> {
    config.ensure_dirs()?;
    let vault = Vault::open(&config.vault_path, &config.db_path)?;
    Ok(
        Server::new(INFO, TOOLS, KnowledgeHandler::new(Arc::new(vault)))
            .read_only(config.read_only),
    )
}

/// [`build`] com a configuração lida do ambiente.
///
/// # Errors
///
/// Configuração inválida ou falha de [`build`].
pub fn build_from_env() -> Result<Server<KnowledgeHandler>, Box<dyn std::error::Error + Send + Sync>>
{
    build(&ChiekoConfig::from_env()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::open(&dir.path().join("vault"), &dir.path().join("chieko.db")).unwrap();
        (dir, v)
    }

    fn call(v: &Vault, name: &str, args: Value) -> Value {
        serde_json::from_str(dispatch(v, name, args).unwrap().as_str()).unwrap()
    }

    #[test]
    fn tool_table_respects_budget_and_is_valid() {
        kit_mcp::assert_tool_budget(TOOLS, 20).unwrap();
        kit_mcp::validate_tools(TOOLS).unwrap();
        let names: Vec<_> = TOOLS.iter().map(|t| t.name).collect();
        assert_eq!(
            names,
            [
                "add_knowledge",
                "search_knowledge",
                "get_knowledge",
                "list_knowledge"
            ]
        );
    }

    #[test]
    fn add_search_get_list_round_trip() {
        let (_d, v) = vault();
        let added = call(
            &v,
            "add_knowledge",
            json!({"title":"MCP","content":"Model Context Protocol","tags":["mcp","ai"],"summary":"s"}),
        );
        let id = added["id"].as_str().unwrap().to_owned();
        assert_eq!(added["title"], "MCP");

        let found = call(&v, "search_knowledge", json!({"query":"Protocol"}));
        assert_eq!(found, json!([{"id": id, "title":"MCP", "summary":"s"}]));

        let got = call(&v, "get_knowledge", json!({"item_id": id}));
        assert_eq!(got["tags"], json!(["mcp", "ai"]));
        assert_eq!(got["content"], "Model Context Protocol");

        assert_eq!(
            call(&v, "list_knowledge", json!({})),
            json!([{"id": id, "title":"MCP"}])
        );
        assert_eq!(call(&v, "list_knowledge", json!({"offset": 5})), json!([]));
    }

    #[test]
    fn not_found_and_unknown_are_plain_text_like_python() {
        let (_d, v) = vault();
        let missing = dispatch(
            &v,
            "get_knowledge",
            json!({"item_id": Uuid::new_v4().to_string()}),
        )
        .unwrap();
        assert_eq!(missing.as_str(), "Item not found.");
        assert_eq!(
            dispatch(&v, "nope", json!({})).unwrap().as_str(),
            "Unknown tool: nope"
        );
    }

    #[test]
    fn bad_arguments_are_errors() {
        let (_d, v) = vault();
        assert!(matches!(
            dispatch(&v, "add_knowledge", json!({"title":"x"})),
            Err(ToolError::InvalidArguments(_))
        ));
        assert!(matches!(
            dispatch(&v, "get_knowledge", json!({"item_id":"nao-uuid"})),
            Err(ToolError::InvalidArguments(_))
        ));
        assert!(matches!(
            dispatch(&v, "search_knowledge", json!({"query":"x","limit":-1})),
            Err(ToolError::InvalidArguments(_))
        ));
    }

    #[test]
    fn hostile_fts_input_is_not_an_error_kb1() {
        let (_d, v) = vault();
        call(
            &v,
            "add_knowledge",
            json!({"title":"C++ guia","content":"foo-bar"}),
        );
        for q in ["C++", "foo-bar", "\"x", "AND"] {
            assert!(
                dispatch(&v, "search_knowledge", json!({"query": q})).is_ok(),
                "{q}"
            );
        }
    }

    #[tokio::test]
    async fn end_to_end_through_the_stdio_server_with_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(&dir.path().join("v"), &dir.path().join("d.db")).unwrap();
        let server =
            Server::new(INFO, TOOLS, KnowledgeHandler::new(Arc::new(vault))).read_only(true);

        let blocked = server
            .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"add_knowledge","arguments":{"title":"a","content":"b"}}}))
            .await
            .unwrap();
        assert_eq!(blocked["result"]["isError"], true);

        let list = server
            .handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .await
            .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 4);
        assert_eq!(
            list["result"]["tools"][1]["inputSchema"]["properties"]["limit"]["default"],
            10
        );
    }
}
