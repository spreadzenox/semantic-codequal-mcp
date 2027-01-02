//! Calls that cost far more than the line they take.
use crate::facts::{Called, Cx, Shape};
use sci_uast::{flag, Kind, NodeId, Op, Role};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Work {
    ReadFile,
    /// A file written whole.
    WriteFile,
    /// A line more at the end of a file.
    Append,
    /// The names in a folder.
    ListFiles,
    /// The names in a folder and in all those below.
    WalkFiles,
    /// A whole object copied or turned into text.
    Copy,
    ParseYaml,
    ParseText,
    /// Another program is started.
    Spawn,
    /// A session with a mail server, a remote host, a browser.
    Connect,
    /// A session with a database.
    Open,
    /// A database that is a file: little more than opening the file.
    OpenLocal,
    Http,
    /// The rows of a store kept on the device.
    Rows,
    /// What the browser keeps, read and written while the page waits.
    Storage,
    StoreWrite,
    /// Asks the browser to lay the page out again.
    Layout,
    /// A pattern, a formatter, a calendar: built once, used many times.
    Build,
    /// A list put in order.
    Sort,
    /// Something waited for, not known by its name.
    Wait,
    /// A whole text gone through: cut, or changed everywhere.
    Text,
    /// A list or a text gone through to find one thing.
    Search,
    /// Asked of a client, a service, a store: maybe far away.
    Remote,
    Sleep,
}

impl Work {
    /// Milliseconds, to one digit.
    pub fn cost(self) -> f64 {
        match self {
            Work::ReadFile => 0.05,
            Work::WriteFile => 0.1,
            Work::Append => 0.03,
            Work::ListFiles => 2.0,
            Work::WalkFiles => 20.0,
            Work::Copy => 0.05,
            Work::ParseYaml => 10.0,
            Work::ParseText => 0.2,
            Work::Spawn => 20.0,
            Work::Connect => 200.0,
            Work::Open => 5.0,
            Work::OpenLocal => 0.3,
            Work::Http => 100.0,
            Work::Rows => 5.0,
            Work::Storage | Work::StoreWrite => 0.02,
            Work::Layout => 0.2,
            Work::Build => 0.02,
            Work::Sort => 0.05,
            Work::Wait => 5.0,
            Work::Text => 0.02,
            Work::Search => 0.005,
            Work::Remote => 1.0,
            Work::Sleep => 50.0,
        }
    }
}

/// Receivers that name a library: the name keeps its meaning there.
const LIBRARY: &[&str] = &["os", "fs", "filepath", "glob", "Dir", "Directory", "Files", "File", "Path", "FileManager", "io", "ioutil", "promises", "fsp", "path"];

/// Is `name` imported here from a module of the project?
fn imported_project(cx: &Cx, name: &str) -> bool {
    let t = cx.t;
    (0..t.nodes.len() as NodeId).any(|n| {
        if cx.kind(n) != Kind::ImportName {
            return false;
        }
        let local = t.child(n, Role::Target).map_or_else(|| t.name(n), |x| t.name(x));
        local == name && cx.above(n).find(|a| cx.kind(*a) == Kind::Import).is_some_and(|i| {
            let module = t.name(i);
            module.starts_with('.') || module.starts_with('/') || module.starts_with("@/")
        })
    })
}

/// Is `name` given a function of the project, or one required from it?
fn assigned_project(cx: &Cx, name: &str) -> bool {
    let t = cx.t;
    for n in 0..t.nodes.len() as NodeId {
        if !matches!(cx.kind(n), Kind::Let | Kind::Assign) || !t.with_role(n, Role::Target).any(|x| cx.kind(x) == Kind::Name && t.name(x) == name) {
            continue;
        }
        if let Some(v) = t.child(n, Role::Value) {
            if cx.kind(cx.bare(v)) == Kind::Function {
                return true;
            }
            let text = cx.text(v);
            if ((text.contains("require(") || text.contains("import(")) && (text.contains("./") || text.contains("../"))) || text.contains("require_relative") {
                return true;
            }
        }
    }
    false
}

