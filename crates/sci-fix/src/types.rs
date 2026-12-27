//! The type of a variable, as its file would write it: what is written where
//! it is declared, or what the declaration of the function it comes from says.
use crate::lang::facts;
use crate::project::{words, Project};
use crate::view::{bound, slice};
use crate::Edit;
use sci_engine::pair::Text;
use sci_resolve::unit::{Ex, FnDecl, Owner, Receiver};
use sci_uast::{Kind, Lang, NodeId, Op, Role};

/// Results of functions that tests of every project call.
const LIBRARY: &[(&str, &str)] = &[
    ("context.Background", "context.Context"),
    ("context.TODO", "context.Context"),
    ("context.WithCancel", "(context.Context, context.CancelFunc)"),
    ("context.WithTimeout", "(context.Context, context.CancelFunc)"),
    ("errors.New", "error"),
    ("fmt.Errorf", "error"),
    ("fmt.Sprintf", "string"),
    ("filepath.Join", "string"),
    ("httptest.NewRecorder", "*httptest.ResponseRecorder"),
    ("httptest.NewRequest", "*http.Request"),
    ("httptest.NewServer", "*httptest.Server"),
    ("http.NewRequest", "(*http.Request, error)"),
    ("bytes.NewBufferString", "*bytes.Buffer"),
    ("json.Marshal", "([]byte, error)"),
    ("os.ReadFile", "([]byte, error)"),
    ("os.Open", "(*os.File, error)"),
    ("os.Create", "(*os.File, error)"),
    ("strings.Split", "[]string"),
    ("strings.TrimSpace", "string"),
    ("time.Now", "time.Time"),
    ("time.Since", "time.Duration"),
    ("t.TempDir", "string"),
    ("path.Join", "string"),
    ("filepath.Dir", "string"),
    ("filepath.Base", "string"),
    ("filepath.Abs", "(string, error)"),
    ("os.OpenFile", "(*os.File, error)"),
    ("os.Getenv", "string"),
    ("os.Getwd", "(string, error)"),
    ("os.MkdirTemp", "(string, error)"),
    ("os.CreateTemp", "(*os.File, error)"),
    ("os.Stat", "(os.FileInfo, error)"),
    ("exec.Command", "*exec.Cmd"),
    ("net.Listen", "(net.Listener, error)"),
    ("net.Dial", "(net.Conn, error)"),
    ("http.Get", "(*http.Response, error)"),
    ("http.NewServeMux", "*http.ServeMux"),
    ("io.ReadAll", "([]byte, error)"),
    ("strconv.Itoa", "string"),
    ("strconv.Atoi", "(int, error)"),
    ("strings.Join", "string"),
    ("strings.Repeat", "string"),
    ("strings.ToLower", "string"),
    ("strings.NewReader", "*strings.Reader"),
    ("bytes.NewReader", "*bytes.Reader"),
    ("bytes.NewBuffer", "*bytes.Buffer"),
    ("url.Parse", "(*url.URL, error)"),
    ("regexp.MustCompile", "*regexp.Regexp"),
    ("json.NewDecoder", "*json.Decoder"),
    ("json.Unmarshal", "error"),
    ("reflect.TypeOf", "reflect.Type"),
    ("sync.NewCond", "*sync.Cond"),
];

const NUMBERS: [&str; 22] = [
    "int", "int8", "int16", "int32", "int64", "uint", "uint8", "uint16", "uint32", "uint64", "float32", "float64",
    "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "usize", "f64",
];

/// Where the list of parameters starts with the object, a call does not write it.
pub fn shift(lang: Lang, f: &FnDecl) -> usize {
    usize::from(matches!(lang, Lang::Go | Lang::Python) && f.receiver != Receiver::None)
}

/// Deep enough for a call on the result of a call.
const DEPTH: u32 = 6;

