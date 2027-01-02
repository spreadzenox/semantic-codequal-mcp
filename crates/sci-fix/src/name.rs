//! A name for statements that had none. Every word comes from the code: what
//! its calls do, what they give, what the functions around it have in common.
//! Several names are made; the one closest in meaning to the code wins, and one
//! that rests on nothing says so.
use crate::extract::{parts, Run};
use crate::project::directory;
use sci_meaning::{Meaning, Parts};
use sci_uast::{Kind, NodeId, Op, Role};
use std::collections::HashSet;

pub struct Name {
    pub words: Vec<String>,
    /// It says what the code does; else a person should choose.
    pub sure: bool,
}

/// What is known of the statements.
pub struct About<'a, 'b> {
    pub runs: &'b [Run<'a>],
    /// The functions around each.
    pub holders: &'b [&'b str],
    /// Variables it receives, in the words of the first.
    pub inputs: &'b [String],
    /// For each value it gives, what each place calls it.
    pub gives: &'b [Vec<String>],
    pub returns: bool,
    /// Values that differ, now parameters.
    pub differs: usize,
}

const VERBS: &[&str] = &[
    "add", "append", "apply", "ask", "assert", "assign", "attach", "bind", "build", "cache", "calculate", "call", "cancel", "change", "check",
    "clean", "clear", "click", "clone", "close", "collect", "compare", "compile", "compute", "configure", "confirm", "connect", "convert",
    "copy", "count", "create", "decode", "decrypt", "delete", "deploy", "describe", "detect", "disable", "discard", "dispatch", "display",
    "download", "draw", "drop", "emit", "enable", "encode", "encrypt", "enqueue", "ensure", "escape", "estimate", "execute", "expand", "expect",
    "export", "extract", "fetch", "fill", "filter", "find", "finish", "flush", "format", "generate", "get", "group", "handle", "hash", "hide",
    "import", "init", "initialize", "insert", "install", "invoke", "join", "launch", "list", "load", "lock", "log", "lookup", "make", "map", "mark",
    "measure", "merge", "mock", "mount", "move", "normalize", "notify", "open", "pack", "paint", "parse", "patch", "pick", "plan", "play", "post",
    "prepare", "print", "process", "prompt", "publish", "pull", "push", "query", "read", "record", "refresh", "refuse", "register", "reject",
    "release", "reload", "remove", "rename", "render", "replace", "report", "request", "require", "reset", "resize", "resolve", "restart",
    "restore", "retry", "return", "revoke", "round", "run", "sanitize", "save", "scan", "schedule", "score", "search", "seed", "select", "send",
    "serialize", "serve", "set", "setup", "show", "sign", "skip", "sort", "split", "start", "stop", "store", "strip", "submit", "subscribe",
    "sum", "summarize", "sync", "test", "toggle", "track", "transform", "translate", "trim", "unlock", "update", "upload", "upsert", "use",
    "validate", "verify", "visit", "wait", "walk", "warn", "watch", "wrap", "write",
];
/// Calls that say nothing of what the code is for.
const PLAIN: &[&str] = &["get", "set", "push", "append", "add", "map", "filter", "join", "split", "log", "print", "format", "use", "test", "round", "sort", "list", "strip", "trim", "replace", "expect", "assert", "clear", "copy", "return", "remove", "call", "select", "insert"];
/// Names of variables that any function could have.
const PLAIN_NAMES: &[&str] = &[
    "data", "result", "results", "res", "ret", "out", "output", "value", "values", "val", "raw", "row", "rows", "json", "body", "text", "tmp",
    "item", "items", "list", "obj", "object", "found", "response", "resp", "info", "entry", "entries", "content", "payload", "params", "args",
    "bytes", "ctx", "state", "seen", "all", "buf", "buffer", "str", "string", "num", "total", "acc", "current", "next", "prev", "first", "last", "temp",
    "old", "new", "x", "y", "z", "i", "j", "k", "n", "a", "b", "c", "d", "e", "f", "g", "h", "m", "p", "q", "r", "s", "t", "u", "v", "w", "o", "l", "el", "err", "error", "ok", "parts",
];
/// Words that any function could have and that still name a thing.
const KNOWN: &[&str] = &["body", "json", "response", "payload", "params"];
/// What a constant ends with, and that says how it is used rather than what it is.
const ENDS: &[&str] = &["url", "uri", "path", "endpoint", "api", "key", "file", "dir", "id", "name", "default", "timeout", "ms"];

