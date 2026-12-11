use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio},
};

use chieko_mcp_obsidian::{INFO, TOOLS};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_chieko-obsidian-server");
const PV: &str = "io.modelcontextprotocol/protocolVersion";
const CC: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

struct StdioClient {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

struct Finished {
    status: ExitStatus,
    trailing_stdout: String,
    stderr: String,
}

impl StdioClient {
    fn spawn(root: &Path, read_only: bool) -> io::Result<Self> {
        let mut child = Command::new(BIN)
            .env("CHIEKO_VAULT_PATH", root.join("vault"))
            .env("CHIEKO_DB_PATH", root.join("chieko.db"))
            .env("CHIEKO_OBSIDIAN_VAULT_PATH", root.join("obsidian"))
            .env("CHIEKO_READ_ONLY", if read_only { "1" } else { "0" })
            .env("RUST_LOG", "debug")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("missing child stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("missing child stdout"))?;

        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
        })
    }

    fn send_raw(&mut self, msg: &Value) -> io::Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| io::Error::other("stdin already closed"))?;
        writeln!(stdin, "{msg}")?;
        stdin.flush()
    }

    fn request(&mut self, msg: &Value) -> io::Result<Value> {
        self.send_raw(msg)?;
        let mut line = String::new();
        let bytes = self.stdout.read_line(&mut line)?;
        if bytes == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "server closed stdout before responding",
            ));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        let frame: Value = serde_json::from_str(trimmed).map_err(|err| {
            io::Error::new(io::ErrorKind::InvalidData, format!("{err}: {line:?}"))
        })?;
        if !frame.is_object() || frame["jsonrpc"] != "2.0" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("non-JSON-RPC line on stdout: {line:?}"),
            ));
        }
        Ok(frame)
    }

    fn notify(&mut self, msg: &Value) -> io::Result<()> {
        self.send_raw(msg)
    }

    fn finish(mut self) -> io::Result<Finished> {
        drop(self.stdin.take());

        let mut trailing_stdout = String::new();
        self.stdout.read_to_string(&mut trailing_stdout)?;

        let mut stderr = String::new();
        if let Some(mut err_pipe) = self.child.stderr.take() {
            err_pipe.read_to_string(&mut stderr)?;
        }

        let status = self.child.wait()?;
        Ok(Finished {
            status,
            trailing_stdout,
            stderr,
        })
    }
}

fn modern_request(id: u64, method: &str, extra: Value) -> Value {
    let mut params = json!({ "_meta": { PV: "2026-07-28", CC: {} } });
    if let (Some(target), Some(source)) = (params.as_object_mut(), extra.as_object()) {
        target.extend(source.clone());
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    })
}

