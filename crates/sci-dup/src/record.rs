//! What one file contributes: its tokens, statements and functions, without
//! its tree or its text. Small, serialisable, independent of its path.
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Sym, Tree, NONE};
use std::collections::{HashMap, HashSet};

/// Part of every cache key: change it whenever a record would differ.
pub const VERSION: u32 = 13;

/// Literals longer than this keep a prefix and a digest.
const LONGEST: usize = 160;

/// What the text behind a token is.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum What {
    Nothing,
    /// A name bound inside the function: free to be renamed.
    Local,
    /// A name that comes from elsewhere: callee, member, global, type.
    Name,
    Literal,
}

/// A distinct token of the file.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Word {
    /// Kind, role, operator, arity and outside name.
    pub named: u32,
    /// The same without the name.
    pub shape: u32,
    pub what: What,
    /// Bits of [`flow`].
    pub flow: u8,
}

/// What a token does to the values and the course of its function: enough to
/// know what a block needs and gives back.
pub mod flow {
    pub const READS: u8 = 1;
    pub const BINDS: u8 = 1 << 1;
    /// Leaves the function.
    pub const RETURNS: u8 = 1 << 2;
    /// Leaves the loop around it.
    pub const JUMPS: u8 = 1 << 3;
    pub const LOOP: u8 = 1 << 4;
    pub const CALLS: u8 = 1 << 5;
}

/// One step of the flow of statements.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Tag {
    /// Moves names, members and literals around, computes nothing.
    Plain,
    Control,
    Other,
    /// A nested block starts or ends: what makes a region well formed.
    Open,
    Close,
    /// An import, a named function, a class, a field: no region crosses it.
    Break,
}

/// The statements of a stretch whose block goes on after it, the outer ones first.
pub fn unclosed(steps: &[Step]) -> Vec<usize> {
    let (mut last, mut rows) = (None, Vec::new());
    for (i, s) in steps.iter().enumerate() {
        match s.tag {
            Tag::Open => rows.push(last.take()),
            Tag::Close => last = rows.pop().flatten(),
            Tag::Break => {}
            _ => last = Some(i),
        }
    }
    rows.into_iter().flatten().collect()
}

