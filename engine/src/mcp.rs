//! A Model Context Protocol server, so an agent can drive GetWort.
//!
//! Prism ships one; this is GetWort's version, and it is deliberately a *thin*
//! adapter: every tool maps to a REST call the UI already makes, so the engine
//! keeps one source of truth and an agent gets exactly the powers a person has.
//! Nothing here starts by itself — `getwort mcp` is an explicit opt-in, and it
//! talks to a local engine with the same bearer token.
//!
//! Transport: newline-delimited JSON-RPC 2.0 on stdin/stdout (the MCP stdio
//! transport). Protocol version: 2024-11-05.

use std::future::Future;
use std::pin::Pin;

use serde_json::{json, Value};

/// The protocol revision this server speaks.
pub const PROTOCOL_VERSION: &str = "2024-11-05";

type Answer<'a> = Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;

/// Whatever answers tool calls: the REST client in real use, a fake in tests.
pub trait Engine {
    fn call<'a>(&'a self, tool: &'a str, arguments: &'a Value) -> Answer<'a>;
}

/// The tools an agent can see. Names are stable API: renaming one breaks a
/// prompt somewhere, so they are chosen once and documented.
pub fn tools() -> Value {
    json!([
        {
            "name": "add_download",
            "description": "Queue a URL in GetWort. Returns the created download (id, fileName, status).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "http(s) link to the file" },
                    "dir": { "type": "string", "description": "folder to save into (default: the configured one)" },
                    "fileName": { "type": "string" },
                    "connections": { "type": "integer", "minimum": 1, "maximum": 32 },
                    "priority": { "type": "integer", "enum": [0, 1, 2], "description": "0 high, 1 normal, 2 low" },
                    "paused": { "type": "boolean", "description": "queue it without starting" },
                    "checksum": { "type": "string", "description": "SHA-256/1 or MD5 to verify after the download" }
                },
                "required": ["url"]
            }
        },
        {
            "name": "hf_add",
            "description": "Queue a file from a Hugging Face repository, by name (hf:owner/repo/file) or link. Gated repositories need a token in Settings.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": { "type": "string", "description": "hf:owner/repo/path, or a huggingface.co link" },
                    "path": { "type": "string", "description": "file inside the repository, when the input is only a repository" },
                    "dir": { "type": "string" }
                },
                "required": ["input"]
            }
        },
        {
            "name": "list_downloads",
            "description": "The queue, newest first. Filter by status: downloading, paused, completed, failed, queued.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "status": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                }
            }
        },
        {
            "name": "check_link",
            "description": "Probe a link without downloading: status, size, range support, latency.",
            "inputSchema": {
                "type": "object",
                "properties": { "url": { "type": "string" } },
                "required": ["url"]
            }
        },
        {
            "name": "server_limits",
            "description": "What GetWort has learned about each server: sockets in use, learned limits, parked hosts.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "hash_file",
            "description": "Hash a finished file (sha256, sha1 or md5) — the same code File DNA uses.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "algorithm": { "type": "string", "enum": ["sha256", "sha1", "md5"] }
                },
                "required": ["path"]
            }
        }
    ])
}

fn tool_names() -> Vec<&'static str> {
    vec![
        "add_download",
        "hf_add",
        "list_downloads",
        "check_link",
        "server_limits",
        "hash_file",
    ]
}

/// JSON-RPC errors are called `failure` on purpose: a helper named `error` is
/// shadowed by every `Err(error)` binding, and that mistake is caught late.
fn failure(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() },
    })
}

fn result(id: Value, value: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": value })
}

/// One connection: feed it lines, it writes answers.
pub struct Server<E: Engine> {
    engine: E,
    version: &'static str,
}

impl<E: Engine> Server<E> {
    pub fn new(engine: E, version: &'static str) -> Self {
        Self { engine, version }
    }

    /// Handle one line of stdin. `None` means "say nothing" (notifications).
    pub async fn handle_line(&mut self, line: &str) -> Option<String> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let request: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => {
                return Some(
                    failure(Value::Null, -32700, format!("That is not JSON: {error}")).to_string(),
                )
            }
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let params = request.get("params").cloned().unwrap_or(Value::Null);