/// Is the bare name `c` a function of the project: declared here, in the
/// class around the call where a bare name is that class, or imported
/// from the project? In JavaScript and TypeScript a method does not
/// shadow a global by a bare name.
pub(crate) fn bare_own(cx: &Cx, id: NodeId, c: &Called) -> bool {
    if c.recv.is_some() {
        return false;
    }
    if imported_project(cx, c.name) || assigned_project(cx, c.name) {
        return true;
    }
    let t = cx.t;
    let caller = cx.above(id).find(|a| cx.kind(*a) == Kind::Class).map(|a| t.name(a));
    t.functions().any(|f| {
        if t.name(f) != c.name {
            return false;
        }
        match cx.above(f).find(|a| cx.kind(*a) == Kind::Class) {
            None => true,
            Some(cl) => !cx.js() && caller == Some(t.name(cl)),
        }
    })
}

/// Is `c` a method of a class of the project, called on that class?
pub(crate) fn method_own(cx: &Cx, c: &Called) -> bool {
    let Some(r) = c.recv else { return false };
    let last = cx.text(r).rsplit(['.', ':', '>', '$']).next().unwrap_or("");
    if imported_project(cx, last) {
        return true;
    }
    let t = cx.t;
    t.functions().any(|f| t.name(f) == c.name && cx.above(f).find(|a| cx.kind(*a) == Kind::Class).is_some_and(|cl| t.name(cl) == last))
}

/// A function or class of this file goes by this name: the name is the project's, not a library's.
pub(super) fn own_name(cx: &Cx, c: &Called) -> bool {
    if let Some(r) = c.recv {
        if cx.text(r).split(['.', ':', '\\', '/', '$', '>']).any(|p| LIBRARY.contains(&p)) {
            return false;
        }
    }
    cx.t.functions().any(|f| cx.t.name(f) == c.name) || (0..cx.t.nodes.len() as NodeId).any(|n| cx.kind(n) == Kind::Class && cx.t.name(n) == c.name)
}

