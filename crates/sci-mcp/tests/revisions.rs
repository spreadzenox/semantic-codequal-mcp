//! Raw JSON-RPC compatibility tests for every supported MCP revision.
//!
//! Frames are written by hand (no MCP client library) and exchanged with a
//! real `Server` over in-process pipes, the exact byte path of
//! `serve_stdio`, against a real temporary Git repository and a real
//! `Engine`. The HTTP replay binds `127.0.0.1:0` only.

use sci_core::{Engine, Tool};
use sci_mcp::protocol::{
    ProtocolProfile, META_CLIENT_CAPABILITIES, META_PROTOCOL_VERSION, SUPPORTED_PROFILES,
};
use sci_mcp::{Server, CAPACITY_MESSAGE, MAX_CONCURRENT_CALLS};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::task::JoinHandle;

const INVALID_PARAMS: i64 = -32602;
const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;
const WAIT: Duration = Duration::from_secs(120);

// ---------------------------------------------------------------- fixture

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_AUTHOR_NAME", "SCI fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.test")
        .env("GIT_COMMITTER_NAME", "SCI fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.test")
        .env("GIT_AUTHOR_DATE", "2024-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2024-01-01T00:00:00Z")
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

const BASE: &str = "def checksum(blob):\n    acc = 7\n    for byte in blob:\n        acc = (acc * 31 + byte) % 65521\n    return acc\n\n\ndef greet(name):\n    return \"hello \" + name.title()\n";
const HEAD: &str = "def checksum(blob):\n    acc = 7\n    for byte in blob:\n        acc = (acc * 31 + byte) % 65521\n    return acc\n\n\ndef greet(name):\n    return \"hello \" + name.title()\n\n\ndef digest(data):\n    total = 7\n    for item in data:\n        total = (total * 31 + item) % 65521\n    return total\n";

/// A two-commit repository: `HEAD` adds a near-duplicate of `checksum`.
fn repository() -> Repo {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "sci-mcp-revisions-{}-{}-{nanos}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("pkg")).unwrap();
    let repo = Repo(root);
    let root = &repo.0;
    git(root, &["init", "-q"]);
    // The largest interactive budget the engine accepts, so parallel debug
    // test runs never hit the default 3 s `check_diff` budget.
    std::fs::write(
        root.join(".sci-gate.toml"),
        "version = 1\nfast_timeout_ms = 10000\nformal_timeout_ms = 10000\n",
    )
    .unwrap();
    std::fs::write(root.join("pkg/lib.py"), BASE).unwrap();
    for index in 0..24 {
        let body = format!(
            "def helper_{index}(values):\n    out = []\n    for value in values:\n        if value % {m} == 0:\n            out.append(value * {index})\n    return out\n",
            m = index + 2
        );
        std::fs::write(root.join(format!("pkg/mod_{index}.py")), body).unwrap();
    }
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "base"]);
    std::fs::write(root.join("pkg/lib.py"), HEAD).unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "head"]);
    repo
}

fn engine(repo: &Repo) -> Engine {
    Engine::new(&repo.0).expect("engine")
}

// ---------------------------------------------------------------- frames

fn meta(version: &str) -> Value {
    json!({
        META_PROTOCOL_VERSION: version,
        META_CLIENT_CAPABILITIES: {},
        "io.modelcontextprotocol/clientInfo": {"name": "revision-tests", "version": "1.0.0"},
    })
}

fn request(id: impl Into<Value>, method: &str, params: Value) -> Value {
    let mut frame = json!({"jsonrpc": "2.0", "id": id.into(), "method": method});
    if !params.is_null() {
        frame["params"] = params;
    }
    frame
}

fn check_diff_args() -> Value {
    json!({"repo": ".", "base": "HEAD~1", "head": "HEAD"})
}

fn metrics_args() -> Value {
    json!({"repo": ".", "base": "HEAD~1", "head": "HEAD"})
}

/// Params of a request under `profile`: `2026-07-28` adds its `_meta`.
fn params(profile: ProtocolProfile, mut params: Value) -> Value {
    if profile == ProtocolProfile::V2026_07_28 {
        if params.is_null() {
            params = json!({});
        }
        params["_meta"] = meta(profile.revision());
    }
    params
}

fn call(profile: ProtocolProfile, id: impl Into<Value>, tool: &str, arguments: Value) -> Value {
    request(
        id,
        "tools/call",
        params(profile, json!({"name": tool, "arguments": arguments})),
    )
}

fn list(profile: ProtocolProfile, id: impl Into<Value>) -> Value {
    request(id, "tools/list", params(profile, Value::Null))
}

// ---------------------------------------------------------------- client

/// A raw newline-delimited JSON-RPC peer of one server connection.
struct Client {
    writer: Option<DuplexStream>,
    reader: BufReader<DuplexStream>,
    server: JoinHandle<Result<(), String>>,
}

