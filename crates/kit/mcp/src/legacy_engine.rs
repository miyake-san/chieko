//! Engine legado em Rust puro (mantido atrás de `--no-default-features` durante a transição
//! da ADR-012 etapa 5.4 para rollback imediato caso necessário).

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use crate::{
    ALL_SUPPORTED_PROTOCOLS, META_CLIENT_CAPABILITIES, META_PROTOCOL_VERSION, META_SERVER_INFO,
    MODERN_PROTOCOLS, SUPPORTED_PROTOCOLS, Server, ToolHandler, UNSUPPORTED_PROTOCOL_VERSION,
    rpc_error,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Era {
    Legacy,
    Modern,
}

impl Era {
    fn stamp(self, mut result: Value) -> Value {
        if self == Self::Modern
            && let Some(object) = result.as_object_mut()
        {
            object.insert("resultType".to_owned(), json!("complete"));
        }
        result
    }
}

impl<H: ToolHandler + Sync> Server<H> {
    pub(crate) async fn handle_impl(&self, message: Value) -> Option<Value> {
        let Some(object) = message.as_object() else {
            return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
        };
        let id = object.get("id").cloned();
        let method = object
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let params = object.get("params").cloned().unwrap_or(Value::Null);

        let id = id?;
        let era = match era_of(&id, method, &params) {
            Ok(era) => era,
            Err(rejection) => return Some(*rejection),
        };
        Some(match method {
            "initialize" => rpc_result(id, self.initialize(&params)),
            "server/discover" => rpc_result(id, self.discover()),
            "ping" => rpc_result(id, era.stamp(json!({}))),
            "tools/list" => rpc_result(id, era.stamp(self.list_tools())),
            "tools/call" => match self.call_tool(&params).await {
                Ok(result) => rpc_result(id, era.stamp(result)),
                Err(message) => rpc_error(id, -32602, &message),
            },
            "" => rpc_error(id, -32600, "Invalid Request"),
            other => rpc_error(id, -32601, &format!("Method not found: {other}")),
        })
    }

    fn discover(&self) -> Value {
        json!({
            "resultType": "complete",
            "supportedVersions": ALL_SUPPORTED_PROTOCOLS,
            "capabilities": { "tools": {} },
            "_meta": {
                META_SERVER_INFO: { "name": self.info.name, "version": self.info.version },
            },
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let requested = params.get("protocolVersion").and_then(Value::as_str);
        let version = requested
            .filter(|v| SUPPORTED_PROTOCOLS.contains(v))
            .unwrap_or(SUPPORTED_PROTOCOLS[SUPPORTED_PROTOCOLS.len() - 1]);
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": self.info.name, "version": self.info.version },
        })
    }

    fn list_tools(&self) -> Value {
        let tools: Vec<Value> = self
            .tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "inputSchema": serde_json::from_str::<Value>(t.input_schema)
                        .unwrap_or_else(|_| json!({"type": "object"})),
                    "annotations": { "readOnlyHint": !t.mutating },
                })
            })
            .collect();
        json!({ "tools": tools })
    }

    async fn call_tool(&self, params: &Value) -> Result<Value, String> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing tool name".to_owned())?;
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        let Some(spec) = self.tools.iter().find(|t| t.name == name) else {
            return Ok(tool_result(&format!("Unknown tool: {name}"), false));
        };
        if self.read_only && spec.mutating {
            return Ok(tool_result(
                &format!("Read-only mode: '{name}' is disabled."),
                true,
            ));
        }
        Ok(match self.handler.call(name, args).await {
            Ok(output) => tool_result(output.as_str(), false),
            Err(err) => tool_result(&err.to_string(), true),
        })
    }

    pub(crate) async fn serve_impl<R, W>(&self, reader: R, mut writer: W) -> std::io::Result<()>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut lines = reader.lines();
        while let Some(line) = lines.next_line().await? {
            if line.trim().is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<Value>(&line) {
                Ok(message) => self.handle_impl(message).await,
                Err(_) => Some(rpc_error(Value::Null, -32700, "Parse error")),
            };
            if let Some(reply) = reply {
                let mut frame = reply.to_string();
                frame.push('\n');
                writer.write_all(frame.as_bytes()).await?;
                writer.flush().await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn serve_stdio_impl(&self) -> std::io::Result<()> {
        self.serve_impl(
            tokio::io::BufReader::new(tokio::io::stdin()),
            tokio::io::stdout(),
        )
        .await
    }
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn era_of(id: &Value, method: &str, params: &Value) -> Result<Era, Box<Value>> {
    if method == "initialize" {
        return Ok(Era::Legacy);
    }
    let Some(meta) = params.get("_meta").and_then(Value::as_object) else {
        return Ok(Era::Legacy);
    };
    let Some(version) = meta.get(META_PROTOCOL_VERSION) else {
        return Ok(Era::Legacy);
    };
    let Some(version) = version.as_str() else {
        return Err(Box::new(rpc_error(
            id.clone(),
            -32602,
            &format!("_meta.{META_PROTOCOL_VERSION} must be a string"),
        )));
    };
    if !MODERN_PROTOCOLS.contains(&version) {
        return Err(Box::new(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": UNSUPPORTED_PROTOCOL_VERSION,
                "message": "Unsupported protocol version",
                "data": { "supported": ALL_SUPPORTED_PROTOCOLS, "requested": version },
            },
        })));
    }
    if method != "server/discover" && !meta.contains_key(META_CLIENT_CAPABILITIES) {
        return Err(Box::new(rpc_error(
            id.clone(),
            -32602,
            &format!("missing required _meta field: {META_CLIENT_CAPABILITIES}"),
        )));
    }
    Ok(Era::Modern)
}

fn tool_result(text: &str, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}
