//! Reading a file the grammar cannot: what the preprocessor would remove or
//! expand is blanked, closed with a `;`, or covered by one identifier.
//!
//! Every edit keeps the length of the text, so the nodes of the repaired
//! text are the nodes of the source. The walk reads names from the source:
//! a covered identifier (`TTTT`) shows what it covers.
use crate::branches::{self, shouts, Truth};
use crate::tokens::{Inside, Is, Page, NOT_FOUND};
use sci_uast::ts;
use std::ops::Range;

const ROUNDS: usize = 16;

pub fn grammar(cpp: bool) -> ts::Language {
    if cpp {
        tree_sitter_cpp::LANGUAGE.into()
    } else {
        tree_sitter_c::LANGUAGE.into()
    }
}

/// The tree of a small piece of code, with the sure repairs only.
pub fn piece(source: &str, cpp: bool) -> Option<ts::Tree> {
    let (cost, tree) = attempt(source.as_bytes(), cpp, 0)?;
    (cost == 0).then_some(tree)
}

/// The best tree of `source`, by the bytes its errors span.
pub fn parse(source: &str, cpp: bool) -> Option<ts::Tree> {
    let mut text = source.as_bytes().to_vec();
    if text.starts_with(b"\xef\xbb\xbf") {
        text[..3].fill(b' ');
    }
    // A directive on the last line needs its new line.
    if text.last() != Some(&b'\n') {
        text.push(b'\n');
    }
    let (cost, tree) = attempt(&text, cpp, 2)?;
    // The C++ grammar reads some C that the C grammar does not.
    let other = if cost == 0 || cpp {
        None
    } else {
        attempt(&text, true, 2)
    };
    Some(
        other
            .filter(|(better, _)| *better < cost)
            .map_or(tree, |(_, tree)| tree),
    )
}

fn attempt(text: &[u8], cpp: bool, most: usize) -> Option<(usize, ts::Tree)> {
    let mut parser = ts::Parser::new();
    parser.set_language(&grammar(cpp)).ok()?;
    let mut text = text.to_vec();
    let mut truth = Truth::new(cpp);
    silent(&mut text, cpp);
    let tree = sci_uast::parse(&mut parser, &text)?;
    let mut bad = errors(&tree);
    let mut best = (cost(&bad), tree);
    let mut bold = 0;
    for _ in 0..ROUNDS {
        if bad.is_empty() {
            break;
        }
        while !Shop::new(&mut text, cpp, &bad, bold).work(&mut truth) {
            bold += 1;
            if bold > most {
                return Some(best);
            }
        }
        let Some(tree) = sci_uast::parse(&mut parser, &text) else { break };
        bad = errors(&tree);
        if cost(&bad) < best.0 {
            best = (cost(&bad), tree);
        }
    }
    Some(best)
}

/// What reads as something else without an error: `class API Name {` as a
/// function, `UNUSED(x)` and the call on the next line as a prototype,
/// `int f(void) NORETURN;` as a variable.
fn silent(text: &mut [u8], cpp: bool) {
    let page = Page::new(text, cpp);
    let word = |i: usize| page.is(i, Is::Word) && !OTHERS.contains(&page.of(text, i));
    let mut drop = Vec::new();
    let mut close = Vec::new();
    for i in 0..page.tokens.len() {
        let mate = page.mate.get(i + 1).copied().unwrap_or(NOT_FOUND);
        if page.inside[i] == Inside::Code
            && page.head[i] == i
            && page.of(text, i + 1) == b"("
            && mate != NOT_FOUND
            && page.is(mate + 1, Is::Word)
            && page.is(i, Is::Word)
            && shouts(page.of(text, i))
        {
            let gap = page.tokens[mate].end..page.tokens[mate + 1].start;
            if text[gap.clone()].contains(&b'\n') && text[gap.start].is_ascii_whitespace() {
                close.push(gap.start);
            }
        }
        // `int f(void) NORETURN;`
        let named =
            i > 0 && word(i) && (word(i - 1) || page.of(text, i - 1) == b"*") && page.head[i] != i;
        if named
            && page.of(text, i + 1) == b"("
            && mate != NOT_FOUND
            && page.is(mate + 1, Is::Word)
            && shouts(page.of(text, mate + 1))
            && matches!(page.of(text, mate + 2), b";" | b"{")
            && !matches!(page.inside[i], Inside::Paren | Inside::Values)
        {
            drop.push(page.tokens[mate + 1].start..page.tokens[mate + 1].end);
        }
        if !TAGS.contains(&page.of(text, i))
            || page.inside[i] == Inside::Paren
            || page.of(text, i + 1) == b"class"
        {
            continue;
        }
        let (mut from, mut to) = (i + 1, i + 1);
        if page.of(text, from) == b"[" || !word(from) {
            continue;
        }
        while word(from) {
            let mut end = from;
            if page.of(text, from + 1) == b"(" && page.mate[from + 1] != NOT_FOUND {
                end = page.mate[from + 1];
            }
            if !word(end + 1) {
                break;
            }
            to = end + 1;
            from = to;
        }
        if to > i + 1 && matches!(page.of(text, to + 1), b"{" | b":" | b"final") {
            drop.push(page.tokens[i + 1].start..page.tokens[to].start);
        }
    }
    for at in close {
        text[at] = b';';
    }
    for range in drop {
        for byte in &mut text[range] {
            if !byte.is_ascii_whitespace() {
                *byte = b' ';
            }
        }
    }
}

fn cost(bad: &[Range<usize>]) -> usize {
    bad.iter().map(|r| r.len() + 4).sum()
}

/// The topmost `ERROR` and `MISSING` nodes.
pub fn errors(tree: &ts::Tree) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        let bad = node.is_error() || node.is_missing();
        if bad {
            out.push(node.start_byte()..node.end_byte());
        }
        if !bad && node.has_error() && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return out;
            }
        }
    }
}

/// The bracket that closes the `(` at `i`.
fn mate_of(shop: &Shop<'_>, i: usize) -> usize {
    if shop.of(i) == b"(" {
        shop.page.mate[i]
    } else {
        NOT_FOUND
    }
}

const TYPES: [&[u8]; 44] = [
    b"void",
    b"bool",
    b"char",
    b"short",
    b"int",
    b"long",
    b"float",
    b"double",
    b"signed",
    b"unsigned",
    b"_Bool",
    b"_Complex",
    b"size_t",
    b"ssize_t",
    b"ptrdiff_t",
    b"intptr_t",
    b"uintptr_t",
    b"charptr_t",
    b"nullptr_t",
    b"max_align_t",
    b"int8_t",
    b"int16_t",
    b"int32_t",
    b"int64_t",
    b"uint8_t",
    b"uint16_t",
    b"uint32_t",
    b"uint64_t",
    b"char8_t",
    b"char16_t",
    b"char32_t",
    b"char64_t",
    b"wchar_t",
    b"auto",
    b"decltype",
    b"__int8",
    b"__int16",
    b"__int32",
    b"__int64",
    b"__int128",
    b"__signed__",
    b"__signed",
    b"u_int",
    b"u_char",
];

const NEUTRAL: [&[u8]; 22] = [
    b"const",
    b"volatile",
    b"static",
    b"extern",
    b"inline",
    b"register",
    b"restrict",
    b"typedef",
    b"constexpr",
    b"mutable",
    b"virtual",
    b"explicit",
    b"friend",
    b"typename",
    b"thread_local",
    b"_Thread_local",
    b"__inline",
    b"__inline__",
    b"__forceinline",
    b"_Atomic",
    b"consteval",
    b"constinit",
];

const TAGS: [&[u8]; 4] = [b"struct", b"union", b"enum", b"class"];