pub fn call(cx: &Cx, id: NodeId, c: &Called) -> Option<Work> {
    if cx.t.lang == sci_uast::Lang::Swift {
        return super::swift::work(cx, id, c);
    }
    let full = cx.full(id).unwrap_or_default();
    let full = full.as_str();
    let recv = c.recv.map(|r| cx.text(r)).unwrap_or("");
    let last = recv.rsplit(['.', ':', '>', '$']).next().unwrap_or("");
    let bare = c.recv.is_none();
    let reads = |a: Option<&NodeId>| a.is_none_or(|a| !cx.text(*a).trim_matches(['"', '\'']).starts_with(['w', 'a', 'x']) || cx.kind(*a) != Kind::Literal);
    let new = cx.t.node(id).is(flag::NEW);
    let mode = |i: usize| c.args.get(i).filter(|a| cx.kind(**a) == Kind::Literal).map(|a| cx.text(*a).trim_matches(['"', '\'']).chars().next().unwrap_or('r'));
    Some(match c.name {
        "open" if bare && c.args.len() > 1 && cx.t.lang == sci_uast::Lang::Python && mode(1) == Some('w') => Work::WriteFile,
        "open" if bare && c.args.len() > 1 && cx.t.lang == sci_uast::Lang::Python && mode(1) == Some('a') => Work::Append,
        "write_text" | "write_bytes" | "writeFileSync" | "file_put_contents" | "WriteAllText" | "WriteAllTextAsync" | "WriteAllBytes" | "writeText" | "writeString" | "writeFile" => Work::WriteFile,
        "WriteFile" if matches!(last, "os" | "ioutil") => Work::WriteFile,
        "write" | "binwrite" if matches!(last, "File" | "IO" | "fs") => Work::WriteFile,
        "replace" | "rename" | "renameSync" | "Rename" | "renameTo" if moved(c, recv, last, cx) => Work::WriteFile,
        "appendFile" | "appendFileSync" | "AppendAllText" | "AppendAllTextAsync" | "appendText" => Work::Append,
        "readText" | "readString" | "readAllBytes" | "readLines" if !bare => Work::ReadFile,
        "rglob" | "WalkDir" | "Walk" | "walkFileTree" | "walkTopDown" if !own_name(cx, c) => Work::WalkFiles,
        "walk" if last == "os" => Work::WalkFiles,
        "readdirSync" | "readdir" | "glob" | "globSync" | "sync" if !own_name(cx, c) && !bare && c.args.iter().any(|a| cx.text(*a).contains("**") || cx.text(*a).contains("recursive: true")) => Work::WalkFiles,
        "structuredClone" | "cloneDeep" | "deepcopy" => Work::Copy,
        "stringify" if last == "JSON" => Work::Copy,
        "setItem" if last.contains("torage") => Work::StoreWrite,
        "putString" => Work::StoreWrite,
        "getString" if c.args.len() == 2 && recv.to_ascii_lowercase().contains("pref") => Work::Storage,
        "open" if bare && !c.args.is_empty() && reads(c.args.get(1)) && cx.t.lang == sci_uast::Lang::Python => Work::ReadFile,
        "read_text" | "read_bytes" | "readFileSync" | "file_get_contents" | "ReadAllText" | "ReadAllLines" | "ReadAllTextAsync" | "read_to_string" | "readFile" => Work::ReadFile,
        "ReadFile" if matches!(last, "os" | "ioutil") => Work::ReadFile,
        "read" | "readlines" | "binread" if matches!(last, "File" | "IO") => Work::ReadFile,
        "iglob" | "walk" | "scandir" | "listdir" | "readdirSync" | "readdir" | "listFiles" | "EnumerateFiles" | "GetFiles" | "glob" | "globSync" | "iterdir" if !own_name(cx, c) && (!bare || c.name != "walk" && c.name != "glob") => Work::ListFiles,
        "safe_load" | "full_load" | "unsafe_load" | "load_file" | "parseFile" => Work::ParseYaml,
        "load" | "parse" | "from_str" if matches!(last, "yaml" | "YAML" | "serde_yaml" | "jsyaml" | "Yaml") => Work::ParseYaml,
        "Unmarshal" if last == "yaml" => Work::ParseYaml,
        "load" | "loads" | "parse" | "from_str" | "Unmarshal" | "Deserialize" if matches!(last, "json" | "JSON" | "tomllib" | "toml" | "tomli" | "TOML" | "serde_json" | "JsonSerializer" | "orjson" | "ujson" | "ET" | "etree") => Work::ParseText,
        "json_decode" | "simplexml_load_file" | "parse_ini_file" | "read_csv" | "BeautifulSoup" => Work::ParseText,
        "run" | "check_output" | "check_call" | "Popen" | "getoutput" | "call" if last == "subprocess" => Work::Spawn,
        "execSync" | "spawnSync" | "execFileSync" | "shell_exec" | "proc_open" | "create_subprocess_exec" | "create_subprocess_shell" | "execFile" | "spawn" if !matches!(last, "tokio" | "thread" | "task") && cx.t.lang != sci_uast::Lang::Rust && !bare_own(cx, id, c) => Work::Spawn,
        "Command" | "CommandContext" if last == "exec" => Work::Spawn,
        "system" if last == "os" => Work::Spawn,
        "capture2" | "capture3" | "capture2e" if !bare_own(cx, id, c) => Work::Spawn,
        "IMAP4_SSL" | "IMAP4" | "SMTP_SSL" | "SMTP" | "SSHClient" | "FTP" | "FTP_TLS" | "Telnet" | "POP3_SSL" => Work::Connect,
        "launch" | "launch_persistent_context" if ["chromium", "firefox", "webkit", "puppeteer", "browser_type", "playwright"].iter().any(|w| recv.contains(w)) => Work::Connect,
        "createTransport" => Work::Connect,
        "Chrome" | "Firefox" if last == "webdriver" => Work::Connect,
        "connect" if matches!(last, "sqlite3" | "aiosqlite" | "duckdb") => Work::OpenLocal,
        "connect" if matches!(last, "psycopg2" | "psycopg" | "asyncpg" | "MySQLdb" | "pymysql" | "connector" | "pyodbc" | "aiomysql") => Work::Open,
        "create_engine" | "create_async_engine" | "MongoClient" | "createPool" | "createConnection" | "mysqli_connect" => Work::Open,
        "PrismaClient" | "Pool" | "PDO" | "MongoClient_" if new => Work::Open,
        "Open" if matches!(last, "sql" | "gorm") => Work::Open,
        "get" | "post" | "put" | "patch" | "delete" | "request" | "head" | "Get" | "Post" if matches!(last, "requests" | "httpx" | "axios" | "http" | "HTTParty" | "Http" | "Faraday" | "RestClient" | "reqwest") && !method_own(cx, c) => Work::Http,
        "urlopen" | "curl_exec" | "axios" if (bare || matches!(last, "request" | "window" | "globalThis")) && !bare_own(cx, id, c) => Work::Http,
        // Only the browser's or Node's own fetch, by its bare name.
        "fetch" if cx.js() && (bare || matches!(last, "request" | "window" | "globalThis")) && !bare_own(cx, id, c) => Work::Http,
        "getAll" | "toArray" if cx.js() && ["store", "Store", "index", "table", "db."].iter().any(|w| recv.contains(w)) => Work::Rows,
        "getItem" if last.contains("torage") => Work::Storage,
        "getBoundingClientRect" | "getComputedStyle" | "getClientRects" => Work::Layout,
        _ if full == "Dir.glob" || full == "filepath.Glob" => Work::ListFiles,
        _ => return None,
    })
}