fn plain(words: &[String]) -> bool {
    words.iter().all(|w| PLAIN_NAMES.contains(&w.as_str()) || w.chars().all(|c| c.is_ascii_digit()))
}

/// Too little for a name that other files read: `int`, `x2`. A tool, `adb`, is
/// known by three letters.
pub fn thin(name: &str) -> bool {
    let short = name.trim_matches('_');
    short.len() < 3 || matches!(short, "int" | "str" | "num" | "bool" | "obj" | "arr" | "func" | "tmp" | "ret" | "val" | "cmp" | "cur") || plain(&parts(name))
}

/// The words in common of two names that each say something of their own:
/// `getRussianPlural` and `getBelarusianPlural` do not do the same for a reader.
pub fn apart(a: &str, b: &str) -> Option<String> {
    let (a, b) = (parts(a), parts(b));
    let own = |x: &[String], y: &[String]| x.iter().any(|w| !y.contains(w) && !alike(w, y));
    (own(&a, &b) && own(&b, &a)).then(|| a.iter().filter(|w| b.contains(w)).cloned().collect::<Vec<_>>().join("_"))
}

/// Does the variable say nothing of what it holds?
pub fn loose(name: &str) -> bool {
    let words = parts(name);
    name.len() < 3 || words.len() == 1 && matches!(words[0].as_str(), "result" | "res" | "ret" | "out" | "tmp" | "val" | "value" | "x")
}

fn verb(word: &str) -> bool {
    VERBS.contains(&word)
}

struct Call {
    words: Vec<String>,
    node: NodeId,
    /// A statement of its own.
    alone: bool,
}