const OTHERS: [&[u8]; 62] = [
    b"return",
    b"if",
    b"else",
    b"for",
    b"while",
    b"do",
    b"switch",
    b"case",
    b"default",
    b"break",
    b"continue",
    b"goto",
    b"sizeof",
    b"typeof",
    b"alignof",
    b"offsetof",
    b"template",
    b"namespace",
    b"using",
    b"new",
    b"delete",
    b"throw",
    b"try",
    b"catch",
    b"public",
    b"private",
    b"protected",
    b"operator",
    b"noexcept",
    b"override",
    b"final",
    b"requires",
    b"concept",
    b"this",
    b"nullptr",
    b"true",
    b"false",
    b"NULL",
    b"TRUE",
    b"FALSE",
    b"and",
    b"or",
    b"not",
    b"xor",
    b"bitand",
    b"bitor",
    b"asm",
    b"__asm__",
    b"__asm",
    b"co_return",
    b"co_await",
    b"co_yield",
    b"static_assert",
    b"_Static_assert",
    b"_Generic",
    b"__typeof__",
    b"__alignof__",
    b"alignas",
    b"__try",
    b"__except",
    b"__finally",
    b"__leave",
];

/// Attributes of compilers: they never carry a name of the program.
const NOISE: [&[u8]; 30] = [
    b"__extension__",
    b"__restrict",
    b"__restrict__",
    b"_Nonnull",
    b"_Nullable",
    b"_Null_unspecified",
    b"__nonnull",
    b"__nullable",
    b"__cdecl",
    b"__stdcall",
    b"__fastcall",
    b"__thiscall",
    b"__vectorcall",
    b"__clrcall",
    b"__ptr64",
    b"__ptr32",
    b"__unaligned",
    b"__w64",
    b"_Noreturn",
    b"__user",
    b"__iomem",
    b"__percpu",
    b"__rcu",
    b"__kernel",
    b"__force",
    b"__volatile__",
    b"__volatile",
    b"__const",
    b"__const__",
    b"__nonstring",
];

pub fn is_type_word(word: &[u8]) -> bool {
    TYPES.contains(&word)
}

/// Does `text` name a type, and nothing but a type?
pub fn is_type(text: &[u8]) -> bool {
    let page = Page::new(text, true);
    typed(&page, text, 0..page.tokens.len())
}

fn typed(page: &Page, text: &[u8], range: Range<usize>) -> bool {
    let (mut certain, mut names, mut starred, mut k) = (false, 0, false, range.start);
    while k < range.end {
        let word = page.of(text, k);
        match word {
            b"*" | b"&" | b"&&" if names > 0 || certain => {
                starred = true;
                k += 1;
                continue;
            }
            b"::" => {
                names = 0;
            }
            b"<" => match page.angle(text, k) {
                Some(end) if names == 1 && end < range.end => k = end,
                _ => return false,
            },
            b"const" | b"volatile" => certain |= names > 0 || k + 1 < range.end,
            _ if starred => return false,
            _ if TAGS.contains(&word) && names == 0 => certain = true,
            _ if TYPES.contains(&word) => {
                certain = true;
                names = 2;
            }
            _ if page.is(k, Is::Word) && names == 0 && !OTHERS.contains(&word) => names = 1,
            _ => return false,
        }
        k += 1;
    }
    names > 0 && (certain || starred)
}

/// One pass over a text whose tree has errors.
struct Shop<'t> {
    text: &'t mut Vec<u8>,
    cpp: bool,
    bad: &'t [Range<usize>],
    /// 0: only what the rules are sure of; then more.
    bold: usize,
    page: Page,
    /// Tokens of the statements an error touches.
    hot: Vec<bool>,
}

impl<'t> Shop<'t> {
    fn new(text: &'t mut Vec<u8>, cpp: bool, bad: &'t [Range<usize>], bold: usize) -> Self {
        let page = Page::new(text, cpp);
        let mut shop = Self {
            text,
            cpp,
            bad,
            bold,
            page,
            hot: Vec::new(),
        };
        shop.warm();
        shop
    }

    fn warm(&mut self) {
        let tokens = &self.page.tokens;
        self.hot = vec![false; tokens.len()];
        let edge = |i: &usize| matches!(self.page.of(self.text, *i), b";" | b"{" | b"}");
        let edges: Vec<usize> = (0..tokens.len()).filter(edge).collect();
        let mut last = 0..0;
        for range in self.bad {
            let mut from = tokens
                .partition_point(|t| t.end <= range.start)
                .saturating_sub(1);
            // `f(int a) { MACRO(a) }` reads as an initialised variable.
            if range.is_empty()
                && self.page.of(self.text, from) == b"}"
                && self.page.mate[from] != NOT_FOUND
            {
                from = self.page.head[self.page.mate[from]];
            }
            from = edges[..edges.partition_point(|e| *e <= from)].last().map_or(0, |e| *e);
            let to = tokens.partition_point(|t| t.start < range.end.max(range.start + 1));
            let to = edges.get(edges.partition_point(|e| *e < to)).map_or(tokens.len(), |e| e + 1);
            // Thousands of errors in one statement say the same thing.
            if last == (from..to) {
                continue;
            }
            last = from..to;
            self.hot[from..to].fill(true);
            // A class read as something else shows its errors further down.
            let around = self.page.around.get(from).copied().unwrap_or(NOT_FOUND);
            let mut brace = if self.page.of(self.text, from) == b"{" {
                from
            } else {
                around
            };
            while brace != NOT_FOUND {
                let mut head = self.page.head[brace];
                // The branches in front of an `else`.
                while head > 1
                    && self.page.of(self.text, head - 1) == b"else"
                    && self.page.mate[head - 2] != NOT_FOUND
                {
                    head = self.page.head[self.page.mate[head - 2]];
                }
                if self.hot[brace] && self.hot[head] {
                    break;
                }
                self.hot[head..=brace].fill(true);
                brace = self.page.around[brace];
            }
        }
    }

    fn rescan(&mut self) {
        self.page = Page::new(self.text, self.cpp);
        self.warm();
    }

    fn of(&self, i: usize) -> &[u8] {
        self.page.of(self.text, i)
    }

    fn blank(&mut self, range: Range<usize>) -> bool {
        let mut any = false;
        for byte in &mut self.text[range] {
            if !byte.is_ascii_whitespace() {
                *byte = b' ';
                any = true;
            }
        }
        any
    }

    fn cover(&mut self, range: Range<usize>) -> bool {
        let old = self.text[range.clone()].iter().all(|b| *b == b'T');
        self.text[range].fill(b'T');
        !old
    }

    /// Bytes of the tokens `from..=to`.
    fn span(&self, from: usize, to: usize) -> Range<usize> {
        self.page.tokens[from].start..self.page.tokens[to].end
    }

    /// Write `mark` in the white space after token `i`.
    fn close(&mut self, i: usize, mark: u8) -> bool {
        let at = self.page.tokens[i].end;
        let free = self
            .text
            .get(at)
            .is_some_and(|b| matches!(b, b' ' | b'\n' | b'\t' | b'\r'));
        if free {
            self.text[at] = mark;
        }
        free
    }

    fn work(mut self, truth: &mut Truth) -> bool {
        let mut any = false;
        let steps: [fn(&mut Self) -> bool; 8] = [
            Self::directives,
            Self::noise,
            Self::arguments,
            Self::calls,
            Self::words,
            Self::trailing,
            Self::small,
            Self::desperate,
        ];
        let ranges = branches::dead(&self.page, self.text, &self.hot);
        for range in ranges {
            any |= self.blank(range);
        }
        if any {
            self.rescan();
        }
        let ranges = branches::resolve(&self.page, self.text, truth, &self.hot, self.bold > 1);
        for range in ranges {
            any |= self.blank(range);
        }
        if any {
            self.rescan();
        }
        for step in steps {
            if step(&mut self) {
                any = true;
                self.rescan();
            }
        }
        any
    }

