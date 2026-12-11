use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio},
};

use chieko_mcp_filesystem::{INFO, TOOLS};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_chieko-filesystem-server");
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
        // Closing stdin sends EOF to the server.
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

    // write -> read -> delete
    let write = client
        .request(&modern_request(
            3,
            "tools/call",
            json!({"name": "write_file", "arguments": {"path": "sub/hello.txt", "content": "olá"}}),
        ))
        .unwrap();
    assert_eq!(write["id"], 3);
    assert_eq!(write["result"]["resultType"], "complete");
    assert_eq!(write["result"]["isError"], false);
    assert_eq!(write["result"]["content"][0]["text"], "Written 4 bytes.");

    let read = client
        .request(&modern_request(
            4,
            "tools/call",
            json!({"name": "read_file", "arguments": {"path": "sub/hello.txt"}}),
        ))
        .unwrap();
    assert_eq!(read["id"], 4);
    assert_eq!(read["result"]["resultType"], "complete");
    assert_eq!(read["result"]["isError"], false);
    assert_eq!(read["result"]["content"][0]["text"], "olá");

    let del = client
        .request(&modern_request(
            5,
            "tools/call",
            json!({"name": "delete_file", "arguments": {"path": "sub/hello.txt"}}),
        ))
        .unwrap();
    assert_eq!(del["id"], 5);
    assert_eq!(del["result"]["resultType"], "complete");
    assert_eq!(del["result"]["isError"], false);
    assert_eq!(
        del["result"]["content"][0]["text"],
        "Deleted 'sub/hello.txt'."
    );

    // Unsupported protocol version (-32022)
    let unsupported = client
        .request(&json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/list",
            "params": { "_meta": { PV: "2099-01-01", CC: {} } }
        }))
        .unwrap();
    assert_eq!(unsupported["id"], 6);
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
                "name": "write_file",
                "arguments": { "path": "legacy.txt", "content": "ok" }
            }
        }))
        .unwrap();
    assert_eq!(write["id"], 3);
    assert_eq!(write["result"]["isError"], false);
    assert_eq!(write["result"]["content"][0]["text"], "Written 2 bytes.");
    assert!(write["result"].get("resultType").is_none());

    let listed_resp = client
        .request(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "list_files",
                "arguments": {}
            }
        }))
        .unwrap();
    assert_eq!(listed_resp["id"], 4);
    assert_eq!(listed_resp["result"]["isError"], false);
    let listed: Value = serde_json::from_str(
        listed_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        listed,
        json!([{"name": "legacy.txt", "type": "file", "size": 2}])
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
fn read_only_env_blocks_mutating_tools_and_allows_reads() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("keep.txt"), "preservado").unwrap();

    let mut client = StdioClient::spawn(dir.path(), true).unwrap();

    let blocked_write = client
        .request(&modern_request(
            1,
            "tools/call",
            json!({"name": "write_file", "arguments": {"path": "blocked.txt", "content": "x"}}),
        ))
        .unwrap();
    assert_eq!(blocked_write["result"]["isError"], true);

    let blocked_delete = client
        .request(&modern_request(
            2,
            "tools/call",
            json!({"name": "delete_file", "arguments": {"path": "keep.txt"}}),
        ))
        .unwrap();
    assert_eq!(blocked_delete["result"]["isError"], true);

    let read = client
        .request(&modern_request(
            3,
            "tools/call",
            json!({"name": "read_file", "arguments": {"path": "keep.txt"}}),
        ))
        .unwrap();
    assert_eq!(read["result"]["isError"], false);
    assert_eq!(read["result"]["content"][0]["text"], "preservado");

    let list = client
        .request(&modern_request(
            4,
            "tools/call",
            json!({"name": "list_files", "arguments": {}}),
        ))
        .unwrap();
    assert_eq!(list["result"]["isError"], false);

    let finished = client.finish().unwrap();
    assert!(finished.status.success(), "stderr: {}", finished.stderr);
    assert!(finished.trailing_stdout.is_empty());

    assert!(!vault.join("blocked.txt").exists());
    assert_eq!(
        fs::read_to_string(vault.join("keep.txt")).unwrap(),
        "preservado"
    );
}

#[test]
fn traversal_and_directory_delete_return_is_error_over_stdio() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    fs::create_dir_all(vault.join("pasta")).unwrap();
    let outside = dir.path().join("segredo.txt");
    fs::write(&outside, "confidencial").unwrap();

    let mut client = StdioClient::spawn(dir.path(), false).unwrap();

    for (id, tool, args) in [
        (1, "read_file", json!({"path": "../segredo.txt"})),
        (
            2,
            "write_file",
            json!({"path": "../pwned.txt", "content": "x"}),
        ),
        (3, "delete_file", json!({"path": "../segredo.txt"})),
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

    let del_dir = client
        .request(&modern_request(
            4,
            "tools/call",
            json!({"name": "delete_file", "arguments": {"path": "pasta"}}),
        ))
        .unwrap();
    assert_eq!(del_dir["result"]["isError"], true);
    let dir_err = del_dir["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        dir_err.contains("Cannot delete directory"),
        "dir_err: {dir_err}"
    );

    let finished = client.finish().unwrap();
    assert!(finished.status.success(), "stderr: {}", finished.stderr);
    assert!(finished.trailing_stdout.is_empty());

    assert_eq!(fs::read_to_string(&outside).unwrap(), "confidencial");
    assert!(!dir.path().join("pwned.txt").exists());
    assert!(vault.join("pasta").is_dir());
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
