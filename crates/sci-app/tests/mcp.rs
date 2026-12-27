//! The server as an agent meets it: the real program, over its pipes.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Server {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Server {
    fn start(root: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sci"))
            .args(["mcp", "serve"])
            .current_dir(root)
            .env("XDG_CACHE_HOME", root.join("cache"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().unwrap());
        Self { child, input, output }
    }

    fn send(&mut self, frame: &Value) {
        writeln!(self.input.as_mut().unwrap(), "{frame}").unwrap();
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.send(&json!({"jsonrpc": "2.0", "id": method, "method": method, "params": params}));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).expect("only frames on stdout");
        assert_eq!(reply["id"], method);
        reply
    }

    /// Closing the pipe is how a client leaves.
    fn leave(mut self) {
        drop(self.input.take());
        assert!(self.child.wait().unwrap().success());
    }
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let text = "def shout(words):\n    out = []\n    for word in words:\n        out.append(word.upper() + '!')\n    return ' '.join(out)\n";
    std::fs::write(dir.path().join("text.py"), text).unwrap();
    dir
}

#[test]
fn a_session_from_the_first_word_to_the_last() {
    let dir = project();
    let mut server = Server::start(dir.path());
    let hello = server.ask(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}),
    );
    assert_eq!(hello["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(hello["result"]["serverInfo"]["name"], "sci");
    server.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let tools = server.ask("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, sci_app::Tool::ALL.map(sci_app::Tool::name));
    assert!(tools["result"]["tools"].as_array().unwrap().iter().all(|t| t["annotations"]["readOnlyHint"] == true));
    let found = server.ask(
        "tools/call",
        json!({"name": "find_existing_implementation", "arguments": {"words": "upper case words joined"}}),
    );
    assert_eq!(found["result"]["structuredContent"]["found"][0]["name"], "shout");
    let unknown = server.ask("tools/call", json!({"name": "nothing", "arguments": {}}));
    assert_eq!(unknown["error"]["code"], -32602);
    let wrong = server.ask("tools/call", json!({"name": "find_callers", "arguments": {"nom": "x"}}));
    assert_eq!(wrong["error"]["code"], -32602);
    server.leave();
}

#[test]
fn the_latest_revision_needs_no_handshake() {
    let dir = project();
    let mut server = Server::start(dir.path());
    let meta = |revision: &str| {
        json!({"io.modelcontextprotocol/protocolVersion": revision, "io.modelcontextprotocol/clientCapabilities": {}})
    };
    let bare = server.ask("tools/list", json!({}));
    assert_eq!(bare["error"]["code"], -32602);
    let old = server.ask("tools/list", json!({"_meta": meta("2099-01-01")}));
    assert!(old["error"]["data"]["supported"].is_array(), "{old}");
    let callers = server.ask(
        "tools/call",
        json!({"name": "find_callers", "arguments": {"name": "shout"}, "_meta": meta("2026-07-28")}),
    );
    assert_eq!(callers["result"]["structuredContent"]["total"], 1, "{callers}");
    server.leave();
}
