//! Servidor MCP do vault Obsidian. Contrato: `docs/rust-migration/handoff-07-mcp-servers.md` §3.5.
//!
//! Mudanças deliberadas em relação ao Python:
//! - MCP-1/MCP-2: `filename` passa por [`kit_safe_path::safe_join`] (leitura **e** escrita);
//! - MCP-4: notas com data YAML sem aspas são legíveis (o Python quebrava no `json.dumps`);
//! - MCP-8: `search_vault` devolve `path` **relativo** ao vault, não o caminho absoluto do host;
//! - MCP-6: `write_vault_note` respeita o modo somente-leitura;
//! - MCP-10: `read_vault_note` recusa notas acima de [`MAX_READ_BYTES`] e `search_vault` pula notas
//!   acima desse teto para evitar OOM;
//! - KB-12: `write_vault_note` grava de forma atômica (`tmp` no mesmo diretório + `sync_all` +
//!   `rename`) e impõe teto defensivo [`MAX_WRITE_BYTES`].
//!
//! Se esta superfície for fundida ao `chieko-mcp-filesystem` (D-mcp-3), o `safe_join` já é comum.

use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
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

/// Teto de leitura (MCP-10): notas maiores são recusadas em vez de inundar o contexto ou a memória.
pub const MAX_READ_BYTES: u64 = 1_000_000;