        // Notifications have no id and are never answered.
        if request.get("id").is_none() && method.starts_with("notifications/") {
            return None;
        }

        let answer = match method.as_str() {
            "initialize" => result(
                id,
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "getwort", "version": self.version },
                    "instructions": "GetWort downloads files and streams. Tools map to the local engine's REST API.",
                }),
            ),
            "ping" => result(id, json!({})),
            "tools/list" => result(id, json!({ "tools": tools() })),
            "tools/call" => self.call_tool(id, &params).await,
            "shutdown" => result(id, Value::Null),
            other => failure(id, -32601, format!("Method not found: {other}")),
        };
        Some(answer.to_string())
    }

    async fn call_tool(&mut self, id: Value, params: &Value) -> Value {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !tool_names().contains(&name) {
            return failure(id, -32602, format!("Unknown tool: {name}"));
        }
        // `arguments` is optional in the protocol; an explicit `null` is common
        // enough that it is normalised here rather than in every tool.
        let arguments = match params.get("arguments") {
            Some(value) if value.is_object() => value.clone(),
            _ => json!({}),
        };

        // One small piece of politeness: the two tools that take a URL say so
        // instead of failing deep inside the engine.
        let needs_url = matches!(name, "add_download" | "check_link");
        if needs_url
            && arguments
                .get("url")
                .and_then(Value::as_str)
                .map(|url| url.trim().is_empty())
                .unwrap_or(true)
        {
            return result(
                id,
                json!({
                    "content": [{ "type": "text", "text": "Pass {\"url\": \"https://…\"}" }],
                    "isError": true,
                }),
            );
        }

        match self.engine.call(name, &arguments).await {
            Ok(value) => {
                let text = serde_json::to_string_pretty(&value)
                    .unwrap_or_else(|_| "{}".to_string());
                result(
                    id,
                    json!({ "content": [{ "type": "text", "text": text }], "isError": false }),
                )
            }
            Err(problem) => result(
                id,
                json!({ "content": [{ "type": "text", "text": problem }], "isError": true }),
            ),
        }
    }
}

/// The real engine, over its REST API.
pub struct Rest {
    base: String,
    token: Option<String>,
    client: reqwest::Client,
}

