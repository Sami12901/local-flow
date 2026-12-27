use chrono::Utc;
use local_flow_core::{FolderItem, MeetingItem, TodoItem};
use local_flow_db::Database;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use uuid::Uuid;

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
pub const MCP_SERVER_NAME: &str = "local-flow";
pub const MCP_SERVER_VERSION: &str = "0.4.1";
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// Live status reported to Settings -> Integrations -> Local MCP Server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpStatus {
    pub running: bool,
    pub url: String,
    pub port: u16,
    pub has_token: bool,
    pub last_error: Option<String>,
}

/// Handle controlling the lifecycle of the opt-in `127.0.0.1` HTTP MCP server.
pub struct McpServerHandle {
    shutdown_tx: watch::Sender<bool>,
    running: Arc<AtomicBool>,
    port: u16,
    last_error: Arc<Mutex<Option<String>>>,
}

impl McpServerHandle {
    pub fn status(&self, has_token: bool) -> McpStatus {
        let last_error = self.last_error.lock().ok().and_then(|g| g.clone());
        McpStatus {
            running: self.running.load(Ordering::SeqCst),
            url: format!("http://127.0.0.1:{}/mcp", self.port),
            port: self.port,
            has_token,
            last_error,
        }
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        let _ = self.shutdown_tx.send(true);
    }
}

impl Drop for McpServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Constant-time byte slice equality check without external crates.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Gracefully stop any running MCP server stored in `slot`.
pub fn stop_mcp_server(slot: &mut Option<McpServerHandle>) {
    if let Some(handle) = slot.take() {
        handle.stop();
    }
}

/// Start or restart the localhost-only (`127.0.0.1:<port>`) HTTP JSON-RPC 2.0 MCP server.
/// Never binds `0.0.0.0` or wildcard interfaces, and fails closed when `token` is empty.
pub fn spawn_or_restart_mcp_server(
    slot: &mut Option<McpServerHandle>,
    db: Arc<Database>,
    port: u16,
    token: String,
) -> McpStatus {
    stop_mcp_server(slot);

    let trimmed_token = token.trim().to_string();
    let effective_port = if port == 0 { 49152 } else { port };
    if trimmed_token.is_empty() {
        return McpStatus {
            running: false,
            url: format!("http://127.0.0.1:{effective_port}/mcp"),
            port: effective_port,
            has_token: false,
            last_error: Some("Generate an MCP bearer token before starting the server.".into()),
        };
    }

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let running = Arc::new(AtomicBool::new(false));
    let last_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let run_flag = Arc::clone(&running);
    let err_slot = Arc::clone(&last_error);
    let expected_token = Arc::new(trimmed_token.into_bytes());

    tauri::async_runtime::spawn(async move {
        run_mcp_listener(
            db,
            effective_port,
            expected_token,
            shutdown_rx,
            run_flag,
            err_slot,
        )
        .await;
    });

    let handle = McpServerHandle {
        shutdown_tx,
        running,
        port: effective_port,
        last_error,
    };
    let status = handle.status(true);
    *slot = Some(handle);
    status
}

async fn run_mcp_listener(
    db: Arc<Database>,
    port: u16,
    expected_token: Arc<Vec<u8>>,
    mut shutdown_rx: watch::Receiver<bool>,
    running: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
) {
    let bind_addr = format!("127.0.0.1:{port}");
    let listener = match TcpListener::bind(&bind_addr).await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("local-flow MCP failed to bind {bind_addr}: {e}");
            if let Ok(mut g) = last_error.lock() {
                *g = Some(format!("Failed to bind {bind_addr}: {e}"));
            }
            running.store(false, Ordering::SeqCst);
            return;
        }
    };

    if let Ok(mut g) = last_error.lock() {
        *g = None;
    }
    running.store(true, Ordering::SeqCst);
    tracing::info!("local-flow MCP listening strictly on http://{bind_addr}/mcp");

    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            accept_res = listener.accept() => {
                match accept_res {
                    Ok((stream, _peer)) => {
                        let db_c = Arc::clone(&db);
                        let tok_c = Arc::clone(&expected_token);
                        tauri::async_runtime::spawn(async move {
                            let _ = handle_connection(stream, db_c, tok_c).await;
                        });
                    }
                    Err(e) => {
                        tracing::warn!("local-flow MCP accept error: {e}");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        }
    }

    running.store(false, Ordering::SeqCst);
    tracing::info!("local-flow MCP server stopped");
}