impl Tag {
    pub fn statement(self) -> bool {
        matches!(self, Tag::Plain | Tag::Control | Tag::Other)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Step {
    /// Digest of the named tokens up to the next step.
    pub sym: u32,
    /// First token, and its position in `atoms`.
    pub token: u32,
    pub atom: u32,
    pub line: u32,
    pub end_line: u32,
    pub tag: Tag,
    /// Of a block: it is the body of a function that belongs to the statement holding it.
    pub lambda: bool,
}

/// Why a function is not worth merging, and where it lives.
pub mod trait_ {
    pub const MODULE: u16 = 1;
    pub const LAMBDA: u16 = 1 << 1;
    pub const CONSTRUCTOR: u16 = 1 << 2;
    /// Nothing, or one short statement: getter, setter, delegation, stub.
    pub const TRIVIAL: u16 = 1 << 3;
    /// Every statement only moves values: `this.a = a`.
    pub const ASSIGNS: u16 = 1 << 4;
    /// Data written as code: mostly literals, or one statement repeated.
    pub const TABLE: u16 = 1 << 5;
    pub const TEST: u16 = 1 << 6;
    pub const GENERATED: u16 = 1 << 7;
    pub const ASYNC: u16 = 1 << 8;
}

/// A function, a large enough lambda, or the whole file (always unit 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub name: u32,
    /// The class around it, an empty text when there is none.
    pub holder: u32,
    /// Enclosing unit; its own number for the file.
    pub parent: u32,
    pub traits: u16,
    pub tokens: (u32, u32),
    pub steps: (u32, u32),
    /// Position of its first token in `atoms`.
    pub atom: u32,
    pub lines: (u32, u32),
    pub statements: u32,
    /// Same tokens, names, literals and types.
    pub exact: u64,
    /// Same tokens and outside names, locals renamed one to one.
    pub renamed: u64,
    /// Same skeleton whatever the names.
    pub shape: u64,
}

impl Unit {
    pub fn is(&self, what: u16) -> bool {
        self.traits & what != 0
    }
    pub fn len(&self) -> usize {
        (self.tokens.1 - self.tokens.0) as usize
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub lines: u32,
    pub strings: Vec<String>,
    pub words: Vec<Word>,
    /// Index in `words`, preorder.
    pub tokens: Vec<u32>,
    /// Index in `strings`, one per token whose word has a text.
    pub atoms: Vec<u32>,
    /// Written types of parameters, results and variables: `(token, string)`.
    /// Kept apart so that `x: int` and `x` stay the same code.
    pub types: Vec<(u32, u32)>,
    pub steps: Vec<Step>,
    pub units: Vec<Unit>,
}

pub fn mix(h: u64, x: u64) -> u64 {
    let v = (h.rotate_left(23) ^ x).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    v ^ (v >> 29)
}

fn text_hash(text: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for b in text.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    mix(h, text.len() as u64)
}

/// `toLower`, `to_lower` and `ToLower` are one name.
fn name_hash(text: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for c in text.chars().filter(|c| *c != '_').flat_map(char::to_lowercase) {
        h = (h ^ u64::from(c as u32)).wrapping_mul(0x0100_0000_01b3);
    }
    mix(h, 1)
}

/// Names bound in each function: `(function, name)`.
fn locals(tree: &Tree) -> HashSet<(NodeId, Sym)> {
    let mut bound = HashSet::new();
    let mut functions: Vec<(NodeId, NodeId)> = Vec::new();
    let mut free: HashSet<(NodeId, Sym)> = HashSet::new();
    // End of the binding position being read, if any.
    let mut binding = 0;
    let mut in_case = false;
    // Where a local is declared, `count = 1` alone writes to something else: a field, a global.
    let declares = matches!(tree.lang, Lang::C | Lang::Cpp | Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Rust | Lang::Go | Lang::JavaScript | Lang::TypeScript);
    // End of the target of such a write.
    let mut written = 0;
    let mut id = 0;
    while (id as usize) < tree.nodes.len() {
        let n = tree.node(id);
        while functions.last().is_some_and(|(_, end)| id >= *end) {
            functions.pop();
        }
        let here = functions.last().map(|(f, _)| *f);
        if declares && n.kind == Kind::Assign {
            let last = tree.with_role(id, Role::Target).last();
            written = written.max(last.map_or(0, |t| t + tree.node(t).size));
        }
        if let Some(f) = here.filter(|_| id >= written || !matches!(n.kind, Kind::Name)) {
            match n.kind {
                Kind::Param if n.sym != NONE => {
                    bound.insert((f, n.sym));
                }
                Kind::Function | Kind::Class if n.sym != NONE => {
                    bound.insert((f, n.sym));
                }
                Kind::ScopeDecl => {
                    free.extend(tree.children(id).map(|c| (f, tree.node(c).sym)));
                }
                _ => {}
            }
            if matches!(n.role, Role::Target | Role::Pattern) {
                if id >= binding {
                    in_case = n.role == Role::Pattern;
                }
                binding = binding.max(id + n.size);
            }
            if id < binding {
                match n.kind {
                    // `case FAST:` names a constant, `case fast:` binds.
                    Kind::Name
                        if !in_case || tree.text(n.sym).starts_with(|c: char| c.is_lowercase()) =>
                    {
                        bound.insert((f, n.sym));
                    }
                    // `a.b = 1`, `a[i] = 1`: nothing is bound.
                    Kind::Member | Kind::Index | Kind::Call | Kind::Type => {
                        id += n.size;
                        continue;
                    }
                    _ => {}
                }
            }
        }
        if n.kind == Kind::Function {
            // A function binds its own name inside itself: a call by that
            // name there is a call to itself.
            if n.sym != NONE {
                bound.insert((id, n.sym));
            }
            functions.push((id, id + n.size));
        }
        id += 1;
    }
    bound.retain(|b| !free.contains(b));
    bound
}

struct Lines<'a> {
    starts: Vec<u32>,
    source: &'a str,
}

impl<'a> Lines<'a> {
    fn new(source: &'a str) -> Self {
        let mut starts = vec![0];
        starts.extend(
            source
                .bytes()
                .enumerate()
                .filter(|(_, b)| *b == b'\n')
                .map(|(i, _)| i as u32 + 1),
        );
        Self { starts, source }
    }
    fn of(&self, byte: u32) -> u32 {
        self.starts.partition_point(|s| *s <= byte) as u32
    }
    /// Line of the last byte before `end` that is not white space.
    fn before(&self, start: u32, end: u32) -> u32 {
        let text = self.source.as_bytes();
        let mut end = end.min(text.len() as u32);
        while end > start + 1 && text[end as usize - 1].is_ascii_whitespace() {
            end -= 1;
        }
        self.of(end.saturating_sub(1).max(start))
    }
    fn count(&self) -> u32 {
        self.source.lines().count() as u32
    }
}

struct Writer<'a> {
    tree: &'a Tree,
    source: &'a str,
    out: Record,
    /// Depth of every token: with the preorder it fixes the tree.
    depth: Vec<u16>,
    kinds: Vec<Kind>,
    known: HashMap<Word, u32>,
    strings: HashMap<String, u32>,
    /// Digest of the step being read.
    head: u64,
    /// Ends of the binding position being read, and of what is only read in it.
    binding: NodeId,
    reading: NodeId,
}