#[test]
fn modern_era_discover_list_call_and_unsupported_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut client = StdioClient::spawn(dir.path(), false).unwrap();

    // server/discover
    let discover = client
        .request(&modern_request(1, "server/discover", json!({})))
        .unwrap();
    assert_eq!(discover["id"], 1);
    assert_eq!(discover["result"]["resultType"], "complete");
    let versions = discover["result"]["supportedVersions"].as_array().unwrap();
    assert!(versions.contains(&json!("2026-07-28")));
    assert!(versions.contains(&json!("2025-06-18")));
    assert!(discover["result"]["capabilities"]["tools"].is_object());
    assert_eq!(discover["result"]["_meta"][SERVER_INFO]["name"], INFO.name);

    // tools/list
    let list = client
        .request(&modern_request(2, "tools/list", json!({})))
        .unwrap();
    assert_eq!(list["id"], 2);
    assert_eq!(list["result"]["resultType"], "complete");
    let listed = list["result"]["tools"].as_array().unwrap();
    assert_eq!(listed.len(), TOOLS.len());
    for (actual, spec) in listed.iter().zip(TOOLS) {
        assert_eq!(actual["name"], spec.name);
        assert_eq!(actual["annotations"]["readOnlyHint"], !spec.mutating);
        assert!(actual["inputSchema"].get("$schema").is_none());
    }

    // write -> read -> search -> list
    let write = client
        .request(&modern_request(
            3,
            "tools/call",
            json!({
                "name": "write_vault_note",
                "arguments": {
                    "filename": "Nota.md",
                    "title": "Nota",
                    "tags": ["rust"],
                    "content": "Corpo com [[Link]]"
                }
            }),
        ))
        .unwrap();
    assert_eq!(write["id"], 3);
    assert_eq!(write["result"]["resultType"], "complete");
    assert_eq!(write["result"]["isError"], false);
    assert_eq!(
        write["result"]["content"][0]["text"],
        "Written 'Nota.md' to vault."
    );

    let read = client
        .request(&modern_request(
            4,
            "tools/call",
            json!({"name": "read_vault_note", "arguments": {"filename": "Nota.md"}}),
        ))
        .unwrap();
    assert_eq!(read["id"], 4);
    assert_eq!(read["result"]["resultType"], "complete");
    assert_eq!(read["result"]["isError"], false);
    let note: Value =
        serde_json::from_str(read["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(note["content"], "Corpo com [[Link]]");
    assert_eq!(note["frontmatter"]["title"], "Nota");
    assert_eq!(note["frontmatter"]["tags"], json!(["rust"]));

    let search = client
        .request(&modern_request(
            5,
            "tools/call",
            json!({"name": "search_vault", "arguments": {"query": "link"}}),
        ))
        .unwrap();
    assert_eq!(search["id"], 5);
    assert_eq!(search["result"]["resultType"], "complete");
    assert_eq!(search["result"]["isError"], false);
    let hits: Value =
        serde_json::from_str(search["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(hits, json!([{"name": "Nota.md", "path": "Nota.md"}]));

    let list_notes = client
        .request(&modern_request(
            6,
            "tools/call",
            json!({"name": "list_vault_notes", "arguments": {}}),
        ))
        .unwrap();
    assert_eq!(list_notes["id"], 6);
    assert_eq!(list_notes["result"]["resultType"], "complete");
    assert_eq!(list_notes["result"]["isError"], false);
    let notes: Value =
        serde_json::from_str(list_notes["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(notes.as_array().unwrap().len(), 1);
    assert_eq!(notes[0]["name"], "Nota.md");

    // Unsupported protocol version (-32022)
    let unsupported = client
        .request(&json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/list",
            "params": { "_meta": { PV: "2099-01-01", CC: {} } }
        }))
        .unwrap();
    assert_eq!(unsupported["id"], 7);
    assert_eq!(
        unsupported["error"]["code"],
        kit_mcp::UNSUPPORTED_PROTOCOL_VERSION
    );
    assert_eq!(unsupported["error"]["data"]["requested"], "2099-01-01");
    assert!(
        unsupported["error"]["data"]["supported"]
            .as_array()
            .unwrap()
            .contains(&json!("2026-07-28"))
    );

    let finished = client.finish().unwrap();
    assert!(finished.status.success(), "stderr: {}", finished.stderr);
    assert!(
        finished.trailing_stdout.is_empty(),
        "unexpected stdout bytes: {:?}",
        finished.trailing_stdout
    );
}

#[test]
fn legacy_era_initialize_2025_06_18_list_and_call() {
    let dir = tempfile::tempdir().unwrap();
    let mut client = StdioClient::spawn(dir.path(), false).unwrap();

    let init = client
        .request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "stdio-test", "version": "0.1.0" }
            }
        }))
        .unwrap();
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], INFO.name);
    assert!(init["result"].get("resultType").is_none());

    client
        .notify(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .unwrap();

    let list = client
        .request(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }))
        .unwrap();
    assert_eq!(list["id"], 2);
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 4);
    assert!(list["result"].get("resultType").is_none());

    let write = client
        .request(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "write_vault_note",
                "arguments": { "filename": "legacy.md", "content": "legado" }
            }
        }))
        .unwrap();
    assert_eq!(write["id"], 3);
    assert_eq!(write["result"]["isError"], false);
    assert_eq!(
        write["result"]["content"][0]["text"],
        "Written 'legacy.md' to vault."
    );
    assert!(write["result"].get("resultType").is_none());

    let list_notes = client
        .request(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "list_vault_notes",
                "arguments": {}
            }
        }))
        .unwrap();
    assert_eq!(list_notes["id"], 4);
    assert_eq!(list_notes["result"]["isError"], false);
    let notes: Value =
        serde_json::from_str(list_notes["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(notes.as_array().unwrap().len(), 1);
    assert_eq!(notes[0]["name"], "legacy.md");

    let finished = client.finish().unwrap();
    assert!(finished.status.success(), "stderr: {}", finished.stderr);
    assert!(
        finished.trailing_stdout.is_empty(),
        "unexpected stdout bytes: {:?}",
        finished.trailing_stdout
    );
}

#[test]
fn read_only_env_blocks_write_vault_note_and_allows_reads() {
    let dir = tempfile::tempdir().unwrap();
    let obsidian = dir.path().join("obsidian");
    fs::create_dir_all(&obsidian).unwrap();
    fs::write(
        obsidian.join("salva.md"),
        "---\ntitle: Salva\n---\nconteudo",
    )
    .unwrap();

    let mut client = StdioClient::spawn(dir.path(), true).unwrap();

    let blocked = client
        .request(&modern_request(
            1,
            "tools/call",
            json!({
                "name": "write_vault_note",
                "arguments": { "filename": "nova.md", "content": "bloqueado" }
            }),
        ))
        .unwrap();
    assert_eq!(blocked["result"]["isError"], true);

    let read = client
        .request(&modern_request(
            2,
            "tools/call",
            json!({"name": "read_vault_note", "arguments": {"filename": "salva.md"}}),
        ))
        .unwrap();
    assert_eq!(read["result"]["isError"], false);
    let note: Value =
        serde_json::from_str(read["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(note["content"], "conteudo");
    assert_eq!(note["frontmatter"]["title"], "Salva");

    let search = client
        .request(&modern_request(
            3,
            "tools/call",
            json!({"name": "search_vault", "arguments": {"query": "conteudo"}}),
        ))
        .unwrap();
    assert_eq!(search["result"]["isError"], false);
    let hits: Value =
        serde_json::from_str(search["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(hits, json!([{"name": "salva.md", "path": "salva.md"}]));

    let list = client
        .request(&modern_request(
            4,
            "tools/call",
            json!({"name": "list_vault_notes", "arguments": {}}),
        ))
        .unwrap();
    assert_eq!(list["result"]["isError"], false);

    let finished = client.finish().unwrap();
    assert!(finished.status.success(), "stderr: {}", finished.stderr);
    assert!(finished.trailing_stdout.is_empty());
    assert!(!obsidian.join("nova.md").exists());
}

#[test]
fn traversal_returns_is_error_over_stdio() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("segredo.md");
    fs::write(&outside, "confidencial").unwrap();

    let mut client = StdioClient::spawn(dir.path(), false).unwrap();

    for (id, tool, args) in [
        (1, "read_vault_note", json!({"filename": "../segredo.md"})),
        (
            2,
            "write_vault_note",
            json!({"filename": "../pwned.md", "content": "x"}),
        ),
        (3, "read_vault_note", json!({"filename": "/etc/passwd"})),
    ] {
        let frame = client
            .request(&modern_request(
                id,
                "tools/call",
                json!({"name": tool, "arguments": args}),
            ))
            .unwrap();
        assert_eq!(frame["result"]["isError"], true, "{tool}");
        let msg = frame["result"]["content"][0]["text"].as_str().unwrap();
        assert!(msg.starts_with("Permission denied"), "{tool}: {msg}");
    }

    let finished = client.finish().unwrap();
    assert!(finished.status.success(), "stderr: {}", finished.stderr);
    assert!(finished.trailing_stdout.is_empty());

    assert_eq!(fs::read_to_string(&outside).unwrap(), "confidencial");
    assert!(!dir.path().join("pwned.md").exists());
}

#[test]
fn clean_exit_on_immediate_eof_and_after_discover() {
    let dir = tempfile::tempdir().unwrap();

    let empty = StdioClient::spawn(dir.path(), false)
        .unwrap()
        .finish()
        .unwrap();
    assert!(empty.status.success(), "stderr: {}", empty.stderr);
    assert!(empty.trailing_stdout.is_empty());

    let mut probe = StdioClient::spawn(dir.path(), false).unwrap();
    let resp = probe
        .request(&modern_request(1, "server/discover", json!({})))
        .unwrap();
    assert_eq!(resp["result"]["resultType"], "complete");
    let finished = probe.finish().unwrap();
    assert!(finished.status.success(), "stderr: {}", finished.stderr);
    assert!(finished.trailing_stdout.is_empty());
}