/// Work too small or too little known to be told alone: only a candidate.
pub fn minor(cx: &Cx, id: NodeId, c: &Called) -> Option<Work> {
    let recv = c.recv.map(|r| cx.text(r)).unwrap_or("");
    let last = recv.rsplit(['.', ':', '>', '$']).next().unwrap_or("");
    Some(match c.name {
        "RegExp" | "Regex" | "NSRegularExpression" | "DateTimeFormat" | "NumberFormat" | "Collator" | "RelativeTimeFormat" | "DateFormatter" | "SimpleDateFormat" | "NumberFormatter" | "ISO8601DateFormatter" | "DecimalFormat" | "Segmenter" | "TextEncoder" | "TextDecoder" | "XmlSerializer" | "ObjectMapper" | "Gson" => Work::Build,
        "compile" if matches!(last, "re" | "Pattern" | "regex") => Work::Build,
        "MustCompile" | "Compile" if last == "regexp" => Work::Build,
        "new" if matches!(last, "Regex" | "RegexSet") => Work::Build,
        "ofPattern" if last == "DateTimeFormatter" => Work::Build,
        "toLocaleString" | "toLocaleDateString" | "toLocaleTimeString" | "localeCompare" => Work::Build,
        "sort" | "sorted" | "sortBy" | "orderBy" | "OrderBy" | "OrderByDescending" | "sortedBy" | "sortedWith" | "sort_by" | "sort_values" | "usort" | "toSorted" | "SliceStable" => Work::Sort,
        "Slice" | "Sort" | "Strings" if last == "sort" => Work::Sort,
        _ if cx.up.get(id as usize).is_some_and(|up| *up != sci_uast::NONE && cx.t.node(*up).op == Op::Await) => Work::Wait,
        _ => return None,
    })
}