/// An ancestor still open.
struct Open {
    id: NodeId,
    end: NodeId,
    kind: Kind,
    unit: Option<u32>,
    /// A block that emitted `Tag::Open`, and whether it is the body of a function.
    block: bool,
    lambda: bool,
    /// A namespace called `tests`.
    tests: bool,
}

impl Writer<'_> {
    fn string(&mut self, text: &str) -> u32 {
        if let Some(id) = self.strings.get(text) {
            return *id;
        }
        let id = self.out.strings.len() as u32;
        self.out.strings.push(text.to_owned());
        self.strings.insert(text.to_owned(), id);
        id
    }

    fn text(&mut self, text: &str) -> u32 {
        if text.len() <= LONGEST {
            return self.string(text);
        }
        let cut = (0..=LONGEST).rev().find(|i| text.is_char_boundary(*i));
        let short = format!("{}…#{:016x}", &text[..cut.unwrap_or(0)], text_hash(text));
        self.string(&short)
    }

    fn step(&mut self, tag: Tag, seed: u64, line: u32, end_line: u32) {
        self.seal();
        self.head = seed;
        let (token, atom) = (self.out.tokens.len() as u32, self.out.atoms.len() as u32);
        self.out.steps.push(Step { sym: 0, token, atom, line, end_line, tag, lambda: false });
    }

    fn lambda(&mut self, lambda: bool) {
        self.out.steps.last_mut().expect("just written").lambda = lambda;
    }

    fn seal(&mut self) {
        let head = self.head;
        if let Some(last) = self.out.steps.last_mut() {
            last.sym = (head ^ (head >> 32)) as u32;
        }
    }

    /// What node `id`, whose parent is `above`, does to a local.
    fn flow(&mut self, id: NodeId, above: Option<NodeId>) -> u8 {
        let n = self.tree.node(id);
        if matches!(n.role, Role::Target | Role::Pattern) {
            self.binding = self.binding.max(id + n.size);
        }
        match n.kind {
            Kind::Param => flow::BINDS,
            Kind::Return => flow::RETURNS,
            Kind::Break | Kind::Continue | Kind::Goto => flow::JUMPS,
            Kind::Loop | Kind::Switch => flow::LOOP,
            Kind::Name if id < self.binding && id >= self.reading => {
                // `n += 1` needs the value it changes.
                let updates = above.is_some_and(|a| {
                    let a = self.tree.node(a);
                    a.kind == Kind::Assign && a.op != Op::None
                });
                flow::BINDS | if updates { flow::READS } else { 0 }
            }
            Kind::Name => flow::READS,
            // `a.b = 1`, `a[i] = 1`: nothing is bound.
            Kind::Member | Kind::Index | Kind::Call | Kind::Type => {
                self.reading = self.reading.max(id + n.size);
                if n.kind == Kind::Call { flow::CALLS } else { 0 }
            }
            _ => 0,
        }
    }

    /// A template without its holes: what they hold has tokens of its own.
    fn fixed(&self, id: NodeId) -> String {
        let n = self.tree.node(id);
        let text = self.tree.text(n.sym);
        // The text of a heredoc is written after the node.
        let own = text.len() == (n.end - n.start) as usize;
        let (mut out, mut from) = (String::new(), 0);
        for hole in self.tree.with_role(id, Role::Part) {
            let hole = self.tree.node(hole);
            let size = (hole.end - hole.start) as usize;
            let start = if own {
                hole.start.checked_sub(n.start).map(|s| s as usize)
            } else {
                let inside = self.source.get(hole.start as usize..hole.end as usize);
                inside.and_then(|i| Some(from + text.get(from..)?.find(i)?))
            };
            let Some(start) = start.filter(|s| *s >= from) else { continue };
            let Some(before) = text.get(from..start) else { continue };
            if text.get(start + size..).is_none() {
                continue;
            }
            out.push_str(before);
            from = start + size;
        }
        out.push_str(&text[from..]);
        out
    }

    fn token(&mut self, id: NodeId, above: Option<NodeId>, depth: usize, local: bool) {
        let flow = self.flow(id, above);
        let n = self.tree.node(id);
        // A declaration and a first assignment are the same step: Python and
        // PHP have no word for the first.
        let kind = if n.kind == Kind::Let { Kind::Assign } else { n.kind };
        let mut shape = mix(kind as u64 + 1, (n.role as u64) << 8 | n.op as u64);
        if kind == Kind::Call {
            let args = self.tree.with_role(id, Role::Arg).count().min(15) as u64;
            shape = mix(shape, args << 1 | u64::from(n.is(flag::NEW)));
        }
        let fixed = (kind == Kind::Template && n.sym != NONE).then(|| self.fixed(id));
        let text = fixed.as_deref().unwrap_or(self.tree.text(n.sym));
        let what = match kind {
            _ if n.sym == NONE => What::Nothing,
            Kind::Literal => What::Literal,
            _ if local => What::Local,
            _ => What::Name,
        };
        let named = match what {
            What::Name => mix(shape, name_hash(text)),
            // `true` and `false` are decisions, not data.
            What::Literal if n.op == Op::Bool => mix(shape, name_hash(text)),
            _ => shape,
        };
        let fold = |h: u64| (h ^ (h >> 32)) as u32;
        let word = Word { named: fold(named), shape: fold(shape), what, flow };
        let words = &mut self.out.words;
        let index = *self.known.entry(word).or_insert_with(|| {
            words.push(word);
            words.len() as u32 - 1
        });
        self.out.tokens.push(index);
        self.depth.push(depth.min(u16::MAX as usize) as u16);
        self.kinds.push(kind);
        self.head = mix(self.head, u64::from(word.named));
        if what != What::Nothing {
            let atom = self.text(text);
            self.out.atoms.push(atom);
        }
    }

    fn finish(&mut self, unit: u32) {
        let mut u = self.out.units[unit as usize].clone();
        u.tokens.1 = self.out.tokens.len() as u32;
        u.steps.1 = self.out.steps.len() as u32;
        let r = &self.out;
        let base = r.units[unit as usize].tokens.0 as usize;
        let floor = self.depth.get(base).copied().unwrap_or(0);
        let mut order: HashMap<u32, u64> = HashMap::new();
        let mut atom = u.atom as usize;
        let (mut exact, mut renamed, mut shape, mut data) = (1u64, 2u64, 3u64, 0usize);
        for t in base..r.tokens.len() {
            let word = r.words[r.tokens[t] as usize];
            // Decorators may sit deeper than the first token.
            let depth = u64::from(self.depth[t].wrapping_sub(floor));
            exact = mix(mix(exact, depth), u64::from(word.named));
            renamed = mix(mix(renamed, depth), u64::from(word.named));
            shape = mix(mix(shape, depth), u64::from(word.shape));
            if word.what != What::Nothing {
                let text = r.atoms[atom];
                atom += 1;
                exact = mix(exact, text_hash(&r.strings[text as usize]));
                if word.what == What::Local {
                    let next = order.len() as u64;
                    renamed = mix(renamed, *order.entry(text).or_insert(next));
                }
            }
            data += usize::from(matches!(
                self.kinds[t],
                Kind::Literal | Kind::List | Kind::Tuple | Kind::Map | Kind::Set | Kind::Entry | Kind::NamedArg
            ));
        }
        let first = r.types.partition_point(|(t, _)| (*t as usize) < base);
        for (t, text) in &r.types[first..] {
            exact = mix(mix(exact, u64::from(*t) - base as u64), text_hash(&r.strings[*text as usize]));
        }
        (u.exact, u.renamed, u.shape) = (exact, renamed, shape);
        let steps = &r.steps[u.steps.0 as usize..];
        let (mut plain, mut control, mut n) = (0, 0, 0usize);
        let mut heads = HashSet::new();
        for s in steps.iter().filter(|s| s.tag.statement()) {
            n += 1;
            plain += usize::from(s.tag == Tag::Plain);
            control += usize::from(s.tag == Tag::Control);
            heads.insert(s.sym);
        }
        u.statements = n as u32;
        let len = u.len();
        if n == 0 || (control == 0 && ((n == 1 && len <= 14) || (n == 2 && len <= 18))) {
            u.traits |= trait_::TRIVIAL;
        }
        if n > 0 && plain == n {
            u.traits |= trait_::ASSIGNS;
        }
        if (len >= 20 && data * 10 >= len * 5) || (n >= 4 && heads.len() * 4 <= n) {
            u.traits |= trait_::TABLE;
        }
        self.out.units[unit as usize] = u;
    }
}

