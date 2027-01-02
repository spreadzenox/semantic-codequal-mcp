//! The type of a variable, as its file would write it: what is written where
//! it is declared, or what the declaration of the function it comes from says.
use crate::lang::facts;
use crate::project::{words, Project};
use crate::view::{bound, names, slice};
use crate::Edit;
use sci_engine::pair::Text;
use sci_resolve::unit::{ClassDecl, Ex, FnDecl, Owner, Receiver, Unit};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, NONE};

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
            if let Some(of) = (tree.lang == Lang::CSharp).then(|| matched(text, *f, name)).flatten() {
                return match of {
                    Matched::As(ty) => Some(ty),
                    Matched::Not(id) => self.value(text, functions, id, depth.checked_sub(1)?).map(|t| t.trim_end_matches('?').to_owned()),
                };
            }
            // Two variables of one name must have one type.
            let mut found: Option<String> = None;
            for id in tree.subtree(*f) {
                let n = tree.node(id);
                // `Node::Text(node) => …`: another `node`, of a type that is not written.
                let inner = match tree.lang {
                    Lang::Rust => n.role == Role::Pattern || n.role == Role::Target && n.kind != Kind::Name && matches!(tree.node(text.parents[id as usize]).kind, Kind::Let | Kind::Loop | Kind::Case),
                    Lang::Java => n.role == Role::Pattern,
                    _ => false,
                };
                if inner && names(text, id).into_iter().any(|t| tree.name(t) == name) {
                    return None;
                }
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
                // `body: @escaping @Sendable () -> Void`: the tree leaves these words out.
                let marks = |w: &&&str| tree.lang == Lang::Swift && n.kind == Kind::Param && ty.contains("->") && slice(text, id).contains(**w) && !ty.contains(**w);
                let ty = ["@Sendable", "@MainActor"].iter().filter(marks).fold(ty.clone(), |ty, w| format!("{w} {ty}"));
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
        // `Int...` is a list of them.
        if tree.lang == Lang::Swift && tree.node(id).kind == Kind::Param && tree.node(id).is(flag::VARIADIC) {
            return None;
        }
        if let Some(ty) = tree.child(id, Role::Type).filter(|t| !matches!(tree.name(*t), "auto" | "constauto" | "var" | "auto&" | "constauto&")) {
            if tree.node(id).kind != Kind::Param && count > 1 && tree.lang != Lang::Go {
                return None;
            }
            let written = slice(text, ty).trim_start_matches(':').trim();
            // `int... layers`, `names ...string`
            if tree.node(id).kind == Kind::Param && tree.node(id).is(flag::VARIADIC) {
                let one = written.trim_matches('.').trim();
                match tree.lang {
                    Lang::Java => return Some(format!("{one}[]")),
                    Lang::Go => return Some(format!("[]{one}")),
                    Lang::Kotlin => return None,
                    _ => {}
                }
            }
            // `char *s[3]`: the name is inside of its type.
            // `ctx?: Context`
            let maybe = tree.lang == Lang::TypeScript && tree.node(id).kind == Kind::Param && slice(text, id).split(':').next().is_some_and(|n| n.trim_end().ends_with('?'));
            if maybe && !written.ends_with("| undefined") {
                return Some(format!("{written} | undefined"));
            }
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
        if !matches!(tree.lang, Lang::Go | Lang::Rust | Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Cpp) {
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
            let ty = self.value(text, functions, values[nth], depth.checked_sub(1)?);
            if tree.lang == Lang::Swift && crate::swift::unwrapped(text, id) {
                return ty.map(|t| t.strip_suffix('?').unwrap_or(&t).to_owned());
            }
            return ty;
        }
        let [call] = values[..] else { return None };
        if let (Kind::Cast, 2) = (tree.node(call).kind, count) {
            // `x, ok := y.(T)`
            return if nth == 0 { tree.child(call, Role::Type).map(|t| slice(text, t).to_owned()) } else { Some("bool".into()) };
        }
        let given = self.result(text, functions, call, depth.checked_sub(1)?)?;
        let parts = if tree.lang == Lang::CSharp { members(&given)? } else { results(&given)? };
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
            // `rows[2..8]`
            Kind::Slice => Some(if lang == Lang::Go { "int" } else { "usize" }.into()),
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
            Kind::Literal if matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp | Lang::Java | Lang::Kotlin) && match n.op {
                Op::Int => slice(text, id).parse::<i32>().is_err() && (slice(text, id).len() > 9 || slice(text, id).ends_with(['u', 'U', 'l', 'L'])),
                Op::Float => slice(text, id).ends_with(['f', 'F', 'l', 'L', 'm', 'M', 'd', 'D']),
                Op::Str => slice(text, id).starts_with(['L', 'u', 'U']),
                _ => false,
            } => None,
            Kind::Literal if lang == Lang::Swift && matches!(n.op, Op::Str | Op::Int | Op::Float | Op::Bool) => crate::swift::literal(self, text, id, (facts(lang).types)(n.op)),
            Kind::Literal => (facts(lang).types)(n.op).map(str::to_owned),
            Kind::Name => self.variable(text, functions, tree.name(id), depth).or_else(|| {
                // A field, which these languages name without its object.
                let known = bound(text, functions).contains(tree.name(id));
                (implicit(lang) && !known).then(|| self.field(text, &around(text, *functions.last()?)?, tree.name(id)))?
            }),
            Kind::This if implicit(lang) => around(text, id),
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
            Kind::Member if implicit(lang) => {
                let of = self.value(text, functions, tree.child(id, Role::Object)?, depth)?;
                let name = tree.name(id);
                if lang == Lang::Swift && (of == "String" || of.starts_with('[') || of.starts_with("ArraySlice<") || of.starts_with("Set<") || of == "Data") && !of.ends_with('?') {
                    match name {
                        "count" => return Some("Int".into()),
                        "isEmpty" => return Some("Bool".into()),
                        _ => {}
                    }
                }
                // `a?.b` may be nothing; a type with parameters means something else for each.
                let plain = !of.contains(['<', '[', '?', '.', ' ']) && !written.contains('?');
                plain.then(|| self.field(text, &of, name))?
            }
            // `names[i]`, not `names[1...]`.
            Kind::Index if lang == Lang::Swift && !written.contains("..") => {
                let of = self.value(text, functions, tree.child(id, Role::Object)?, depth)?;
                let item = of.strip_prefix('[')?.strip_suffix(']')?;
                (!item.contains([':', '['])).then(|| item.to_owned())
            }
            // `x as? Date` may be nothing.
            Kind::Cast if lang == Lang::Swift && n.is(flag::OPTIONAL) => tree.child(id, Role::Type).map(|t| slice(text, t)).filter(|t| !t.ends_with('?') && !t.contains([' ', '&'])).map(|t| format!("{t}?")),
            // `Event::Signal { … }` is an `Event`.
            Kind::Composite if lang == Lang::Rust && !written.contains("Self") => {
                let ty = slice(text, tree.child(id, Role::Type)?);
                let of = ty.rsplit_once("::").map(|(of, _)| of).filter(|of| of.rsplit("::").next().is_some_and(|l| l.starts_with(char::is_uppercase)));
                let ty = of.unwrap_or(ty);
                // `struct Layout<'a>`: what it borrows is said.
                let lends = lent(self, text, ty) == Some(true);
                Some(if lends { format!("{ty}<'_>") } else { ty.to_owned() })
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
            Kind::Call if matches!(lang, Lang::CSharp | Lang::Java | Lang::Cpp) && written.starts_with("new ") && tree.child(id, Role::Callee).is_none_or(|c| tree.node(c).kind != Kind::Member || !slice(text, c).starts_with("new ")) => {
                let made = written[4..].split(['(', '{', '[']).next()?.trim();
                (!made.is_empty() && !made.ends_with("<>") && !written[4..].contains('[')).then(|| if lang == Lang::Cpp { format!("{made} *") } else { made.to_owned() })
            }
            // `User(name)` makes one of a class without type parameters.
            Kind::Call if lang == Lang::Kotlin && tree.child(id, Role::Callee).is_some_and(|c| tree.node(c).kind == Kind::Name && self.class(tree.name(c)).is_some_and(|(u, k)| u.lang == lang && k.vars.is_empty())) => {
                tree.child(id, Role::Callee).map(|c| tree.name(c).to_owned())
            }
            // `Point(x: 1)`: a type of the project, whose initializers always give one.
            Kind::Call if lang == Lang::Swift && tree.child(id, Role::Callee).is_some_and(|c| tree.node(c).kind == Kind::Name && tree.name(c).starts_with(char::is_uppercase)) => {
                let name = tree.name(tree.child(id, Role::Callee)?);
                let plain = self.class(name).is_some_and(|(u, c)| u.lang == lang && c.vars.is_empty());
                let sure = !self.named("init").any(|(u, f)| {
                    let there = self.text(&u.path);
                    f.path.rsplit('.').nth(1) == Some(name) && there.as_ref().as_ref().is_none_or(|t| slice(t, f.node).split('(').next().is_some_and(|h| h.contains("init?")))
                });
                (plain && sure).then(|| name.to_owned())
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
            let own = || around(text, *functions.last()?).filter(|_| implicit(lang)).and_then(|class| self.returned(text, &class, name, None));
            return self.returned(text, "", name, None).or_else(own);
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
            let known = self.unit(&text.path).and_then(|u| u.exports.iter().find(|(n, e)| **n == *tree.name(object) || matches!(e, Ex::Import(m, _) if m.rsplit(['.', '/']).next() == Some(tree.name(object)))));
            if let (Lang::Go, Some((_, Ex::Import(module, _)))) = (lang, known) {
                return self.returned(text, "", name, Some((module, tree.name(object))));
            }
            if matches!(lang, Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift) && tree.name(object).starts_with(char::is_uppercase) {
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
            Some((module, package)) => {
                let file = self.file_of(&text.path, module)
                    .or_else(|| self.file_of(&text.path, &module.replace('/', ".")))
                    .or_else(|| self.file_of(&text.path, &module.replace('.', "/")));
                match file.and_then(|f| self.unit(f)) {
                    Some(u) => u.module.clone(),
                    None => self.paths.iter().filter_map(|p| self.unit(p)).find(|u| u.lang == lang && u.module.rsplit('.').next() == Some(package))?.module.clone(),
                }
            }
            None => own.module.clone(),
        };
        let mut found: Option<String> = None;
        for (unit, f) in self.named(name) {
            let owner = match &f.owner {
                Owner::None => String::new(),
                _ => f.path.rsplit_once('.').map_or(String::new(), |(o, _)| o.rsplit('.').next().unwrap_or("").to_owned()),
            };
            // `string Named()` written in a method is for that method.
            if lang == Lang::CSharp && class.is_empty() && unit.path != own.path {
                continue;
            }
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
    pub fn field(&self, text: &Text, class: &str, name: &str) -> Option<String> {
        let (from, class) = match class.rsplit_once('.') {
            Some((package, class)) => (Some(package), class),
            None => (None, class),
        };
        let (unit, decl) = self.class(class)?;
        if unit.lang != text.tree.lang || !decl.vars.is_empty() || text.tree.lang == Lang::Go && from.is_none() && unit.module != self.unit(&text.path)?.module {
            return None;
        }
        let there = self.text(&unit.path);
        let there = there.as_ref().as_ref()?;
        let tree = &there.tree;
        if tree.lang != Lang::Go {
            return self.member(text, there, decl.node, name);
        }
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

    /// The type of a field of a class, or of what computes it.
    fn member(&self, text: &Text, there: &Text, class: NodeId, name: &str) -> Option<String> {
        let tree = &there.tree;
        let own = |id: NodeId| std::iter::successors(Some(there.parents[id as usize]), |p| Some(there.parents[*p as usize]).filter(|q| *q != NONE)).find(|p| matches!(tree.node(*p).kind, Kind::Class | Kind::Function)) == Some(class);
        let mut all = tree.subtree(class).filter(|id| own(*id) && match tree.node(*id).kind {
            Kind::Let => tree.with_role(*id, Role::Target).any(|t| tree.name(t) == name),
            Kind::Param | Kind::Function => tree.name(*id) == name && (tree.node(*id).is(flag::ACCESSOR) || tree.node(*id).kind == Kind::Param),
            _ => false,
        });
        // `record Shop(string Name, Town? Town = null);`
        let headed = || {
            let head = slice(there, class).split(['{', ';']).next()?;
            let list = head.split_once("record ").and_then(|h| h.1.split_once('('))?.1.rsplit_once(')')?.0;
            let of = |p: &str| p.split('=').next().and_then(|p| p.trim().rsplit_once(char::is_whitespace)).filter(|p| p.1 == name).map(|p| p.0.trim().to_owned());
            split(list).into_iter().find_map(of).filter(|t| !t.contains(']') || t.ends_with(']')).filter(|t| self.seen(text, t))
        };
        let Some(one) = all.next() else { return (tree.lang == Lang::CSharp).then(headed).flatten() };
        let ty = match tree.child(one, Role::Type) {
            Some(ty) => slice(there, ty).trim_start_matches(':').trim().to_owned(),
            // `var pos = 0`
            None => {
                let value = tree.child(one, Role::Value).filter(|v| tree.node(*v).kind == Kind::Literal)?;
                (facts(tree.lang).types)(tree.node(value).op)?.to_owned()
            }
        };
        // A name of the class that holds it, or one that this file may not know.
        (!ty.is_empty() && all.next().is_none() && !ty.contains("some ") && !ty.contains("Self") && self.seen(text, &ty)).then_some(ty)
    }

    /// C#: `Session? Session`, in any part of the class.
    pub fn nullable(&self, class: &str, name: &str) -> bool {
        self.classes(class).filter(|(u, _)| u.lang == Lang::CSharp).any(|(u, c)| {
            let there = self.text(&u.path);
            let Some(there) = there.as_ref() else { return false };
            let tree = &there.tree;
            tree.subtree(c.node).any(|id| {
                let own = match tree.node(id).kind {
                    Kind::Let => tree.with_role(id, Role::Target).any(|t| tree.name(t) == name),
                    Kind::Function => tree.name(id) == name && tree.node(id).is(flag::ACCESSOR),
                    _ => false,
                };
                own && tree.child(id, Role::Type).is_some_and(|t| slice(there, t).ends_with('?') || there.source[tree.node(t).end as usize..].starts_with('?'))
            })
        })
    }

    /// Go: remember where the packages of a type written in `from` are.
    fn imported(&self, text: &Text, from: &str, ty: &str) {
        let (Lang::Go, Some(unit)) = (text.tree.lang, self.unit(from)) else { return };
        let there = self.text(from);
        let Some(there) = there.as_ref() else { return };
        words_replaced(ty, |w, _| {
            if let Some((_, Ex::Import(module, None))) = unit.exports.iter().find(|(n, _)| **n == *w) {
                let tree = &there.tree;
                let line = tree.tops().into_iter().find(|c| tree.node(*c).kind == Kind::Import && tree.name(*c) == &**module);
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
            let module = packages.get(w).filter(|_| !known && types.contains(&format!("{w}.")))?;
            let line = format!("\t{module}\n");
            let at = beside(&text.source, module)?;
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
            let bound = |w: &str| own.is_some_and(|u| u.exports.iter().any(|(n, e)| **n == *w || matches!(e, Ex::Import(m, _) if m.rsplit(['.', '/']).next() == Some(w))));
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
            !w.starts_with(char::is_uppercase) || matches!(w, "String" | "Vec" | "Option" | "Result" | "Box") || w.len() == 1 || known(w) || self.class(w).is_some()
        }),
    }
}

}

/// Where a package joins the list of a file of Go: in its order, with those of its kind.
fn beside(source: &str, module: &str) -> Option<usize> {
    let from = source.find("\nimport (\n")? + "\nimport (\n".len();
    let to = from + source[from..].find("\n)")? + 1;
    let path = |l: &str| l.split('"').nth(1).map(str::to_owned);
    let own = path(module)?;
    let far = |p: &str| p.split('/').next().is_some_and(|h| h.contains('.'));
    let mut lines = Vec::new();
    let mut at = from;
    for l in source[from..to].split_inclusive('\n') {
        lines.extend(path(l).map(|p| (at, at + l.len(), p)));
        at += l.len();
    }
    let same: Vec<_> = lines.iter().filter(|l| far(&l.2) == far(&own)).collect();
    let next = same.iter().find(|l| l.2 > own).map(|l| l.0);
    Some(next.or_else(|| same.last().map(|l| l.1)).unwrap_or(to))
}

/// `_db.Photos`, `_db.Documents`: does the code say that they are of two types?
pub fn unlike(project: &Project, lang: Lang, values: &[String]) -> bool {
    if !matches!(lang, Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift) {
        return false;
    }
    let said = |value: &String| -> Option<String> {
        let name = value.rsplit_once('.').filter(|_| !value.contains('(')).map(|v| v.1)?;
        let mut all: Vec<String> = project.holding(name).filter_map(|p| project.beside(p)).flat_map(|s| {
            s.lines().filter_map(|l| {
                let (before, after) = l.split_once(name).filter(|(b, _)| b.ends_with(' '))?;
                let type_first = matches!(lang, Lang::CSharp | Lang::Java);
                if type_first {
                    let starts = after.trim_start().starts_with(['{', ';', '=']);
                    before.split_once(' ').filter(|_| starts).and_then(|_| before.trim().strip_prefix("public ").or_else(|| before.trim().strip_prefix("private ")).or_else(|| before.trim().strip_prefix("internal ")))
                        .map(|t| ["virtual ", "static ", "readonly ", "required ", "final ", "override "].iter().fold(t.trim(), |t, w| t.trim_start_matches(w)).to_owned())
                } else {
                    let declared = ["val ", "var ", "let "].iter().any(|w| before.ends_with(w));
                    after.strip_prefix(':').filter(|_| declared).map(|t| t.split(['=', '{', ',', ')']).next().unwrap_or("").trim().to_owned())
                }
            }).collect::<Vec<_>>()
        }).filter(|t| !t.is_empty()).collect();
        all.sort_unstable();
        all.dedup();
        all.pop().filter(|_| all.is_empty())
    };
    let types: Vec<String> = values.iter().filter_map(said).collect();
    types.iter().any(|t| *t != types[0])
}

/// Where the fields of the object are named without it.
fn implicit(lang: Lang) -> bool {
    matches!(lang, Lang::Swift | Lang::CSharp | Lang::Java | Lang::Kotlin)
}

/// Does `struct Layout<'a>` borrow something? `true` when that is all it asks for. One of this file first.
pub fn lent(project: &Project, text: &Text, name: &str) -> Option<bool> {
    let all: Vec<_> = project.classes(name).filter(|(u, _)| u.lang == Lang::Rust).collect();
    let own = all.iter().any(|(u, _)| *u.path == *text.path);
    let borrows = |(u, c): &(&Unit, &ClassDecl)| {
        let there = project.text(&u.path);
        let whole = slice(there.as_ref().as_ref()?, c.node);
        let (_, rest) = ["struct", "enum"].iter().find_map(|k| whole.split_once(&format!("{k} {name}<'")))?;
        Some(rest.split_once('>').is_some_and(|(own, _)| !own.contains([',', '<'])))
    };
    let found: Vec<Option<bool>> = all.iter().filter(|(u, _)| !own || *u.path == *text.path).map(borrows).collect();
    found.iter().any(Option::is_some).then(|| found.iter().all(|f| *f == Some(true)))
}

/// The class around, when it has no type parameters to choose.
fn around(text: &Text, id: NodeId) -> Option<String> {
    let tree = &text.tree;
    let class = std::iter::successors(Some(id), |n| Some(text.parents[*n as usize]).filter(|p| *p != NONE)).find(|n| tree.node(*n).kind == Kind::Class && tree.node(*n).op != Op::Namespace)?;
    let name = tree.name(class);
    (!name.is_empty() && tree.child(class, Role::TypeParam).is_none()).then(|| name.to_owned())
}

/// How a pattern of C# names a value.
enum Matched {
    /// `x is Shop shop`
    As(String),
    /// `x is { } shop`: what `x` is.
    Not(NodeId),
}

fn matched(text: &Text, function: NodeId, name: &str) -> Option<Matched> {
    let (tree, source) = (&text.tree, &text.source);
    let f = tree.node(function);
    let named = |c: char| c.is_alphanumeric() || c == '_';
    let body = &source[f.start as usize..f.end as usize];
    let mut all = body.match_indices(" is ").filter_map(|(i, m)| {
        let rest = body[i + m.len()..].trim_start();
        let rest = rest.strip_prefix("not ").map_or(rest, str::trim_start);
        let (ty, after) = match rest.strip_prefix("{ }").or_else(|| rest.strip_prefix("{}")) {
            Some(after) => ("", after),
            None => rest.split_once(' ').filter(|(ty, _)| !matches!(*ty, "not" | "null" | "var") && ty.chars().all(|c| named(c) || c == '.'))?,
        };
        let after = after.trim_start().strip_prefix(name)?;
        (!after.starts_with(named)).then_some((i + f.start as usize, ty))
    });
    let (at, ty) = all.next().filter(|_| all.next().is_none())?;
    if !ty.is_empty() {
        return Some(Matched::As(ty.to_owned()));
    }
    tree.subtree(function).find(|id| matches!(tree.node(*id).kind, Kind::Name | Kind::Member) && tree.node(*id).end as usize == at).map(Matched::Not)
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

/// `(Shop shop, int)` of C#: the name of a part is after its type.
fn members(ty: &str) -> Option<Vec<String>> {
    let parts = split(ty.strip_prefix('(')?.strip_suffix(')')?);
    Some(parts.into_iter().map(|p| {
        let p = p.trim();
        p.rsplit_once(' ').filter(|(_, name)| name.chars().all(|c| c.is_alphanumeric() || c == '_')).map_or(p, |(ty, _)| ty.trim_end()).to_owned()
    }).collect())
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