impl Project<'_> {
    pub fn type_of(&self, text: &Text, functions: &[NodeId], name: &str) -> Option<String> {
        self.variable(text, functions, name, DEPTH)
    }

    fn variable(&self, text: &Text, functions: &[NodeId], name: &str, depth: u32) -> Option<String> {
        let tree = &text.tree;
        for f in functions {
            // Two variables of one name must have one type.
            let mut found: Option<String> = None;
            for id in tree.subtree(*f) {
                let n = tree.node(id);
                let nth = match n.kind {
                    Kind::Param if tree.name(id) == name => 0,
                    Kind::Let | Kind::Loop => {
                        let of = |t: NodeId| tree.node(t).kind == Kind::Name && tree.name(t) == name;
                        match tree.with_role(id, Role::Target).position(of) {
                            Some(i) => i,
                            None => continue,
                        }
                    }
                    _ => continue,
                };
                let ty = self.declared(text, functions, id, nth, depth)?;
                if found.as_ref().is_some_and(|f| *f != ty) {
                    return None;
                }
                found = Some(ty);
            }
            if found.is_some() {
                return found;
            }
        }
        // As everyone names it.
        (tree.lang == Lang::Go && name == "err").then(|| "error".into())
    }

    fn declared(&self, text: &Text, functions: &[NodeId], id: NodeId, nth: usize, depth: u32) -> Option<String> {
        let tree = &text.tree;
        let count = tree.with_role(id, Role::Target).count();
        if let Some(ty) = tree.child(id, Role::Type).filter(|t| !matches!(tree.name(*t), "auto" | "constauto" | "var" | "auto&" | "constauto&")) {
            if tree.node(id).kind != Kind::Param && count > 1 && tree.lang != Lang::Go {
                return None;
            }
            let written = slice(text, ty).trim_start_matches(':').trim();
            // `char *s[3]`: the name is inside of its type.
            let bare = |t: &str| t.split_whitespace().collect::<String>().replace("const", "");
            if bare(tree.name(ty)) == bare(written) {
                let fixed = matches!(tree.lang, Lang::C | Lang::Cpp) && words(tree.name(ty)).any(|w| w == "const") && !words(written).any(|w| w == "const");
                return Some(if fixed { format!("const {written}") } else { written.to_owned() });
            }
            // The tree leaves out what C cannot: `struct point`.
            let whole = slice(text, id);
            let tagged = words_replaced(tree.name(ty), |w, _| {
                ["struct", "union", "enum"].iter().map(|t| format!("{t} {w}")).find(|t| {
                    whole.match_indices(t.as_str()).any(|(i, _)| !whole[i + t.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))
                })
            });
            return spelled(if tree.lang == Lang::C { &tagged } else { tree.name(ty) });
        }
        if !matches!(tree.lang, Lang::Go | Lang::Rust | Lang::CSharp | Lang::Cpp) {
            return None;
        }
        if tree.node(id).kind == Kind::Loop {
            let of = self.value(text, functions, tree.child(id, Role::Iter)?, depth.checked_sub(1)?)?;
            return match (tree.lang, nth) {
                (Lang::Go, 0) if of.starts_with("[]") => Some("int".into()),
                (Lang::Go, 1) => of.strip_prefix("[]").map(str::to_owned),
                _ => None,
            };
        }
        let values: Vec<NodeId> = tree.with_role(id, Role::Value).collect();
        if values.len() == count && count > 0 {
            return self.value(text, functions, values[nth], depth.checked_sub(1)?);
        }
        let [call] = values[..] else { return None };
        if let (Kind::Cast, 2) = (tree.node(call).kind, count) {
            // `x, ok := y.(T)`
            return if nth == 0 { tree.child(call, Role::Type).map(|t| slice(text, t).to_owned()) } else { Some("bool".into()) };
        }
        let parts = results(&self.result(text, functions, call, depth.checked_sub(1)?)?)?;
        (parts.len() == count).then(|| parts[nth].clone())
    }

    /// Go and Rust: a number has the type of what receives it.
    fn number(&self, text: &Text, functions: &[NodeId], id: NodeId, depth: u32) -> Option<String> {
        let (tree, lang) = (&text.tree, text.tree.lang);
        let above = text.parents[id as usize];
        let alone = || (lang == Lang::Go).then(|| if tree.node(id).op == Op::Int { "int" } else { "float64" }.to_owned());
        match tree.node(above).kind {
            Kind::Let if tree.child(above, Role::Type).is_none() => alone(),
            Kind::Index => Some(if lang == Lang::Go { "int" } else { "usize" }.into()),
            Kind::Assign => self.value(text, functions, tree.child(above, Role::Target)?, depth),
            Kind::Binary => {
                let other = if tree.node(id).role == Role::Left { Role::Right } else { Role::Left };
                self.value(text, functions, tree.child(above, other)?, depth)
            }
            Kind::Call if tree.node(id).role == Role::Arg => {
                let callee = tree.child(above, Role::Callee)?;
                let name = tree.name(callee);
                let i = tree.with_role(above, Role::Arg).position(|a| a == id)?;
                let mut found: Option<String> = None;
                for (unit, f) in self.named(name).filter(|(u, _)| u.lang == lang) {
                    let there = self.text(&unit.path);
                    let there = there.as_ref().as_ref()?;
                    let own = lang == Lang::Rust && there.tree.child(f.node, Role::Param).is_some_and(|p| there.tree.name(p) == "self");
                    let param = there.tree.with_role(f.node, Role::Param).nth(i + shift(lang, f) + usize::from(own))?;
                    let ty = there.tree.name(there.tree.child(param, Role::Type)?).to_owned();
                    if found.as_ref().is_some_and(|f| *f != ty) {
                        return None;
                    }
                    found = Some(ty);
                }
                let any = matches!(name, "Equal" | "NotEqual" | "EqualValues" | "make" | "Errorf" | "Fatalf" | "Logf" | "Printf" | "Sprintf");
                match found.as_deref() {
                    None if any => alone(),
                    Some("any" | "interface{}") => alone(),
                    found => found.filter(|t| NUMBERS.contains(t)).map(str::to_owned),
                }
            }
            _ => None,
        }
    }

    /// The type of an expression.
    pub fn value(&self, text: &Text, functions: &[NodeId], id: NodeId, depth: u32) -> Option<String> {
        let (tree, lang) = (&text.tree, text.tree.lang);
        let n = tree.node(id);
        let written = slice(text, id);
        let depth = depth.checked_sub(1)?;
        match n.kind {
            Kind::Literal if matches!(lang, Lang::Go | Lang::Rust) && matches!(n.op, Op::Int | Op::Float) => self.number(text, functions, id, depth),
            // `10UL`, `1.5f`, `L"a"` are not what they look like; nor is what an `int` cannot hold.
            Kind::Literal if matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp) && match n.op {
                Op::Int => slice(text, id).parse::<i32>().is_err() && (slice(text, id).len() > 9 || slice(text, id).ends_with(['u', 'U', 'l', 'L'])),
                Op::Float => slice(text, id).ends_with(['f', 'F', 'l', 'L', 'm', 'M', 'd', 'D']),
                Op::Str => slice(text, id).starts_with(['L', 'u', 'U']),
                _ => false,
            } => None,
            Kind::Literal => (facts(lang).types)(n.op).map(str::to_owned),
            Kind::Name => self.variable(text, functions, tree.name(id), depth),
            Kind::Binary => match n.op {
                Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::And | Op::Or => (facts(lang).types)(Op::Bool).map(str::to_owned),
                Op::Add if lang != Lang::Rust => [Role::Left, Role::Right].iter().find_map(|r| {
                    let side = tree.child(id, *r)?;
                    self.value(text, functions, side, depth).filter(|t| t.eq_ignore_ascii_case("string"))
                }),
                _ => None,
            },
            // The head of a function is its type.
            Kind::Function if lang == Lang::Go => {
                let body = tree.node(tree.child(id, Role::Body)?).start as usize;
                Some(text.source[n.start as usize..body].trim().to_owned()).filter(|t| t.starts_with("func(") && !t.contains('\n'))
            }
            Kind::Member if lang == Lang::Go => {
                let of = self.value(text, functions, tree.child(id, Role::Object)?, depth)?;
                self.field(text, of.trim_start_matches('*'), tree.name(id))
            }
            Kind::Composite | Kind::Cast => tree.child(id, Role::Type).map(|t| slice(text, t).to_owned()),
            Kind::Unary if n.op == Op::Ref && matches!(lang, Lang::Go | Lang::Rust) => {
                let of = self.value(text, functions, tree.child(id, Role::Value)?, depth)?;
                Some(format!("{}{of}", if lang == Lang::Go { "*" } else { "&" }))
            }
            Kind::Unary if n.op == Op::Await && lang == Lang::CSharp => {
                let of = self.value(text, functions, tree.child(id, Role::Value)?, depth)?;
                Some(of.strip_prefix("Task<")?.strip_suffix('>')?.to_owned())
            }
            Kind::Unary if n.op == Op::Try && lang == Lang::Rust => {
                success(&self.value(text, functions, tree.child(id, Role::Value)?, depth)?)
            }
            Kind::Call if matches!(lang, Lang::CSharp | Lang::Cpp) && written.starts_with("new ") && tree.child(id, Role::Callee).is_none_or(|c| tree.node(c).kind != Kind::Member || !slice(text, c).starts_with("new ")) => {
                let made = written[4..].split(['(', '{', '[']).next()?.trim();
                (!made.is_empty() && !written[4..].contains('[')).then(|| if lang == Lang::Cpp { format!("{made} *") } else { made.to_owned() })
            }
            Kind::Call if lang == Lang::Go && written.starts_with("new(") => {
                Some(format!("*{}", written.strip_prefix("new(")?.strip_suffix(')')?))
            }
            Kind::Call if lang == Lang::Go && written.starts_with("make(") => {
                tree.child(id, Role::Arg).map(|t| slice(text, t).to_owned())
            }
            Kind::Call => self.result(text, functions, id, depth).filter(|t| !(lang == Lang::Go && t.starts_with('('))),
            _ => None,
        }
    }

    /// What a call gives, as the declaration of the function has it.
    fn result(&self, text: &Text, functions: &[NodeId], call: NodeId, depth: u32) -> Option<String> {
        let (tree, lang) = (&text.tree, text.tree.lang);
        let callee = tree.child(call, Role::Callee)?;
        let name = tree.name(callee);
        if lang == Lang::Go {
            let whole = slice(text, callee);
            if let Some((_, ty)) = LIBRARY.iter().find(|l| l.0 == whole) {
                return self.seen(text, ty).then(|| (*ty).to_owned());
            }
        }
        if tree.node(callee).kind != Kind::Member {
            return self.returned(text, "", name, None);
        }
        let object = tree.child(callee, Role::Object)?;
        if lang == Lang::Rust {
            let value = |d: u32| self.value(text, functions, object, d);
            match name {
                "unwrap" | "expect" => return success(&value(depth)?),
                "to_string" | "to_owned" if tree.node(object).op == Op::Str => return Some("String".into()),
                _ => {}
            }
            let class = tree.name(object);
            if tree.node(object).kind == Kind::Name && class.starts_with(char::is_uppercase) {
                let plain = || self.class(class).is_some_and(|(u, c)| u.lang == lang && c.vars.is_empty());
                return match (class, name) {
                    ("String", "new" | "from") => Some("String".into()),
                    _ => self.returned(text, class, name, None).or_else(|| (name == "default" && plain()).then(|| class.to_owned())),
                };
            }
            if tree.node(object).kind == Kind::Name && class.starts_with(char::is_lowercase) && !bound(text, functions).contains(class) {
                return self.returned(text, "", name, Some((class, class)));
            }
        }
        if tree.node(object).kind == Kind::Name {
            let known = self.unit(&text.path).and_then(|u| u.exports.iter().find(|(n, _)| **n == *tree.name(object)));
            if let (Lang::Go, Some((_, Ex::Import(module, None)))) = (lang, known) {
                return self.returned(text, "", name, Some((module, tree.name(object))));
            }
            if lang == Lang::CSharp && tree.name(object).starts_with(char::is_uppercase) {
                return self.returned(text, tree.name(object), name, None);
            }
        }
        let of = self.value(text, functions, object, depth)?;
        let class = of.trim_start_matches(['*', '&']).trim_start_matches("mut ");
        let class = class.split(['<', '[']).next()?.trim();
        match class.rsplit_once('.') {
            Some((package, class)) => {
                let known = self.unit(&text.path)?.exports.iter().find(|(n, _)| **n == *package)?;
                let Ex::Import(module, None) = &known.1 else { return None };
                self.returned(text, class, name, Some((module, package)))
            }
            None => self.returned(text, class, name, None),
        }
    }

    /// The result every function of this name declares. `from`: the module it
    /// is in, and what the file calls it.
    fn returned(&self, text: &Text, class: &str, name: &str, from: Option<(&str, &str)>) -> Option<String> {
        let lang = text.tree.lang;
        let own = self.unit(&text.path)?;
        let module = match from {
            Some(_) if lang == Lang::Rust => own.module.clone(),
            Some((module, _)) => self.unit(self.file_of(&text.path, module)?)?.module.clone(),
            None => own.module.clone(),
        };
        let mut found: Option<String> = None;
        for (unit, f) in self.named(name) {
            let owner = match &f.owner {
                Owner::None => String::new(),
                _ => f.path.rsplit_once('.').map_or(String::new(), |(o, _)| o.rsplit('.').next().unwrap_or("").to_owned()),
            };
            let near = unit.module == module || lang != Lang::Go && !class.is_empty() || lang == Lang::Rust && from.is_some();
            if owner != class || !near || unit.lang != lang {
                continue;
            }
            let there = self.text(&unit.path);
            let there = there.as_ref().as_ref()?;
            let ty = there.tree.child(f.node, Role::Type)?;
            let mut ty = slice(there, ty).trim_start_matches("->").trim().to_owned();
            // `T` means something else in each call.
            if there.tree.with_role(f.node, Role::TypeParam).any(|p| words(&ty).any(|w| w == there.tree.name(p))) {
                return None;
            }
            if lang == Lang::Rust {
                ty = words_replaced(&ty, |w, _| (w == "Self").then(|| class.to_owned()));
            }
            if let Some((_, package)) = from.filter(|_| lang == Lang::Go) {
                ty = words_replaced(&ty, |w, before| {
                    (w.starts_with(char::is_uppercase) && before != Some('.')).then(|| format!("{package}.{w}"))
                });
            }
            self.imported(text, &there.path, &ty);
            if found.as_ref().is_some_and(|f| *f != ty) {
                return None;
            }
            found = Some(ty);
        }
        found.filter(|t| self.seen(text, t) && !t.contains("impl ") && !t.contains('\''))
    }

    /// The type of a field of a struct.
    fn field(&self, text: &Text, class: &str, name: &str) -> Option<String> {
        let (from, class) = match class.rsplit_once('.') {
            Some((package, class)) => (Some(package), class),
            None => (None, class),
        };
        let (unit, decl) = self.class(class)?;
        if from.is_none() && unit.module != self.unit(&text.path)?.module {
            return None;
        }
        let there = self.text(&unit.path);
        let there = there.as_ref().as_ref()?;
        let tree = &there.tree;
        let let_ = tree.subtree(decl.node).find(|id| {
            tree.node(*id).kind == Kind::Let && tree.with_role(*id, Role::Target).any(|t| tree.name(t) == name)
        })?;
        let mut ty = slice(there, tree.child(let_, Role::Type)?).to_owned();
        if let Some(package) = from {
            ty = words_replaced(&ty, |w, before| (w.starts_with(char::is_uppercase) && before != Some('.')).then(|| format!("{package}.{w}")));
        }
        self.imported(text, &there.path, &ty);
        Some(ty).filter(|t| self.seen(text, t))
    }

    /// Go: remember where the packages of a type written in `from` are.
    fn imported(&self, text: &Text, from: &str, ty: &str) {
        let (Lang::Go, Some(unit)) = (text.tree.lang, self.unit(from)) else { return };
        let there = self.text(from);
        let Some(there) = there.as_ref() else { return };
        words_replaced(ty, |w, _| {
            if let Some((_, Ex::Import(module, None))) = unit.exports.iter().find(|(n, _)| **n == *w) {
                let tree = &there.tree;
                let line = tree.children(0).find(|c| tree.node(*c).kind == Kind::Import && tree.name(*c) == &**module);
                if let Some(line) = line {
                    self.packages.borrow_mut().insert(w.to_owned(), slice(there, line).to_owned());
                }
            }
            None
        });
    }

    /// Imports a file needs to write these types.
    pub fn missing(&self, text: &Text, types: &str) -> Vec<Edit> {
        let mut out: Vec<Edit> = Vec::new();
        let (Lang::Go, Some(unit)) = (text.tree.lang, self.unit(&text.path)) else { return out };
        words_replaced(types, |w, before| {
            let known = before == Some('.') || unit.exports.iter().any(|(n, _)| **n == *w);
            let packages = self.packages.borrow();
            let module = packages.get(w).filter(|_| !known)?;
            let line = format!("\t{module}\n");
            let at = text.source.find("\nimport (\n")?;
            let at = at + "\nimport (\n".len();
            if !out.iter().any(|e| e.text == line) {
                out.push(Edit { path: text.path.clone(), start: at, end: at, text: line });
            }
            None
        });
        out
    }
}