/// Does this statement only move values? A call to the parent constructor counts.
fn plain(tree: &Tree, id: NodeId) -> bool {
    let n = tree.node(id);
    let calls_super = |c: NodeId| {
        let callee = tree.child(c, Role::Callee);
        callee.is_some_and(|c| {
            tree.subtree(c).any(|i| {
                tree.node(i).kind == Kind::Super || matches!(tree.name(i), "super" | "__construct")
            })
        })
    };
    match n.kind {
        Kind::Call => calls_super(id),
        Kind::Let | Kind::Assign if n.op == Op::None => tree.subtree(id).all(|i| {
            !matches!(
                tree.node(i).kind,
                Kind::Call | Kind::Binary | Kind::Unary | Kind::If | Kind::Function | Kind::Comp
                    | Kind::Switch | Kind::Template | Kind::Index
            )
        }),
        _ => false,
    }
}

fn control(kind: Kind) -> bool {
    matches!(kind, Kind::If | Kind::Loop | Kind::Switch | Kind::Try | Kind::With)
}

/// Whether a line of comment says that its file was written by a tool: the line opens on it, or on
/// the file. `the verbs are generated from it` speaks of something else.
pub fn by_a_tool(line: &str) -> bool {
    let line = line.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '<');
    let end = (0..=300.min(line.len())).rev().find(|n| line.is_char_boundary(*n)).unwrap_or(0);
    let (opens, line) = (line.starts_with(char::is_uppercase), line[..end].to_lowercase());
    // `Makefile.in generated by automake 1.16 from Makefile.am.`
    if ["@generated", "<auto-generated", "code generated by", "generated by automake", "generated by gnu autoconf", "generated automatically by a"].iter().any(|m| line.contains(m)) {
        return true;
    }
    // `Do not edit` alone is said by people too: it takes a word that says a tool wrote it.
    if line.contains("do not edit") && (["generated", "generator", "produced by", "built by", "compiled from"].iter().any(|m| line.contains(m)) || written_by_tool(&line)) {
        return true;
    }
    let mut words = line.split(|c: char| !c.is_alphanumeric() && c != '-').filter(|w| !w.is_empty()).peekable();
    let mut of_the_file = false;
    while let Some(w) = words.next_if(|w| matches!(*w, "this" | "the" | "file" | "code" | "source" | "module" | "class" | "header" | "is" | "was" | "were" | "has" | "been" | "an" | "a")) {
        of_the_file |= matches!(w, "file" | "code" | "source" | "module" | "class" | "header");
    }
    let tool = words.next_if(|w| matches!(*w, "auto" | "automatically")).is_some();
    let Some(said) = words.next() else { return false };
    let next = words.next();
    // A line of a longer sentence may begin with these words too, in small letters.
    (opens || of_the_file)
        && (matches!(said, "auto-generated" | "autogenerated") || said == "generated" && (tool || matches!(next, Some("by" | "from" | "with" | "using" | "on" | "at" | "automatically"))))
}

