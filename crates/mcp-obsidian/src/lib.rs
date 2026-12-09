//! Servidor MCP do vault Obsidian. Contrato: `docs/rust-migration/handoff-07-mcp-servers.md` §3.5.
//!
//! Mudanças deliberadas em relação ao Python:
//! - MCP-1/MCP-2: `filename` passa por [`kit_safe_path::safe_join`] (leitura **e** escrita);
//! - MCP-4: notas com data YAML sem aspas são legíveis (o Python quebrava no `json.dumps`);
//! - MCP-8: `search_vault` devolve `path` **relativo** ao vault, não o caminho absoluto do host;
//! - MCP-6: `write_vault_note` respeita o modo somente-leitura.
//!
//! Se esta superfície for fundida ao `chieko-mcp-filesystem` (D-mcp-3), o `safe_join` já é comum.

use std::{
    fs,
    path::{Path, PathBuf},
};

use chieko_core::ChiekoConfig;
use kit_frontmatter::Document;
use kit_mcp::{
    Server, ServerInfo, ToolError, ToolHandler, ToolOutput, ToolSpec, blocking, parse_args,
};
use kit_safe_path::safe_join;
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// Tools do servidor (idênticas ao Python).
pub const TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "list_vault_notes",
        description: "List all Markdown notes in the Obsidian vault.",
        input_schema: r#"{"type":"object","properties":{}}"#,
        mutating: false,
    },
    ToolSpec {
        name: "read_vault_note",
        description: "Read a note from the Obsidian vault by filename.",
        input_schema: r#"{"type":"object","properties":{"filename":{"type":"string","description":"Filename (e.g. 'My Note.md')"}},"required":["filename"]}"#,
        mutating: false,
    },
    ToolSpec {
        name: "write_vault_note",
        description: "Write or update a note in the Obsidian vault. Supports YAML frontmatter and wikilinks.",
        input_schema: r#"{"type":"object","properties":{"filename":{"type":"string"},"title":{"type":"string"},"content":{"type":"string"},"tags":{"type":"array","items":{"type":"string"}},"aliases":{"type":"array","items":{"type":"string"}}},"required":["filename","content"]}"#,
        mutating: true,
    },
    ToolSpec {
        name: "search_vault",
        description: "Search for notes in the vault by keyword.",
        input_schema: r#"{"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}"#,
        mutating: false,
    },
];

/// Identidade do servidor.
pub const INFO: ServerInfo = ServerInfo {
    name: "chieko-obsidian-server",
    version: env!("CARGO_PKG_VERSION"),
};

#[derive(Deserialize)]
struct ReadArgs {
    filename: String,
}

#[derive(Deserialize)]
struct WriteArgs {
    filename: String,
    content: String,
    title: Option<String>,
    tags: Option<Vec<String>>,
    aliases: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct SearchArgs {
    query: String,
}

/// Operações sobre o vault Obsidian.
#[derive(Debug, Clone)]
pub struct ObsidianHandler {
    root: PathBuf,
}

impl ObsidianHandler {
    /// `root` precisa existir.
    ///
    /// # Errors
    ///
    /// Se a raiz não puder ser canonicalizada.
    pub fn new(root: &Path) -> std::io::Result<Self> {
        Ok(Self {
            root: root.canonicalize()?,
        })
    }

    fn resolve(&self, rel: &str) -> Result<PathBuf, ToolError> {
        safe_join(&self.root, rel).map_err(|e| ToolError::Failed(format!("Permission denied: {e}")))
    }

    /// Notas `*.md` do vault (não recursivo), em ordem alfabética.
    fn notes(&self) -> Result<Vec<PathBuf>, ToolError> {
        let mut notes: Vec<PathBuf> = fs::read_dir(&self.root)
            .map_err(ToolError::failed)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md"))
            .collect();
        notes.sort();
        Ok(notes)
    }