impl Project<'_> {
/// Can the file write this type, as it is or with one more import?
fn seen(&self, text: &Text, ty: &str) -> bool {
    let known = |w: &str| words(&text.source).any(|k| k == w);
    match text.tree.lang {
        Lang::Go => {
            let own = self.unit(&text.path);
            let bound = |w: &str| own.is_some_and(|u| u.exports.iter().any(|(n, _)| **n == *w));
            let grouped = text.source.contains("\nimport (\n");
            let mut fine = true;
            words_replaced(ty, |w, before| {
                let package = ty.contains(&format!("{w}.")) && before != Some('.');
                fine &= !package || bound(w) || grouped && self.packages.borrow().contains_key(w);
                None
            });
            fine
        }
        _ => words(ty).all(|w| {
            !w.starts_with(char::is_uppercase) || matches!(w, "String" | "Vec" | "Option" | "Result" | "Box") || w.len() == 1 || known(w)
        }),
    }
}

}

/// `T` of `Option<T>` and of `Result<T, E>`.
fn success(ty: &str) -> Option<String> {
    let (head, rest) = ty.split_once('<')?;
    let inner = rest.strip_suffix('>')?;
    let first = split(inner).into_iter().next()?;
    (head.ends_with("Result") || head.ends_with("Option")).then(|| first.trim().to_owned())
}