    /// Conditions and lines the grammar does not read, directives in lists.
    fn directives(&mut self) -> bool {
        let mut any = false;
        for i in 0..self.page.tokens.len() {
            if !self.page.is(i, Is::Directive) {
                continue;
            }
            let span = self.span(i, i);
            let line = self.text[span.clone()].to_vec();
            let word = branches::directive(&line).to_vec();
            let skip = line
                .iter()
                .position(u8::is_ascii_alphanumeric)
                .unwrap_or(line.len());
            let after = (skip + word.len()).min(line.len());
            let rest = Page::new(&line[after..], self.cpp).tokens;
            let part = |from: usize, to: usize| {
                span.start + after + rest[from].start..span.start + after + rest[to].end
            };
            let listed = matches!(
                self.page.inside[i],
                Inside::Paren | Inside::Square | Inside::Values | Inside::Enum
            );
            let free = |b: Option<&u8>| b.is_none_or(u8::is_ascii_whitespace);
            match word.as_slice() {
                b"else" | b"endif" if !rest.is_empty() => {
                    any |= self.blank(part(0, rest.len() - 1))
                }
                b"ifdef" | b"ifndef" | b"elifdef" | b"elifndef" if rest.len() > 1 => {
                    any |= self.blank(part(1, rest.len() - 1));
                }
                b"ifdef" | b"ifndef" if rest.first().is_some_and(|t| t.is != Is::Word) => {
                    any |= self.cover(part(0, 0));
                }
                b"if" | b"elif" if self.hot[i] && !rest.is_empty() => {
                    let odd = rest.iter().any(|t| {
                        t.is == Is::Text && line[after + t.start] == b'"'
                            || matches!(&line[after + t.start..after + t.end], b"::" | b"?" | b"##")
                    });
                    let include = line
                        .windows(11)
                        .any(|w| w == b"has_include" || w == b"has_embed(");
                    if odd || include || self.bold > 0 {
                        any |= self.cover(part(0, rest.len() - 1));
                    }
                }
                b"include" if listed => {
                    let fits = free(self.text.get(span.end));
                    any |= self.cover(span.clone());
                    if fits
                        && self.page.inside[i] != Inside::Paren
                        && span.end + 1 < self.text.len()
                    {
                        self.text[span.end] = b',';
                    }
                }
                b"include" if self.hot[i] && self.bold > 0 => {
                    let tail = rest.iter().position(|t| t.is == Is::Text);
                    if let Some(tail) = tail.filter(|t| t + 1 < rest.len()) {
                        any |= self.blank(part(tail + 1, rest.len() - 1));
                    }
                }
                _ if word.first().is_some_and(u8::is_ascii_digit) || word.is_empty() => {
                    any |= self.blank(span);
                }
                b"define"
                    if self.hot[i]
                        && (self.comments(span.clone()) | self.named_dots(&line, span.start)) =>
                {
                    any = true
                }
                b"define" | b"undef" | b"pragma" | b"error" | b"warning" | b"line" | b"include" => {
                    let next = self.of(i + 1);
                    let cuts = matches!(
                        next,
                        b"{" | b"," | b"=" | b"." | b"->" | b")" | b"?" | b"&&" | b"||" | b"else"
                    );
                    let last = self.page.before(i).map_or(b"" as &[u8], |p| self.of(p));
                    let held = matches!(
                        last,
                        b"," | b"=" | b"(" | b"&&" | b"||" | b"+" | b"<" | b"?"
                    );
                    if listed || cuts || held {
                        any |= self.blank(span);
                    }
                }
                _ => {}
            }
        }
        any
    }

    /// A comment inside a macro ends it, for the grammar.
    fn comments(&mut self, span: Range<usize>) -> bool {
        let line = self.text[span.clone()].to_vec();
        // The words in front keep the line from being a directive.
        let probe = [b"x", &line[1..]].concat();
        let mut from = 0;
        let mut any = false;
        for token in crate::tokens::scan(&probe) {
            any |= self.gap(span.start + from..span.start + token.start, span.end);
            from = token.end;
        }
        any | self.gap(span.start + from..span.end, span.end)
    }

    /// `#define F(args...)`
    fn named_dots(&mut self, line: &[u8], start: usize) -> bool {
        let end = line.iter().position(|b| *b == b')').unwrap_or(0);
        let Some(dots) = crate::tokens::find(&line[..end], 0, b"...") else {
            return false;
        };
        let word = line[..dots]
            .iter()
            .rposition(|b| !crate::tokens::wordy(*b))
            .map_or(0, |p| p + 1);
        self.blank(start + word..start + dots)
    }

    /// Blank the comments of `range`, inside the macro that ends at `end`.
    fn gap(&mut self, range: Range<usize>, end: usize) -> bool {
        let mut any = false;
        for at in range {
            let next = self.text.get(at + 1).filter(|_| at + 1 < end);
            // Every line but the last one goes on.
            let ends = next.is_some_and(|b| matches!(b, b'\n' | b'\r')) && self.text[at] != b'\n';
            let new = if ends { b'\\' } else { b' ' };
            if self.text[at] != new && (ends || !self.text[at].is_ascii_whitespace()) {
                self.text[at] = new;
                any = true;
            }
        }
        any
    }

    /// `__attribute__((…))`, `[[…]]`, `__declspec(…)` and words like them.
    fn noise(&mut self) -> bool {
        let mut any = false;
        for i in 0..self.page.tokens.len() {
            if !self.hot[i] || self.page.is(i, Is::Directive) {
                continue;
            }
            let mate = self.page.mate.get(i + 1).copied().unwrap_or(NOT_FOUND);
            let called = self.of(i + 1) == b"(" && mate != NOT_FOUND;
            let word = self.of(i);
            let doubled = word == b"["
                && self.of(i + 1) == b"["
                && mate != NOT_FOUND
                && self.page.mate[i] == mate + 1
                && self.page.tokens[i].end == self.page.tokens[i + 1].start;
            let end = match word {
                b"__ASM" | b"ASM" | b"__asm" | b"_asm"
                    if matches!(
                        self.of(i + 1),
                        b"volatile" | b"__volatile__" | b"__volatile"
                    ) =>
                {
                    let start = self.page.tokens[i].start;
                    self.text[start..start + 3].copy_from_slice(b"asm");
                    any |= self.blank(start + 3..self.page.tokens[i].end);
                    let next = self.page.tokens[i + 1];
                    any |= self.blank(next.start..next.end);
                    continue;
                }
                b"__volatile__" | b"__volatile" | b"volatile"
                    if i > 0 && self.of(i - 1).ends_with(b"asm") =>
                {
                    i
                }
                b"__attribute__" | b"__attribute" | b"__declspec" | b"_declspec" | b"alignas"
                | b"_Alignas" | b"__pragma" | b"_Pragma"
                    if called =>
                {
                    mate
                }
                _ if doubled => mate + 1,
                b"__asm" | b"_asm" if self.of(i + 1) == b"{" && mate != NOT_FOUND => mate,
                b"__asm" | b"_asm"
                    if self.page.is(i + 1, Is::Word)
                        && !matches!(self.of(i + 1), b"goto" | b"inline") =>
                {
                    let mut end = i + 1;
                    while end + 1 < self.hot.len() && !self.line_between(end, end + 1) {
                        end += 1;
                    }
                    end
                }
                b"typename"
                    if {
                        let mut end = i + 1;
                        while self.page.is(end, Is::Word) && self.of(end + 1) == b"::" {
                            end = self.page.angle(self.text, end).unwrap_or(end) + 2;
                        }
                        end > i + 1
                            && matches!(self.of(end + 1), b"(" | b"{")
                            && self.page.inside[i] != Inside::File
                            && self.page.inside[i] != Inside::Class
                    } =>
                {
                    i
                }
                b"typename"
                    if self.page.inside[i] == Inside::Code
                        && i > 0
                        && (self.page.is(i - 1, Is::Punct) || self.of(i - 1) == b"return")
                        && !self.starts(i) =>
                {
                    i
                }
                b"const" if i > 0 && self.of(i - 1) == b"new" => i,
                b"typename" if i > 0 && self.of(i - 1) == b"using" => i,
                b"::" if i > 0 && self.of(i - 1) == b"<" => i,
                b"slots" | b"Q_SLOTS" if i > 0 && self.of(i + 1) == b":" => i,
                b"emit" | b"Q_EMIT" if self.page.is(i + 1, Is::Word) => i,
                _ if self.of(i + 1) == b":"
                    && self.page.inside[i] == Inside::Class
                    && self.starts(i)
                    && word.len() > 5
                    && (shouts(word) || word == b"signals") =>
                {
                    let at = self.page.tokens[i];
                    any |= self.blank(at.start..at.end);
                    self.text[at.start..at.start + 6].copy_from_slice(b"public");
                    continue;
                }
                _ if NOISE.contains(&word) => i,
                _ => continue,
            };
            any |= self.blank(self.span(i, end));
        }
        any
    }