    /// Execução síncrona (testável sem runtime).
    ///
    /// # Errors
    ///
    /// [`ToolError`] para caminhos recusados, YAML inválido ou falhas de I/O.
    pub fn dispatch(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
        match name {
            "list_vault_notes" => {
                let rows: Vec<Value> = self
                    .notes()?
                    .iter()
                    .map(|p| {
                        json!({"name": file_name(p), "size": fs::metadata(p).map(|m| m.len()).unwrap_or(0)})
                    })
                    .collect();
                ToolOutput::json(&rows)
            }
            "read_vault_note" => {
                let a: ReadArgs = parse_args(args)?;
                let path = self.resolve(&a.filename)?;
                if !path.is_file() {
                    return Ok(ToolOutput::text(format!(
                        "Note '{}' not found.",
                        a.filename
                    )));
                }
                let text = fs::read_to_string(&path).map_err(ToolError::failed)?;
                let doc = kit_frontmatter::parse(&text).map_err(ToolError::failed)?;
                ToolOutput::json(&json!({"frontmatter": doc.meta, "content": doc.body}))
            }
            "write_vault_note" => {
                let a: WriteArgs = parse_args(args)?;
                let path = self.resolve(&a.filename)?;
                let mut meta = Map::new();
                if let Some(title) = a.title {
                    meta.insert("title".into(), json!(title));
                }
                if let Some(tags) = a.tags {
                    meta.insert("tags".into(), json!(tags));
                }
                if let Some(aliases) = a.aliases {
                    meta.insert("aliases".into(), json!(aliases));
                }
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(ToolError::failed)?;
                }
                fs::write(
                    &path,
                    kit_frontmatter::render(&Document {
                        meta,
                        body: a.content,
                    }),
                )
                .map_err(ToolError::failed)?;
                Ok(ToolOutput::text(format!(
                    "Written '{}' to vault.",
                    a.filename
                )))
            }
            "search_vault" => {
                let a: SearchArgs = parse_args(args)?;
                let needle = a.query.to_lowercase();
                let rows: Vec<Value> = self
                    .notes()?
                    .iter()
                    .filter(|p| {
                        // `errors="ignore"` do Python: bytes inválidos são descartados.
                        fs::read(p)
                            .map(|bytes| {
                                String::from_utf8_lossy(&bytes)
                                    .to_lowercase()
                                    .contains(&needle)
                            })
                            .unwrap_or(false)
                    })
                    .map(|p| json!({"name": file_name(p), "path": file_name(p)}))
                    .collect();
                ToolOutput::json(&rows)
            }
            other => Ok(ToolOutput::text(format!("Unknown tool: {other}"))),
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl ToolHandler for ObsidianHandler {
    async fn call(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
        let handler = self.clone();
        let name = name.to_owned();
        blocking(move || handler.dispatch(&name, args)).await
    }
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Monta o servidor sobre o vault Obsidian (ou o vault padrão).
///
/// # Errors
///
/// Falha ao criar/canonicalizar a raiz.
pub fn build(config: &ChiekoConfig) -> Result<Server<ObsidianHandler>, BoxError> {
    fs::create_dir_all(config.obsidian_root())?;
    let handler = ObsidianHandler::new(config.obsidian_root())?;
    Ok(Server::new(INFO, TOOLS, handler).read_only(config.read_only))
}

/// [`build`] com a configuração do ambiente.
///
/// # Errors
///
/// Configuração inválida ou falha de [`build`].
pub fn build_from_env() -> Result<Server<ObsidianHandler>, BoxError> {
    build(&ChiekoConfig::from_env()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, ObsidianHandler) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("vault")).unwrap();
        let handler = ObsidianHandler::new(&dir.path().join("vault")).unwrap();
        (dir, handler)
    }

    fn json_of(h: &ObsidianHandler, name: &str, args: Value) -> Value {
        serde_json::from_str(h.dispatch(name, args).unwrap().as_str()).unwrap()
    }

    #[test]
    fn table_is_valid() {
        kit_mcp::assert_tool_budget(TOOLS, 20).unwrap();
        kit_mcp::validate_tools(TOOLS).unwrap();
    }

    #[test]
    fn write_read_list_search() {
        let (_d, h) = setup();
        let msg = h
            .dispatch("write_vault_note", json!({"filename":"Minha Nota.md","content":"Texto com [[Link]]","title":"Minha","tags":["a","b"],"aliases":["m"]}))
            .unwrap();
        assert_eq!(msg.as_str(), "Written 'Minha Nota.md' to vault.");

        let note = json_of(&h, "read_vault_note", json!({"filename":"Minha Nota.md"}));
        assert_eq!(note["content"], "Texto com [[Link]]");
        assert_eq!(
            note["frontmatter"],
            json!({"title":"Minha","tags":["a","b"],"aliases":["m"]})
        );

        let list = json_of(&h, "list_vault_notes", json!({}));
        assert_eq!(list[0]["name"], "Minha Nota.md");

        assert_eq!(
            json_of(&h, "search_vault", json!({"query":"LINK"})),
            json!([{"name":"Minha Nota.md","path":"Minha Nota.md"}])
        );
        assert_eq!(
            json_of(&h, "search_vault", json!({"query":"zzz"})),
            json!([])
        );
    }

    #[test]
    fn missing_note_is_plain_text() {
        let (_d, h) = setup();
        assert_eq!(
            h.dispatch("read_vault_note", json!({"filename":"x.md"}))
                .unwrap()
                .as_str(),
            "Note 'x.md' not found."
        );
    }

    #[test]
    fn unquoted_yaml_dates_are_readable_mcp4() {
        let (_d, h) = setup();
        fs::write(
            h.root.join("diario.md"),
            "---\ndate: 2024-01-01\ncreated: 2024-01-01T10:00:00\n---\nHoje",
        )
        .unwrap();
        let note = json_of(&h, "read_vault_note", json!({"filename":"diario.md"}));
        assert_eq!(note["frontmatter"]["date"], "2024-01-01");
        assert_eq!(note["content"], "Hoje");
    }

    #[test]
    fn traversal_is_denied_on_read_and_write_mcp1_mcp2() {
        let (dir, h) = setup();
        fs::write(dir.path().join("segredo.txt"), "top secret").unwrap();
        for filename in ["../segredo.txt", "/etc/passwd", "a/../../segredo.txt"] {
            let read = h
                .dispatch("read_vault_note", json!({"filename": filename}))
                .unwrap_err();
            assert!(
                read.to_string().starts_with("Permission denied"),
                "{filename}"
            );
            let write = h
                .dispatch(
                    "write_vault_note",
                    json!({"filename": filename, "content": "pwned"}),
                )
                .unwrap_err();
            assert!(
                write.to_string().starts_with("Permission denied"),
                "{filename}"
            );
        }
        assert_eq!(
            fs::read_to_string(dir.path().join("segredo.txt")).unwrap(),
            "top secret"
        );
    }

    #[test]
    fn invalid_yaml_in_one_note_is_an_error_not_a_crash() {
        let (_d, h) = setup();
        fs::write(h.root.join("ruim.md"), "---\na: [1, 2\n---\nx").unwrap();
        assert!(
            h.dispatch("read_vault_note", json!({"filename":"ruim.md"}))
                .is_err()
        );
        // a listagem continua funcionando
        assert_eq!(
            json_of(&h, "list_vault_notes", json!({}))
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn read_only_blocks_write_only() {
        let (_d, h) = setup();
        let server = Server::new(INFO, TOOLS, h).read_only(true);
        let blocked = server
            .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"write_vault_note","arguments":{"filename":"a.md","content":"x"}}}))
            .await
            .unwrap();
        assert_eq!(blocked["result"]["isError"], true);
        let ok = server
            .handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_vault_notes","arguments":{}}}))
            .await
            .unwrap();
        assert_eq!(ok["result"]["isError"], false);
    }
}