#[derive(Debug)]
struct ParsedHttpRequest {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl ParsedHttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn is_allowed_localhost_host(host: &str) -> bool {
    let trimmed = host.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("[::1]") {
        return rest.is_empty()
            || rest
                .strip_prefix(':')
                .is_some_and(|p| p.chars().all(|c| c.is_ascii_digit()));
    }
    for base in ["127.0.0.1", "localhost"] {
        if let Some(rest) = trimmed.strip_prefix(base) {
            return rest.is_empty()
                || rest
                    .strip_prefix(':')
                    .is_some_and(|p| p.chars().all(|c| c.is_ascii_digit()));
        }
    }
    false
}

fn extract_bearer_token(header_val: &str) -> Option<&str> {
    let (scheme, token) = header_val.trim().split_once(' ')?;
    if scheme.eq_ignore_ascii_case("bearer") {
        let t = token.trim();
        if !t.is_empty() {
            return Some(t);
        }
    }
    None
}

async fn write_http_response(
    stream: &mut TcpStream,
    status_line: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    if !body.is_empty() {
        stream.write_all(body).await?;
    }
    stream.flush().await
}

async fn write_json_response(
    stream: &mut TcpStream,
    status_line: &str,
    val: &Value,
) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(val).unwrap_or_else(|_| b"{}".to_vec());
    write_http_response(stream, status_line, "application/json", &bytes).await
}

async fn read_http_request(
    stream: &mut TcpStream,
) -> Result<ParsedHttpRequest, (&'static str, &'static str)> {
    let mut buf = Vec::<u8>::with_capacity(2048);
    let mut tmp = [0u8; 4096];

    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return Err(("431 Request Header Fields Too Large", "Headers too large"));
        }
        let n = tokio::time::timeout(IO_TIMEOUT, stream.read(&mut tmp))
            .await
            .map_err(|_| ("408 Request Timeout", "Timed out reading headers"))?
            .map_err(|_| ("400 Bad Request", "Failed reading request"))?;
        if n == 0 {
            return Err(("400 Bad Request", "Connection closed before headers"));
        }
        buf.extend_from_slice(&tmp[..n]);
    };

    let header_bytes = &buf[..header_end];
    let body_prefix = &buf[(header_end + 4)..];
    let header_text = std::str::from_utf8(header_bytes)
        .map_err(|_| ("400 Bad Request", "Invalid header UTF-8"))?;

    let mut lines = header_text.split("\r\n");
    let request_line = lines
        .next()
        .ok_or(("400 Bad Request", "Missing request line"))?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or(("400 Bad Request", "Missing HTTP method"))?
        .to_string();
    let raw_target = parts
        .next()
        .ok_or(("400 Bad Request", "Missing HTTP path"))?;
    let path = raw_target
        .split('?')
        .next()
        .unwrap_or(raw_target)
        .to_string();

    let mut headers = Vec::new();
    let mut content_length: usize = 0;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (k, v) = line
            .split_once(':')
            .ok_or(("400 Bad Request", "Malformed header line"))?;
        let key = k.trim().to_string();
        let val = v.trim().to_string();
        if key.eq_ignore_ascii_case("transfer-encoding")
            && val.to_ascii_lowercase().contains("chunked")
        {
            return Err((
                "411 Length Required",
                "Chunked transfer encoding not supported",
            ));
        }
        if key.eq_ignore_ascii_case("content-length") {
            let parsed = val
                .parse::<usize>()
                .map_err(|_| ("400 Bad Request", "Invalid Content-Length"))?;
            if parsed > MAX_BODY_BYTES {
                return Err(("413 Payload Too Large", "Request body exceeds 2 MiB limit"));
            }
            content_length = parsed;
        }
        headers.push((key, val));
    }

    let mut body = Vec::with_capacity(content_length.min(MAX_BODY_BYTES));
    if body_prefix.len() >= content_length {
        body.extend_from_slice(&body_prefix[..content_length]);
    } else {
        body.extend_from_slice(body_prefix);
        while body.len() < content_length {
            let remaining = content_length - body.len();
            let to_read = remaining.min(tmp.len());
            let n = tokio::time::timeout(IO_TIMEOUT, stream.read(&mut tmp[..to_read]))
                .await
                .map_err(|_| ("408 Request Timeout", "Timed out reading body"))?
                .map_err(|_| ("400 Bad Request", "Failed reading body"))?;
            if n == 0 {
                return Err(("400 Bad Request", "Unexpected EOF reading request body"));
            }
            body.extend_from_slice(&tmp[..n]);
        }
    }

    Ok(ParsedHttpRequest {
        method,
        path,
        headers,
        body,
    })
}