/// Names for the statements, the best first.
pub fn names(about: &About) -> Vec<Name> {
    let base = &about.runs[0];
    let text = base.text;
    let calls = calls(base);
    let mut all: Vec<(Vec<String>, f32)> = Vec::new();
    let shared = shared(about.holders);
    let topic = topic(about);
    let object = about.inputs.iter().find_map(|i| i.strip_suffix("_id").or_else(|| i.strip_suffix("Id"))).map(parts).filter(|p| !plain(p));

    if base.whole && !shared.is_empty() {
        // The functions are the statements: what they share in name is what they do.
        let mut words = shared.clone();
        // The topic of the file says where it is, not what it does.
        let vague = words.len() == 1 && verb(&words[0]) && object.is_none();
        if words.len() == 1 && verb(&words[0]) {
            words.extend(object.clone().or_else(|| topic.clone()).unwrap_or_default());
        }
        let good = words.len() > 1 && words.len() < 6 && !vague;
        all.push((words, if good { 1.2 } else { 0.3 }));
    }

    // What it gives.
    let nouns: Vec<Vec<String>> = about.gives.iter().map(|names| noun(names)).collect();
    if !nouns.is_empty() || about.returns {
        let given = if about.returns { returned(base) } else { None };
        let nouns = if about.returns { given.iter().map(|n| vec![parts(n)]).map(|n| n.concat()).collect() } else { nouns };
        let how: Vec<(&str, f32)> = if about.returns {
            vec![maker(base, given.as_deref(), &calls)]
        } else {
            about.gives.iter().map(|g| maker(base, Some(&g[0]), &calls)).collect()
        };
        let from_env = about.inputs.is_empty() && about.differs == 0 && calls_env(base);
        let best = how.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or(("build", 0.2));
        let mut words: Vec<String> = Vec::new();
        let mut trust = best.1;
        match nouns.first() {
            Some(first) if !plain(first) => {
                words.extend(first.iter().take(4).cloned());
                if let Some(second) = nouns.get(1).filter(|s| !plain(s) && !s.iter().any(|w| alike(w, first)) && s.len() + first.len() < 5) {
                    words.push("and".into());
                    words.extend(second.iter().cloned());
                }
            }
            // `parse_body`: with a verb that says more than `get`.
            Some(first) if best.1 >= 0.6 && first.len() == 1 && KNOWN.contains(&first[0].as_str()) && subject(base, &calls).is_none() => words.extend(first.iter().cloned()),
            _ => match (nouns.iter().skip(1).find(|n| !plain(n)).cloned().or_else(|| subject(base, &calls)), &topic) {
                (Some(other), _) => words.extend(other),
                // What the file is about is not what this gives.
                (None, Some(topic)) => {
                    words.extend(topic.iter().cloned());
                    trust = trust.min(0.4);
                }
                (None, None) => {
                    words.extend(nouns.first().cloned().unwrap_or_default());
                    trust = 0.0;
                }
            },
        }
        if from_env {
            words.truncate(3);
            words.extend(["from".into(), "env".into()]);
            all.push((words.clone(), trust + 0.2));
        }
        let grouped = words.iter().any(|w| w == "by") && words.first().is_some_and(|w| w == "by");
        let lead = if grouped { "group" } else { best.0 };
        if words.first().is_none_or(|w| !verb(w)) {
            words.insert(0, lead.into());
        }
        if grouped {
            trust = 1.0;
        }
        // `[server, port, client]` named after one of them; `call1`.
        if nouns.len() > 2 && !grouped || words.iter().any(|w| w.ends_with(|c: char| c.is_numeric())) {
            trust = trust.min(0.4);
        }
        // `resetModules(); mock(…)`: a test that also prepares what is around it.
        if sci_dup::is_test(&text.path) && calls.iter().any(|c| c.alone) {
            trust = trust.min(0.4);
        }
        if !words.is_empty() {
            all.push((words, trust));
        }
    } else {
        effects(about, &calls, topic.as_ref(), &mut all);
    }
    if !base.whole && shared.len() > 1 && all.iter().all(|c| c.1 < 0.5) {
        let mut words = shared.clone();
        if !verb(&words[0]) {
            words.insert(0, if sci_dup::is_test(&text.path) { "prepare" } else { "handle" }.into());
        }
        all.push((words, 0.4));
    }
    if all.is_empty() {
        let words = topic.clone().or_else(|| Some(shared.clone()).filter(|s| !s.is_empty())).unwrap_or_else(|| vec!["steps".into()]);
        all.push(([vec!["shared".to_owned()], words].concat(), 0.0));
    }
    let code: String = base.nodes.iter().map(|n| crate::view::slice(text, *n)).collect::<Vec<_>>().join("\n");
    let doc = Meaning::of_function(&Parts { code: &code, path: &text.path, ..Default::default() });
    let score = |c: &(Vec<String>, f32)| c.1 + Meaning::of(&c.0.join(" ")).query().alike(&doc);
    // A verb alone is often the name of something that is there: said of what?
    let input = about.inputs.iter().map(|i| parts(i)).find(|p| !plain(p));
    let more: Vec<(Vec<String>, f32)> = all.iter().filter(|c| c.0.len() == 1 && verb(&c.0[0])).flat_map(|c| {
        let rest: Vec<String> = shared.iter().filter(|w| **w != c.0[0]).cloned().collect();
        let rest = Some(rest).filter(|r| !r.is_empty() && !verb(&r[0]));
        [rest, input.clone(), topic.clone()].into_iter().flatten().map(|w| ([c.0.clone(), w].concat(), c.1 - 0.1)).collect::<Vec<_>>()
    }).collect();
    all.extend(more);
    all.sort_by(|a, b| score(b).total_cmp(&score(a)));
    all.into_iter().filter(|c| !c.0.is_empty()).map(|(mut words, trust)| {
        words.dedup();
        Name { sure: trust >= 0.5, words }
    }).collect()
}