/// `written by tools/gen.py`: a tool after `by`, not a hand.
fn written_by_tool(line: &str) -> bool {
    let Some(rest) = line.split_once("written by").map(|(_, r)| r.trim_start_matches(|c: char| !c.is_alphanumeric())) else { return false };
    let mut words = rest.split(|c: char| !c.is_alphanumeric() && c != '-' && c != '.' && c != '/').filter(|w| !w.is_empty());
    let first = words.next().unwrap_or("").trim_end_matches('.');
    let word = if matches!(first, "a" | "an" | "the") { words.next().unwrap_or("") } else { first };
    !word.is_empty() && !matches!(word, "hand" | "hands" | "human" | "humans" | "person" | "people" | "author" | "authors" | "maintainer" | "maintainers" | "me" | "us" | "someone" | "anyone" | "everyone")
}

/// Says so in its first comments, often below a licence.
fn generated(tree: &Tree, source: &str) -> bool {
    let marked = source.lines().take(40).map(str::trim_start).any(|line| {
        let at = (line.as_ptr() as usize - source.as_ptr() as usize) as u32;
        // `<?php /* … */` opens on the line of the comment.
        let comment = ["//", "#", "*", "/*", "--", "\"\"\"", "<?php"].iter().any(|m| line.starts_with(m));
        comment && by_a_tool(line)
            // The header a generator writes sits in one of its strings.
            && !tree.nodes.iter().any(|n| matches!(n.kind, Kind::Literal | Kind::Template) && n.start < at && at < n.end)
    });
    // Minified or bundled: nobody wrote these lines.
    marked || source.len() > 1500 && source.len() / source.lines().count().max(1) > 300
}

/// `#[test]`, `@Test`, `[Fact]`.
pub fn marked_test(tree: &Tree, id: NodeId) -> bool {
    let last = |name: &str| name.rsplit(['.', ':', '\\']).next().unwrap_or("").to_lowercase();
    tree.with_role(id, Role::Decorator)
        .any(|d| matches!(last(tree.name(d)).as_str(), "test" | "rstest" | "fact" | "theory" | "testmethod" | "testcase"))
}

/// `#[cfg(windows)]`, asked of a mark of a function: it says in which builds that one is, not what it does.
pub fn for_builds(tree: &Tree, mark: NodeId) -> bool {
    tree.lang == Lang::Rust && tree.node(mark).kind == Kind::Decorator && tree.name(mark) == "cfg"
}

/// Statements below `id`, the nested ones included.
fn statements(tree: &Tree, id: NodeId) -> usize {
    tree.subtree(id)
        .filter(|b| tree.node(*b).kind == Kind::Block)
        .map(|b| tree.children(b).count())
        .sum()
}