    /// Arguments that are types, operators or nothing.
    fn arguments(&mut self) -> bool {
        let mut any = false;
        for open in 1..self.page.tokens.len() {
            let close = self.page.mate[open];
            if self.of(open) != b"(" || close == NOT_FOUND || !self.hot[open] {
                continue;
            }
            let name = self.of(open - 1);
            if !self.page.is(open - 1, Is::Word) || (OTHERS.contains(&name) && name != b"offsetof")
            {
                continue;
            }
            let member = name == b"offsetof";
            let list = self.list(open, close);
            for (at, part) in list.iter().enumerate() {
                // Calls in calls in calls: each is read once for each around it.
                if !sci_uast::fuel::burn(part.len() as u64 / 64) {
                    return any;
                }
                if part.is_empty() {
                    // `F(, a)`, `F(a,)`.
                    if list.len() > 1 {
                        let comma = if at == 0 { part.end } else { part.start - 1 };
                        if self.of(comma) == b"," {
                            any |= self.blank(self.span(comma, comma));
                        }
                    }
                    continue;
                }
                let lone = part.len() == 1 && self.of(part.start) == b"void" && list.len() == 1;
                let marks = part.clone().all(|k| {
                    self.page.is(k, Is::Punct)
                        && !matches!(self.of(k), b"..." | b"(" | b")" | b"{" | b"}" | b"[" | b"]")
                });
                let numbers = part.clone().any(|k| {
                    k + 1 < part.end
                        && self.page.is(k, Is::Number)
                        && self.page.is(k + 1, Is::Number)
                });
                let words: [&[u8]; 10] = [
                    b"return",
                    b"if",
                    b"for",
                    b"while",
                    b"switch",
                    b"do",
                    b"break",
                    b"continue",
                    b"goto",
                    b"using",
                ];
                let statement = words.contains(&self.of(part.start))
                    || part
                        .clone()
                        .any(|k| self.of(k) == b";" && self.page.around[k] == open);
                let marks = marks || numbers || statement;
                let path = member && at == 1 && part.len() > 1;
                let declares = self.of(close + 1) == b"["; // `T (&)[N]`
                if !lone
                    && !declares
                    && (marks || path || typed(&self.page, self.text, part.clone()))
                {
                    any |= self.cover(self.span(part.start, part.end - 1));
                }
            }
        }
        any
    }

    /// Tokens between the commas of a list.
    fn list(&self, open: usize, close: usize) -> Vec<Range<usize>> {
        let (mut out, mut from, mut k) = (Vec::new(), open + 1, open + 1);
        while k < close {
            match self.of(k) {
                b"(" | b"[" | b"{" if self.page.mate[k] != NOT_FOUND => k = self.page.mate[k],
                b"<" if self.cpp => {
                    k = self
                        .page
                        .angle(self.text, k)
                        .filter(|e| *e < close)
                        .unwrap_or(k)
                }
                b"," => {
                    out.push(from..k);
                    from = k + 1;
                }
                _ => {}
            }
            k += 1;
        }
        out.push(from..close);
        out
    }

    fn line_between(&self, from: usize, to: usize) -> bool {
        match (self.page.tokens.get(from), self.page.tokens.get(to)) {
            (Some(a), Some(b)) => self.text[a.end..b.start].contains(&b'\n'),
            _ => true,
        }
    }

    /// `MACRO(…)` where the grammar wants a statement, a member or an element.
    fn calls(&mut self) -> bool {
        let mut any = false;
        // The token after a `;` just written starts a statement too.
        let mut fresh = NOT_FOUND;
        for i in 0..self.page.tokens.len() {
            let close = self.page.mate.get(i + 1).copied().unwrap_or(NOT_FOUND);
            let word = self.of(i);
            let first = self.page.head[i] == i || fresh == i;
            let alone = shouts(word) && self.of(i + 2) == b"(" && shouts(self.of(i + 1));
            if self.hot[i]
                && first
                && alone
                && self.line_between(i, i + 1)
                && self.starts(self.page.head[i])
            {
                any |= self.close(i, b';');
                fresh = i + 1;
                continue;
            }
            if !self.hot[i]
                || !first
                || !self.page.is(i, Is::Word)
                || self.of(i + 1) != b"("
                || close == NOT_FOUND
                || OTHERS.contains(&word)
                || TYPES.contains(&word)
                || NEUTRAL.contains(&word)
                || TAGS.contains(&word)
            {
                continue;
            }
            let mut close = close;
            while self.of(close + 1) == b"(" && self.page.mate[close + 1] != NOT_FOUND {
                close = self.page.mate[close + 1];
            }
            let next = self.of(close + 1).to_vec();
            let next_is = self.page.tokens.get(close + 1).map(|t| t.is);
            if next_is == Some(Is::Word)
                && !self.line_between(close, close + 1)
                && self.loud(close + 1) > 0
                && !shouts(word)
            {
                continue; // `Name(Name&&) NOEXCEPT = default;`
            }
            let starts = matches!(next_is, None | Some(Is::Word | Is::Directive))
                || matches!(next.as_slice(), b"}" | b"~");
            match self.page.inside[i] {
                Inside::Enum | Inside::Values => {
                    let whole = self.page.inside[i] == Inside::Enum;
                    if whole && matches!(next.as_slice(), b"," | b"}" | b"=")
                        || starts
                        || next == b"{"
                    {
                        if whole {
                            any |= self.cover(self.span(i, close));
                        }
                        if starts && next != b"}" {
                            any |= self.close(close, b',');
                        }
                    }
                }
                Inside::Paren | Inside::Square => {}
                Inside::Class if next == b";" && shouts(word) => any |= self.plain(i, close),
                inside => {
                    if inside == Inside::Code && (starts || next == b"{") {
                        // `foreach (int x, xs)`
                        for part in self.list(i + 1, self.page.mate[i + 1]) {
                            let pair = |k: usize| self.runs(k) && self.runs(k + 1);
                            let dots = part.len() == 1 && self.of(part.start) == b"...";
                            if dots || part.clone().any(|k| k + 1 < part.end && pair(k)) {
                                any |= self.cover(self.span(part.start, part.end - 1));
                            }
                        }
                    }
                    if next == b"{" {
                        if inside == Inside::Code && self.tests(i, close + 1) {
                            // `IF_CONSTEXPR(a) { … } else { … }`
                            let token = self.page.tokens[i];
                            self.text[token.start..token.start + 2].copy_from_slice(b"if");
                            any |= self.blank(token.start + 2..token.end);
                        } else if inside == Inside::Code {
                            // `FOR_EACH(a, b) { … }`
                            any |= self.close(close, b';') || {
                                let end = self.page.tokens[close];
                                let covered = self.cover(self.span(i, close - 1));
                                self.text[end.start] = b';';
                                covered
                            };
                        } else {
                            any |= self.define(i, close);
                        }
                    } else if starts
                        && (self.line_between(close, close + 1)
                            || !matches!(
                                next.as_slice(),
                                b"const" | b"noexcept" | b"override" | b"try"
                            ))
                    {
                        // `f(a, b) int a; { … }` declares its parameters.
                        if inside == Inside::File && self.old_style(i + 1, close) {
                            if !self.cpp {
                                any |= self.split(i);
                            }
                            continue;
                        }
                        if inside == Inside::Class {
                            // Only parameters may stand there.
                            any |= self.plain(i, close);
                        }
                        any |= self.close(close, b';');
                        fresh = close + 1;
                    }
                }
            }
        }
        any
    }

