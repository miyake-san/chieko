//! Servidor MCP de arquivos. Contrato: `docs/rust-migration/handoff-07-mcp-servers.md` §3.4.
//!
//! Mudanças deliberadas em relação ao Python:
//! - MCP-3: confinamento por [`kit_safe_path::safe_join`] (componentes + symlinks), não por
//!   prefixo de string;
//! - recusa de caminho vira `isError` (no Python era texto de sucesso `Permission denied: …`);
//! - MCP-10: `read_file` tem teto de [`MAX_READ_BYTES`];
//! - MCP-6: modo somente-leitura (`CHIEKO_READ_ONLY=1`) recusa `write_file`/`delete_file`;
//! - KB-12: `write_file` grava de forma atômica (`tmp` no mesmo diretório + `sync_all` + `rename`)
//!   e impõe teto defensivo [`MAX_WRITE_BYTES`].

use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use chieko_core::ChiekoConfig;
use kit_mcp::{
    Server, ServerInfo, ToolError, ToolHandler, ToolOutput, ToolSpec, blocking, parse_args,
};
use kit_safe_path::safe_join;
use serde::Deserialize;
use serde_json::{Value, json};

/// Tools do servidor (idênticas ao Python; o README só citava 3).
pub const TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "read_file",
        description: "Read a file from the allowed filesystem root.",
        input_schema: r#"{"type":"object","properties":{"path":{"type":"string","description":"Relative file path"}},"required":["path"]}"#,
        mutating: false,
    },
    ToolSpec {
        name: "write_file",
        description: "Write content to a file in the allowed filesystem root.",
        input_schema: r#"{"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"]}"#,
        mutating: true,
    },
    ToolSpec {
        name: "list_files",
        description: "List files in a directory under the allowed root.",
        input_schema: r#"{"type":"object","properties":{"path":{"type":"string","default":".","description":"Relative directory path"}}}"#,
        mutating: false,
    },
    ToolSpec {
        name: "delete_file",
        description: "Delete a file from the allowed filesystem root.",
        input_schema: r#"{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}"#,
        mutating: true,
    },
];

/// Identidade do servidor.
pub const INFO: ServerInfo = ServerInfo {
    name: "chieko-filesystem-server",
    version: env!("CARGO_PKG_VERSION"),
};

/// Teto de leitura (MCP-10): arquivos maiores são recusados em vez de inundar o contexto.
pub const MAX_READ_BYTES: u64 = 1_000_000;

/// Teto defensivo de escrita por arquivo (5 MiB).
pub const MAX_WRITE_BYTES: usize = 5 * 1024 * 1024;

#[derive(Deserialize)]
struct PathArgs {
    path: String,
}

#[derive(Deserialize)]
struct WriteArgs {
    path: String,
    content: String,
}

#[derive(Deserialize)]
struct ListArgs {
    #[serde(default = "dot")]
    path: String,
}

fn dot() -> String {
    ".".to_owned()
}

/// Operações de arquivo confinadas a `root` (já canonicalizada).
#[derive(Debug, Clone)]
pub struct FsHandler {
    root: PathBuf,
}

impl FsHandler {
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