impl Record {
    pub fn of(tree: &Tree, source: &str) -> Self {
        let bound = locals(tree);
        let lines = Lines::new(source);
        let mut w = Writer {
            tree,
            source,
            out: Record { lines: lines.count(), ..Record::default() },
            depth: Vec::new(),
            kinds: Vec::new(),
            known: HashMap::new(),
            strings: HashMap::new(),
            head: 0,
            binding: 0,
            reading: 0,
        };
        let file = if generated(tree, source) { trait_::GENERATED } else { 0 };
        let mut stack: Vec<Open> = Vec::new();
        let mut functions: Vec<(NodeId, NodeId)> = Vec::new();
        let mut units: Vec<u32> = Vec::new();
        let mut id: NodeId = 0;
        let total = tree.nodes.len() as NodeId;
        while id <= total {
            while stack.last().is_some_and(|o| id >= o.end) {
                let done = stack.pop().expect("just seen");
                if done.block {
                    w.step(Tag::Close, 11, 0, 0);
                    w.lambda(done.lambda);
                }
                if let Some(unit) = done.unit {
                    w.seal();
                    w.finish(unit);
                    units.pop();
                }
            }
            if id == total {
                break;
            }
            while functions.last().is_some_and(|(_, end)| id >= *end) {
                functions.pop();
            }
            let n = *tree.node(id);
            let above = stack.last().map(|o| o.kind);
            let written = n.kind == Kind::Type
                && n.role == Role::Type
                && matches!(above, Some(Kind::Function | Kind::Param | Kind::Let));
            if written {
                let text = w.text(tree.text(n.sym));
                w.out.types.push((w.out.tokens.len() as u32, text));
                id += n.size;
                continue;
            }
            if above == Some(Kind::Function) && for_builds(tree, id) {
                id += n.size;
                continue;
            }
            // A docstring or `'use strict'`: a comment written as a statement.
            if n.kind == Kind::Literal && n.op == Op::Str && n.role == Role::Child && tree.lang != Lang::Swift
                && matches!(above, Some(Kind::Block | Kind::Module))
            {
                id += n.size;
                continue;
            }
            let end = id + n.size;
            let in_class = above == Some(Kind::Class)
                || stack.len() >= 2 && above == Some(Kind::Block) && stack[stack.len() - 2].kind == Kind::Class;
            let named_function = n.kind == Kind::Function && n.sym != NONE;
            let has_body = n.kind == Kind::Function && tree.child(id, Role::Body).is_some();
            let mut block = false;
            if n.kind == Kind::Block {
                // The body of a unit or class starts a sequence of its own.
                let starts = stack.last().is_some_and(|o| {
                    o.kind == Kind::Class
                        || o.unit.is_some_and(|u| !w.out.units[u as usize].is(trait_::LAMBDA))
                });
                if !starts {
                    w.step(Tag::Open, 7 + n.role as u64, 0, 0);
                    w.lambda(above == Some(Kind::Function));
                    block = true;
                }
            } else if named_function || matches!(n.kind, Kind::Class | Kind::Import) || in_class {
                w.step(Tag::Break, 0, 0, 0);
            } else if n.role == Role::Child && matches!(above, Some(Kind::Block | Kind::Module)) {
                let tag = if control(n.kind) {
                    Tag::Control
                } else if plain(tree, id) {
                    Tag::Plain
                } else {
                    Tag::Other
                };
                w.step(tag, 5, lines.of(n.start), lines.before(n.start, n.end));
            }
            let mut unit = None;
            if n.kind != Kind::Module {
                let local = n.sym != NONE
                    && matches!(n.kind, Kind::Name | Kind::Param | Kind::Function | Kind::Class)
                    && functions.iter().any(|(f, _)| bound.contains(&(*f, n.sym)));
                w.token(id, stack.last().map(|o| o.id), stack.len(), local);
            }
            let lambda = has_body && !named_function;
            if n.kind == Kind::Module || has_body && (named_function || statements(tree, id) >= 3) {
                let name = w.string(if n.kind == Kind::Module { "" } else { tree.text(n.sym) });
                let class = |o: &&Open| o.kind == Kind::Class && tree.node(o.id).op != Op::Namespace;
                let class = stack.iter().rev().find(class).map_or("", |o| tree.name(o.id));
                // `func (t *T) m()`, `T::m`: the class is in the name.
                let written = tree.text(n.sym).rsplit_once('.').map_or("", |(class, _)| class);
                let holder = w.string(if class.is_empty() && named_function { written } else { class });
                let index = w.out.units.len() as u32;
                let mut traits = file;
                if n.kind == Kind::Module {
                    traits |= trait_::MODULE;
                }
                if lambda {
                    traits |= trait_::LAMBDA;
                }
                if marked_test(tree, id) || stack.iter().any(|o| o.tests) {
                    traits |= trait_::TEST;
                }
                if n.kind == Kind::Function && n.is(flag::ASYNC) {
                    traits |= trait_::ASYNC;
                }
                if n.is(flag::CONSTRUCTOR) {
                    traits |= trait_::CONSTRUCTOR;
                }
                w.out.units.push(Unit {
                    name,
                    holder,
                    parent: units.last().copied().unwrap_or(0),
                    traits,
                    tokens: (w.out.tokens.len() as u32, 0),
                    steps: (w.out.steps.len() as u32, 0),
                    atom: w.out.atoms.len() as u32,
                    lines: (lines.of(n.start), lines.before(n.start, n.end)),
                    statements: 0,
                    exact: 0,
                    renamed: 0,
                    shape: 0,
                });
                units.push(index);
                unit = Some(index);
            }
            if n.kind == Kind::Function {
                functions.push((id, end));
            }
            let tests = n.kind == Kind::Class && matches!(tree.text(n.sym), "test" | "tests" | "Tests");
            stack.push(Open { id, end, kind: n.kind, unit, block, lambda: above == Some(Kind::Function), tests });
            id += 1;
        }
        w.out
    }