    /// Does the macro `name` stand for an `if` before the block at `brace`?
    fn tests(&self, name: usize, brace: usize) -> bool {
        let word = self.of(name);
        let end = self.page.mate[brace];
        shouts(word)
            && (word.split(|b| *b == b'_').any(|w| w == b"IF")
                || end != NOT_FOUND && self.of(end + 1) == b"else")
    }

    /// `f(a, b)` followed by declarations and a body.
    fn old_style(&self, open: usize, close: usize) -> bool {
        let names = self.list(open, close);
        if !names.iter().all(|n| n.len() <= 1) || !self.page.is(close + 1, Is::Word) {
            return false;
        }
        let mut k = close + 1;
        while k < self.page.tokens.len() && k < close + 200 {
            match self.of(k) {
                b"{" => return self.of(k - 1) == b";",
                b"(" if self.page.mate[k] != NOT_FOUND => k = self.page.mate[k],
                b"}" | b"=" => return false,
                _ => {}
            }
            k += 1;
        }
        false
    }

    /// `TEST(Suite, "name") { … }`
    fn define(&mut self, name: usize, close: usize) -> bool {
        // The C grammar wants a return type: `TEST` becomes `T ST`.
        self.plain(name, close) | (!self.cpp && self.split(name))
    }

    /// Cover the arguments that do not read as parameters.
    fn plain(&mut self, name: usize, close: usize) -> bool {
        let mut any = false;
        let close = self.page.mate[name + 1].min(close);
        for part in self.list(name + 1, close) {
            let last = part.end.max(part.start + 1) - 1;
            let plain = part.len() < 2
                && part
                    .clone()
                    .all(|k| self.page.is(k, Is::Word) || self.of(k) == b"...")
                || typed(&self.page, self.text, part.clone())
                || self.page.is(last, Is::Word) && typed(&self.page, self.text, part.start..last)
                || part.len() == 2 && part.clone().all(|k| self.runs(k));
            if !plain {
                any |= self.cover(self.span(part.start, part.end - 1));
            }
        }
        any
    }

    fn split(&mut self, name: usize) -> bool {
        let token = self.page.tokens[name];
        let fits = token.end - token.start > 2;
        if fits {
            self.text[token.start + 1] = b' ';
        }
        fits
    }

    /// Runs of words: a declaration needs one type and one name, the rest are
    /// macros that stand for attributes.
    fn words(&mut self) -> bool {
        let mut any = false;
        let mut i = 0;
        while i < self.page.tokens.len() {
            if !self.hot[i] || !self.runs(i) {
                i += 1;
                continue;
            }
            i = self.run(i, &mut any).max(i + 1);
        }
        any
    }

    fn runs(&self, i: usize) -> bool {
        self.page.is(i, Is::Word) && !OTHERS.contains(&self.of(i))
    }

    fn run(&mut self, start: usize, any: &mut bool) -> usize {
        let before = self.page.before(start).filter(|_| start > 0);
        let last = before.map_or(b"" as &[u8], |b| self.of(b)).to_vec();
        if matches!(last.as_slice(), b"." | b"->" | b"::" | b")" | b"operator")
            && !self.starts(start)
        {
            // After a `)`: see `trailing`.
            let mut k = start;
            while self.runs(k) {
                k += 1;
            }
            return k;
        }
        let starred = matches!(last.as_slice(), b"*" | b"&" | b"&&") && !self.starts(start);
        // Each piece: its tokens, and whether it can only be a type.
        let mut names: Vec<(usize, usize)> = Vec::new();
        let mut macros: Vec<(usize, usize)> = Vec::new();
        let (mut builtin, mut tag, mut k) = (None, None, start);
        while self.runs(k) {
            let word = self.of(k);
            if TAGS.contains(&word) {
                tag = Some(k);
                if self.runs(k + 1) && self.of(k + 2) != b"(" {
                    names.push((k + 1, k + 1));
                    k += 1;
                    if let Some(end) = self.page.angle(self.text, k + 1).filter(|_| self.cpp) {
                        k = end;
                    }
                }
            } else if TYPES.contains(&word) {
                builtin = Some(k);
                if word == b"decltype"
                    && self.of(k + 1) == b"("
                    && self.page.mate[k + 1] != NOT_FOUND
                {
                    k = self.page.mate[k + 1];
                }
            } else if !NEUTRAL.contains(&word) {
                let mate = self.page.mate.get(k + 1).copied().unwrap_or(NOT_FOUND);
                if self.of(k + 1) == b"(" && mate != NOT_FOUND {
                    let more = self.page.is(mate + 1, Is::Word)
                        && !OTHERS.contains(&self.of(mate + 1))
                        && !matches!(self.of(mate + 1), b"const" | b"volatile");
                    let near = !self.line_between(mate, mate + 1) && self.loud(mate + 1) == 0;
                    let more = more && (self.loud(k) > 0 || near);
                    let more = more || (shouts(word) && matches!(self.of(mate + 1), b"*" | b"::"));
                    if !more {
                        names.push((k, k));
                        k += 1;
                        break;
                    }
                    macros.push((k, mate));
                    k = mate;
                } else {
                    let from = k;
                    loop {
                        if self.cpp {
                            if let Some(end) = self.page.angle(self.text, k + 1) {
                                k = end;
                            }
                        }
                        if self.of(k + 1) == b"::"
                            && self.page.is(k + 2, Is::Word)
                            && self.of(k + 2) != b"operator"
                        {
                            k += 2;
                        } else {
                            break;
                        }
                    }
                    names.push((from, k));
                }
            }
            k += 1;
        }
        let next = self.of(k).to_vec();
        if k == start || names.is_empty() && macros.is_empty() {
            return k;
        }
        if macros.is_empty()
            && builtin.is_none()
            && tag.is_none()
            && (self.lone(start, k, &names) || self.joined(&last, &names, &next))
        {
            *any = true;
            return k;
        }
        let only =
            names.len() == 1 && names[0].0 == start && start + 1 == k && shouts(self.of(start));
        if only
            && matches!(
                next.as_slice(),
                b"operator" | b"template" | b"namespace" | b"using" | b"~"
            )
        {
            *any |= self.blank(self.span(start, start));
            return k;
        }
        let pointed = matches!(next.as_slice(), b"*" | b"&" | b"&&");
        let mut drop: Vec<(usize, usize)> = Vec::new();
        if let (Some(tag), true) = (
            tag,
            matches!(next.as_slice(), b"{" | b":" | b";" | b"final"),
        ) {
            // `class API Name : Base {`
            let tagged: Vec<_> = names.iter().copied().filter(|n| n.0 > tag).collect();
            drop.extend(names.iter().filter(|n| n.0 < tag));
            if tagged.len() > 1 && next != b";" {
                drop.extend(&tagged[..tagged.len() - 1]);
            }
            drop.extend(&macros);
        } else {
            // A tag and the name after it are the type.
            let owned = tag.map(|t| t + 1);
            type Pieces = Vec<(usize, usize)>;
            let (fixed, mut free): (Pieces, Pieces) =
                names.iter().copied().partition(|n| Some(n.0) == owned);
            let typed = builtin.is_some() || !fixed.is_empty();
            let anchor = builtin.into_iter().chain(owned).min();
            if typed {
                drop.extend(free.iter().filter(|n| Some(n.0) < anchor));
                free.retain(|n| Some(n.0) > anchor);
            }
            let more = self.page.mate.get(k).copied().unwrap_or(NOT_FOUND);
            let last = names.last().map_or(NOT_FOUND, |n| n.0);
            let builds = next == b"("
                && more != NOT_FOUND
                && !typed
                && !starred
                && (self.of(more + 1) == b":"
                    || (start..k).any(|w| self.of(w) == b"explicit")
                    || self.page.inside[start] == Inside::Class
                        && last != NOT_FOUND
                        && self.class_of(start) == self.of(last));
            // `T operator+`, `operator T`
            let converts = self.page.is(k + 1, Is::Word)
                && !matches!(self.of(k + 1), b"new" | b"delete" | b"co_await");
            let mut room = match (starred, typed) {
                _ if next == b"operator" => usize::from(!converts),
                _ if builds => 1,
                (true, _) => usize::from(!pointed),
                (_, true) => usize::from(!pointed),
                (_, false) => 2 - usize::from(pointed),
            };
            if !starred && !typed && free.len() == 1 && macros.len() == 1 && !pointed {
                // `LIST_HEAD(item) head;`: the macro is the type.
                let (from, to) = macros[0];
                if free[0].0 > to && next != b"(" && !self.line_between(to, free[0].0) {
                    *any |= self.cover(self.span(from, to));
                    macros.clear();
                    room = 1;
                }
            }
            if !starred && !typed && free.is_empty() && macros.len() == 1 && pointed {
                let (from, to) = macros[0];
                *any |= self.cover(self.span(from, to));
                macros.clear();
            }
            // The loudest go first, and the first of those as loud.
            let extra = free.len().saturating_sub(room);
            free.sort_by_cached_key(|n| std::cmp::Reverse(self.loud(n.0)));
            drop.extend(&free[..extra]);
            drop.extend(&macros);
        }
        for (from, to) in drop {
            // Alone on its line, it is a statement: `Q_OBJECT`.
            let alone = self.starts(from) && self.line_between(to, to + 1);
            *any |= alone && self.close(to, b';') || self.blank(self.span(from, to));
        }
        k
    }