impl Rest {
    pub fn new(base: impl Into<String>, token: Option<String>) -> Self {
        Self {
            base: base.into(),
            token,
            client: reqwest::Client::new(),
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, String> {
        let url = format!("{}{path}", self.base.trim_end_matches('/'));
        let mut request = match method {
            "POST" => self.client.post(&url),
            _ => self.client.get(&url),
        };
        if let Some(token) = &self.token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        if let Some(body) = body {
            request = request
                .header("content-type", "application/json")
                .body(body.to_string());
        }
        let response = request
            .send()
            .await
            .map_err(|error| format!("The engine did not answer at {url}: {error}"))?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        let parsed: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
        if !status.is_success() {
            let message = parsed
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("the engine refused the call")
                .to_string();
            return Err(format!("{message} ({status})"));
        }
        Ok(parsed)
    }
}

impl Engine for Rest {
    fn call<'a>(&'a self, tool: &'a str, arguments: &'a Value) -> Answer<'a> {
        Box::pin(async move {
            match tool {
                "add_download" => {
                    let mut body = arguments.clone();
                    if let Some(paused) = body.get("paused").and_then(Value::as_bool) {
                        body["start"] = json!(!paused);
                        if let Some(object) = body.as_object_mut() {
                            object.remove("paused");
                        }
                    }
                    let urls = match body.get("url").and_then(Value::as_str) {
                        Some(url) => vec![url.to_string()],
                        None => return Err("add_download needs a url".to_string()),
                    };
                    let payload = json!({
                        "urls": urls,
                        "dir": body.get("dir").cloned(),
                        "fileName": body.get("fileName").cloned(),
                        "connections": body.get("connections").cloned(),
                        "priority": body.get("priority").cloned(),
                        "checksum": body.get("checksum").cloned(),
                        "start": body.get("start").cloned().unwrap_or(json!(true)),
                    });
                    let answer = self.send("POST", "/api/downloads", Some(payload)).await?;
                    let added = answer.get("added").cloned().unwrap_or(json!([]));
                    let errors = answer.get("errors").cloned().unwrap_or(json!([]));
                    if added.as_array().map(|list| list.is_empty()).unwrap_or(true) {
                        let reason = errors
                            .get(0)
                            .and_then(|row| row.get("error"))
                            .and_then(Value::as_str)
                            .unwrap_or("nothing was added");
                        return Err(reason.to_string());
                    }
                    Ok(json!({ "added": added, "errors": errors }))
                }
                "hf_add" => {
                    let answer = self.send("POST", "/api/hf/add", Some(arguments.clone())).await?;
                    Ok(answer)
                }
                "list_downloads" => {
                    let answer = self.send("GET", "/api/downloads", None).await?;
                    let rows = answer
                        .get("downloads")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let wanted = arguments
                        .get("status")
                        .and_then(Value::as_str)
                        .map(str::to_lowercase);
                    let limit = arguments
                        .get("limit")
                        .and_then(Value::as_u64)
                        .unwrap_or(25)
                        .min(200) as usize;
                    let kept: Vec<Value> = rows
                        .into_iter()
                        .filter(|row| match &wanted {
                            Some(status) => row
                                .get("status")
                                .and_then(Value::as_str)
                                .map(|value| value.eq_ignore_ascii_case(status))
                                .unwrap_or(false),
                            None => true,
                        })
                        .take(limit)
                        .map(|row| {
                            json!({
                                "id": row.get("id"),
                                "fileName": row.get("fileName"),
                                "status": row.get("status"),
                                "size": row.get("size"),
                                "downloaded": row.get("downloaded"),
                                "speed": row.get("speed"),
                                "error": row.get("error"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": kept.len(), "downloads": kept }))
                }
                "check_link" => {
                    let url = arguments
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    self.send("POST", "/api/tools/check", Some(json!({ "url": url })))
                        .await
                }
                "server_limits" => self.send("GET", "/api/hosts", None).await,
                "hash_file" => {
                    let path = arguments
                        .get("path")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let algorithm = arguments
                        .get("algorithm")
                        .and_then(Value::as_str)
                        .unwrap_or("sha256")
                        .to_string();
                    self.send(
                        "POST",
                        "/api/tools/hash",
                        Some(json!({ "path": path, "algorithm": algorithm })),
                    )
                    .await
                }
                other => Err(format!("Unknown tool: {other}")),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct Fake {
        calls: Arc<AtomicUsize>,
        fail: bool,
        last: Arc<std::sync::Mutex<Value>>,
    }

    impl Engine for Fake {
        fn call<'a>(&'a self, tool: &'a str, arguments: &'a Value) -> Answer<'a> {
            Box::pin(async move {
                self.calls.fetch_add(1, Ordering::SeqCst);
                *self.last.lock().unwrap() = json!({ "tool": tool, "arguments": arguments });
                if self.fail {
                    return Err("the server said no".to_string());
                }
                Ok(json!({ "tool": tool, "ok": true }))
            })
        }
    }

    fn fake(fail: bool) -> (Server<Fake>, Arc<AtomicUsize>, Arc<std::sync::Mutex<Value>>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let last = Arc::new(std::sync::Mutex::new(Value::Null));
        let engine = Fake {
            calls: calls.clone(),
            fail,
            last: last.clone(),
        };
        (Server::new(engine, "1.5.0"), calls, last)
    }

    fn parse(line: &str) -> Value {
        serde_json::from_str(line).expect("a JSON answer")
    }

    #[tokio::test]
    async fn initialize_names_the_tools_and_the_version() {
        let (mut server, _, _) = fake(false);
        let answer = parse(
            &server
                .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
                .await
                .unwrap(),
        );
        assert_eq!(answer["id"], json!(1));
        assert_eq!(answer["result"]["protocolVersion"], json!(PROTOCOL_VERSION));
        assert_eq!(answer["result"]["serverInfo"]["name"], json!("getwort"));
        assert_eq!(answer["result"]["serverInfo"]["version"], json!("1.5.0"));
        assert_eq!(answer["result"]["capabilities"]["tools"]["listChanged"], json!(false));
    }

    #[tokio::test]
    async fn notifications_are_never_answered() {
        let (mut server, _, _) = fake(false);
        let answer = server
            .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .await;
        assert!(answer.is_none(), "a notification has no response");
        // Blank lines are not requests either.
        assert!(server.handle_line("   ").await.is_none());
    }

    #[tokio::test]
    async fn the_tool_list_is_the_documented_set() {
        let (mut server, _, _) = fake(false);
        let answer = parse(
            &server
                .handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
                .await
                .unwrap(),
        );
        let tools = answer["result"]["tools"].as_array().cloned().unwrap();
        assert_eq!(tools.len(), 6);
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "add_download",
                "hf_add",
                "list_downloads",
                "check_link",
                "server_limits",
                "hash_file"
            ]
        );
        // Every tool has a schema an agent can fill in.
        for tool in &tools {
            assert_eq!(tool["inputSchema"]["type"], json!("object"));
            assert!(tool["description"].as_str().unwrap().len() > 10);
        }
    }

    #[tokio::test]
    async fn a_tool_call_reaches_the_engine_and_comes_back_as_text() {
        let (mut server, calls, last) = fake(false);
        let answer = parse(
            &server
                .handle_line(
                    r#"{"jsonrpc":"2.0","id":"a","method":"tools/call","params":{"name":"check_link","arguments":{"url":"https://example.com/f.iso"}}}"#,
                )
                .await
                .unwrap(),
        );
        assert_eq!(answer["id"], json!("a"), "string ids are echoed back");
        assert_eq!(answer["result"]["isError"], json!(false));
        let text = answer["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("check_link"), "{text}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(last.lock().unwrap()["arguments"]["url"], json!("https://example.com/f.iso"));
    }

    #[tokio::test]
    async fn a_failing_tool_is_a_tool_error_not_a_protocol_error() {
        let (mut server, _, _) = fake(true);
        let answer = parse(
            &server
                .handle_line(
                    r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"server_limits","arguments":{}}}"#,
                )
                .await
                .unwrap(),
        );
        assert!(answer.get("error").is_none());
        assert_eq!(answer["result"]["isError"], json!(true));
        assert!(answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("the server said no"));
    }

    #[tokio::test]
    async fn protocol_mistakes_get_protocol_errors() {
        let (mut server, calls, _) = fake(false);

        let bad = parse(&server.handle_line("{nope").await.unwrap());
        assert_eq!(bad["error"]["code"], json!(-32700));
        assert_eq!(bad["id"], Value::Null);

        let unknown = parse(&server.handle_line(r#"{"jsonrpc":"2.0","id":4,"method":"nope"}"#).await.unwrap());
        assert_eq!(unknown["error"]["code"], json!(-32601));

        let tool = parse(
            &server
                .handle_line(
                    r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"rm_rf","arguments":{}}}"#,
                )
                .await
                .unwrap(),
        );
        assert_eq!(tool["error"]["code"], json!(-32602));
        assert_eq!(calls.load(Ordering::SeqCst), 0, "the engine is never called");
    }

    #[tokio::test]
    async fn a_tool_that_needs_a_url_says_so_before_calling_the_engine() {
        let (mut server, calls, _) = fake(false);
        let answer = parse(
            &server
                .handle_line(r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"add_download","arguments":{}}}"#)
                .await
                .unwrap(),
        );
        assert_eq!(answer["result"]["isError"], json!(true));
        assert!(answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("url"));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn ping_and_shutdown_are_quiet() {
        let (mut server, _, _) = fake(false);
        let pong = parse(&server.handle_line(r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#).await.unwrap());
        assert_eq!(pong["result"], json!({}));
        let bye = parse(&server.handle_line(r#"{"jsonrpc":"2.0","id":8,"method":"shutdown"}"#).await.unwrap());
        assert_eq!(bye["result"], Value::Null);
    }
}