async fn handle_connection(
    mut stream: TcpStream,
    db: Arc<Database>,
    expected_token: Arc<Vec<u8>>,
) -> std::io::Result<()> {
    let req = match read_http_request(&mut stream).await {
        Ok(r) => r,
        Err((status, msg)) => {
            return write_json_response(&mut stream, status, &json!({ "error": msg })).await;
        }
    };

    // Guard against browser cross-origin and DNS rebinding attacks.
    if let Some(host) = req.header("host") {
        if !is_allowed_localhost_host(host) {
            return write_json_response(
                &mut stream,
                "403 Forbidden",
                &json!({ "error": "Invalid Host header" }),
            )
            .await;
        }
    }
    if req.method.eq_ignore_ascii_case("OPTIONS") {
        return write_http_response(&mut stream, "403 Forbidden", "text/plain", b"").await;
    }

    if req.path == "/health" {
        if !req.method.eq_ignore_ascii_case("GET") {
            return write_json_response(
                &mut stream,
                "405 Method Not Allowed",
                &json!({ "error": "Method not allowed" }),
            )
            .await;
        }
        return write_json_response(&mut stream, "200 OK", &json!({ "ok": true })).await;
    }

    if req.path != "/mcp" {
        return write_json_response(
            &mut stream,
            "404 Not Found",
            &json!({ "error": "Not found" }),
        )
        .await;
    }

    if req.header("origin").is_some() {
        return write_json_response(
            &mut stream,
            "403 Forbidden",
            &json!({ "error": "Cross-origin browser access is disabled" }),
        )
        .await;
    }

    if !req.method.eq_ignore_ascii_case("POST") {
        return write_json_response(
            &mut stream,
            "405 Method Not Allowed",
            &json!({ "error": "Use POST for /mcp" }),
        )
        .await;
    }

    let provided_token = req
        .header("authorization")
        .and_then(extract_bearer_token)
        .unwrap_or("");
    if expected_token.is_empty()
        || !constant_time_eq(provided_token.as_bytes(), expected_token.as_slice())
    {
        return write_json_response(
            &mut stream,
            "401 Unauthorized",
            &json!({ "error": "Invalid or missing bearer token" }),
        )
        .await;
    }

    let rpc_req: Value = match serde_json::from_slice(&req.body) {
        Ok(v) => v,
        Err(e) => {
            return write_json_response(
                &mut stream,
                "400 Bad Request",
                &json_rpc_error(Value::Null, -32700, &format!("Parse error: {e}")),
            )
            .await;
        }
    };

    let response = handle_jsonrpc_value(&db, &rpc_req).await;
    if response.is_null() {
        return write_http_response(&mut stream, "202 Accepted", "application/json", b"").await;
    }
    write_json_response(&mut stream, "200 OK", &response).await
}

fn json_rpc_result(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn json_rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

fn tool_ok(payload: Value) -> Value {
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false,
    })
}

fn tool_ok_text(text: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false,
    })
}

fn tool_err(message: impl Into<String>) -> Value {
    json!({
        "content": [{ "type": "text", "text": message.into() }],
        "isError": true,
    })
}

fn mcp_tools_schema() -> Value {
    json!({
        "tools": [
            {
                "name": "search_meetings",
                "description": "Search non-deleted meetings by title, summary, decisions, discussed topics, participants, and transcript text ranked by relevance.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Search keywords or phrase." },
                        "folder_id": { "type": "string", "description": "Optional folder ID filter." },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 50, "description": "Max meetings to return (default 10)." }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "list_meetings",
                "description": "List recent meetings with summary metadata (excludes dictations, scratchpad notes, and secrets).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "folder_id": { "type": "string", "description": "Optional folder ID filter." },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Max meetings to return (default 25)." }
                    }
                }
            },
            {
                "name": "get_meeting",
                "description": "Fetch full summary, decisions, discussed points, and timestamped transcript for one meeting.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "meeting_id": { "type": "string", "description": "Meeting ID." }
                    },
                    "required": ["meeting_id"]
                }
            },
            {
                "name": "list_folders",
                "description": "List all meeting folders and their meeting counts.",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            },
            {
                "name": "create_folder",
                "description": "Create a new meeting folder.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Folder name." },
                        "description": { "type": "string", "description": "Optional folder description." }
                    },
                    "required": ["name"]
                }
            },
            {
                "name": "move_meeting_to_folder",
                "description": "Assign a meeting to a folder, or pass null for folder_id to unassign it.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "meeting_id": { "type": "string", "description": "Meeting ID." },
                        "folder_id": { "type": ["string", "null"], "description": "Target folder ID, or null to remove from folder." }
                    },
                    "required": ["meeting_id"]
                }
            },
            {
                "name": "list_action_items",
                "description": "List meeting action items (todos), optionally filtered by meeting_id and status ('open' or 'done').",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "meeting_id": { "type": "string", "description": "Optional meeting ID filter." },
                        "status": { "type": "string", "enum": ["open", "done"], "description": "Optional status filter." }
                    }
                }
            },
            {
                "name": "run_ask_skill",
                "description": "Render an Ask Anything skill prompt together with a meeting's grounded transcript context for execution by the MCP client.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "skill_id": { "type": "string", "description": "Skill ID (provide skill_id or skill_name)." },
                        "skill_name": { "type": "string", "description": "Skill display name (case-insensitive)." },
                        "meeting_id": { "type": "string", "description": "Meeting ID to attach as context." }
                    },
                    "required": ["meeting_id"]
                }
            }
        ]
    })
}