    /// Macros alone on their lines: `BEGIN_DECLS`, `DISABLE_WARNINGS`.
    fn lone(&mut self, start: usize, k: usize, names: &[(usize, usize)]) -> bool {
        let next = self.of(k).to_vec();
        let plain = |n: &(usize, usize)| n.0 == n.1;
        // `NO_WARNINGS` then `extern "C" {`
        if self.starts(start)
            && shouts(self.of(start))
            && self.of(start + 1) == b"extern"
            && self.page.is(start + 2, Is::Text)
        {
            return self.close(start, b';');
        }
        if !self.starts(start) || names.len() != k - start || !names.iter().all(plain) {
            return false;
        }
        if next == b"{" && names.len() == 1 && self.page.inside[start] == Inside::Code {
            return self.close(start, b';');
        }
        let words: [&[u8]; 24] = [
            b"}",
            b"template",
            b"namespace",
            b"using",
            b"public",
            b"private",
            b"protected",
            b"~",
            b"if",
            b"for",
            b"while",
            b"return",
            b"switch",
            b"[",
            b"case",
            b"default",
            b"do",
            b"delete",
            b"throw",
            b"try",
            b"break",
            b"continue",
            b"goto",
            b"this",
        ];
        let ends = self.page.is(k, Is::Directive)
            || k >= self.page.tokens.len()
            || words.contains(&next.as_slice());
        let within = matches!(
            next.as_slice(),
            b"." | b"->" | b"++" | b"--" | b"+=" | b"-=" | b"|=" | b"&=" | b"*=" | b"<" | b"::"
        ) || next == b"(" && self.page.inside[start] == Inside::Code;
        // The last word starts the next statement.
        let count = if within { names.len() - 1 } else { names.len() };
        if !ends && !within || !(start..start + count).all(|n| shouts(self.of(n))) {
            return false;
        }
        let mut any = false;
        for i in start..start + count {
            any |= if self.line_between(i, i + 1) || i + 1 < start + count {
                self.close(i, b';')
            } else {
                !matches!(next.as_slice(), b"[" | b"{" | b"." | b"->")
                    && self.blank(self.span(i, i))
            };
        }
        any
    }

    /// `= PREFIX SUFFIX`: strings side by side.
    fn joined(&mut self, before: &[u8], names: &[(usize, usize)], next: &[u8]) -> bool {
        let value = matches!(before, b"=" | b"return" | b"+" | b"<<" | b"?" | b":")
            || matches!(before, b"(" | b",") && matches!(next, b")" | b",");
        let value =
            value && names.len() > 1 && names.iter().all(|n| n.0 == n.1 && shouts(self.of(n.0)));
        value
            && names[1..]
                .iter()
                .fold(false, |any, n| self.quote(self.span(n.0, n.0)) | any)
    }

    /// The name of the class around a token.
    fn class_of(&self, i: usize) -> &[u8] {
        let brace = self.page.around[i];
        if brace == NOT_FOUND {
            return b"";
        }
        let end = (self.page.head[brace]..brace).find(|k| matches!(self.of(*k), b":" | b"final"));
        let end = end.unwrap_or(brace);
        if end == 0 {
            b""
        } else {
            self.of(end - 1)
        }
    }

    fn starts(&self, i: usize) -> bool {
        self.page.head.get(i) == Some(&i)
            && !matches!(
                self.page.inside[i],
                Inside::Paren | Inside::Square | Inside::Values | Inside::Enum
            )
    }

    /// How much a word looks like an attribute macro.
    fn loud(&self, i: usize) -> usize {
        let word = self.of(i);
        let upper = word.to_ascii_uppercase();
        let has = |part: &[u8]| upper.windows(part.len()).any(|w| w == part);
        let known: [&[u8]; 22] = [
            b"API",
            b"EXPORT",
            b"IMPORT",
            b"INLINE",
            b"EXTERN",
            b"UNUSED",
            b"DEPRECATED",
            b"NORETURN",
            b"ATTR",
            b"PACKED",
            b"ALIGN",
            b"PUBLIC",
            b"PRIVATE",
            b"VISIB",
            b"WARN",
            b"CALLBACK",
            b"FORCE",
            b"USED",
            b"STATIC",
            b"NONNULL",
            b"DECL",
            b"LOCAL",
        ];
        let loud = shouts(word) || word.starts_with(b"_");
        match (loud, known.iter().any(|k| has(k))) {
            (true, true) => 4,
            (true, false) if word.contains(&b'_') => 3,
            (true, false) => 2,
            (false, true) if word.contains(&b'_') => 1,
            _ => 0,
        }
    }