    /// Execução síncrona (testável sem runtime).
    ///
    /// # Errors
    ///
    /// [`ToolError`] para caminhos recusados ou falhas de I/O.
    pub fn dispatch(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
        match name {
            "read_file" => {
                let a: PathArgs = parse_args(args)?;
                let path = self.resolve(&a.path)?;
                let size = fs::metadata(&path).map_err(ToolError::failed)?.len();
                if size > MAX_READ_BYTES {
                    return Err(ToolError::Failed(format!(
                        "file is {size} bytes, above the {MAX_READ_BYTES}-byte read limit"
                    )));
                }
                // UTF-8 estrito, como o Python: binário → erro.
                Ok(ToolOutput::text(
                    fs::read_to_string(&path).map_err(ToolError::failed)?,
                ))
            }
            "write_file" => {
                let a: WriteArgs = parse_args(args)?;
                let path = self.resolve(&a.path)?;
                if a.content.len() > MAX_WRITE_BYTES {
                    return Err(ToolError::Failed(format!(
                        "content is {} bytes, above the {MAX_WRITE_BYTES}-byte write limit",
                        a.content.len()
                    )));
                }
                if path == self.root || path.is_dir() {
                    return Err(ToolError::Failed(format!(
                        "Cannot write to directory '{}'.",
                        a.path
                    )));
                }
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(ToolError::failed)?;
                }
                write_atomic(&path, a.content.as_bytes()).map_err(ToolError::failed)?;
                let size = fs::metadata(&path).map_err(ToolError::failed)?.len();
                Ok(ToolOutput::text(format!("Written {size} bytes.")))
            }
            "list_files" => {
                let a: ListArgs = parse_args(args)?;
                let dir = self.resolve(&a.path)?;
                let mut paths: Vec<PathBuf> = fs::read_dir(&dir)
                    .map_err(ToolError::failed)?
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .collect();
                paths.sort();
                let entries: Vec<Value> = paths
                    .iter()
                    .map(|p| {
                        let is_dir = p.is_dir();
                        let size = (!is_dir && p.is_file())
                            .then(|| fs::metadata(p).map(|m| m.len()).ok())
                            .flatten();
                        json!({
                            "name": p.file_name().map(|n| n.to_string_lossy().into_owned()),
                            "type": if is_dir { "directory" } else { "file" },
                            "size": size,
                        })
                    })
                    .collect();
                ToolOutput::json(&entries)
            }
            "delete_file" => {
                let a: PathArgs = parse_args(args)?;
                let path = self.resolve(&a.path)?;
                if path == self.root {
                    return Err(ToolError::Failed(format!(
                        "Cannot delete directory '{}': delete_file only removes files.",
                        a.path
                    )));
                }
                let meta = match fs::symlink_metadata(&path) {
                    Ok(meta) => meta,
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        return Ok(ToolOutput::text(format!("File '{}' not found.", a.path)));
                    }
                    Err(err) => return Err(ToolError::failed(err)),
                };
                if meta.file_type().is_symlink() {
                    return Err(ToolError::Failed(format!(
                        "Permission denied: refused to follow symlink '{}'.",
                        a.path
                    )));
                }
                if meta.is_dir() {
                    return Err(ToolError::Failed(format!(
                        "Cannot delete directory '{}': delete_file only removes files.",
                        a.path
                    )));
                }
                fs::remove_file(&path).map_err(ToolError::failed)?;
                Ok(ToolOutput::text(format!("Deleted '{}'.", a.path)))
            }
            other => Ok(ToolOutput::text(format!("Unknown tool: {other}"))),
        }
    }
}