/// Teto defensivo de escrita por nota (5 MiB).
pub const MAX_WRITE_BYTES: usize = 5 * 1024 * 1024;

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
                let Ok(meta) = fs::metadata(&path) else {
                    return Ok(ToolOutput::text(format!(
                        "Note '{}' not found.",
                        a.filename
                    )));
                };
                if !meta.is_file() {
                    return Ok(ToolOutput::text(format!(
                        "Note '{}' not found.",
                        a.filename
                    )));
                }
                let size = meta.len();
                if size > MAX_READ_BYTES {
                    return Err(ToolError::Failed(format!(
                        "note is {size} bytes, above the {MAX_READ_BYTES}-byte read limit"
                    )));
                }
                let text = fs::read_to_string(&path).map_err(ToolError::failed)?;
                let doc = kit_frontmatter::parse(&text).map_err(ToolError::failed)?;
                ToolOutput::json(&json!({"frontmatter": doc.meta, "content": doc.body}))
            }
            "write_vault_note" => {
                let a: WriteArgs = parse_args(args)?;
                let path = self.resolve(&a.filename)?;
                if a.content.len() > MAX_WRITE_BYTES {
                    return Err(ToolError::Failed(format!(
                        "content is {} bytes, above the {MAX_WRITE_BYTES}-byte write limit",
                        a.content.len()
                    )));
                }
                if path == self.root || path.is_dir() {
                    return Err(ToolError::Failed(format!(
                        "Cannot write to directory '{}'.",
                        a.filename
                    )));
                }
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
                let rendered = kit_frontmatter::render(&Document {
                    meta,
                    body: a.content,
                });
                if rendered.len() > MAX_WRITE_BYTES {
                    return Err(ToolError::Failed(format!(
                        "note is {} bytes, above the {MAX_WRITE_BYTES}-byte write limit",
                        rendered.len()
                    )));
                }
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(ToolError::failed)?;
                }
                write_atomic(&path, rendered.as_bytes()).map_err(ToolError::failed)?;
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
                        // MCP-10: pula notas acima do teto para evitar OOM.
                        let within_limit = fs::metadata(p)
                            .map(|m| m.len() <= MAX_READ_BYTES)
                            .unwrap_or(false);
                        if !within_limit {
                            return false;
                        }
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

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Grava em arquivo temporário no mesmo diretório, executa `sync_all` e substitui o destino via
/// `rename` (atômico em POSIX — KB-12), removendo o temporário em caso de erro.
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "target path has no parent directory",
        )
    })?;
    let (tmp_path, mut file) = create_temp_file(parent)?;

    let result = (|| -> io::Result<()> {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, path)
    })();

    if let Err(err) = result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn create_temp_file(parent: &Path) -> io::Result<(PathBuf, fs::File)> {
    let pid = std::process::id();
    for _ in 0..64 {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".chieko-tmp-{pid}-{seq}.tmp"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate unique temporary file",
    ))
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

    fn tmp_leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".chieko-tmp-") || name.ends_with(".tmp"))
            .collect()
    }

    #[test]
    fn atomic_write_overwrites_cleanly_and_cleans_up_on_error() {
        let (_d, h) = setup();
        h.dispatch(
            "write_vault_note",
            json!({"filename":"sub/nota.md","content":"v1","title":"V1"}),
        )
        .unwrap();
        h.dispatch(
            "write_vault_note",
            json!({"filename":"sub/nota.md","content":"v2","title":"V2"}),
        )
        .unwrap();

        let note = json_of(&h, "read_vault_note", json!({"filename":"sub/nota.md"}));
        assert_eq!(note["content"], "v2");
        assert_eq!(note["frontmatter"]["title"], "V2");
        assert!(tmp_leftovers(&h.root.join("sub")).is_empty());
        assert!(tmp_leftovers(&h.root).is_empty());

        // Falha no rename (alvo é diretório): erro e nenhum temporário remanescente.
        let dir_target = h.root.join("pasta");
        fs::create_dir(&dir_target).unwrap();
        assert!(write_atomic(&dir_target, b"conteudo").is_err());
        assert!(tmp_leftovers(&h.root).is_empty());

        // Via dispatch, tentar escrever sobre diretório ou "." falha sem tocar o pai do vault.
        for bad in [".", "pasta"] {
            assert!(
                h.dispatch("write_vault_note", json!({"filename": bad, "content": "x"}))
                    .is_err(),
                "{bad}"
            );
        }
        assert!(tmp_leftovers(&h.root).is_empty());
        assert!(tmp_leftovers(h.root.parent().unwrap()).is_empty());
    }

    #[test]
    fn read_vault_note_enforces_max_read_bytes_mcp10() {
        let (_d, h) = setup();
        let exact = "a".repeat(usize::try_from(MAX_READ_BYTES).unwrap());
        fs::write(h.root.join("limite.md"), &exact).unwrap();
        let ok = json_of(&h, "read_vault_note", json!({"filename":"limite.md"}));
        assert_eq!(ok["content"].as_str().unwrap().len(), exact.len());

        let oversized = "a".repeat(usize::try_from(MAX_READ_BYTES).unwrap() + 1);
        fs::write(h.root.join("grande.md"), &oversized).unwrap();
        let err = h
            .dispatch("read_vault_note", json!({"filename":"grande.md"}))
            .unwrap_err();
        assert!(
            matches!(err, ToolError::Failed(ref msg) if msg.contains("read limit")),
            "erro inesperado: {err}"
        );
    }

    #[test]
    fn search_vault_skips_notes_above_max_read_bytes() {
        let (_d, h) = setup();
        fs::write(h.root.join("pequena.md"), "termo agulha aqui").unwrap();
        let mut big = "x".repeat(usize::try_from(MAX_READ_BYTES).unwrap());
        big.push_str(" agulha");
        fs::write(h.root.join("gigante.md"), &big).unwrap();

        let hits = json_of(&h, "search_vault", json!({"query":"agulha"}));
        assert_eq!(hits, json!([{"name":"pequena.md","path":"pequena.md"}]));
    }

    #[test]
    fn write_vault_note_enforces_max_write_bytes() {
        let (_d, h) = setup();
        h.dispatch(
            "write_vault_note",
            json!({"filename":"existente.md","content":"original"}),
        )
        .unwrap();

        let too_big = "a".repeat(MAX_WRITE_BYTES + 1);
        let err = h
            .dispatch(
                "write_vault_note",
                json!({"filename":"existente.md","content":too_big}),
            )
            .unwrap_err();
        assert!(
            matches!(err, ToolError::Failed(ref msg) if msg.contains("write limit")),
            "erro inesperado: {err}"
        );
        // Conteúdo anterior preservado.
        assert_eq!(
            json_of(&h, "read_vault_note", json!({"filename":"existente.md"}))["content"],
            "original"
        );

        // Frontmatter + conteúdo ultrapassando o teto também é recusado.
        let near_limit = "b".repeat(MAX_WRITE_BYTES - 4);
        let err = h
            .dispatch(
                "write_vault_note",
                json!({"filename":"nova.md","title":"Titulo grande","content":near_limit}),
            )
            .unwrap_err();
        assert!(
            matches!(err, ToolError::Failed(ref msg) if msg.contains("write limit")),
            "erro inesperado: {err}"
        );
        assert!(!h.root.join("nova.md").exists());
        assert!(tmp_leftovers(&h.root).is_empty());
    }
}