/// Other names for the same statements, when no name is sure: somebody chooses.
pub fn others(about: &About) -> Vec<Vec<String>> {
    let base = &about.runs[0];
    let tree = &base.text.tree;
    let calls = calls(base);
    let topic = topic(about);
    let given = if about.returns { returned(base).map(|n| parts(&n)) } else { about.gives.first().map(|g| noun(g)) };
    let input = about.inputs.iter().map(|i| parts(i)).find(|p| !plain(p) && !verb(&p[0]));
    let waits = base.nodes.iter().flat_map(|n| tree.subtree(*n)).any(|n| tree.node(n).kind == Kind::Unary && tree.node(n).op == Op::Await);
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut say = |words: &[&[String]]| {
        let mut words = words.concat();
        words.dedup();
        if words.len() > 1 && words.len() < 6 {
            out.push(words);
        }
    };
    let one = |w: &str| vec![w.to_owned()];
    if let Some(given) = given.filter(|g| !g.is_empty()) {
        let how = match maker(base, None, &calls).0 {
            "get" | "create" if waits => "fetch",
            "get" => "read",
            how => how,
        };
        let known = !plain(&given);
        if known {
            say(&[&one(how), &given]);
        }
        if let Some(input) = input.as_ref().filter(|i| !given.iter().any(|g| i.contains(g))) {
            say(&[&given, &one(if known { "of" } else { "from" }), input]);
        }
        if let Some(topic) = topic.as_ref().filter(|t| !given.iter().any(|g| t.contains(g))) {
            say(&[&one(how), topic, &given]);
        }
        return out;
    }
    // What it does last is most often what it is for.
    for c in calls.iter().rev().filter(|c| c.alone && verb(&c.words[0])).take(2) {
        let own: Vec<String> = c.words[1..].to_vec();
        match [Some(own), input.clone(), topic.clone()].into_iter().flatten().find(|w| !w.is_empty() && !plain(w)) {
            Some(what) => say(&[&one(&c.words[0]), &what]),
            None => {}
        }
    }
    let shared = shared(about.holders);
    if !shared.is_empty() {
        say(&[&if verb(&shared[0]) { Vec::new() } else { one("run") }, &shared]);
    }
    out
}

/// `weight` and `weighted`.
fn alike(word: &str, others: &[String]) -> bool {
    others.iter().any(|o| {
        let same = word.chars().zip(o.chars()).take_while(|(a, b)| a == b).count();
        same >= 4 && same + 3 >= word.len().min(o.len())
    })
}

fn calls(r: &Run) -> Vec<Call> {
    let tree = &r.text.tree;
    r.nodes.iter().flat_map(|n| tree.subtree(*n)).filter(|n| tree.node(*n).kind == Kind::Call).filter_map(|id| {
        let callee = tree.child(id, Role::Callee)?;
        let mut up = r.text.parents[id as usize];
        while tree.node(up).kind == Kind::Unary && tree.node(up).op == Op::Await {
            up = r.text.parents[up as usize];
        }
        let words = parts(tree.name(callee));
        (!words.is_empty()).then_some(Call { words, node: id, alone: tree.node(up).kind == Kind::Block })
    }).collect()
}

/// What all these names have in common, in the order of the first.
fn shared(names: &[&str]) -> Vec<String> {
    let all: Vec<Vec<String>> = names.iter().filter(|n| !n.is_empty()).map(|n| parts(n.rsplit(['.', ':']).next().unwrap_or(n))).collect();
    let Some(first) = all.first() else { return Vec::new() };
    let mut out: Vec<String> = first.iter().filter(|w| all.iter().all(|a| a.contains(w))).cloned().collect();
    out.retain(|w| !matches!(w.as_str(), "test" | "it" | "should" | "main" | "a" | "the" | "and" | "of" | "with"));
    out.truncate(5);
    out
}