/// Work told by a name that says little: enough for a list that somebody reads.
/// A search also gives its receiver when nothing says it is a list: the list says it walks only then.
pub fn bulk(cx: &Cx, id: NodeId, c: &Called) -> Option<(Work, Option<String>)> {
    use sci_uast::Lang;
    let recv = c.recv.map(|r| cx.text(r)).unwrap_or("");
    let last = recv.rsplit(['.', ':', '>', '$']).next().unwrap_or("").trim_end_matches(['(', ')']);
    let rust = cx.t.lang == Lang::Rust;
    let looped = !cx.repeats(id).is_empty();
    // `drive_client_`, `questionDao`: the last word says what it is.
    let far = || crate::size::words(last).last().is_some_and(|w| ["client", "api", "http", "remote", "sdk", "docker", "gateway", "rpc", "llm", "provider", "service", "backend", "engine", "dao", "repo", "repository", "database", "db", "conn", "connection", "adapter", "socket", "transport", "model", "manager"].contains(&w.as_str()));
    let service = cx.t.lang == Lang::C && c.recv.is_none() && crate::size::words(c.name).iter().any(|w| matches!(w.as_str(), "service" | "client" | "http" | "db" | "rpc" | "sqlite3"));
    // `DataPermission.where(…)`, `$model::active()->get()`
    let class = last.starts_with(char::is_uppercase) && matches!(c.name, "where" | "find_by" | "find" | "all" | "order" | "includes" | "pluck" | "first" | "exists?" | "count" | "create" | "latest" | "with" | "query");
    let rows = recv.ends_with(')') && (matches!(c.name, "get" | "first") && c.args.is_empty() || matches!(c.name, "pluck" | "find_each" | "paginate"));
    let asks = matches!(cx.t.lang, Lang::Ruby | Lang::Php) && (class || rows);
    // What takes the context of a request is seldom only a sum.
    let context = cx.t.lang == Lang::Go && c.recv.is_some() && c.args.first().is_some_and(|a| matches!(cx.text(*a), "ctx" | "context" | "r.Context()"));
    let work = match c.name {
        _ if service || asks || context => Work::Remote,
        "Checkout" | "checkout" | "Pull" | "FetchContext" | "PlainClone" if c.recv.is_some() => Work::Remote,
        "addLayer" | "addLayers" | "clearLayers" | "appendChild" | "replaceChildren" | "insertAdjacentHTML" | "setData" | "requestLayout" | "notifyDataSetChanged" => Work::Layout,
        "read" if last == "fs" => Work::ReadFile,
        "open" if last == "File" && rust => Work::ReadFile,
        "newInputStream" | "openStream" | "OpenRead" | "readAsBytes" => Work::ReadFile,
        "new" if last == "Command" => Work::Spawn,
        "ProcessBuilder" | "popen" | "execvp" | "posix_spawn" if !bare_own(cx, id, c) && !own_name(cx, c) => Work::Spawn,
        "Start" if last == "Process" => Work::Spawn,
        "exec" if last.contains("untime") || last.contains("rocess") => Work::Spawn,
        "sleep" | "Sleep" | "usleep" | "nanosleep" => Work::Sleep,
        "clone" | "to_vec" if rust && c.args.is_empty() => Work::Copy,
        "to_string" | "to_string_pretty" | "to_vec" | "to_vec_pretty" | "to_value" if last == "serde_json" => Work::Copy,
        "dumps" | "safe_dump" | "json_encode" | "writeValueAsString" | "toJson" | "encodeToString" | "SerializeToUtf8Bytes" | "Serialize" | "serialize" | "Marshal" | "MarshalIndent" | "to_json" | "DeepCopy" | "deepClone" | "asdict" | "model_dump" | "ToList" | "toList" | "ToArray" => Work::Copy,
        "replaceAll" | "ReplaceAll" | "Replace" | "gsub" | "str_replace" | "preg_replace" | "splitlines" | "strip_tags" | "Split" | "split" | "normalize" | "lines" => Work::Text,
        "in_array" if cx.t.lang == Lang::Php && looped && c.recv.is_none() && c.args.len() >= 2 => Work::Search,
        "Contains" if cx.t.lang == Lang::Go && looped && last == "slices" && c.args.len() == 2 => Work::Search,
        "find" if cx.t.lang == Lang::Cpp && looped && last == "std" && c.args.len() == 3 => Work::Search,
        "indexOf" | "IndexOf" | "includes" | "include?" | "member?" | "contains" | "Contains" | "index" | "find" | "count" if (looped || c.name.eq_ignore_ascii_case("indexof")) && c.args.len() == 1 && c.recv.is_some() => Work::Search,
        n if cx.js() && c.recv.is_none() && (n.starts_with("fetch") || n.starts_with("request")) && !bare_own(cx, id, c) => Work::Remote,
        _ if c.recv.is_some() && far() => Work::Remote,
        _ => return None,
    };
    if work == Work::Search && c.args.len() == 1 {
        // A set or a map answers at once; a test on each element walks even there. `in_array`,
        // `slices.Contains` and `std::find` walk whatever they are given, at however many arguments.
        let recv = c.recv?;
        if cx.kind(c.args[0]) != Kind::Function && cx.kind(recv) != Kind::Range {
            if matches!(cx.shape(recv), Shape::Set | Shape::Map) {
                return None;
            }
            match cx.list_kind(recv) {
                Some(false) => return None,
                Some(true) => return Some((work, None)),
                None => {}
            }
            match cx.shape(recv) {
                Shape::Set | Shape::Map => return None,
                Shape::Unknown => return Some((work, Some(crate::size::short(cx.text(recv))))),
                _ => {}
            }
        }
    }
    Some((work, None))
}