    /// `int f(void) NOEXCEPT;`, `char a[4] ALIGNED;`
    fn trailing(&mut self) -> bool {
        let mut any = false;
        for i in 1..self.page.tokens.len() {
            let outer = self.of(i - 1);
            if !self.hot[i]
                || !self.runs(i)
                || !matches!(
                    outer,
                    b")" | b"]" | b"}" | b"const" | b"noexcept" | b"override" | b"final"
                )
            {
                continue;
            }
            let inside = self.page.inside[i];
            if self.starts(i) || inside == Inside::Values {
                continue;
            }
            if outer == b"const" && (i < 2 || self.of(i - 2) != b")") {
                continue;
            }
            // `(long)rand()`, `if (a) b;`: not the end of a declarator.
            let open = self.page.mate[i - 1];
            if outer == b")" && (open == NOT_FOUND || open == 0 || !self.declares(open - 1)) {
                continue;
            }
            let (mut k, mut quiet) = (i, 0);
            let mut drop = Vec::new();
            while self.page.is(k, Is::Word) {
                let word = self.of(k);
                let mate = self.page.mate.get(k + 1).copied().unwrap_or(NOT_FOUND);
                let called = self.of(k + 1) == b"(" && mate != NOT_FOUND;
                if TYPES.contains(&word)
                    || TAGS.contains(&word)
                    || NEUTRAL.contains(&word) && word != b"const"
                {
                    quiet += 1;
                }
                let end = if called { mate } else { k };
                if !OTHERS.contains(&word) && word != b"const" {
                    quiet += usize::from(self.loud(k) == 0 && !called);
                    drop.push((k, end));
                }
                k = end + 1;
            }
            let ends = matches!(
                self.of(k),
                b";" | b"{" | b"," | b"=" | b":" | b")" | b"->" | b""
            );
            // One quiet word can be an attribute; more declare a parameter.
            let sure = quiet == 0 || quiet == 1 && drop.len() == 1 && inside != Inside::Code;
            let sure = sure && (inside != Inside::Code || drop.iter().all(|d| self.loud(d.0) > 1));
            let sure = sure || self.of(i - 1) == b"}" && drop.len() > 1;
            if self.of(i - 1) == b"}" {
                // `} name PACKED;`
                let quiet = (0..drop.len()).min_by_key(|d| self.loud(drop[*d].0));
                if let Some(name) = quiet {
                    drop.remove(name);
                }
            }
            if ends && sure && (self.of(i - 1) != b"}" || matches!(self.of(k), b";" | b"=")) {
                for (from, to) in drop {
                    any |= self.blank(self.span(from, to));
                }
            }
        }
        any
    }

    /// Can the token before a `(` be a declared name?
    fn declares(&self, i: usize) -> bool {
        match self.page.tokens[i].is {
            Is::Word => !OTHERS.contains(&self.of(i)) || self.of(i) == b"noexcept",
            Is::Punct => {
                matches!(self.of(i), b")" | b"]" | b">")
                    || (i.saturating_sub(6)..i).any(|k| self.of(k) == b"operator")
            }
            _ => false,
        }
    }