impl ToolHandler for FsHandler {
    async fn call(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
        let handler = self.clone();
        let name = name.to_owned();
        blocking(move || handler.dispatch(&name, args)).await
    }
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

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Monta o servidor confinado a `root` (padrão: o vault configurado).
///
/// # Errors
///
/// Falha ao criar/canonicalizar a raiz.
pub fn build(config: &ChiekoConfig, root: Option<&Path>) -> Result<Server<FsHandler>, BoxError> {
    config.ensure_dirs()?;
    let handler = FsHandler::new(root.unwrap_or(&config.vault_path))?;
    Ok(Server::new(INFO, TOOLS, handler).read_only(config.read_only))
}

/// [`build`] com a configuração do ambiente e a raiz padrão.
///
/// # Errors
///
/// Configuração inválida ou falha de [`build`].
pub fn build_from_env() -> Result<Server<FsHandler>, BoxError> {
    build(&ChiekoConfig::from_env()?, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, FsHandler) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("vault")).unwrap();
        let handler = FsHandler::new(&dir.path().join("vault")).unwrap();
        (dir, handler)
    }

    fn text(h: &FsHandler, name: &str, args: Value) -> String {
        h.dispatch(name, args).unwrap().as_str().to_owned()
    }

    #[test]
    fn table_is_valid() {
        kit_mcp::assert_tool_budget(TOOLS, 20).unwrap();
        kit_mcp::validate_tools(TOOLS).unwrap();
    }

    #[test]
    fn write_read_list_delete() {
        let (_d, h) = setup();
        assert_eq!(
            text(
                &h,
                "write_file",
                json!({"path":"notas/a.md","content":"olá"})
            ),
            "Written 4 bytes."
        );
        assert_eq!(text(&h, "read_file", json!({"path":"notas/a.md"})), "olá");

        let list: Value = serde_json::from_str(&text(&h, "list_files", json!({}))).unwrap();
        assert_eq!(
            list,
            json!([{"name":"notas","type":"directory","size":null}])
        );
        let inner: Value =
            serde_json::from_str(&text(&h, "list_files", json!({"path":"notas"}))).unwrap();
        assert_eq!(inner, json!([{"name":"a.md","type":"file","size":4}]));

        assert_eq!(
            text(&h, "delete_file", json!({"path":"notas/a.md"})),
            "Deleted 'notas/a.md'."
        );
        assert_eq!(
            text(&h, "delete_file", json!({"path":"notas/a.md"})),
            "File 'notas/a.md' not found."
        );
    }

    #[test]
    fn traversal_is_denied_for_every_tool_mcp3() {
        let (dir, h) = setup();
        // diretório irmão com o MESMO prefixo da raiz: o `startswith` do Python deixava passar
        fs::create_dir(dir.path().join("vault-evil")).unwrap();
        fs::write(dir.path().join("vault-evil/segredo.txt"), "x").unwrap();
        fs::write(dir.path().join("fora.txt"), "x").unwrap();

        for (tool, args) in [
            ("read_file", json!({"path":"../vault-evil/segredo.txt"})),
            ("read_file", json!({"path":"../fora.txt"})),
            ("read_file", json!({"path":"/etc/passwd"})),
            (
                "write_file",
                json!({"path":"../vault-evil/novo","content":"x"}),
            ),
            ("list_files", json!({"path":".."})),
            ("delete_file", json!({"path":"../fora.txt"})),
        ] {
            let err = h.dispatch(tool, args.clone()).unwrap_err();
            assert!(
                err.to_string().starts_with("Permission denied"),
                "{tool} {args}: {err}"
            );
        }
        assert!(
            dir.path().join("fora.txt").exists(),
            "nada foi apagado fora da raiz"
        );
        assert!(!dir.path().join("vault-evil/novo").exists());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_is_denied() {
        let (dir, h) = setup();
        fs::create_dir(dir.path().join("vault-evil")).unwrap();
        std::os::unix::fs::symlink(
            dir.path().join("vault-evil"),
            dir.path().join("vault/atalho"),
        )
        .unwrap();
        let err = h
            .dispatch("write_file", json!({"path":"atalho/x.txt","content":"x"}))
            .unwrap_err();
        assert!(err.to_string().starts_with("Permission denied"));
        assert!(!dir.path().join("vault-evil/x.txt").exists());
    }

    #[test]
    fn read_limit_and_binary_are_errors() {
        let (_d, h) = setup();
        let big = "a".repeat(usize::try_from(MAX_READ_BYTES).unwrap() + 1);
        text(&h, "write_file", json!({"path":"grande.txt","content":big}));
        assert!(
            h.dispatch("read_file", json!({"path":"grande.txt"}))
                .unwrap_err()
                .to_string()
                .contains("read limit")
        );

        fs::write(h.root.join("bin.dat"), [0xff, 0xfe, 0x00]).unwrap();
        assert!(h.dispatch("read_file", json!({"path":"bin.dat"})).is_err());
    }

    #[test]
    fn missing_file_is_an_error_and_unknown_tool_is_text() {
        let (_d, h) = setup();
        assert!(
            h.dispatch("read_file", json!({"path":"nao-existe.md"}))
                .is_err()
        );
        assert_eq!(text(&h, "nope", json!({})), "Unknown tool: nope");
    }

    #[tokio::test]
    async fn read_only_server_refuses_writes_and_deletes() {
        let (_d, h) = setup();
        let server = Server::new(INFO, TOOLS, h).read_only(true);
        for (tool, args) in [
            ("write_file", json!({"path":"a","content":"b"})),
            ("delete_file", json!({"path":"a"})),
        ] {
            let r = server
                .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool,"arguments":args}}))
                .await
                .unwrap();
            assert_eq!(r["result"]["isError"], true, "{tool}");
        }
        let ok = server
            .handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_files","arguments":{}}}))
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
        assert_eq!(
            text(
                &h,
                "write_file",
                json!({"path":"notas/a.txt","content":"v1"})
            ),
            "Written 2 bytes."
        );
        assert_eq!(
            text(
                &h,
                "write_file",
                json!({"path":"notas/a.txt","content":"versao-2"})
            ),
            "Written 8 bytes."
        );
        assert_eq!(
            text(&h, "read_file", json!({"path":"notas/a.txt"})),
            "versao-2"
        );
        assert!(tmp_leftovers(&h.root.join("notas")).is_empty());
        assert!(tmp_leftovers(&h.root).is_empty());

        // Falha no rename (alvo é diretório): erro e nenhum temporário remanescente.
        let dir_target = h.root.join("pasta");
        fs::create_dir(&dir_target).unwrap();
        assert!(write_atomic(&dir_target, b"conteudo").is_err());
        assert!(tmp_leftovers(&h.root).is_empty());

        // Via dispatch, tentar escrever sobre diretório ou "." falha sem tocar o pai da raiz.
        for bad in [".", "pasta"] {
            assert!(
                h.dispatch("write_file", json!({"path": bad, "content": "x"}))
                    .is_err(),
                "{bad}"
            );
        }
        assert!(tmp_leftovers(&h.root).is_empty());
        assert!(tmp_leftovers(h.root.parent().unwrap()).is_empty());
    }

    #[test]
    fn write_file_enforces_max_write_bytes() {
        let (_d, h) = setup();
        text(
            &h,
            "write_file",
            json!({"path":"existente.txt","content":"original"}),
        );

        let too_big = "a".repeat(MAX_WRITE_BYTES + 1);
        let err = h
            .dispatch(
                "write_file",
                json!({"path":"existente.txt","content":too_big}),
            )
            .unwrap_err();
        assert!(
            matches!(err, ToolError::Failed(ref msg) if msg.contains("write limit")),
            "erro inesperado: {err}"
        );
        assert_eq!(
            text(&h, "read_file", json!({"path":"existente.txt"})),
            "original"
        );

        let err = h
            .dispatch(
                "write_file",
                json!({"path":"novo.txt","content":"b".repeat(MAX_WRITE_BYTES + 1)}),
            )
            .unwrap_err();
        assert!(
            matches!(err, ToolError::Failed(ref msg) if msg.contains("write limit")),
            "erro inesperado: {err}"
        );
        assert!(!h.root.join("novo.txt").exists());
        assert!(tmp_leftovers(&h.root).is_empty());
    }

    #[test]
    fn delete_file_rejects_directories_with_clear_error() {
        let (_d, h) = setup();
        text(
            &h,
            "write_file",
            json!({"path":"pasta/dentro.txt","content":"x"}),
        );

        for target in ["pasta", ".", ""] {
            let err = h
                .dispatch("delete_file", json!({"path": target}))
                .unwrap_err();
            assert!(
                matches!(err, ToolError::Failed(ref msg) if msg.contains("Cannot delete directory")),
                "{target:?}: {err}"
            );
        }
        assert!(h.root.join("pasta/dentro.txt").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn delete_file_never_follows_symlink_outside_root_or_to_directory() {
        let (dir, h) = setup();
        let outside_file = dir.path().join("segredo.txt");
        fs::write(&outside_file, "intacto").unwrap();
        let outside_dir = dir.path().join("vault-evil");
        fs::create_dir(&outside_dir).unwrap();
        let outside_nested = outside_dir.join("alvo.txt");
        fs::write(&outside_nested, "intacto").unwrap();

        std::os::unix::fs::symlink(&outside_file, h.root.join("link-arquivo")).unwrap();
        std::os::unix::fs::symlink(&outside_dir, h.root.join("link-dir")).unwrap();
        std::os::unix::fs::symlink(
            dir.path().join("fantasma.txt"),
            h.root.join("link-quebrado"),
        )
        .unwrap();

        for path in [
            "link-arquivo",
            "link-dir",
            "link-dir/alvo.txt",
            "link-quebrado",
        ] {
            let err = h
                .dispatch("delete_file", json!({"path": path}))
                .unwrap_err();
            assert!(
                err.to_string().starts_with("Permission denied"),
                "{path}: {err}"
            );
        }
        assert!(outside_file.is_file());
        assert!(outside_nested.is_file());

        // Symlink interno apontando para diretório interno também é recusado como diretório.
        let inner_dir = h.root.join("sub");
        fs::create_dir(&inner_dir).unwrap();
        std::os::unix::fs::symlink(&inner_dir, h.root.join("atalho-sub")).unwrap();
        let err = h
            .dispatch("delete_file", json!({"path": "atalho-sub"}))
            .unwrap_err();
        assert!(
            matches!(err, ToolError::Failed(ref msg) if msg.contains("Cannot delete directory")),
            "erro inesperado: {err}"
        );
        assert!(inner_dir.is_dir());
    }
}