/// Pure, testable JSON-RPC 2.0 MCP handler strictly scoped to meetings, folders, action items, and ask skills.
/// NEVER accesses dictation history, dictionary entries, scratchpad notes, contacts emails, or secrets.
pub async fn handle_jsonrpc_value(db: &Database, req: &Value) -> Value {
    let Some(obj) = req.as_object() else {
        return json_rpc_error(Value::Null, -32600, "Invalid Request: expected JSON object");
    };
    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return json_rpc_error(
            id.unwrap_or(Value::Null),
            -32600,
            "Invalid Request: missing method",
        );
    };
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => json_rpc_result(
            id.unwrap_or(Value::Null),
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": MCP_SERVER_NAME,
                    "version": MCP_SERVER_VERSION,
                }
            }),
        ),
        "notifications/initialized" | "notifications/cancelled" => Value::Null,
        "ping" => json_rpc_result(id.unwrap_or(Value::Null), json!({})),
        "tools/list" => json_rpc_result(id.unwrap_or(Value::Null), mcp_tools_schema()),
        "tools/call" => {
            let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let tool_result = call_mcp_tool(db, tool_name, &args);
            json_rpc_result(id.unwrap_or(Value::Null), tool_result)
        }
        _ if id.is_none() => Value::Null,
        _ => json_rpc_error(
            id.unwrap_or(Value::Null),
            -32601,
            &format!("Method not found: {method}"),
        ),
    }
}

fn meeting_summary_json(m: &MeetingItem) -> Value {
    json!({
        "id": m.id,
        "title": m.title,
        "folder_id": m.folder_id,
        "created_at": m.created_at.to_rfc3339(),
        "modified_at": m.modified_at.to_rfc3339(),
        "ended_at": m.ended_at.map(|d| d.to_rfc3339()),
        "recorded_ms": m.recorded_ms,
        "participant_names": m.participant_names,
        "summary_language": m.summary_language,
        "import_source": m.import_source,
        "summary": m.summary,
        "decisions_md": m.decisions_md,
        "discussed_md": m.discussed_md,
        "segment_count": m.transcript.len(),
    })
}

fn meeting_detail_json(m: &MeetingItem) -> Value {
    json!({
        "id": m.id,
        "title": m.title,
        "folder_id": m.folder_id,
        "created_at": m.created_at.to_rfc3339(),
        "modified_at": m.modified_at.to_rfc3339(),
        "ended_at": m.ended_at.map(|d| d.to_rfc3339()),
        "recorded_ms": m.recorded_ms,
        "participant_names": m.participant_names,
        "summary_language": m.summary_language,
        "import_source": m.import_source,
        "summary": m.summary,
        "decisions_md": m.decisions_md,
        "discussed_md": m.discussed_md,
        "transcript": m.transcript,
    })
}

fn folder_json(f: &FolderItem) -> Value {
    json!({
        "id": f.id,
        "name": f.name,
        "description": f.description,
        "meeting_count": f.meeting_count,
        "created_at": f.created_at.to_rfc3339(),
        "modified_at": f.modified_at.to_rfc3339(),
    })
}

fn todo_json(t: &TodoItem) -> Value {
    json!({
        "id": t.id,
        "meeting_id": t.meeting_id,
        "title": t.title,
        "status": t.status,
        "due_at": t.due_at.map(|d| d.to_rfc3339()),
        "remind_at": t.remind_at.map(|d| d.to_rfc3339()),
        "priority": t.priority,
        "created_at": t.created_at.to_rfc3339(),
        "modified_at": t.modified_at.to_rfc3339(),
    })
}

fn tokenize_query_words(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| {
                !c.is_alphanumeric() && !('\u{0980}'..='\u{09FF}').contains(&c)
            })
            .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

