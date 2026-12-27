//! How large does this get in real life? Read from the code: where the values
//! come from, what they are called, and what the author already does because
//! there are many of them.
use crate::facts::{Cx, How};
use sci_uast::{Kind, Lang, NodeId, Op, Role};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Written in the source: never grows.
    Fixed,
    /// A handful: options, columns, plugins.
    Few,
    Unknown,
    /// Named or shaped like data.
    Many,
    /// Read from a file, a database or the network, or treated as large by the author.
    Data,
}

impl Level {
    /// How many to expect, when nothing says more.
    pub fn usual(self) -> f64 {
        match self {
            Level::Fixed => 3.0,
            Level::Few => 6.0,
            Level::Unknown => 20.0,
            Level::Many => 200.0,
            Level::Data => 5000.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Size {
    pub level: Level,
    pub why: String,
    /// Read by a query for one owner or a chosen part, not for all.
    #[serde(skip)]
    pub part: bool,
}

impl Size {
    fn new(level: Level, why: impl Into<String>) -> Size {
        Size { level, why: why.into(), part: false }
    }
    fn unknown() -> Size {
        Size::new(Level::Unknown, "")
    }
}

const FEW: &[&str] = &[
    "arg", "args", "argv", "option", "options", "opt", "opts", "flag", "flags", "param", "params", "parameter", "parameters", "header", "headers",
    "field", "fields", "column", "columns", "col", "cols", "attr", "attrs", "attribute", "attributes", "prop", "props", "property", "properties",
    "setting", "settings", "config", "configs", "plugin", "plugins", "ext", "exts", "extension", "extensions", "format", "formats", "locale", "locales",
    "language", "languages", "lang", "langs", "mode", "modes", "dim", "dims", "axis", "axes", "shape", "shapes", "theme", "themes", "provider", "providers",
    "method", "methods", "type", "types", "kind", "kinds", "scope", "scopes", "role", "roles", "permission", "permissions", "level", "levels", "stage", "stages",
    "step", "steps", "env", "vars", "feature", "features", "hook", "hooks", "middleware", "middlewares", "module", "modules", "platform", "platforms", "arch",
    "version", "versions", "category", "categories", "class", "classes", "button", "buttons", "tab", "tabs", "menu", "part", "parts", "segment", "segments", "suffix",
    "suffixes", "prefix", "prefixes", "modifier", "modifiers", "color", "colors", "command", "commands", "handler", "handlers", "listener", "listeners", "backend",
    "backends", "worker", "workers", "gpu", "device", "devices", "layer", "layers", "alias", "aliases", "enum", "constraint", "constraints", "validator", "validators",
    "rule", "rules", "mention", "mentions", "mentioned", "recipient", "recipients", "attach", "attachment", "attachments", "plan", "plans", "currency", "currencies", "country", "countries", "region", "regions",
    "schema", "schemas", "chart", "charts", "table", "tables", "site", "sites", "status", "statuses", "state", "states", "choice", "choices", "variant", "variants", "group", "groups", "team", "teams", "default", "defaults", "kwargs", "pattern", "patterns", "allowed", "supported", "tag", "tags", "realm", "realms", "folder", "folders", "webhook", "webhooks", "manager", "managers", "domain", "domains", "administration", "administrations", "bot", "bots", "membership", "memberships", "area", "areas", "weekday", "month", "months", "days", "interface",
];
const MANY: &[&str] = &[
    "row", "rows", "record", "records", "user", "users", "ids", "line", "lines", "file", "files", "path", "paths", "filenames", "entry", "entries", "node", "nodes",
    "edge", "edges", "event", "events", "message", "messages", "token", "tokens", "result", "results", "data", "dataset", "document", "documents", "doc", "docs",
    "post", "posts", "comment", "comments", "order", "orders", "product", "products", "customer", "customers", "transaction", "transactions", "log", "logs",
    "sample", "samples", "point", "points", "vertices", "triangles", "faces", "word", "words", "url", "urls", "link", "links", "image", "images", "frame", "frames",
    "packet", "packets", "job", "jobs", "task", "tasks", "commit", "commits", "symbol", "symbols", "pairs", "objects", "values", "elements", "pods", "instances",
    "articles", "contacts", "members", "accounts", "hosts", "items", "rubygems", "gems", "packages", "queue", "history", "matches", "changes", "chunks", "sentences",
    "prices", "invoices", "payments", "tickets", "players", "photos", "videos", "tracks", "songs", "keywords", "assets", "resources", "issues", "tweets", "emails",
];

/// Words of an identifier, in lower case: `userIds` is `user`, `ids`.
pub fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut last_lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            last_lower = false;
            out.push(String::new());
            continue;
        }
        if out.is_empty() || c.is_uppercase() && last_lower {
            out.push(String::new());
        }
        last_lower = c.is_lowercase() || c.is_numeric();
        if let Some(w) = out.last_mut() {
            w.extend(c.to_lowercase());
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

pub fn by_name(name: &str) -> Size {
    let w = words(name);
    let Some(last) = w.last() else { return Size::unknown() };
    if w.iter().any(|x| FEW.contains(&x.as_str())) {
        return Size::new(Level::Few, format!("`{name}` is usually a handful"));
    }
    if MANY.contains(&last.as_str()) || w.first().is_some_and(|f| f == "all") && w.len() > 1 {
        return Size::new(Level::Many, format!("`{name}` is named like data"));
    }
    Size::unknown()
}

/// Calls whose answer is as long as the outside world makes it.
fn outside(cx: &Cx, id: NodeId) -> Option<Size> {
    let c = cx.called(id)?;
    let full = cx.full(id).unwrap_or_default();
    let recv = c.recv.map(|r| cx.text(r)).unwrap_or("");
    let file = matches!(
        full.as_str(),
        "os.listdir" | "os.walk" | "os.scandir" | "glob.glob" | "fs.readdirSync" | "fs.readdir" | "fs.promises.readdir" | "filepath.Glob" | "os.ReadDir" | "ioutil.ReadDir" | "Dir.glob" | "Dir.entries"
            | "Directory.GetFiles" | "Directory.EnumerateFiles" | "scandir" | "fs.read_dir" | "std.fs.read_dir" | "glob.sync" | "WalkDir.new"
    );
    if file {
        return Some(Size::new(Level::Data, format!("`{full}` lists files")));
    }
    let text = matches!(c.name, "readlines" | "splitlines" | "lines" | "readLines" | "ReadAllLines" | "ReadLines" | "each_line" | "readAsArray" | "iterdir" | "rglob");
    if text {
        return Some(Size::new(Level::Data, format!("`{}` gives as many as the text has", c.name)));
    }
    if matches!(full.as_str(), "json.load" | "json.loads" | "JSON.parse" | "csv.reader" | "csv.DictReader" | "yaml.safe_load" | "file" | "pd.read_csv") {
        return Some(Size::new(Level::Data, format!("`{full}` gives what was stored")));
    }
    if crate::io::rows(cx, id) || crate::io::query(cx, id).is_some_and(|q| !q.one) {
        let chain = crate::io::chain(cx, id);
        // One row per group: `.values("kind").annotate(…)`.
        if chain.windows(2).any(|w| w[0] == "values" && w[1] == "annotate") {
            return Some(Size::new(Level::Unknown, "one row per group"));
        }
        if let Some(n) = limited(cx.text(id)) {
            return Some(Size::new(if n < 50 { Level::Few } else { Level::Many }, format!("at most {n} rows are read")));
        }
        if let Some(why) = narrow(cx, id, &chain) {
            return Some(Size { part: true, ..Size::new(Level::Many, why) });
        }
        let model = chain.into_iter().next().unwrap_or_default();
        // `providerOrganizationRepository.GetManyByProviderId(id)`.
        let w = words(&model);
        if let [.., last, "repository" | "repo" | "dao"] = &w.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            let named = by_name(last);
            let one = words(c.name).windows(2).any(|w| w[0] == "by" && !w[1].ends_with('s') && w[1] != "many");
            return Some(if named.level == Level::Few { named } else { Size::new(if one { Level::Many } else { Level::Data }, format!("`{}` is a query", short(cx.text(id)))) });
        }
        let named = by_name(&model);
        if named.level == Level::Few {
            return Some(named);
        }
        return Some(Size::new(Level::Data, format!("`{}` is a query", short(cx.text(id)))));
    }
 // What a request brings, by its name: `$request->input('ids')`.
    let given = matches!(c.name, "input" | "get" | "getlist" | "fetch" | "dig" | "query" | "post" | "param" | "getAll" | "validated" | "require" | "permit");
    if let Some(key) = c.args.first().filter(|a| given && c.recv.is_some() && cx.kind(**a) == Kind::Literal) {
        let named = by_name(cx.t.name(*key).trim_matches(['"', '\'', ':', '[', ']']));
        if named.level != Level::Unknown {
            return Some(named);
        }
    }
    let split = matches!(c.name, "split" | "Split" | "explode");
    if split {
        let newline = cx.text(id).contains("\\n") || cx.text(id).contains("PHP_EOL");
        return Some(if newline {
            Size::new(Level::Data, "one per line of a text")
        } else {
            by_name(recv.rsplit(['.', '>', '$', ':']).next().unwrap_or("")).max_few("a split of a short text")
        });
    }
    None
}

/// What a table keeps adding to, year after year, for one owner too.
const GROWS: &[&str] = &[
    "journal", "journals", "transaction", "transactions", "log", "logs", "message", "messages", "order", "orders", "post", "posts", "comment", "comments", "entry", "entries", "history", "histories", "ping", "pings", "visit", "visits",
    "payment", "payments", "invoice", "invoices", "activity", "activities", "submission", "submissions", "issue", "issues", "status", "statuses", "click", "clicks", "reading", "readings", "measurement", "measurements", "answer", "answers",
    "vote", "votes", "photo", "photos", "image", "images", "file", "files", "track", "tracks", "song", "songs", "record", "records", "expense", "expenses", "ticket", "tickets",
];

/// A query for what belongs to one owner, or to a list, gives few rows as a
/// rule: a whole table does not.
fn narrow(cx: &Cx, id: NodeId, chain: &[String]) -> Option<String> {
    let t = cx.t;
    let mut at = cx.bare(id);
    let (mut fixed, mut range) = (false, false);
    while let Some(c) = cx.called(at) {
        let picks = matches!(c.name, "filter" | "where" | "Where" | "filter_by" | "whereIn" | "whereKey" | "whereBetween" | "whereDate" | "get" | "whereRelation" | "findMany" | "find" | "findAll" | "findBy" | "findByIds") || c.name.starts_with("where");
        if picks && !c.args.is_empty() {
            let text = c.args.iter().map(|a| cx.text(*a)).collect::<Vec<_>>().join(", ");
            range |= ["__gt", "__lt", "__range", "__in", ">", "<", "$in", "in:", "gte", "lte", "In(", ".."].iter().any(|w| text.contains(w)) || ["whereIn", "whereBetween", "whereDate", "whereKey", "findByIds"].contains(&c.name);
            fixed |= c.args.iter().flat_map(|a| t.subtree(*a)).any(|n| {
                let free = cx.kind(n) == Kind::Name || cx.kind(n) == Kind::This;
                free && t.name(n).chars().next().is_none_or(|c| !c.is_uppercase()) && !matches!(t.name(n), "models" | "timezone" | "now" | "db" | "q" | "query" | "true" | "false" | "null" | "undefined")
            });
        }
        let Some(r) = c.recv else { break };
        at = cx.bare(r);
    }
    // `bill.journals`: what hangs on one object.
    let first = chain.first()?;
    let owned = first.chars().next().is_some_and(|c| c.is_lowercase()) && !matches!(first.as_str(), "db" | "session" | "prisma" | "this" | "query" | "repository" | "tx" | "ctx");
    let grows = chain.iter().any(|n| words(n).last().is_some_and(|w| GROWS.contains(&w.as_str())));
    match () {
        _ if range => Some("a query for a chosen part".into()),
        _ if (fixed || owned) && !grows => Some("a query for what belongs to one".into()),
        _ => None,
    }
}

/// `.limit(25)`, `take: 100`: the most a query gives.
fn limited(text: &str) -> Option<u32> {
    ["limit", "take", "first", "per_page", "pageSize", "page_size", "paginate", "Take", "Limit", "maxResults", "head"].iter().find_map(|w| {
        text.match_indices(w).find_map(|(i, _)| {
            let after = text[i + w.len()..].trim_start_matches(['(', ':', ' ', '=', '"', '\'']);
            let n: String = after.chars().take_while(|c| c.is_ascii_digit() || *c == '_').filter(|c| *c != '_').collect();
            (after.len() < text.len() - i - w.len()).then_some(())?;
            n.parse().ok().filter(|n| *n <= 1000)
        })
    })
}

impl Size {
    /// The pieces of a text are few unless the text is named like data.
    fn max_few(self, why: &str) -> Size {
        if self.level >= Level::Many { self } else { Size::new(Level::Few, why) }
    }
}

pub fn short(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= 60 {
        return one;
    }
    let cut: String = one.chars().take(57).collect();
    format!("{cut}...")
}

/// Methods that give about as much as they are given.
const SAME: &[&str] = &[
    "map", "filter", "sort", "sorted", "slice", "reverse", "reversed", "iter", "iter_mut", "into_iter", "copy", "clone", "ToList", "ToArray", "to_a", "select", "Select",
    "Where", "reject", "collect", "enumerate", "entries", "values", "keys", "items", "each_with_index", "uniq", "compact", "OrderBy", "toArray", "from", "list", "set", "tuple",
    "array_values", "array_keys", "array_map", "array_filter", "array_unique", "zip", "flatMap", "flat", "filter_map", "Keys", "Values", "cloned", "copied", "rev", "chain", "to_vec",
    "len", "length", "size", "count", "Len", "Count", "as_slice", "concat", "array_merge", "append", "Distinct", "flatten", "sort_by", "to_set", "all", "Array",
];

pub fn size(cx: &Cx, id: NodeId) -> Size {
    let s = size_in(cx, id, 0);
    if s.level >= Level::Data || s.level == Level::Fixed {
        return s;
    }
    witness(cx, id).unwrap_or(s)
}

fn size_in(cx: &Cx, id: NodeId, depth: u32) -> Size {
    let id = cx.bare(id);
    if let Some(s) = cx.sizes.borrow().get(&id) {
        return s.clone();
    }
    cx.sizes.borrow_mut().insert(id, Size::unknown());
    let s = size_of(cx, id, depth);
    cx.sizes.borrow_mut().insert(id, s.clone());
    s
}

fn size_of(cx: &Cx, id: NodeId, depth: u32) -> Size {
    let t = cx.t;
    let n = t.node(id);
    if depth > 40 {
        return Size::unknown();
    }
    let next = |x: NodeId| size_in(cx, x, depth + 1);
    match n.kind {
        Kind::Literal if n.op == Op::Int => Size::new(Level::Fixed, format!("{} times", t.name(id))),
        Kind::Literal => Size::new(Level::Fixed, "a constant"),
        Kind::List | Kind::Tuple | Kind::Set | Kind::Map | Kind::Composite => {
            let spread = t.children(id).filter(|c| cx.kind(*c) == Kind::Spread).filter_map(|c| t.child(c, Role::Value)).map(next).max_by_key(|s| s.level);
            spread.unwrap_or_else(|| Size::new(Level::Fixed, "written in the source"))
        }
        Kind::Comp => {
            let clauses = t.children(id).filter(|c| cx.kind(*c) == Kind::Clause);
            clauses.filter_map(|c| t.child(c, Role::Iter)).map(next).max_by_key(|s| s.level).unwrap_or_else(Size::unknown)
        }
        Kind::Range => t.child(id, Role::Hi).map_or_else(Size::unknown, next),
        Kind::Binary => {
            let sides: Vec<Size> = [Role::Left, Role::Right].iter().filter_map(|r| t.child(id, *r)).map(next).collect();
            sides.into_iter().max_by_key(|s| s.level).unwrap_or_else(Size::unknown)
        }
        Kind::If => {
            let sides = [Role::Then, Role::Else].iter().filter_map(|r| t.child(id, *r)).map(next);
            sides.max_by_key(|s| s.level).unwrap_or_else(Size::unknown)
        }
        Kind::Index => {
            // A cut of a list is as long as the list; an element is something else.
            let cut = t.child(id, Role::Index).is_some_and(|i| matches!(cx.kind(i), Kind::Slice | Kind::Range));
            let key = t.child(id, Role::Index).filter(|k| cx.kind(*k) == Kind::Literal && t.node(*k).op != Op::Int);
            match t.child(id, Role::Object) {
                Some(_) if cut && cut_at(cx, id).is_some_and(|n| n <= 1000) => Size::new(if cut_at(cx, id) < Some(50) { Level::Few } else { Level::Many }, "cut to a fixed number"),
                Some(o) if cut => next(o),
                // `params[:ids]`
                Some(_) if key.is_some() => by_name(t.name(key.unwrap_or(id)).trim_matches(['"', '\'', ':'])),
                _ => Size::unknown(),
            }
        }
        Kind::Call => {
            if let Some(s) = outside(cx, id) {
                return s;
            }
            let Some(c) = cx.called(id) else { return Size::unknown() };
            if c.name == "range" || c.name == "range.new" {
                return c.args.iter().copied().map(next).max_by_key(|s| s.level).unwrap_or_else(Size::unknown);
            }
            if SAME.contains(&c.name) {
                let of = match c.recv {
                    Some(r) if !matches!(cx.text(r), "Array" | "Object" | "maps" | "slices") => Some(r),
                    _ => c.args.first().copied(),
                };
                let s = of.map_or_else(Size::unknown, next);
                // The keys of an object are fields unless it holds data.
                let object = matches!(cx.full(id).as_deref(), Some("Object.keys" | "Object.entries" | "Object.values"));
                return if object && s.level == Level::Unknown { Size::new(Level::Few, "the keys of an object") } else { s };
            }
            let mut named = by_name(c.name.strip_suffix("Async").unwrap_or(c.name));
            if named.level == Level::Unknown && words(c.name).iter().any(|w| matches!(w.as_str(), "all" | "many" | "list")) {
                named.level = Level::Many;
            }
            if named.level == Level::Many { Size::new(Level::Many, format!("`{}` answers with data", c.name)) } else { named }
        }
        Kind::Member if matches!(t.name(id), "length" | "Length" | "Count" | "size" | "shape") => t.child(id, Role::Object).map_or_else(Size::unknown, next),
        Kind::Name | Kind::Member => {
            let name = t.name(id);
            let defs = cx.defs(id);
            let constant = name.chars().any(|c| c.is_uppercase()) && !name.chars().any(|c| c.is_lowercase()) && name.len() > 1;
            let mut best: Option<Size> = None;
            for d in defs.iter().filter(|d| d.how == How::Set) {
                if let Some(v) = d.value {
                    let empty = matches!(cx.kind(v), Kind::List | Kind::Map | Kind::Set | Kind::Composite) && t.children(v).all(|c| cx.kind(c) == Kind::Type);
                    let made = cx.called(v).is_some_and(|c| c.args.is_empty() || matches!(c.name, "make" | "with_capacity"));
                    let s = if empty || made && next(v).level == Level::Unknown { grown(cx, id, depth) } else { next(v) };
                    if best.as_ref().is_none_or(|b| s.level > b.level) {
                        best = Some(s);
                    }
                } else if d.ty.is_some() {
                    best = best.or_else(|| Some(grown(cx, id, depth)));
                }
            }
            if t.lang == Lang::Go && filled(cx, id) {
                return Size::new(Level::Data, format!("a query fills `{name}`"));
            }
            let named = by_name(name);
            if let Some(s) = given(cx, id, &defs, depth).filter(|s| s.level > named.level) {
                return s;
            }
            match best {
                Some(s) if s.level == Level::Fixed && defs.iter().any(|d| d.how != How::Set) => named,
                // The organizations of a user are rows, and few.
                Some(s) if s.level == Level::Data && s.why.ends_with("is a query") && (named.level == Level::Few || words(name).iter().any(|w| matches!(w.as_str(), "org" | "orgs" | "organization" | "organizations" | "membership" | "memberships"))) => {
                    Size { level: Level::Many, ..s }
                }
                // Two names disagree: the nearest one tells.
                Some(s) if s.level == Level::Many && named.level == Level::Few => named,
                Some(s) if s.level != Level::Unknown => s,
                _ if constant => Size::new(Level::Few, format!("`{name}` is a constant")),
                _ => named,
            }
        }
        _ => Size::unknown(),
    }
}

/// `rows[:50]`.
fn cut_at(cx: &Cx, id: NodeId) -> Option<u32> {
    let text = cx.text(cx.t.child(id, Role::Index)?);
    text.trim_end_matches(']').rsplit([':', '.']).next()?.trim().parse().ok()
}

/// `db.Find(&rows)`.
fn filled(cx: &Cx, id: NodeId) -> bool {
    let vars = cx.vars(cx.home(id));
    let Some(v) = cx.place(id).and_then(|p| vars.get(&p).map(|v| v.uses.clone())) else { return false };
    v.iter().any(|u| {
        let up = cx.up[*u as usize];
        let call = cx.up[up as usize];
        cx.t.node(up).op == Op::Ref && cx.called(call).is_some_and(|c| matches!(c.name, "Find" | "Select" | "SelectContext" | "FindAndCount") && c.args.contains(&up))
    })
}

/// What the callers of this file give for a parameter.
fn given(cx: &Cx, id: NodeId, defs: &[crate::facts::Def], depth: u32) -> Option<Size> {
    let t = cx.t;
    let [d] = defs else { return None };
    let f = cx.up[d.node as usize];
    if d.how != How::Param || depth > 30 || cx.kind(f) != Kind::Function || cx.lambda(f) || t.name(f).is_empty() {
        return None;
    }
    let mut at = t.with_role(f, Role::Param).position(|p| p == d.node)?;
    if t.with_role(f, Role::Param).next().is_some_and(|p| matches!(t.name(p), "self" | "cls")) {
        at = at.checked_sub(1)?;
    }
    let mut best: Option<Size> = None;
    for call in cx.calls_of(t.name(f)) {
        let args: Vec<NodeId> = t.with_role(call, Role::Arg).collect();
        let named = args.iter().copied().find(|a| cx.kind(*a) == Kind::NamedArg && t.name(*a) == t.name(id));
        let arg = named.and_then(|a| t.child(a, Role::Value)).or_else(|| args.get(at).copied().filter(|a| cx.kind(*a) != Kind::NamedArg));
        let Some(arg) = arg.filter(|_| !t.subtree(f).contains(&call)) else { continue };
        let s = size_in(cx, arg, depth + 2);
        if s.level >= Level::Many && best.as_ref().is_none_or(|b| s.level > b.level) {
            best = Some(s);
        }
    }
    best
}

/// `while (std::getline(in, line))`: one turn per line of the outside.
fn reads(cx: &Cx, r: &crate::facts::Repeat) -> Option<Size> {
    let cond = cx.t.child(r.node, Role::Cond)?;
    let c = cx.t.subtree(cond).filter_map(|n| cx.called(n)).find(|c| {
        matches!(c.name, "getline" | "fgets" | "Scan" | "ReadLine" | "ReadLineAsync" | "Next" | "fgetcsv" | "Read" | "ReadAsync" | "MoveNext" | "fetch_assoc" | "mysqli_fetch_assoc" | "fetch" | "gets" | "fread")
    })?;
    Some(Size::new(Level::Data, format!("one turn per `{}`", c.name)))
}

/// A collection that starts empty is as large as the loops that fill it.
fn grown(cx: &Cx, id: NodeId, depth: u32) -> Size {
    let Some(p) = cx.place(id) else { return Size::unknown() };
    let home = cx.home(id);
    let mut best = by_name(cx.t.name(id));
    // The names of the columns stay few, over any number of rows.
    if best.level == Level::Few {
        return best;
    }
    for change in cx.changes(&p, &cx.t.subtree(home), false) {
        for r in cx.repeats(change) {
            if let Some(s) = reads(cx, &r) {
                return s;
            }
            let Some(over) = r.over else { continue };
            if cx.place(over).as_deref() == Some(&p) {
                continue;
            }
            let s = size_in(cx, over, depth + 2);
            if s.level > best.level {
                best = s;
            }
        }
    }
    best
}

/// What the author wrote because there are many: a progress bar, batches,
/// pages, a pool, a generator. Few people do that for ten elements.
fn witness(cx: &Cx, id: NodeId) -> Option<Size> {
    let p = cx.place(id)?;
    let home = cx.home(id);
    let vars = cx.vars(home);
    let v = vars.get(&p)?;
    for u in &v.uses {
        for up in cx.above(*u).take(3) {
            let Some(c) = cx.called(up) else { continue };
            if !c.args.iter().any(|a| cx.t.subtree(*a).contains(u)) {
                continue;
            }
            let w = words(c.name);
            let said = ["tqdm", "trange", "progress", "batch", "batches", "batched", "chunk", "chunked", "chunks", "paginate", "paginator", "bulk", "executemany", "track"];
            if let Some(word) = w.iter().find(|w| said.contains(&w.as_str())) {
                return Some(Size::new(Level::Data, format!("the code already treats `{p}` as large ({word})")));
            }
        }
    }
    None
}

/// Turns of a loop. A loop on a condition has no known length.
pub fn turns(cx: &Cx, r: &crate::facts::Repeat) -> Size {
    if let Some(c) = cx.called(r.node).filter(|c| matches!(c.name, "find_each" | "eachById" | "each_row")) {
        return Size::new(Level::Data, format!("`{}` is for many rows", c.name));
    }
    match r.over {
        Some(o) => size(cx, o),
        None => reads(cx, r).unwrap_or_else(Size::unknown),
    }
}

/// Code that serves nobody: a test, an example, a migration run once.
pub fn aside(path: &str) -> bool {
    let p = path.to_ascii_lowercase().replace('\\', "/");
    let dirs = ["test", "tests", "spec", "specs", "__tests__", "testing", "e2e", "fixtures", "example", "examples", "sample", "samples", "demo", "demos", "bench", "benches", "benchmark", "benchmarks",
        "docs", "doc", "migrations", "migrate", "vendor", "third_party", "thirdparty", "node_modules", "dist", "build", "generated", "mocks", "mock", "playground", "external", "deps", "tutorials", "testdata", "contrib", "scripts", "script", "seeds", "seeders", "seed", "factories", "evals", "storybook", "stories", "installer", "migration", "post_migrate", "post_migrations", "data_update_scripts", "data_migrations", "seeder", "build-scripts", "fixture", "integration", "factory", "old_migrations", "cutover"];
    let mut parts: Vec<&str> = p.split('/').collect();
    let file = parts.pop().unwrap_or("");
    p.contains("/lib/tasks/") || p.contains("/db/data/") || parts.iter().find(|d| !d.is_empty()) == Some(&"tools") || words(file).iter().any(|w| w == "migration" || w == "migrations") || parts.iter().any(|d| dirs.contains(&d.trim_matches('_')) || d.contains("integration-test") || d.ends_with("tests") || d.ends_with(".test") || d.ends_with("_test"))
        || file.starts_with("test_") || file.contains("_test.") || file.contains(".test.") || file.contains(".spec.") || file.contains("_spec.") || file.contains(".min.")
        || file.ends_with("tests.cs") || file.ends_with("test.cs") || file.ends_with("test.php") || file.starts_with("bench") || file == "conftest.py" || file == "tests.py" || p.contains("/step_definitions/") || file == "setup.py" || file.starts_with("seed")
}