impl Client {
    fn start(server: Server) -> Self {
        let (client_writer, server_reader) = tokio::io::duplex(1 << 20);
        let (server_writer, client_reader) = tokio::io::duplex(1 << 20);
        let server = tokio::spawn(async move {
            server
                .serve_io(server_reader, server_writer)
                .await
                .map_err(|error| error.to_string())
        });
        Self {
            writer: Some(client_writer),
            reader: BufReader::new(client_reader),
            server,
        }
    }

    async fn send_raw(&mut self, bytes: &[u8]) {
        let writer = self.writer.as_mut().expect("open");
        writer.write_all(bytes).await.unwrap();
        writer.flush().await.unwrap();
    }

    async fn send(&mut self, frame: &Value) {
        let mut line = serde_json::to_vec(frame).unwrap();
        line.push(b'\n');
        self.send_raw(&line).await;
    }

    /// The next frame. Every byte the server writes must belong to one
    /// newline-terminated JSON-RPC 2.0 object.
    async fn next(&mut self) -> Value {
        let mut line = String::new();
        let read = tokio::time::timeout(WAIT, self.reader.read_line(&mut line))
            .await
            .expect("server answered in time")
            .unwrap();
        assert!(read > 0, "server closed its output early");
        assert_json_rpc_line(&line)
    }

    /// Send a request and wait for its response, skipping notifications.
    async fn ask(&mut self, frame: &Value) -> Value {
        self.send(frame).await;
        let id = frame["id"].clone();
        loop {
            let reply = self.next().await;
            if reply.get("method").is_none() && reply["id"] == id {
                return reply;
            }
        }
    }

    /// Responses to `ids`, in that order, whatever order they arrive in.
    async fn responses(&mut self, ids: &[Value]) -> Vec<Value> {
        let mut found: Vec<Option<Value>> = vec![None; ids.len()];
        while found.iter().any(Option::is_none) {
            let reply = self.next().await;
            if reply.get("method").is_some() {
                continue;
            }
            if let Some(index) = ids.iter().position(|id| *id == reply["id"]) {
                found[index] = Some(reply);
            }
        }
        found.into_iter().map(Option::unwrap).collect()
    }

    async fn initialize(&mut self, profile: ProtocolProfile) -> Value {
        let reply = self
            .ask(&request(
                "init",
                "initialize",
                json!({
                    "protocolVersion": profile.revision(),
                    "capabilities": {},
                    "clientInfo": {"name": "revision-tests", "version": "1.0.0"},
                }),
            ))
            .await;
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
        reply
    }

    /// Open a connection the way `profile` requires: a handshake for the
    /// older revisions, nothing at all for `2026-07-28`.
    async fn open(server: Server, profile: ProtocolProfile) -> Self {
        let mut client = Self::start(server);
        if profile.requires_initialize() {
            let reply = client.initialize(profile).await;
            assert_eq!(reply["result"]["protocolVersion"], profile.revision());
        }
        client
    }

    /// Close stdin (EOF): the server must stop cleanly, and whatever it
    /// still writes must be JSON-RPC.
    async fn close(mut self) {
        drop(self.writer.take());
        let mut rest = String::new();
        tokio::time::timeout(WAIT, self.reader.read_to_string(&mut rest))
            .await
            .expect("server output closed in time")
            .unwrap();
        for line in rest.split_inclusive('\n') {
            assert_json_rpc_line(line);
        }
        let outcome = tokio::time::timeout(WAIT, self.server)
            .await
            .expect("server stopped after EOF")
            .expect("server task did not panic");
        assert_eq!(outcome, Ok(()));
    }
}

fn assert_json_rpc_line(line: &str) -> Value {
    assert!(line.ends_with('\n'), "unterminated frame: {line:?}");
    let frame: Value = serde_json::from_str(line)
        .unwrap_or_else(|error| panic!("non JSON-RPC bytes on stdout ({error}): {line:?}"));
    assert_eq!(frame["jsonrpc"], "2.0", "not JSON-RPC 2.0: {line}");
    frame
}

fn error_code(reply: &Value) -> i64 {
    reply["error"]["code"]
        .as_i64()
        .unwrap_or_else(|| panic!("expected an error: {reply}"))
}

/// The engine envelope of a successful `tools/call`, checked against the
/// shape `profile` promises: the text block always holds the JSON, and only
/// revisions with structured output repeat it in `structuredContent`.
fn envelope(profile: ProtocolProfile, reply: &Value) -> Value {
    let result = &reply["result"];
    assert!(result.is_object(), "expected a result: {reply}");
    let content = result["content"].as_array().expect("content");
    assert_eq!(content.len(), 1, "{reply}");
    assert_eq!(content[0]["type"], "text");
    let text: Value = serde_json::from_str(content[0]["text"].as_str().unwrap())
        .expect("text content is readable JSON");
    if profile.contract().structured_content {
        assert_eq!(result["structuredContent"], text);
    } else {
        assert!(result.get("structuredContent").is_none(), "{reply}");
    }
    assert_eq!(
        result.get("resultType").is_some(),
        profile.contract().result_type,
        "{reply}"
    );
    text
}