fn score_meeting_match(m: &MeetingItem, query_lower: &str, words: &[String]) -> (i64, Vec<String>) {
    let title_l = m.title.to_lowercase();
    let summary_l = m.summary.to_lowercase();
    let decisions_l = m.decisions_md.as_deref().unwrap_or("").to_lowercase();
    let discussed_l = m.discussed_md.as_deref().unwrap_or("").to_lowercase();
    let participants_l = m.participant_names.join(" ").to_lowercase();

    let mut score: i64 = 0;
    if !query_lower.is_empty() {
        if title_l.contains(query_lower) {
            score += 12;
        }
        if summary_l.contains(query_lower) {
            score += 6;
        }
        if decisions_l.contains(query_lower) || discussed_l.contains(query_lower) {
            score += 5;
        }
    }

    for w in words {
        if title_l.contains(w) {
            score += 5;
        }
        if summary_l.contains(w) {
            score += 3;
        }
        if decisions_l.contains(w) {
            score += 3;
        }
        if discussed_l.contains(w) {
            score += 2;
        }
        if participants_l.contains(w) {
            score += 2;
        }
    }

    let mut matched_excerpts = Vec::new();
    let mut seg_hits = 0i64;
    for seg in &m.transcript {
        let seg_l = seg.text.to_lowercase();
        let spk_l = seg.speaker_name.to_lowercase();
        let phrase_hit = !query_lower.is_empty() && seg_l.contains(query_lower);
        let word_hits = words
            .iter()
            .filter(|w| seg_l.contains(w.as_str()) || spk_l.contains(w.as_str()))
            .count() as i64;
        if phrase_hit || word_hits > 0 {
            seg_hits += 1;
            score += if phrase_hit { 4 } else { 0 } + word_hits.min(4);
            if matched_excerpts.len() < 3 {
                let mins = seg.start_ms / 60_000;
                let secs = (seg.start_ms % 60_000) / 1000;
                let snippet: String = seg.text.chars().take(180).collect();
                matched_excerpts.push(format!(
                    "[{mins:02}:{secs:02}] {}: {snippet}",
                    seg.speaker_name
                ));
            }
            if seg_hits >= 10 {
                break;
            }
        }
    }

    (score, matched_excerpts)
}