    pub fn text(&self, id: u32) -> &str {
        &self.strings[id as usize]
    }

    /// Text number of each token of `range`, `NONE` where it has none; `atom`
    /// is the position of the first one in `atoms`.
    pub fn atoms_of(&self, range: (u32, u32), atom: u32) -> Vec<u32> {
        let mut atom = atom as usize;
        self.tokens[range.0 as usize..range.1 as usize]
            .iter()
            .map(|t| {
                if self.words[*t as usize].what == What::Nothing {
                    return NONE;
                }
                atom += 1;
                self.atoms[atom - 1]
            })
            .collect()
    }

    /// The bag of runs of four named tokens, as a set: the second time a run
    /// appears it is another element.
    pub fn grams(&self, unit: &Unit) -> Vec<u32> {
        let named: Vec<u64> = self.tokens[unit.tokens.0 as usize..unit.tokens.1 as usize]
            .iter()
            .map(|t| u64::from(self.words[*t as usize].named))
            .collect();
        let mut out: Vec<u32> = named
            .windows(GRAM)
            .map(|w| {
                let h = w.iter().fold(17, |h, x| mix(h, *x));
                (h ^ (h >> 32)) as u32
            })
            .collect();
        out.sort_unstable();
        let mut again = 0u32;
        for i in 1..out.len() {
            let first = out[i - 1 - again as usize];
            if out[i] == first {
                again += 1;
                let h = mix(u64::from(first), u64::from(again));
                out[i] = (h ^ (h >> 32)) as u32;
            } else {
                again = 0;
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Tokens per element of a bag.
pub const GRAM: usize = 4;

// ---------------------------------------------------------------- codec

struct Out(Vec<u8>);

impl Out {
    fn n(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.0.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
}

struct In<'a>(&'a [u8]);

impl In<'_> {
    fn n(&mut self) -> Option<u64> {
        let (mut v, mut shift) = (0u64, 0);
        loop {
            let (b, rest) = self.0.split_first()?;
            self.0 = rest;
            v |= u64::from(b & 0x7f).checked_shl(shift)?;
            if b & 0x80 == 0 {
                return Some(v);
            }
            shift += 7;
        }
    }
    fn u(&mut self) -> Option<u32> {
        u32::try_from(self.n()?).ok()
    }
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn fixed4(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn fixed8(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    /// A length that the remaining bytes can hold.
    fn len(&mut self) -> Option<usize> {
        let n = self.n()? as usize;
        (n <= self.0.len()).then_some(n)
    }
}

const TAGS: [Tag; 6] = [Tag::Plain, Tag::Control, Tag::Other, Tag::Open, Tag::Close, Tag::Break];
/// From the number of `Open` and `Close` to that of those of a function.
const LAMBDAS: u64 = 3;
const WHATS: [What; 4] = [What::Nothing, What::Local, What::Name, What::Literal];

impl Record {
    /// Digests as they are, everything else as short integers.
    pub fn encode(&self) -> Vec<u8> {
        let mut o = Out(Vec::with_capacity(self.tokens.len() * 3 + 64));
        o.n(u64::from(self.lines));
        o.n(self.strings.len() as u64);
        for s in &self.strings {
            o.n(s.len() as u64);
            o.0.extend(s.as_bytes());
        }
        o.n(self.words.len() as u64);
        for w in &self.words {
            o.0.extend(w.named.to_le_bytes());
            o.0.extend(w.shape.to_le_bytes());
            o.0.push(w.flow << 2 | w.what as u8);
        }
        for list in [&self.tokens, &self.atoms] {
            o.n(list.len() as u64);
            list.iter().for_each(|v| o.n(u64::from(*v)));
        }
        o.n(self.types.len() as u64);
        let mut last = 0;
        for (t, s) in &self.types {
            o.n(u64::from(t - last));
            o.n(u64::from(*s));
            last = *t;
        }
        // Symbols repeat within a file: a table and short indexes.
        let mut table: HashMap<u32, u64> = HashMap::new();
        let mut order = Vec::new();
        for s in &self.steps {
            table.entry(s.sym).or_insert_with(|| {
                order.push(s.sym);
                order.len() as u64 - 1
            });
        }
        o.n(order.len() as u64);
        order.iter().for_each(|s| o.0.extend(s.to_le_bytes()));
        o.n(self.steps.len() as u64);
        let (mut token, mut line) = (0, 0u32);
        for s in &self.steps {
            // The two tags of a block have a second number each.
            o.n(table[&s.sym] << 3 | s.tag as u64 + if s.lambda { LAMBDAS } else { 0 });
            o.n(u64::from(s.token - token));
            token = s.token;
            if s.tag.statement() {
                // Lines grow, except between the parts of one statement.
                let delta = i64::from(s.line) - i64::from(line);
                o.n(((delta << 1) ^ (delta >> 63)) as u64);
                o.n(u64::from(s.end_line - s.line));
                line = s.line;
            }
        }
        o.n(self.units.len() as u64);
        for u in &self.units {
            for v in [u.name, u.holder, u.parent, u32::from(u.traits), u.tokens.0, u.tokens.1 - u.tokens.0,
                      u.steps.0, u.steps.1 - u.steps.0, u.atom, u.lines.0, u.lines.1 - u.lines.0,
                      u.statements] {
                o.n(u64::from(v));
            }
            for v in [u.exact, u.renamed, u.shape] {
                o.0.extend(v.to_le_bytes());
            }
        }
        o.0
    }

    /// `None` for anything `encode` did not write.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut i = In(bytes);
        let lines = i.u()?;
        let mut r = Record { lines, ..Record::default() };
        for _ in 0..i.len()? {
            let n = i.len()?;
            r.strings.push(String::from_utf8(i.take(n)?.to_vec()).ok()?);
        }
        for _ in 0..i.len()? {
            let (named, shape) = (i.fixed4()?, i.fixed4()?);
            let last = i.take(1)?[0];
            r.words.push(Word { named, shape, what: WHATS[usize::from(last & 3)], flow: last >> 2 });
        }
        for which in 0..2 {
            let n = i.len()?;
            let mut list = Vec::with_capacity(n);
            for _ in 0..n {
                list.push(i.u()?);
            }
            if which == 0 { r.tokens = list } else { r.atoms = list }
        }
        let mut last = 0u32;
        for _ in 0..i.len()? {
            last = last.checked_add(i.u()?)?;
            r.types.push((last, i.u()?));
        }
        let mut table = Vec::new();
        for _ in 0..i.len()? {
            table.push(i.fixed4()?);
        }
        let (mut token, mut line) = (0u32, 0i64);
        // Tokens with a text, up to a token.
        let (mut texts, mut seen) = (0u32, 0u32);
        for _ in 0..i.len()? {
            let code = i.n()?;
            let lambda = code & 7 >= TAGS.len() as u64;
            let tag = *TAGS.get(((code & 7) - if lambda { LAMBDAS } else { 0 }) as usize)?;
            token = token.checked_add(i.u()?)?;
            for t in seen..token {
                let word = r.words.get(*r.tokens.get(t as usize)? as usize)?;
                texts += u32::from(word.what != What::Nothing);
            }
            seen = token;
            let mut s = Step { sym: *table.get((code >> 3) as usize)?, token, atom: texts, line: 0, end_line: 0, tag, lambda };
            if tag.statement() {
                let z = i.n()?;
                line += (z >> 1) as i64 ^ -((z & 1) as i64);
                s.line = u32::try_from(line).ok()?;
                s.end_line = s.line.checked_add(i.u()?)?;
            }
            r.steps.push(s);
        }
        for _ in 0..i.len()? {
            let mut v = [0u32; 12];
            for slot in &mut v {
                *slot = i.u()?;
            }
            r.units.push(Unit {
                name: v[0],
                holder: v[1],
                parent: v[2],
                traits: v[3] as u16,
                tokens: (v[4], v[4].checked_add(v[5])?),
                steps: (v[6], v[6].checked_add(v[7])?),
                atom: v[8],
                lines: (v[9], v[9].checked_add(v[10])?),
                statements: v[11],
                exact: i.fixed8()?,
                renamed: i.fixed8()?,
                shape: i.fixed8()?,
            });
        }
        i.0.is_empty().then_some(r)
    }
}