/// What the file is about, less the name of the project.
fn topic(about: &About) -> Option<Vec<String>> {
    let of = |path: &str| {
        let whole: HashSet<String> = directory(path).split('/').flat_map(parts).collect();
        let mut words = parts(crate::place::stem(path));
        words.retain(|w| !whole.contains(w) && !matches!(w.as_str(), "test" | "tests" | "spec" | "index" | "main" | "utils" | "util" | "proj" | "mod" | "lib" | "init" | "app" | "check" | "cli"));
        words
    };
    let first = of(&about.runs[0].text.path);
    let words: Vec<String> = first.into_iter().filter(|w| about.runs.iter().all(|r| of(&r.text.path).contains(w))).collect();
    // The name a repository gives itself starts most of its scripts.
    let words = if words.len() > 1 { words[1..].to_vec() } else { words };
    (!words.is_empty() && words.len() < 4 && !plain(&words)).then_some(words)
}

/// One noun for a value that each place calls its own way.
fn noun(names: &[String]) -> Vec<String> {
    let all: Vec<Vec<String>> = names.iter().map(|n| parts(n)).collect();
    let common: Vec<String> = all[0].iter().filter(|w| all.iter().all(|a| a.contains(w))).cloned().collect();
    if !common.is_empty() && !plain(&common) {
        return common;
    }
    let mut best = all;
    best.sort_by_key(|w| (plain(w), std::cmp::Reverse(w.len().min(3))));
    best.remove(0)
}

/// The variable that is returned.
fn returned(r: &Run) -> Option<String> {
    let tree = &r.text.tree;
    let last = *r.nodes.last()?;
    let value = tree.child(last, Role::Value).or_else(|| tree.children(last).next()).filter(|_| tree.node(last).kind == Kind::Return)?;
    (tree.node(value).kind == Kind::Name).then(|| tree.name(value).to_owned())
}

/// The verb for how a value is made, and how much it says.
fn maker<'c>(r: &Run, value: Option<&str>, calls: &'c [Call]) -> (&'c str, f32) {
    let tree = &r.text.tree;
    let all = || r.nodes.iter().flat_map(|n| tree.subtree(*n));
    let has = |words: &[&str]| calls.iter().any(|c| words.contains(&c.words[0].as_str()));
    let set: Vec<NodeId> = all().filter(|id| {
        matches!(tree.node(*id).kind, Kind::Let | Kind::Assign)
            && tree.with_role(*id, Role::Target).any(|t| crate::view::names(r.text, t).iter().any(|n| Some(tree.name(*n)) == value))
    }).collect();
    let filled = |methods: &[&str]| calls.iter().any(|c| {
        methods.contains(&c.words[0].as_str()) && tree.child(c.node, Role::Callee).and_then(|m| tree.child(m, Role::Object)).is_some_and(|o| Some(tree.name(o)) == value)
    });
    let text = |id: NodeId| crate::view::slice(r.text, id);
    let query = all().any(|n| tree.node(n).op == Op::Str && text(n).to_uppercase().contains("SELECT "));
    let counted = set.iter().any(|s| text(*s).to_uppercase().contains("COUNT("));
    // `x = x.lenient()` changes what was made before.
    let own = |v: NodeId| tree.subtree(v).any(|n| tree.node(n).kind == Kind::Name && Some(tree.name(n)) == value);
    let made = set.iter().rev().filter_map(|s| tree.child(*s, Role::Value)).find(|v| !own(*v)).or_else(|| set.last().and_then(|s| tree.child(*s, Role::Value)));
    let first = set.first().and_then(|s| tree.child(*s, Role::Value));
    let value_call = made.and_then(|m| calls.iter().find(|c| {
        let n = tree.node(m);
        let inner = if n.kind == Kind::Unary && n.op == Op::Await { tree.child(m, Role::Value) } else { Some(m) };
        Some(c.node) == inner
    }));
    if counted {
        return ("count", 0.7);
    }
    if first.is_some_and(|f| tree.node(f).kind == Kind::List) && filled(&["push", "append"]) {
        return ("collect", 0.8);
    }
    if let Some(call) = value_call {
        let word = call.words[0].as_str();
        if matches!(word, "find" | "next") {
            return ("find", 0.9);
        }
        if verb(word) && !PLAIN.contains(&word) {
            return (word, 0.8);
        }
    }
    // For this value, or for another one?
    let near = |words: &[&str]| set.is_empty() || set.iter().any(|s| calls.iter().any(|c| tree.subtree(*s).contains(&c.node) && words.contains(&c.words[0].as_str())));
    if has(&["fetch", "request"]) {
        return ("fetch", if near(&["fetch", "request"]) { 0.8 } else { 0.4 });
    }
    if query || has(&["execute", "query"]) {
        let read = ["execute", "query", "fetchall", "fetchone", "all", "get", "run"];
        return ("load", if query || near(&read) { 0.7 } else { 0.4 });
    }
    if has(&["hmac", "digest", "sign"]) {
        return ("compute", 0.7);
    }
    if has(&["loads", "parse"]) {
        return ("parse", 0.6);
    }
    let adds = all().any(|n| tree.node(n).kind == Kind::Assign && tree.node(n).op == Op::Add);
    if adds {
        return ("compute", 0.7);
    }
    match made.map(|m| tree.node(m).kind) {
        Some(Kind::Template) => ("format", 0.6),
        Some(Kind::Map | Kind::Composite | Kind::Comp | Kind::List) => ("build", 0.6),
        Some(Kind::Call) if sci_dup::is_test(&r.text.path) => ("make", 0.6),
        Some(Kind::Call) => ("create", 0.5),
        Some(Kind::Binary) => ("compute", 0.5),
        _ => ("get", 0.4),
    }
}