fn call_mcp_tool(db: &Database, name: &str, args: &Value) -> Value {
    match name {
        "search_meetings" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if query.is_empty() {
                return tool_err("Missing required parameter: query");
            }
            let folder_filter = args.get("folder_id").and_then(Value::as_str);
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(10)
                .clamp(1, 50);

            let meetings = match db.list_meetings() {
                Ok(ms) => ms,
                Err(e) => return tool_err(format!("Database error: {e}")),
            };
            let query_lower = query.to_lowercase();
            let words = tokenize_query_words(query);
            let mut scored: Vec<(i64, chrono::DateTime<Utc>, Value)> = meetings
                .into_iter()
                .filter(|m| !m.is_deleted)
                .filter(|m| folder_filter.is_none_or(|fid| m.folder_id.as_deref() == Some(fid)))
                .filter_map(|m| {
                    let (score, excerpts) = score_meeting_match(&m, &query_lower, &words);
                    if score > 0 {
                        let mut item = meeting_summary_json(&m);
                        if let Some(obj) = item.as_object_mut() {
                            obj.insert("relevance_score".into(), json!(score));
                            obj.insert("matched_excerpts".into(), json!(excerpts));
                        }
                        Some((score, m.modified_at, item))
                    } else {
                        None
                    }
                })
                .collect();

            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
            let results: Vec<Value> = scored.into_iter().take(limit).map(|(_, _, v)| v).collect();
            tool_ok(json!({ "meetings": results, "count": results.len() }))
        }
        "list_meetings" => {
            let folder_filter = args.get("folder_id").and_then(Value::as_str);
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(25)
                .clamp(1, 100);
            let meetings = match db.list_meetings() {
                Ok(ms) => ms,
                Err(e) => return tool_err(format!("Database error: {e}")),
            };
            let results: Vec<Value> = meetings
                .into_iter()
                .filter(|m| !m.is_deleted)
                .filter(|m| folder_filter.is_none_or(|fid| m.folder_id.as_deref() == Some(fid)))
                .take(limit)
                .map(|m| meeting_summary_json(&m))
                .collect();
            tool_ok(json!({ "meetings": results, "count": results.len() }))
        }
        "get_meeting" => {
            let Some(meeting_id) = args
                .get("meeting_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return tool_err("Missing required parameter: meeting_id");
            };
            match db.get_meeting(meeting_id) {
                Ok(Some(m)) if !m.is_deleted => tool_ok(meeting_detail_json(&m)),
                Ok(_) => tool_err(format!("Meeting not found: {meeting_id}")),
                Err(e) => tool_err(format!("Database error: {e}")),
            }
        }
        "list_folders" => match db.list_folders() {
            Ok(folders) => {
                let items: Vec<Value> = folders.iter().map(folder_json).collect();
                tool_ok(json!({ "folders": items, "count": items.len() }))
            }
            Err(e) => tool_err(format!("Database error: {e}")),
        },
        "create_folder" => {
            let Some(folder_name) = args
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return tool_err("Missing required parameter: name");
            };
            let desc = args
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            match db.upsert_folder(&Uuid::new_v4().to_string(), folder_name, desc) {
                Ok(folder) => tool_ok(folder_json(&folder)),
                Err(e) => tool_err(format!("Database error: {e}")),
            }
        }
        "move_meeting_to_folder" => {
            let Some(meeting_id) = args
                .get("meeting_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return tool_err("Missing required parameter: meeting_id");
            };
            match db.get_meeting(meeting_id) {
                Ok(Some(m)) if !m.is_deleted => {}
                Ok(_) => return tool_err(format!("Meeting not found: {meeting_id}")),
                Err(e) => return tool_err(format!("Database error: {e}")),
            }
            let target_folder_id: Option<&str> = match args.get("folder_id") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if s.trim().is_empty() => None,
                Some(Value::String(s)) => Some(s.trim()),
                Some(_) => return tool_err("Invalid folder_id: expected string or null"),
            };
            if let Some(fid) = target_folder_id {
                let exists = db
                    .list_folders()
                    .map(|fs| fs.iter().any(|f| f.id == fid))
                    .unwrap_or(false);
                if !exists {
                    return tool_err(format!("Folder not found: {fid}"));
                }
            }
            if let Err(e) = db.assign_meeting_folder(meeting_id, target_folder_id) {
                return tool_err(format!("Database error: {e}"));
            }
            tool_ok(json!({
                "ok": true,
                "meeting_id": meeting_id,
                "folder_id": target_folder_id,
            }))
        }
        "list_action_items" => {
            let meeting_filter = args
                .get("meeting_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let status_filter = args
                .get("status")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let live_meetings: HashSet<String> = db
                .list_meetings()
                .unwrap_or_default()
                .into_iter()
                .filter(|m| !m.is_deleted)
                .map(|m| m.id)
                .collect();
            let todos = match db.list_todos(meeting_filter) {
                Ok(ts) => ts,
                Err(e) => return tool_err(format!("Database error: {e}")),
            };
            let items: Vec<Value> = todos
                .into_iter()
                .filter(|t| {
                    t.meeting_id
                        .as_deref()
                        .is_none_or(|mid| live_meetings.contains(mid))
                })
                .filter(|t| status_filter.is_none_or(|st| t.status.eq_ignore_ascii_case(st)))
                .map(|t| todo_json(&t))
                .collect();
            tool_ok(json!({ "action_items": items, "count": items.len() }))
        }
        "run_ask_skill" => {
            let Some(meeting_id) = args
                .get("meeting_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return tool_err("Missing required parameter: meeting_id");
            };
            let skill_id = args
                .get("skill_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let skill_name = args
                .get("skill_name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if skill_id.is_none() && skill_name.is_none() {
                return tool_err("Provide either skill_id or skill_name");
            }
            let skills = match db.list_ask_skills() {
                Ok(s) => s,
                Err(e) => return tool_err(format!("Database error: {e}")),
            };
            let Some(skill) = skills.into_iter().find(|s| {
                skill_id.is_some_and(|id| s.id == id)
                    || skill_name.is_some_and(|nm| s.name.eq_ignore_ascii_case(nm))
            }) else {
                return tool_err("Ask skill not found");
            };
            let meeting = match db.get_meeting(meeting_id) {
                Ok(Some(m)) if !m.is_deleted => m,
                Ok(_) => return tool_err(format!("Meeting not found: {meeting_id}")),
                Err(e) => return tool_err(format!("Database error: {e}")),
            };

            let mut transcript_text = String::new();
            for seg in &meeting.transcript {
                let mins = seg.start_ms / 60_000;
                let secs = (seg.start_ms % 60_000) / 1000;
                transcript_text.push_str(&format!(
                    "[{mins:02}:{secs:02}] {}: {}\n",
                    seg.speaker_name, seg.text
                ));
                if transcript_text.len() > 60_000 {
                    transcript_text.push_str("\n[Transcript truncated for MCP context window]");
                    break;
                }
            }
            let lang_line = skill
                .output_language
                .as_deref()
                .filter(|l| !l.trim().is_empty())
                .map(|l| format!("Output language: {l}\n"))
                .unwrap_or_default();
            let prompt = format!(
                "# Skill: {}\n{}\n## Instructions\n{}\n\n## Meeting Context\n- Title: {}\n- Recorded: {}\n- Participants: {}\n\n### Summary\n{}\n\n### Decisions\n{}\n\n### Discussed\n{}\n\n### Transcript\n{}",
                skill.name,
                lang_line,
                skill.prompt_template,
                meeting.title,
                meeting.created_at.to_rfc3339(),
                meeting.participant_names.join(", "),
                meeting.summary,
                meeting.decisions_md.as_deref().unwrap_or("(none)"),
                meeting.discussed_md.as_deref().unwrap_or("(none)"),
                transcript_text
            );
            tool_ok_text(prompt)
        }
        other => tool_err(format!("Unknown tool: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use local_flow_core::{ContactItem, HistoryItem, NoteItem, TranscriptSegment};

    #[test]
    fn constant_time_eq_checks_all_cases() {
        assert!(constant_time_eq(b"secret-token", b"secret-token"));
        assert!(!constant_time_eq(b"secret-token", b"secret-tokeN"));
        assert!(!constant_time_eq(b"short", b"longer"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn host_header_validation_allows_only_localhost() {
        assert!(is_allowed_localhost_host("127.0.0.1:49152"));
        assert!(is_allowed_localhost_host("localhost:49152"));
        assert!(is_allowed_localhost_host("[::1]:49152"));
        assert!(is_allowed_localhost_host("127.0.0.1"));
        assert!(!is_allowed_localhost_host("evil.com"));
        assert!(!is_allowed_localhost_host("127.0.0.1.evil.com"));
        assert!(!is_allowed_localhost_host("0.0.0.0:49152"));
    }

    #[tokio::test]
    async fn mcp_protocol_tools_and_privacy_boundary() {
        let db = Database::open_in_memory().expect("in-memory db");
        let now = Utc::now();

        // Seed sensitive non-meeting records that MCP must NEVER expose.
        let _ = db.insert_history(
            &HistoryItem {
                transcript_entity_id: "h1".into(),
                asr_text: "SECRET_DICTATION_TOKEN".into(),
                formatted_text: "SECRET_DICTATION_TOKEN".into(),
                edited_text: None,
                tone_matched_text: None,
                timestamp: now,
                duration_secs: 1.0,
                speech_duration_secs: 1.0,
                num_words: 1,
                app: Some("Slack".into()),
                url: None,
                platform: "linux".into(),
                e2e_latency_ms: 10.0,
                language: Some("en".into()),
                detected_language: Some("en".into()),
                transcript_command: None,
                has_reverted_ai: false,
                num_words_corrected: 0,
                num_dictionary_replacements: 0,
                is_archived: false,
                has_audio_blob: false,
                feedback: None,
                translated_text: None,
                is_flagged: false,
                audio_mime: None,
                audio_expires_at: None,
            },
            None,
        );
        let _ = db.upsert_dictionary_entry("SECRET_DICT_WORD", Some("x"), None, false, "manual");
        let _ = db.upsert_note(
            &NoteItem {
                id: "n1".into(),
                title: "Private Scratchpad".into(),
                content_preview: "SECRET_SCRATCHPAD".into(),
                content: "SECRET_SCRATCHPAD".into(),
                pinned: false,
                finalized: false,
                created_at: now,
                modified_at: now,
                is_deleted: false,
            },
            None,
        );
        let _ = db.upsert_contact(&ContactItem {
            id: "c1".into(),
            name: "Alice".into(),
            email: Some("SECRET_ALICE@example.com".into()),
            role: Some("PM".into()),
            company: None,
            notes: "SECRET_CONTACT_NOTE".into(),
            created_at: now,
            modified_at: now,
        });

        let m1 = MeetingItem {
            id: "m1".into(),
            title: "Q1 Roadmap Planning".into(),
            created_at: now,
            modified_at: now,
            ended_at: Some(now),
            recorded_ms: 60_000,
            notes: "PRIVATE_MEETING_DRAFT_NOTE".into(),
            summary: "Agreed on Local Flow v0.4.1 release timeline.".into(),
            transcript: vec![TranscriptSegment {
                entry_id: "s1".into(),
                speaker_id: "spk_1".into(),
                speaker_name: "Alice".into(),
                speaker_color: "#054D3D".into(),
                start_ms: 1000,
                end_ms: 5000,
                text: "Let us finalize the Q1 roadmap budget and launch checklist.".into(),
            }],
            participant_names: vec!["Alice".into()],
            calendar_event_id: None,
            folder_id: None,
            is_deleted: false,
            decisions_md: Some("- Ship v0.4.1 on Friday".into()),
            discussed_md: Some("- Roadmap budget".into()),
            summary_language: Some("en".into()),
            import_source: Some("live".into()),
            has_audio_blob: false,
        };
        let m2 = MeetingItem {
            id: "m2".into(),
            title: "Weekly Standup".into(),
            created_at: now,
            modified_at: now,
            ended_at: Some(now),
            recorded_ms: 30_000,
            notes: String::new(),
            summary: "Mentioned roadmap briefly.".into(),
            transcript: vec![],
            participant_names: vec!["Bob".into()],
            calendar_event_id: None,
            folder_id: None,
            is_deleted: false,
            decisions_md: None,
            discussed_md: None,
            summary_language: Some("en".into()),
            import_source: Some("live".into()),
            has_audio_blob: false,
        };
        let m_del = MeetingItem {
            id: "m_del".into(),
            title: "Deleted Roadmap Secret".into(),
            is_deleted: true,
            ..m2.clone()
        };
        db.upsert_meeting(&m1).unwrap();
        db.upsert_meeting(&m2).unwrap();
        db.upsert_meeting(&m_del).unwrap();

        let _ = db.upsert_todo(&TodoItem {
            id: "t1".into(),
            meeting_id: Some("m1".into()),
            title: "Send roadmap checklist".into(),
            status: "open".into(),
            sort_order: 0,
            created_at: now,
            modified_at: now,
            due_at: None,
            remind_at: None,
            fired_at: None,
            assignee_contact_id: None,
            priority: None,
        });

        let init = handle_jsonrpc_value(
            &db,
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        )
        .await;
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(init["result"]["serverInfo"]["name"], "local-flow");
        assert_eq!(init["result"]["serverInfo"]["version"], "0.4.1");

        let notif = handle_jsonrpc_value(
            &db,
            &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        )
        .await;
        assert!(notif.is_null());

        let ping =
            handle_jsonrpc_value(&db, &json!({"jsonrpc":"2.0","id":2,"method":"ping"})).await;
        assert_eq!(ping["result"], json!({}));

        let tools =
            handle_jsonrpc_value(&db, &json!({"jsonrpc":"2.0","id":3,"method":"tools/list"})).await;
        assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 8);

        let search = handle_jsonrpc_value(
            &db,
            &json!({
                "jsonrpc":"2.0","id":4,"method":"tools/call",
                "params":{"name":"search_meetings","arguments":{"query":"Q1 roadmap budget"}}
            }),
        )
        .await;
        let search_txt = search["result"]["content"][0]["text"].as_str().unwrap();
        assert!(search_txt.contains("Q1 Roadmap Planning"));
        assert!(!search_txt.contains("Deleted Roadmap Secret"));
        assert!(!search_txt.contains("SECRET_"));
        assert!(!search_txt.contains("PRIVATE_MEETING_DRAFT_NOTE"));
        let parsed: Value = serde_json::from_str(search_txt).unwrap();
        assert_eq!(parsed["meetings"][0]["id"], "m1");

        let created = handle_jsonrpc_value(
            &db,
            &json!({
                "jsonrpc":"2.0","id":5,"method":"tools/call",
                "params":{"name":"create_folder","arguments":{"name":"Planning","description":"Q1"}}
            }),
        )
        .await;
        let folder_id = serde_json::from_str::<Value>(
            created["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        let moved = handle_jsonrpc_value(
            &db,
            &json!({
                "jsonrpc":"2.0","id":6,"method":"tools/call",
                "params":{"name":"move_meeting_to_folder","arguments":{"meeting_id":"m1","folder_id":folder_id}}
            }),
        )
        .await;
        assert_eq!(moved["result"]["isError"], false);

        let skill = handle_jsonrpc_value(
            &db,
            &json!({
                "jsonrpc":"2.0","id":7,"method":"tools/call",
                "params":{"name":"run_ask_skill","arguments":{"skill_name":"Executive Brief","meeting_id":"m1"}}
            }),
        )
        .await;
        let skill_txt = skill["result"]["content"][0]["text"].as_str().unwrap();
        assert!(skill_txt.contains("Executive Brief"));
        assert!(skill_txt.contains("Q1 Roadmap Planning"));
        assert!(!skill_txt.contains("SECRET_"));

        let get_m = handle_jsonrpc_value(
            &db,
            &json!({
                "jsonrpc":"2.0","id":8,"method":"tools/call",
                "params":{"name":"get_meeting","arguments":{"meeting_id":"m1"}}
            }),
        )
        .await;
        let get_txt = get_m["result"]["content"][0]["text"].as_str().unwrap();
        assert!(!get_txt.contains("PRIVATE_MEETING_DRAFT_NOTE"));
        assert!(!get_txt.contains("SECRET_"));
    }
}