/// At the commas that are inside of nothing.
fn split(list: &str) -> Vec<&str> {
    let (mut out, mut depth, mut from) = (Vec::new(), 0, 0);
    for (i, c) in list.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                out.push(list[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(list[from..].trim());
    out.retain(|p| !p.is_empty());
    out
}

/// `(int, error)`, `(n int, err error)`: one type for each.
fn results(ty: &str) -> Option<Vec<String>> {
    let Some(inner) = ty.strip_prefix('(').and_then(|t| t.strip_suffix(')')) else { return Some(vec![ty.to_owned()]) };
    let parts = split(inner);
    let word = |p: &str| ["chan", "func", "map", "struct", "interface", "<-chan"].iter().any(|k| p.starts_with(k));
    let named = |p: &str| !word(p) && p.contains(' ');
    if !parts.iter().any(|p| named(p)) {
        return Some(parts.into_iter().map(str::to_owned).collect());
    }
    // `a, b int`: each takes the type of the next one that has it.
    let mut out = Vec::new();
    let mut last = None;
    for p in parts.iter().rev() {
        if let Some((_, ty)) = p.split_once(' ') {
            last = Some(ty.to_owned());
        }
        out.push(last.clone()?);
    }
    out.reverse();
    Some(out)
}

/// `f` sees each word and the character before it.
fn words_replaced(text: &str, mut f: impl FnMut(&str, Option<char>) -> Option<String>) -> String {
    let (mut out, mut from) = (String::new(), 0);
    while from < text.len() {
        let rest = &text[from..];
        let word = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
        if word == 0 {
            let c = rest.chars().next().unwrap_or(' ');
            out.push(c);
            from += c.len_utf8();
            continue;
        }
        let new = f(&rest[..word], text[..from].chars().next_back());
        out += new.as_deref().unwrap_or(&rest[..word]);
        from += word;
    }
    out
}

/// `const char*` as it is written.
fn spelled(ty: &str) -> Option<String> {
    let fine = |c: char| c.is_alphanumeric() || matches!(c, '_' | '*' | '&' | ' ');
    let bare = ty.trim_end_matches('*').trim_end();
    let stars = ty.len() - ty.trim_end_matches('*').len();
    ty.chars().all(fine).then(|| if stars > 0 { format!("{bare} {}", "*".repeat(stars)) } else { bare.to_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_of_go() {
        assert_eq!(results("(a, b int, err error)").unwrap(), ["int", "int", "error"]);
        assert_eq!(results("(map[string]int, error)").unwrap(), ["map[string]int", "error"]);
        assert_eq!(results("*T").unwrap(), ["*T"]);
    }

    #[test]
    fn success_of_rust() {
        assert_eq!(success("Result<Vec<u8>, Error>").unwrap(), "Vec<u8>");
        assert_eq!(success("io::Result<File>").unwrap(), "File");
        assert!(success("Vec<u8>").is_none());
    }
}