/// A new copy put in the place of the old one: `os.replace(tmp, path)`, `tmp.replace(path)`.
fn moved(c: &Called, recv: &str, last: &str, cx: &Cx) -> bool {
    let draft = |s: &str| ["tmp", "temp", "draft", "partial"].iter().any(|w| s.to_ascii_lowercase().contains(w));
    match c.args[..] {
        [from, _] => matches!(last, "os" | "fs" | "File" | "fsp" | "promises" | "shutil") && draft(cx.text(from)),
        [_] => draft(recv),
        _ => false,
    }
}

/// The argument that says which file, or which key.
pub fn place(cx: &Cx, c: &Called, work: Work) -> Option<NodeId> {
    let own = matches!(c.name, "read_text" | "read_bytes" | "write_text" | "write_bytes" | "readText" | "writeText" | "appendText" | "readBytes") || c.name == "readLines" && c.args.is_empty();
    match work {
        Work::ReadFile | Work::WriteFile | Work::Append | Work::Storage | Work::StoreWrite => {}
        _ => return None,
    }
    if cx.t.lang == sci_uast::Lang::Swift {
        return super::swift::place(c);
    }
    if own && c.recv.is_some_and(|r| !matches!(cx.text(r), "Files" | "File" | "fs")) {
        return c.recv;
    }
    if matches!(c.name, "replace" | "rename" | "renameSync" | "Rename" | "renameTo") {
        return c.args.last().copied();
    }
    c.args.first().copied()
}

/// Reading these makes the browser finish its layout first.
pub fn member(cx: &Cx, id: NodeId) -> Option<Work> {
    let n = cx.t.node(id);
    if !cx.js() || matches!(n.role, Role::Target | Role::Callee) || n.op == Op::Await {
        return None;
    }
    matches!(cx.t.name(id), "offsetWidth" | "offsetHeight" | "offsetTop" | "offsetLeft" | "clientWidth" | "clientHeight" | "scrollHeight" | "scrollWidth").then_some(Work::Layout)
}