    /// Small extensions, one token at a time.
    fn small(&mut self) -> bool {
        let mut any = false;
        for i in 0..self.page.tokens.len() {
            if !self.hot[i] {
                continue;
            }
            let mate = self.page.mate[i];
            match self.of(i) {
                // `f __P((int a))` → `f (int a)`
                b"(" if i > 1
                    && self.of(i + 1) == b"("
                    && mate != NOT_FOUND
                    && self.page.mate[i + 1] + 1 == mate
                    && self.page.is(i - 1, Is::Word)
                    && self.page.is(i - 2, Is::Word)
                    && shouts(self.of(i - 1).strip_prefix(b"__").unwrap_or(self.of(i - 1))) =>
                {
                    any |= self.blank(self.span(i - 1, i));
                    any |= self.blank(self.span(mate, mate));
                }
                // `template class T<int>;`
                b"template"
                    if self.of(i + 1) != b"<"
                        && self.page.is(i + 1, Is::Word)
                        && self.starts(self.page.head[i]) =>
                {
                    any |= self.blank(self.span(i, i));
                }
                // `using T DEPRECATED("…") = U;`
                b"using" if self.runs(i + 1) && self.runs(i + 2) => {
                    let end =
                        (i..self.page.tokens.len()).find(|k| matches!(self.of(*k), b"=" | b";"));
                    if let Some(end) = end.filter(|e| self.of(*e) == b"=") {
                        any |= self.blank(self.span(i + 2, end - 1));
                    }
                }
                // `x.operator==(y)`, `operator++();`
                b"operator"
                    if i > 0
                        && self.page.inside[i] != Inside::Class
                        && self.page.inside[i] != Inside::File =>
                {
                    let used = matches!(
                        self.of(i - 1),
                        b"." | b"->"
                            | b";"
                            | b"{"
                            | b"}"
                            | b"("
                            | b"&"
                            | b"!"
                            | b"="
                            | b"return"
                            | b","
                    );
                    let mut end = i + 1;
                    if self.of(end) == b"(" || self.of(end) == b"[" {
                        end += 1;
                    } else {
                        while end < i + 4 && self.of(end + 1) != b"(" {
                            end += 1;
                        }
                    }
                    if used && self.of(end + 1) == b"(" {
                        any |= self.cover(self.span(i, end));
                    }
                }
                // `enum : int { … }`: the base takes the place of the name.
                b"enum" if self.of(i + 1) == b":" => {
                    let end =
                        (i..self.page.tokens.len()).find(|k| matches!(self.of(*k), b"{" | b";"));
                    if let Some(end) = end {
                        any |= self.cover(self.span(i + 1, end - 1));
                    }
                }
                // `NAME META(…) = 1,`
                _ if self.page.inside[i] == Inside::Enum
                    && self.page.head[i] == i
                    && self.page.is(i, Is::Word)
                    && self.page.is(i + 1, Is::Word) =>
                {
                    let mut end = i + 1;
                    while end + 1 < self.hot.len()
                        && !matches!(self.of(end + 1), b"=" | b"," | b"}")
                        && !self.page.is(end + 1, Is::Directive)
                    {
                        end = if self.of(end + 1) == b"(" && self.page.mate[end + 1] != NOT_FOUND {
                            self.page.mate[end + 1]
                        } else {
                            end + 1
                        };
                    }
                    any |= self.blank(self.span(i + 1, end));
                }
                // `T f(T) = delete;` outside a class
                b"=" if self.of(i + 1) == b"delete" && self.page.inside[i] == Inside::File => {
                    any |= self.blank(self.span(i, i + 1));
                }
                // `template <class U, class T> struct Of<U T::*>`
                b"::"
                    if i > 1
                        && self.of(i + 1) == b"*"
                        && self.of(i + 2) == b")"
                        && self.of(i - 2) == b"(" =>
                {
                    any |= self.blank(self.span(i - 1, i));
                }
                b"::"
                    if i > 1
                        && self.of(i + 1) == b"*"
                        && matches!(self.of(i + 2), b">" | b",")
                        && self.runs(i - 2) =>
                {
                    any |= self.cover(self.span(i - 2, i + 1));
                }
                // `p->*field`
                b"->" if self.of(i + 1) == b"*" => any |= self.blank(self.span(i + 1, i + 1)),
                // `T Class::*field;`
                b"::" if i > 0 && self.of(i + 1) == b"*" => {
                    any |= self.blank(self.span(i - 1, i));
                }
                // `c ? a : throw b`, `CHECK(throw a)`
                b"throw"
                    if i > 0
                        && matches!(self.of(i - 1), b"(" | b"," | b"?" | b":")
                        && !self.starts(i) =>
                {
                    let mut end = i;
                    while end + 1 < self.hot.len()
                        && !matches!(self.of(end + 1), b"," | b")" | b";" | b":")
                    {
                        end = match self.of(end + 1) {
                            b"(" | b"{" | b"[" if self.page.mate[end + 1] != NOT_FOUND => {
                                self.page.mate[end + 1]
                            }
                            _ => end + 1,
                        };
                    }
                    any |= self.cover(self.span(i, end));
                }
                // `new T*[n]`
                b"new" => {
                    let from = if self.of(i + 1) == b"(" && mate_of(self, i + 1) != NOT_FOUND {
                        self.page.mate[i + 1] + 1
                    } else {
                        i + 1
                    };
                    let mut end = from;
                    while end < self.hot.len()
                        && (self.page.is(end, Is::Word) || self.of(end) == b"::")
                    {
                        end = self.page.angle(self.text, end + 1).unwrap_or(end) + 1;
                    }
                    if end > from && self.of(end) == b"*" {
                        while self.of(end + 1) == b"*" {
                            end += 1;
                        }
                        any |= self.cover(self.span(from, end));
                    }
                }
                // `decltype(a, b)`
                b"decltype" if mate_of(self, i + 1) != NOT_FOUND => {
                    let end = self.page.mate[i + 1];
                    if self.list(i + 1, end).len() > 1 {
                        any |= self.cover(self.span(i, end));
                    }
                }
                // `Is<a >= 0, T>`
                b"<" if self.cpp && i > 0 && self.page.is(i - 1, Is::Word) => {
                    let Some(end) = self.page.angle(self.text, i) else {
                        continue;
                    };
                    for part in self.list(i, end) {
                        if part
                            .clone()
                            .any(|k| matches!(self.of(k), b">=" | b"<=" | b"==" | b"!="))
                        {
                            any |= self.cover(self.span(part.start, part.end - 1));
                        }
                    }
                }
                // `template <class T, T* = nullptr>`
                b"*" if i > 1 && self.of(i + 1) == b"=" && self.page.inside[i] != Inside::Code => {
                    let (mut from, mut depth) = (i, 0usize);
                    while from > 0 {
                        match self.of(from - 1) {
                            b">" => depth += 1,
                            b"<" if depth > 0 => depth -= 1,
                            b"," | b"<" if depth == 0 => break,
                            b"(" | b";" | b"{" => break,
                            b")" if self.page.mate[from - 1] != NOT_FOUND => {
                                from = self.page.mate[from - 1] + 1
                            }
                            _ => {}
                        }
                        from -= 1;
                    }
                    any |= self.cover(self.span(from, i));
                }
                // `typedef T& (*F)(T&);`
                b"&" if i > 1
                    && self.of(i + 1) == b"("
                    && self.of(i + 2) == b"*"
                    && self.runs(i - 1) =>
                {
                    let mut from = i - 1;
                    while from > 1 && self.of(from - 1) == b"::" {
                        from -= 2;
                    }
                    any |= self.cover(self.span(from, i));
                }
                // `T (&)[N]`
                b"&" if i > 1
                    && self.of(i - 1) == b"("
                    && self.of(i + 1) == b")"
                    && self.of(i + 2) == b"["
                    && self.runs(i - 2) =>
                {
                    let end = self.page.mate[i + 2];
                    any |= end != NOT_FOUND && self.cover(self.span(i - 2, end));
                }
                // `f(T a = {})`
                b"{" if i > 0
                    && self.of(i - 1) == b"="
                    && self.page.inside[i] == Inside::Paren
                    && mate != NOT_FOUND =>
                {
                    any |= self.cover(self.span(i, mate));
                }
                // `&&label`
                b"&&" if i > 0 && matches!(self.of(i - 1), b"=" | b"," | b"{" | b"(" | b"-") => {
                    let at = self.page.tokens[i].start;
                    any |= self.blank(at..at + 1);
                }
                b"goto" if self.of(i + 1) == b"*" => {
                    let end = (i..self.page.tokens.len()).find(|k| self.of(*k) == b";");
                    if let Some(end) = end {
                        any |= self.cover(self.span(i + 1, end - 1));
                    }
                }
                // `case 1 ... 5:`
                b"case" => {
                    let mut k = i + 1;
                    while k < self.page.tokens.len() && !matches!(self.of(k), b":" | b";" | b"{") {
                        k += 1;
                    }
                    if (i + 1..k).any(|d| self.of(d) == b"...") {
                        any |= self.cover(self.span(i + 1, k - 1));
                    }
                }
                b"typeof" | b"__typeof__" | b"__typeof" | b"__decltype"
                    if self.of(i + 1) == b"(" && self.page.mate[i + 1] != NOT_FOUND =>
                {
                    any |= self.cover(self.span(i, self.page.mate[i + 1]));
                }
                b"##" => {
                    any |=
                        self.cover(self.span(i.saturating_sub(1), (i + 1).min(self.hot.len() - 1)))
                }
                _ if self.page.is(i, Is::Word) => any |= self.beside_text(i),
                _ => {}
            }
        }
        any
    }

    /// `"%" PRIu64`, `"a" NAME(x) "b"`: what stands between strings is text.
    fn beside_text(&mut self, i: usize) -> bool {
        let texts = |k: usize| self.page.is(k, Is::Text) && self.of(k).ends_with(b"\"");
        let mate = self.page.mate.get(i + 1).copied().unwrap_or(NOT_FOUND);
        let end = if self.of(i + 1) == b"(" && mate != NOT_FOUND {
            mate
        } else {
            i
        };
        let word = self.of(i);
        if OTHERS.contains(&word) || TYPES.contains(&word) || matches!(word, b"extern" | b"L") {
            return false;
        }
        let linkage = i > 1 && matches!(self.of(i - 2), b"extern" | b"operator");
        if linkage || !(i > 0 && texts(i - 1) || texts(end + 1)) {
            return false;
        }
        let span = self.span(i, end);
        if span.len() < 2 {
            return self.blank(span);
        }
        self.quote(span)
    }

    fn quote(&mut self, span: Range<usize>) -> bool {
        let quotes = [span.start, span.end - 1];
        self.cover(span);
        for at in quotes {
            self.text[at] = b'"';
        }
        true
    }

    /// Nothing else worked: cover the arguments an error touches, then close
    /// or drop the statement.
    fn desperate(&mut self) -> bool {
        let mut any = false;
        if self.bold == 0 {
            return false;
        }
        for range in self.bad {
            let at = self.page.tokens.partition_point(|t| t.end <= range.start);
            // The innermost call around the error.
            let mut open = at.min(self.hot.len());
            let mut found = None;
            for _ in 0..400 {
                if open == 0 {
                    break;
                }
                open -= 1;
                let mate = self.page.mate[open];
                match self.of(open) {
                    b")" | b"]" | b"}" if mate != NOT_FOUND => open = mate,
                    b"(" if mate != NOT_FOUND && mate >= at => {
                        found = Some((open, mate));
                        let called = open > 0
                            && self.page.is(open - 1, Is::Word)
                            && !OTHERS.contains(&self.of(open - 1));
                        if called {
                            break;
                        }
                    }
                    b"{" | b";" if self.bold < 2 => break,
                    _ => {}
                }
            }
            let Some((open, close)) = found else { continue };
            for part in self.list(open, close) {
                if part.is_empty() {
                    continue;
                }
                let span = self.span(part.start, part.end - 1);
                if span.end >= range.start && span.start <= range.end {
                    any |= self.cover(span);
                }
            }
        }
        any
    }
}