/// The engine's decision, without wall-clock timing.
fn decision(mut envelope: Value) -> Value {
    envelope
        .as_object_mut()
        .expect("envelope object")
        .remove("execution_time_ms");
    envelope
}

async fn wait_for_capacity(server: &Server) {
    tokio::time::timeout(WAIT, async {
        while server.available_capacity() != MAX_CONCURRENT_CALLS {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("every tools/call slot was released");
}

fn check_tools(profile: ProtocolProfile, reply: &Value) {
    let result = &reply["result"];
    let tools = result["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), Tool::ALL.len());
    assert_eq!(Tool::ALL.len(), 16);
    for (tool, item) in Tool::ALL.into_iter().zip(tools) {
        assert_eq!(item["name"], tool.name());
        assert_eq!(item["inputSchema"], tool.input_schema());
        if profile.contract().output_schema {
            assert_eq!(item["outputSchema"], tool.output_schema());
            assert_eq!(item["outputSchema"]["type"], "object");
        } else {
            let mut keys: Vec<&str> = item
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            keys.sort_unstable();
            assert_eq!(keys, ["description", "inputSchema", "name"], "{item}");
        }
    }
    assert!(result.get("nextCursor").is_none());
    let latest = profile == ProtocolProfile::V2026_07_28;
    assert_eq!(result.get("resultType").is_some(), latest, "{reply}");
    assert_eq!(result.get("ttlMs").is_some(), latest, "{reply}");
}

// ---------------------------------------------------------------- 2026-07-28

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn latest_serves_direct_requests_and_validates_meta() {
    let repo = repository();
    let latest = ProtocolProfile::V2026_07_28;
    let mut client = Client::start(Server::new(engine(&repo)));

    // Before the lifecycle is selected (rmcp's own first-request checks).
    let missing = client.ask(&request(1, "tools/list", Value::Null)).await;
    assert_eq!(error_code(&missing), INVALID_PARAMS);
    let message = missing["error"]["message"].as_str().unwrap();
    assert!(message.contains(META_PROTOCOL_VERSION) && message.contains(META_CLIENT_CAPABILITIES));

    let no_capabilities = client
        .ask(&request(
            2,
            "tools/list",
            json!({"_meta": {META_PROTOCOL_VERSION: "2026-07-28"}}),
        ))
        .await;
    assert_eq!(error_code(&no_capabilities), INVALID_PARAMS);
    let message = no_capabilities["error"]["message"].as_str().unwrap();
    assert!(message.contains(META_CLIENT_CAPABILITIES) && !message.contains(META_PROTOCOL_VERSION));

    let malformed = client
        .ask(&request(
            3,
            "tools/list",
            json!({"_meta": {META_PROTOCOL_VERSION: 20260728, META_CLIENT_CAPABILITIES: "all"}}),
        ))
        .await;
    assert_eq!(error_code(&malformed), INVALID_PARAMS);

    for (id, unknown) in [(4, "2025-03-26"), (5, "2099-01-01")] {
        let reply = client
            .ask(&request(id, "tools/list", json!({"_meta": meta(unknown)})))
            .await;
        assert_eq!(error_code(&reply), UNSUPPORTED_PROTOCOL_VERSION);
        assert_eq!(reply["error"]["data"]["requested"], unknown);
        assert_eq!(
            reply["error"]["data"]["supported"],
            json!(sci_core::SUPPORTED_MCP_REVISIONS)
        );
    }

    // A valid direct request opens the per-request lifecycle.
    let tools = client.ask(&list(latest, "list")).await;
    check_tools(latest, &tools);
    let reply = client
        .ask(&call(latest, "call", "check_diff", check_diff_args()))
        .await;
    let result = envelope(latest, &reply);
    assert_eq!(result["tool"], "check_diff");
    assert_eq!(reply["result"]["isError"], false);

    // Every later request is validated again.
    let missing = client.ask(&request(6, "tools/list", json!({}))).await;
    assert_eq!(error_code(&missing), INVALID_PARAMS);
    let no_capabilities = client
        .ask(&request(
            7,
            "tools/call",
            json!({"name": "check_diff", "arguments": check_diff_args(),
                   "_meta": {META_PROTOCOL_VERSION: "2026-07-28"}}),
        ))
        .await;
    assert_eq!(error_code(&no_capabilities), INVALID_PARAMS);
    for (id, unknown) in [(8, "2025-03-26"), (9, "2099-01-01")] {
        let reply = client
            .ask(&request(id, "tools/list", json!({"_meta": meta(unknown)})))
            .await;
        assert_eq!(error_code(&reply), UNSUPPORTED_PROTOCOL_VERSION);
    }
    // Handshake revisions conflict with a connection that never initialized.
    for (id, conflicting) in [(10, "2025-11-25"), (11, "2024-11-05")] {
        let reply = client
            .ask(&request(
                id,
                "tools/call",
                json!({"name": "check_diff", "arguments": check_diff_args(),
                       "_meta": meta(conflicting)}),
            ))
            .await;
        assert_eq!(error_code(&reply), INVALID_PARAMS);
        assert_eq!(reply["error"]["data"]["requested"], conflicting);
    }
    // The connection still serves valid requests afterwards.
    check_tools(latest, &client.ask(&list(latest, 12)).await);
    client.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn latest_rejects_conflicts_on_first_request_and_after_initialize() {
    let repo = repository();
    // A first direct request naming a handshake revision.
    let mut client = Client::start(Server::new(engine(&repo)));
    let reply = client
        .ask(&request(
            1,
            "tools/list",
            json!({"_meta": meta("2025-11-25")}),
        ))
        .await;
    assert_eq!(error_code(&reply), INVALID_PARAMS);
    assert_eq!(reply["error"]["data"]["requested"], "2025-11-25");
    // ... does not poison the connection for valid 2026-07-28 requests.
    check_tools(
        ProtocolProfile::V2026_07_28,
        &client.ask(&list(ProtocolProfile::V2026_07_28, 2)).await,
    );
    client.close().await;

    // A 2026-07-28 request inside a session negotiated over initialize.
    for profile in [ProtocolProfile::V2025_11_25, ProtocolProfile::V2024_11_05] {
        let mut client = Client::open(Server::new(engine(&repo)), profile).await;
        let reply = client
            .ask(&list(ProtocolProfile::V2026_07_28, "conflict"))
            .await;
        assert_eq!(error_code(&reply), INVALID_PARAMS);
        assert_eq!(reply["error"]["data"]["requested"], "2026-07-28");
        assert_eq!(reply["error"]["data"]["negotiated"], profile.revision());
        // Naming the negotiated version is not a conflict.
        let same = client
            .ask(&request(
                "same",
                "tools/list",
                json!({"_meta": {META_PROTOCOL_VERSION: profile.revision()}}),
            ))
            .await;
        check_tools(profile, &same);
        client.close().await;
    }
}

// ---------------------------------------------------------------- 2025-11-25

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn current_revision_negotiates_and_returns_structured_content() {
    let repo = repository();
    let current = ProtocolProfile::V2025_11_25;
    let mut client = Client::start(Server::new(engine(&repo)));
    let init = client.initialize(current).await;
    let result = &init["result"];
    assert_eq!(result["protocolVersion"], "2025-11-25");
    assert_eq!(result["serverInfo"]["name"], "sci");
    // The agent is told when to call which tool as soon as it connects.
    let instructions = result["instructions"].as_str().unwrap();
    for tool in [
        "find_existing_implementation",
        "check_diff",
        "index_repository",
    ] {
        assert!(instructions.contains(tool), "{instructions}");
    }
    assert!(result["capabilities"]["tools"].is_object());

    let ping = client.ask(&request("ping", "ping", Value::Null)).await;
    assert_eq!(ping["result"], json!({}));
    check_tools(current, &client.ask(&list(current, 1)).await);
    let reply = client
        .ask(&call(current, 2, "check_diff", check_diff_args()))
        .await;
    let result = envelope(current, &reply);
    assert_eq!(result["tool"], "check_diff");
    assert!(reply["result"]["structuredContent"].is_object());
    assert_eq!(reply["result"]["isError"], false);
    client.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn initialize_falls_back_to_the_newest_handshake_revision() {
    let repo = repository();
    for requested in ["2026-07-28", "2025-03-26", "2099-01-01"] {
        let mut client = Client::start(Server::new(engine(&repo)));
        let reply = client
            .ask(&request(
                0,
                "initialize",
                json!({"protocolVersion": requested, "capabilities": {},
                       "clientInfo": {"name": "revision-tests", "version": "1"}}),
            ))
            .await;
        assert_eq!(
            reply["result"]["protocolVersion"], "2025-11-25",
            "{requested}"
        );
        client.close().await;
    }
}

// ---------------------------------------------------------------- 2024-11-05

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_revision_gets_text_only_results() {
    let repo = repository();
    let legacy = ProtocolProfile::V2024_11_05;
    let mut client = Client::start(Server::new(engine(&repo)));
    let init = client.initialize(legacy).await;
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
    assert!(init["result"].get("resultType").is_none());

    let tools = client.ask(&list(legacy, 1)).await;
    check_tools(legacy, &tools);
    assert!(!tools.to_string().contains("outputSchema"));

    let reply = client
        .ask(&call(legacy, 2, "check_diff", check_diff_args()))
        .await;
    let result = envelope(legacy, &reply);
    assert_eq!(result["tool"], "check_diff");
    let keys: Vec<&String> = reply["result"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["content", "isError"], "{reply}");
    client.close().await;
}

// ---------------------------------------------------------------- engine parity

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engine_decisions_are_identical_across_revisions() {
    let repo = repository();
    let direct = engine(&repo);
    for (tool, arguments) in [
        (Tool::CheckDiff, check_diff_args()),
        (Tool::GetDuplicationMetrics, metrics_args()),
    ] {
        // Warm the caches so every revision sees the same cache state.
        direct.execute(tool, arguments.clone()).unwrap();
        let expected = decision(direct.execute(tool, arguments.clone()).unwrap().json);
        for profile in SUPPORTED_PROFILES {
            let mut client = Client::open(Server::new(engine(&repo)), profile).await;
            let reply = client
                .ask(&call(profile, "parity", tool.name(), arguments.clone()))
                .await;
            let actual = decision(envelope(profile, &reply));
            assert_eq!(actual, expected, "{} {}", tool.name(), profile.revision());
            client.close().await;
        }
    }
}

// ---------------------------------------------------------------- framing

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn request_ids_are_echoed_exactly() {
    let repo = repository();
    for profile in SUPPORTED_PROFILES {
        let mut client = Client::open(Server::new(engine(&repo)), profile).await;
        let ids = [
            json!(0),
            json!(7),
            json!(9_007_199_254_740_991_i64),
            json!(-3),
            json!("abc"),
            json!("42"),
            json!(""),
        ];
        for id in &ids {
            let reply = client.ask(&list(profile, id.clone())).await;
            assert_eq!(&reply["id"], id);
            assert!(reply["result"]["tools"].is_array());
            let error = client
                .ask(&call(
                    profile,
                    id.clone(),
                    "no_such_tool",
                    json!({"repo": "."}),
                ))
                .await;
            assert_eq!(&error["id"], id);
            assert_eq!(error_code(&error), INVALID_PARAMS);
        }
        client.close().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdout_carries_only_json_rpc_frames() {
    let repo = repository();
    let mut client = Client::open(Server::new(engine(&repo)), ProtocolProfile::V2025_11_25).await;
    // Unparsable input is ignored, blank lines are skipped, and a JSON value
    // that is no JSON-RPC message gets a JSON-RPC error: nothing else is
    // ever written.
    client.send_raw(b"this is not json\n\n").await;
    client.send_raw(b"{\"hello\":\"world\"}\n").await;
    let invalid = client.next().await;
    assert_eq!(error_code(&invalid), -32600);
    let reply = client
        .ask(&call(
            ProtocolProfile::V2025_11_25,
            1,
            "check_diff",
            check_diff_args(),
        ))
        .await;
    envelope(ProtocolProfile::V2025_11_25, &reply);
    client.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn invalid_requests_map_to_invalid_params() {
    let repo = repository();
    for profile in SUPPORTED_PROFILES {
        let mut client = Client::open(Server::new(engine(&repo)), profile).await;
        let unknown = client
            .ask(&call(profile, 1, "no_such_tool", json!({"repo": "."})))
            .await;
        assert_eq!(error_code(&unknown), INVALID_PARAMS);
        assert_eq!(unknown["error"]["message"], "unknown tool name");

        // Missing required argument: an engine invocation error.
        let missing = client.ask(&call(profile, 2, "check_diff", json!({}))).await;
        assert_eq!(error_code(&missing), INVALID_PARAMS);
        // Wrong argument type.
        let wrong = client
            .ask(&call(
                profile,
                3,
                "check_diff",
                json!({"repo": 5, "base": "HEAD~1", "head": "HEAD"}),
            ))
            .await;
        assert_eq!(error_code(&wrong), INVALID_PARAMS);
        // Out-of-range argument.
        let zero = client
            .ask(&call(
                profile,
                4,
                "check_diff",
                json!({"repo": ".", "base": "HEAD~1", "head": "HEAD", "timeout_ms": 0}),
            ))
            .await;
        assert_eq!(error_code(&zero), INVALID_PARAMS);
        // `arguments` that is not an object never reaches a handler.
        let not_object = client
            .ask(&request(
                5,
                "tools/call",
                params(profile, json!({"name": "check_diff", "arguments": [1, 2]})),
            ))
            .await;
        assert_eq!(error_code(&not_object), INVALID_PARAMS);
        // Paths outside the authorized root.
        let outside = client
            .ask(&call(
                profile,
                6,
                "check_diff",
                json!({"repo": "/", "base": "HEAD~1", "head": "HEAD"}),
            ))
            .await;
        assert_eq!(error_code(&outside), INVALID_PARAMS);
        // The tool list has a single page.
        let cursor = client
            .ask(&request(
                7,
                "tools/list",
                params(profile, json!({"cursor": "page-2"})),
            ))
            .await;
        assert_eq!(error_code(&cursor), INVALID_PARAMS);
        assert_eq!(cursor["error"]["message"], "invalid tools cursor");
        client.close().await;
    }
}

// ---------------------------------------------------------------- capacity

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancellation_releases_every_slot() {
    let repo = repository();
    for profile in SUPPORTED_PROFILES {
        let server = Server::new(engine(&repo));
        let mut client = Client::open(server.clone(), profile).await;
        let slow: Vec<Value> = (0..MAX_CONCURRENT_CALLS)
            .map(|index| json!(format!("slow-{index}")))
            .collect();
        for id in &slow {
            client
                .send(&call(
                    profile,
                    id.clone(),
                    "index_repository",
                    json!({"repo": ".", "head": "HEAD"}),
                ))
                .await;
        }
        for id in &slow {
            client
                .send(
                    &json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                              "params": {"requestId": id, "reason": "test"}}),
                )
                .await;
        }
        // The server reads frames in order: once this barrier is answered,
        // every slow call was dispatched and every cancellation applied, so
        // no cancelled call can take a slot any more.
        let barrier = client.ask(&list(profile, "barrier")).await;
        assert!(barrier["result"]["tools"].is_array());
        wait_for_capacity(&server).await;

        let fresh: Vec<Value> = (0..MAX_CONCURRENT_CALLS)
            .map(|index| json!(format!("fresh-{index}")))
            .collect();
        for id in &fresh {
            client
                .send(&call(profile, id.clone(), "check_diff", check_diff_args()))
                .await;
        }
        for reply in client.responses(&fresh).await {
            let result = envelope(profile, &reply);
            assert_eq!(result["tool"], "check_diff");
            assert_eq!(reply["result"]["isError"], false, "{reply}");
        }
        wait_for_capacity(&server).await;
        client.close().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fifth_concurrent_call_reports_capacity() {
    let repo = repository();
    let server = Server::new(engine(&repo));
    let mut client = Client::open(server.clone(), ProtocolProfile::V2025_11_25).await;
    let ids: Vec<Value> = (0..12).map(|index| json!(index)).collect();
    for id in &ids {
        client
            .send(&call(
                ProtocolProfile::V2025_11_25,
                id.clone(),
                "index_repository",
                json!({"repo": ".", "head": "HEAD"}),
            ))
            .await;
    }
    let replies = client.responses(&ids).await;
    let mut busy = 0;
    for reply in &replies {
        let result = &reply["result"];
        if result["isError"] == true {
            assert_eq!(result["content"][0]["text"], CAPACITY_MESSAGE, "{reply}");
            assert!(result.get("structuredContent").is_none());
            busy += 1;
        } else {
            envelope(ProtocolProfile::V2025_11_25, reply);
        }
    }
    assert!(busy <= ids.len() - MAX_CONCURRENT_CALLS);
    wait_for_capacity(&server).await;
    client.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn timeout_returns_an_error_result_and_frees_the_slot() {
    let repo = repository();
    for profile in SUPPORTED_PROFILES {
        let server = Server::new(engine(&repo));
        let mut client = Client::open(server.clone(), profile).await;
        let reply = client
            .ask(&call(
                profile,
                1,
                "index_repository",
                json!({"repo": ".", "head": "HEAD", "timeout_ms": 1}),
            ))
            .await;
        assert_eq!(reply["result"]["isError"], false, "{reply}");
        let result = envelope(profile, &reply);
        assert_eq!(result["reason"]["code"], "TIMEOUT");
        assert_eq!(result["verdict"], "UNKNOWN");
        assert_eq!(result["data"]["complete"], false);
        wait_for_capacity(&server).await;
        let after = client
            .ask(&call(profile, 2, "check_diff", check_diff_args()))
            .await;
        assert_eq!(after["result"]["isError"], false, "{after}");
        client.close().await;
    }
}

// ---------------------------------------------------------------- disconnect

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn eof_stops_the_server_cleanly() {
    let repo = repository();
    // Before any request.
    Client::start(Server::new(engine(&repo))).close().await;
    // After a rejected first request.
    let mut client = Client::start(Server::new(engine(&repo)));
    let reply = client.ask(&request(1, "tools/list", Value::Null)).await;
    assert_eq!(error_code(&reply), INVALID_PARAMS);
    client.close().await;
    // In every lifecycle, with a call still running.
    for profile in SUPPORTED_PROFILES {
        let server = Server::new(engine(&repo));
        let mut client = Client::open(server.clone(), profile).await;
        client
            .send(&call(
                profile,
                "inflight",
                "index_repository",
                json!({"repo": ".", "head": "HEAD"}),
            ))
            .await;
        client.close().await;
        wait_for_capacity(&server).await;
    }
    // A truncated trailing frame is dropped, not answered with garbage.
    let mut client = Client::open(Server::new(engine(&repo)), ProtocolProfile::V2025_11_25).await;
    client
        .send_raw(b"{\"jsonrpc\":\"2.0\",\"id\":9,\"meth")
        .await;
    client.close().await;
}

// ---------------------------------------------------------------- HTTP

#[cfg(feature = "http")]
mod http {
    use super::*;
    use tokio::net::{TcpListener, TcpStream};

    const TOKEN: &str = "revision-tests-token-0123456789";

    struct Reply {
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
    }

    impl Reply {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        }

        /// The JSON-RPC body of a non-200 reply.
        fn json_lenient(&self) -> Value {
            serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("JSON body: {}", self.body))
        }

        fn json(&self) -> Value {
            assert_eq!(self.status, 200, "{}", self.body);
            assert!(self
                .header("content-type")
                .is_some_and(|value| value.starts_with("application/json")));
            assert_json_rpc_line(&format!("{}\n", self.body))
        }
    }

    struct Http {
        address: std::net::SocketAddr,
        stop: Option<tokio::sync::oneshot::Sender<()>>,
        task: JoinHandle<Result<(), String>>,
    }

    impl Http {
        async fn start(engine: Engine) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
            let task = tokio::spawn(async move {
                sci_mcp::serve_http_listener(engine, listener, TOKEN.into(), async {
                    let _ = stopped.await;
                })
                .await
                .map_err(|error| error.to_string())
            });
            Self {
                address,
                stop: Some(stop),
                task,
            }
        }

        async fn send(
            &self,
            method: &str,
            headers: &[(&str, &str)],
            body: Option<&Value>,
        ) -> Reply {
            let body = body.map(Value::to_string).unwrap_or_default();
            let mut head = format!(
                "{method} /mcp HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n",
                self.address,
                body.len()
            );
            for (name, value) in headers {
                head.push_str(&format!("{name}: {value}\r\n"));
            }
            head.push_str("\r\n");
            let mut stream = TcpStream::connect(self.address).await.unwrap();
            stream.write_all(head.as_bytes()).await.unwrap();
            stream.write_all(body.as_bytes()).await.unwrap();
            let mut raw = Vec::new();
            tokio::time::timeout(WAIT, stream.read_to_end(&mut raw))
                .await
                .expect("HTTP reply in time")
                .unwrap();
            parse(&raw)
        }

        /// POST one JSON-RPC message with a valid token.
        async fn post(&self, frame: &Value, extra: &[(&str, &str)]) -> Reply {
            let auth = format!("Bearer {TOKEN}");
            let mut headers = vec![
                ("Authorization", auth.as_str()),
                ("Content-Type", "application/json"),
                ("Accept", "application/json, text/event-stream"),
            ];
            headers.extend_from_slice(extra);
            self.send("POST", &headers, Some(frame)).await
        }

        /// POST a request the way `profile` sends it over HTTP: `2026-07-28`
        /// adds the SEP-2243 standard headers.
        async fn ask(&self, profile: ProtocolProfile, frame: &Value) -> Value {
            let method = frame["method"].as_str().unwrap().to_owned();
            let name = frame["params"]["name"].as_str().map(str::to_owned);
            let mut extra = vec![("MCP-Protocol-Version", profile.revision())];
            if profile == ProtocolProfile::V2026_07_28 {
                extra.push(("Mcp-Method", method.as_str()));
                if let Some(name) = name.as_deref() {
                    extra.push(("Mcp-Name", name));
                }
            }
            let reply = self.post(frame, &extra).await.json();
            assert_eq!(reply["id"], frame["id"]);
            reply
        }

        async fn stop(mut self) {
            let _ = self.stop.take().unwrap().send(());
            let outcome = tokio::time::timeout(WAIT, self.task)
                .await
                .expect("HTTP server stopped")
                .unwrap();
            assert_eq!(outcome, Ok(()));
        }
    }

    fn parse(raw: &[u8]) -> Reply {
        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("HTTP head");
        let head = String::from_utf8(raw[..split].to_vec()).unwrap();
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .unwrap()
            .split(' ')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers: Vec<(String, String)> = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
            .collect();
        let mut body = raw[split + 4..].to_vec();
        let chunked = headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("transfer-encoding") && value.contains("chunked")
        });
        if chunked {
            let mut decoded = Vec::new();
            let mut rest = body.as_slice();
            loop {
                let end = rest.windows(2).position(|w| w == b"\r\n").unwrap();
                let size =
                    usize::from_str_radix(std::str::from_utf8(&rest[..end]).unwrap().trim(), 16)
                        .unwrap();
                rest = &rest[end + 2..];
                if size == 0 {
                    break;
                }
                decoded.extend_from_slice(&rest[..size]);
                rest = &rest[size + 2..];
            }
            body = decoded;
        }
        Reply {
            status,
            headers,
            body: String::from_utf8(body).unwrap(),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn http_requires_the_bearer_token_and_claims_no_legacy_sse() {
        let repo = repository();
        let server = Http::start(engine(&repo)).await;
        let frame = list(ProtocolProfile::V2025_11_25, 1);
        let json = [
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
        ];
        let anonymous = server.send("POST", &json, Some(&frame)).await;
        assert_eq!(anonymous.status, 401);
        assert_eq!(anonymous.header("www-authenticate"), Some("Bearer"));
        let wrong = format!("Bearer {}x", &TOKEN[1..]);
        let mut headers = json.to_vec();
        headers.push(("Authorization", wrong.as_str()));
        assert_eq!(
            server.send("POST", &headers, Some(&frame)).await.status,
            401
        );

        let auth = format!("Bearer {TOKEN}");
        let authorized = [
            ("Authorization", auth.as_str()),
            ("Accept", "text/event-stream"),
        ];
        let get = server.send("GET", &authorized, None).await;
        assert_eq!(get.status, 405);
        assert_eq!(get.header("allow"), Some("POST"));
        assert_eq!(server.send("DELETE", &authorized, None).await.status, 405);
        server.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn http_replays_every_revision_with_identical_decisions() {
        let repo = repository();
        let direct = engine(&repo);
        direct.execute(Tool::CheckDiff, check_diff_args()).unwrap();
        let expected = decision(
            direct
                .execute(Tool::CheckDiff, check_diff_args())
                .unwrap()
                .json,
        );
        let server = Http::start(engine(&repo)).await;
        for profile in SUPPORTED_PROFILES {
            if profile.requires_initialize() {
                let init = server
                    .ask(
                        profile,
                        &request(
                            "init",
                            "initialize",
                            json!({"protocolVersion": profile.revision(), "capabilities": {},
                                   "clientInfo": {"name": "revision-tests", "version": "1"}}),
                        ),
                    )
                    .await;
                assert_eq!(init["result"]["protocolVersion"], profile.revision());
                let initialized = server
                    .post(
                        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                        &[("MCP-Protocol-Version", profile.revision())],
                    )
                    .await;
                assert_eq!(initialized.status, 202);
            }
            check_tools(profile, &server.ask(profile, &list(profile, 1)).await);
            let reply = server
                .ask(
                    profile,
                    &call(profile, "call", "check_diff", check_diff_args()),
                )
                .await;
            assert_eq!(
                decision(envelope(profile, &reply)),
                expected,
                "{}",
                profile.revision()
            );
        }
        server.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn http_rejects_bad_latest_metadata() {
        let repo = repository();
        let server = Http::start(engine(&repo)).await;
        let latest = ProtocolProfile::V2026_07_28;
        // Header and _meta disagree: rmcp's SEP-2243 check (-32020).
        let mismatch = server
            .post(
                &list(latest, 1),
                &[
                    ("MCP-Protocol-Version", "2025-11-25"),
                    ("Mcp-Method", "tools/list"),
                ],
            )
            .await;
        assert_eq!(mismatch.status, 400);
        assert_eq!(error_code(&mismatch.json_lenient()), -32020);
        // A 2026-07-28 header without per-request _meta.
        let missing = server
            .post(
                &request(2, "tools/list", json!({})),
                &[
                    ("MCP-Protocol-Version", "2026-07-28"),
                    ("Mcp-Method", "tools/list"),
                ],
            )
            .await;
        assert_eq!(missing.status, 400);
        assert_eq!(error_code(&missing.json_lenient()), INVALID_PARAMS);
        // Unknown header versions are refused before any handler runs.
        let unknown = server
            .post(
                &request(3, "tools/list", json!({"_meta": meta("2099-01-01")})),
                &[
                    ("MCP-Protocol-Version", "2099-01-01"),
                    ("Mcp-Method", "tools/list"),
                ],
            )
            .await;
        assert_eq!(unknown.status, 400);
        // A header-pinned 2025-11-25 request without _meta gets that
        // revision's shape (no resultType, no cache hints).
        let legacy = server
            .ask(
                ProtocolProfile::V2025_11_25,
                &list(ProtocolProfile::V2025_11_25, 4),
            )
            .await;
        check_tools(ProtocolProfile::V2025_11_25, &legacy);
        server.stop().await;
    }
}
