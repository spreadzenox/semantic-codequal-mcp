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
        Self::with(root, |sci| sci)
    }

    fn with(root: &std::path::Path, more: impl Fn(&mut Command) -> &mut Command) -> Self {
        let mut sci = Command::new(env!("CARGO_BIN_EXE_sci"));
        sci.args(["mcp", "serve"]).current_dir(root).env("XDG_CACHE_HOME", root.join("cache")).stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = more(&mut sci).spawn().unwrap();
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
    let prompts = server.ask("prompts/list", json!({}));
    assert_eq!(prompts["result"]["prompts"][0]["name"], "clean");
    // This folder has no commit to compare with.
    let refused = server.ask("prompts/get", json!({"name": "clean", "arguments": {"folder": ".", "step": ""}}));
    assert!(refused["error"]["message"].as_str().unwrap().contains("needs a git repository"), "{refused}");
    assert_eq!(server.ask("prompts/get", json!({"name": "clear"}))["error"]["code"], -32602);
    let unknown = server.ask("tools/call", json!({"name": "nothing", "arguments": {}}));
    assert_eq!(unknown["error"]["code"], -32602);
    let wrong = server.ask("tools/call", json!({"name": "find_callers", "arguments": {"nom": "x"}}));
    assert_eq!(wrong["error"]["code"], -32602);
    server.leave();
}

#[test]
fn a_line_that_is_not_json_gets_a_parse_error_and_the_server_goes_on() {
    let dir = project();
    let mut server = Server::start(dir.path());
    server.ask(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}),
    );
    server.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    writeln!(server.input.as_mut().unwrap(), "this is not json{{{{").unwrap();
    server.input.as_mut().unwrap().write_all(&[0xFF, b'\n']).unwrap();
    writeln!(server.input.as_mut().unwrap()).unwrap();
    for _ in 0..2 {
        let mut line = String::new();
        server.output.read_line(&mut line).unwrap();
        let error: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(error, json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Parse error"}}), "{line}");
    }
    let ping = server.ask("ping", json!({}));
    assert!(ping["result"].is_object(), "{ping}");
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

/// Agents start it where they work: the whole repository is looked at, and paths lead there from here.
#[test]
fn a_server_started_in_a_folder_sees_the_repository_around_it() {
    let dir = project();
    std::fs::create_dir(dir.path().join("app")).unwrap();
    std::fs::write(dir.path().join("app/use.py"), "from text import shout\n\nprint(shout(['a']))\n").unwrap();
    assert!(Command::new("git").args(["init", "-q"]).current_dir(dir.path()).status().unwrap().success());
    let mut server = Server::start(&dir.path().join("app"));
    server.ask("initialize", json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}));
    server.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let mut call = |name: &str, arguments: Value| server.ask("tools/call", json!({"name": name, "arguments": arguments}))["result"].clone();
    let callers = call("find_callers", json!({"name": "shout"}));
    let one = &callers["structuredContent"]["found"][0];
    assert_eq!((&one["path"], &one["callers"][0]["path"]), (&json!("../text.py"), &json!("use.py")), "{callers}");
    let found = call("find_existing_implementation", json!({"words": "send a letter by post"}));
    assert!(found["structuredContent"]["advice"].as_str().unwrap().contains(" ../text.py:1"), "{found}");
    let lost = call("find_duplicates", json!({"under": "nowhere"}));
    assert!(lost["isError"] == true && lost["content"][0]["text"].as_str().unwrap().contains("no such file or folder: nowhere"), "{lost}");
    server.leave();
}

/// A server that ends leaves the agent without a word: it stays, and tells each call which folder it was given.
#[test]
fn a_server_started_from_a_home_waits_for_a_repository() {
    let dir = project();
    let home = dir.path().canonicalize().unwrap();
    let mut server = Server::with(&home, |sci| sci.env("HOME", &home));
    let hello = server.ask("initialize", json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}));
    assert!(hello["result"]["instructions"].as_str().unwrap().contains("is your home folder"), "{hello}");
    server.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    assert_eq!(server.ask("tools/list", json!({}))["result"]["tools"].as_array().unwrap().len(), sci_app::Tool::ALL.len());
    let mut call = |name: &str, arguments: Value| server.ask("tools/call", json!({"name": name, "arguments": arguments}))["result"].clone();
    for tool in sci_app::Tool::ALL {
        let told = call(tool.name(), json!({}));
        assert!(told["isError"] == true && told["content"][0]["text"].as_str().unwrap().contains("Name the project with --repo <folder>"), "{told}");
    }
    assert!(!home.join("cache").exists(), "something was read");
    assert!(Command::new("git").args(["init", "-q"]).current_dir(&home).status().unwrap().success());
    assert_eq!(call("find_callers", json!({"name": "shout"}))["structuredContent"]["total"], 1);
    server.leave();
}