fn calls_env(r: &Run) -> bool {
    let source: String = r.nodes.iter().map(|n| crate::view::slice(r.text, *n)).collect();
    ["process.env", "os.environ", "os.getenv", "import.meta.env", "ENV["].iter().any(|e| source.contains(e))
}

/// What a constant given to a call is about: `fetch(TOKEN_URL)`.
fn subject(r: &Run, calls: &[Call]) -> Option<Vec<String>> {
    let tree = &r.text.tree;
    calls.iter().flat_map(|c| tree.with_role(c.node, Role::Arg)).filter(|a| tree.node(*a).kind == Kind::Name).find_map(|a| {
        let name = tree.name(a);
        if name.len() < 3 || name.contains(char::is_lowercase) {
            return None;
        }
        let mut words = parts(name);
        let whole = words.len();
        while words.last().is_some_and(|w| ENDS.contains(&w.as_str())) {
            words.pop();
        }
        (words.len() < whole && !words.is_empty() && !plain(&words)).then_some(words)
    })
}

/// Statements that give nothing: what they do to what they receive.
fn effects(about: &About, calls: &[Call], topic: Option<&Vec<String>>, all: &mut Vec<(Vec<String>, f32)>) {
    let base = &about.runs[0];
    let tree = &base.text.tree;
    let nodes = || base.nodes.iter().flat_map(|n| tree.subtree(*n));
    let root = |mut id: NodeId| {
        while let Some(o) = tree.child(id, Role::Object) {
            id = o;
        }
        id
    };
    // `day.kcal += …`, `args.sha = …`.
    let mut written: Vec<(&str, bool)> = Vec::new();
    let mut fields: Vec<&str> = Vec::new();
    for id in nodes().filter(|n| tree.node(*n).kind == Kind::Assign) {
        for t in tree.with_role(id, Role::Target).filter(|t| matches!(tree.node(*t).kind, Kind::Member | Kind::Index)) {
            written.push((tree.name(root(t)), tree.node(id).op == Op::Add));
            if tree.node(t).kind == Kind::Member {
                fields.push(tree.name(t));
            }
        }
    }
    let changed = about.inputs.iter().filter(|i| written.iter().any(|w| w.0 == i.as_str())).max_by_key(|i| written.iter().filter(|w| w.0 == i.as_str()).count());
    let other = about.inputs.iter().find(|i| Some(*i) != changed && parts(i).iter().all(|w| w != "id"));
    if let Some(target) = changed {
        let sums = written.iter().filter(|w| w.0 == target.as_str() && w.1).count();
        if sums * 2 > written.iter().filter(|w| w.0 == target.as_str()).count() {
            let mut words = vec!["add".to_owned()];
            words.extend(other.map(|o| parts(o)).unwrap_or_default());
            words.push("to".into());
            words.extend(parts(target));
            all.push((words, 0.9));
        }
    }
    // The verb that comes back most.
    let mut verbs: Vec<(&str, usize)> = Vec::new();
    for c in calls.iter().filter(|c| verb(&c.words[0]) && !PLAIN.contains(&c.words[0].as_str())) {
        match verbs.iter_mut().find(|v| v.0 == c.words[0]) {
            Some(v) => v.1 += 1,
            None => verbs.push((&c.words[0], 1)),
        }
    }
    verbs.sort_by_key(|v| std::cmp::Reverse(v.1));
    if let Some((word, n)) = verbs.first().copied() {
        let own = calls.iter().find(|c| c.words[0] == word).map(|c| c.words[1..].to_vec()).filter(|w| !w.is_empty() && !plain(w));
        let mut words = vec![word.to_owned()];
        let mut trust = 0.6;
        if let Some(target) = changed {
            let target = parts(target);
            let options = target.iter().any(|w| matches!(w.as_str(), "args" | "opts" | "options" | "config" | "settings" | "params"));
            if options {
                words.extend(topic.cloned().unwrap_or_default());
                words.push("options".into());
                trust = 0.9;
            } else {
                words.extend(target);
            }
        } else if let Some(own) = own {
            words.extend(own);
        } else if let Some(topic) = topic {
            words.extend(topic.iter().cloned());
            trust = 0.4;
        } else {
            trust = 0.3;
        }
        if n > 1 || calls.iter().any(|c| c.alone && c.words[0] == word) {
            all.push((words, trust));
        } else {
            all.push((words, trust - 0.2));
        }
    }
    // `a.download = name`: a property that is an order.
    if let Some(field) = fields.iter().find(|f| { let p = parts(f); p.len() == 1 && verb(&p[0]) && !PLAIN.contains(&p[0].as_str()) }) {
        let mut words = parts(field);
        let mut object = about.inputs.iter().map(|i| parts(i)).find(|p| !plain(p)).unwrap_or_default();
        // `filename` says how the file is called; the file is what is meant.
        match object.last_mut() {
            Some(last) if last == "name" => { object.pop(); }
            Some(last) if last.len() > 4 && last.ends_with("name") => last.truncate(last.len() - 4),
            _ => {}
        }
        words.extend(object);
        all.push((words, 0.9));
    }
    // Only a check.
    let throws = nodes().any(|n| tree.node(n).kind == Kind::Throw);
    // What is called before is what it does: the check only looks at its result.
    let asked = |id: NodeId| {
        let mut at = id;
        while at != sci_uast::NONE && !base.nodes.contains(&at) {
            if tree.node(at).kind == Kind::Throw || tree.node(at).role == Role::Cond {
                return true;
            }
            at = base.text.parents[at as usize];
        }
        false
    };
    if throws && calls.iter().all(|c| asked(c.node)) {
        if let Some(input) = about.inputs.iter().map(|i| parts(i)).find(|p| !plain(p)) {
            all.push(([vec!["require".to_owned()], input].concat(), 0.6));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_names_for_two_things() {
        assert_eq!(apart("getRussianPlural", "getBelarusianPlural").as_deref(), Some("get_plural"));
        assert_eq!(apart("endMs", "entryEndMs"), None);
        assert_eq!(apart("_non_utf8", "nonUtf8"), None);
    }
}
