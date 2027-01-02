//! The same code, byte for byte as long, written so that the grammar reads it.
//!
//! The grammar gives up on some code that Kotlin takes: `open(a)` where `open`
//! is a function, `{ val a = 1 }` as the body of a class, `$$"…"`, `a[b,]`, `[]`,
//! a line that starts with `in1`, `f<A> { … }`. Only the grammar sees what is written here:
//! each name is still taken from the file.

/// Words of the language that are names elsewhere.
const SOFT: [&str; 28] = [
    "open", "override", "internal", "external", "public", "private", "protected", "abstract", "final", "inline", "infix", "operator", "data", "inner",
    "value", "enum", "annotation", "actual", "expect", "lateinit", "vararg", "noinline", "crossinline", "const", "companion", "get", "set", "suspend",
];

/// More of them, that no declaration starts with.
const LATE: [&str; 5] = ["where", "by", "sealed", "tailrec", "dynamic"];

/// What follows them when they are names.
const AFTER: [&str; 28] = [
    ".", "?.", ")", "]", "}", ",", "=", "+=", "-=", "?", "?:", "!", "&&", "||", "==", "!=", ">", "<", ">=", "<=", "+", "-", "*", "/", "++", "--", "is", "in",
];

/// What shows that the word before it is a name.
const USES: [&str; 26] = [
    "(", ".", "?.", ",", ")", "=", "[", "?", "!", ":", "-", "+", "*", "/", "<", ">", "==", "!=", "++", "--", "&&", "||", "->", ">=", "<=", "::",
];

/// The words that may start a line without ending the one above.
const JOINS: [&str; 9] = ["instanceof", "constructor", "where", "else", "get", "set", "in", "by", "as"];

/// The words that start a declaration.
const DECLARES: [&str; 6] = ["class", "fun", "val", "var", "interface", "object"];

#[derive(Clone, Copy, PartialEq)]
enum What {
    Word,
    Sign,
    /// The end of a text.
    Text,
    /// The start or the end of `${…}`.
    Hole,
}

#[derive(Clone, Copy)]
struct Token {
    what: What,
    start: usize,
    end: usize,
}

enum Within {
    Braces,
    Hole,
    /// How many `$` start a hole, and whether it has three quotes.
    Text(usize, bool),
}

struct Reader<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    edits: Vec<(usize, u8)>,
}

fn part_of_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

impl<'a> Reader<'a> {
    fn text(&self, i: usize) -> &'a str {
        self.tokens.get(i).map_or("", |t| match t.what {
            What::Text => "\"",
            What::Hole => "$",
            _ => &self.source[t.start..t.end],
        })
    }

    fn is_word(&self, i: usize) -> bool {
        self.tokens.get(i).is_some_and(|t| t.what == What::Word)
    }

    /// Is it the first of its line?
    fn starts(&self, i: usize) -> bool {
        i == 0 || i >= self.tokens.len() || self.source.as_bytes()[self.tokens[i - 1].end..self.tokens[i].start].contains(&b'\n')
    }

    fn put(&mut self, what: What, start: usize, end: usize) {
        self.tokens.push(Token { what, start, end });
    }

    fn blank(&mut self, start: usize, end: usize, only: Option<u8>) {
        let bytes = self.source.as_bytes();
        self.edits.extend((start..end).filter(|i| only.map_or(bytes[*i] != b'\n', |b| bytes[*i] == b)).map(|i| (i, b' ')));
    }

    fn scan(&mut self) {
        let bytes = self.source.as_bytes();
        let at = |i: usize| bytes.get(i).copied().unwrap_or(0);
        let run = |from: usize, byte: u8| bytes[from.min(bytes.len())..].iter().take_while(|b| **b == byte).count();
        let mut within: Vec<Within> = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if let Some(Within::Text(dollars, raw)) = within.last() {
                let (dollars, raw) = (*dollars, *raw);
                match bytes[i] {
                    b'\\' if !raw => i += 2,
                    b'$' => {
                        let count = run(i, b'$');
                        let next = at(i + count);
                        let hole = count >= dollars && (next == b'{' || next == b'`' || part_of_word(next) && !next.is_ascii_digit());
                        if dollars > 1 {
                            self.edits.extend((i..i + count - usize::from(hole)).map(|i| (i, b'_')));
                        }
                        i += count;
                        if hole && next == b'{' {
                            within.push(Within::Hole);
                            self.put(What::Hole, i - 1, i + 1);
                            i += 1;
                        }
                    }
                    b'"' if raw && run(i, b'"') < 3 => i += 1,
                    b'"' | b'\n' if !raw || bytes[i] == b'"' => {
                        i += if raw { run(i, b'"') } else { 1 };
                        within.pop();
                        self.put(What::Text, i - 1, i);
                    }
                    _ => i += 1,
                }
                continue;
            }
            let from = i;
            match bytes[i] {
                b if b.is_ascii_whitespace() => i += 1,
                b'/' if at(i + 1) == b'/' => i += bytes[i..].iter().position(|b| *b == b'\n').unwrap_or(bytes.len() - i),
                b'/' if at(i + 1) == b'*' => {
                    let mut depth = 1;
                    i += 2;
                    while i < bytes.len() && depth > 0 {
                        match (bytes[i], at(i + 1)) {
                            (b'/', b'*') => (depth, i) = (depth + 1, i + 2),
                            (b'*', b'/') => (depth, i) = (depth - 1, i + 2),
                            _ => i += 1,
                        }
                    }
                }
                b'$' | b'"' => {
                    let count = run(i, b'$');
                    let quotes = run(i + count, b'"');
                    if count > 0 && quotes > 0 {
                        self.blank(i, i + count, None);
                    }
                    i += count;
                    if quotes > 0 {
                        let raw = quotes >= 3;
                        within.push(Within::Text(count.max(1), raw));
                        i += if raw { 3 } else { 1 };
                        self.put(What::Text, from, i);
                    }
                }
                b'\'' => {
                    i += 1;
                    while i < bytes.len() && !matches!(bytes[i], b'\'' | b'\n') {
                        i += if bytes[i] == b'\\' { 2 } else { 1 };
                    }
                    i = (i + 1).min(bytes.len());
                    self.put(What::Text, from, i);
                }
                b'`' => {
                    i += 1 + bytes[i + 1..].iter().position(|b| matches!(b, b'`' | b'\n')).map_or(bytes.len() - i - 1, |n| n + 1);
                    self.put(What::Word, from, i);
                }
                b if part_of_word(b) => {
                    i += bytes[i..].iter().take_while(|b| part_of_word(**b)).count();
                    self.put(What::Word, from, i);
                }
                b'}' if matches!(within.pop(), Some(Within::Hole)) => {
                    i += 1;
                    self.put(What::Hole, from, i);
                }
                b => {
                    if b == b'{' {
                        within.push(Within::Braces);
                    }
                    let two = self.source.get(i..i + 2).is_some_and(|two| two == "::" || USES.contains(&two));
                    i += if two { 2 } else { 1 };
                    self.put(What::Sign, from, i);
                }
            }
        }
    }

    /// The token after the `)` of the `(` that is `open`.
    fn after(&self, open: usize) -> usize {
        let mut depth = 0;
        for i in open..self.tokens.len() {
            match self.text(i) {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return i + 1;
            }
        }
        self.tokens.len()
    }

    /// Where the words and the annotations written before `i` start.
    fn before(&self, i: usize, words: bool) -> usize {
        let mut at = i;
        while at > 0 {
            let last = at - 1;
            let mut name = last;
            if self.text(last) == ")" {
                let mut depth = 0;
                while name > 0 {
                    depth += i32::from(self.text(name) == ")") - i32::from(self.text(name) == "(");
                    if depth == 0 {
                        break;
                    }
                    name -= 1;
                }
                name = name.saturating_sub(1);
            }
            // `@get:Rule`, `@kotlin.Suppress`
            while name > 2 && self.is_word(name) && self.is_word(name - 2) && matches!(self.text(name - 1), "." | ":") {
                name -= 2;
            }
            if name > 0 && self.is_word(name) && self.text(name - 1) == "@" {
                at = name - 1;
            } else if words && SOFT.contains(&self.text(last)) {
                at = last;
            } else {
                break;
            }
        }
        at
    }

    /// `@A private fun f() { … }` may be a call of `fun` on `private` for the
    /// grammar, and `@A @B class C { … }` one of `C` on `class`. `@[A B] class C`
    /// is only a class: the words are left out, and read in the file.
    fn apart(&mut self, i: usize) {
        let mut from = i;
        while from > 0 && (SOFT.contains(&self.text(from - 1)) || matches!(self.text(from - 1), "sealed" | "tailrec")) {
            from -= 1;
        }
        let marks = self.before(from, false);
        if marks == from || from == i && marks + 2 == from {
            return;
        }
        let bytes = self.source.as_bytes();
        let (first, last) = (self.tokens[marks].start, self.tokens[from - 1].end);
        let on: Vec<usize> = (marks..from).filter(|t| self.text(*t) == "@").map(|t| self.tokens[t].start).collect();
        // `@get:A`, which stays out of brackets.
        let placed = (marks..from).any(|t| self.text(t) == "@" && self.text(t + 2) == ":");
        let body = (self.text(i + 2), self.text(i + 4));
        let short = (from..i).any(|w| self.text(w) == "enum") && body.0 == "{" && body.1 != ",";
        let ends = bytes[..first].trim_ascii_end();
        let above = &bytes[marks.checked_sub(1).map_or(0, |t| self.tokens[t].end)..first];
        let comment = above.windows(2).any(|w| w == b"//");
        let room = first > 0 && bytes[first - 1].is_ascii_whitespace() && bytes[last].is_ascii_whitespace();
        // A line has to end between what is above and the bracket.
        let near = first - ends.len() == 1 && !ends.is_empty();
        let block = ends.ends_with(b"*/") && ends.len() > 4 && ends[ends.len() - 3].is_ascii() && &ends[ends.len() - 3..] != b"/*/";
        let room = room && (!near || block || comment && ends.last().is_some_and(u8::is_ascii));
        if placed && !short {
            return;
        }
        // A comment of several lines after the annotation ends it for the grammar.
        let gap = &self.source[last..self.tokens[from].start];
        let long = gap.find("/*").zip(gap.rfind("*/")).filter(|(open, close)| gap[*open..*close].contains('\n'));
        if short || !room || long.is_some() && !gap.is_ascii() {
            // The annotation is lost, not what it is on.
            self.blank(first, self.tokens[from].start, None);
            return;
        }
        if let Some((open, close)) = long {
            self.edits.extend((last + open..last + close + 2).map(|at| (at, b' ')));
        }
        // The comment ends one letter earlier.
        if near && block {
            self.edits.extend([(first - 4, b'*'), (first - 3, b'/')]);
        }
        if near {
            self.edits.push((first - 2, b'\n'));
        }
        self.edits.extend(on.iter().map(|at| (*at, b' ')));
        self.edits.extend([(first - 1, b'@'), (first, b'['), (last, b']')]);
        for word in from..i {
            if self.text(word) != "enum" {
                self.blank(self.tokens[word].start, self.tokens[word].end, None);
            }
        }
    }

    /// `get() = …`, `set(value) { … }`
    fn is_accessor(&self, i: usize) -> bool {
        let end = self.after(i + 1);
        let short = if self.text(i) == "get" { end == i + 3 } else { self.is_word(i + 2) && matches!(self.text(i + 3), ")" | ":" | ",") };
        short && matches!(self.text(end), "=" | "{" | ":")
    }

    /// Does this `>` close the types of `fun <T>`, not that of a property?
    fn generic(&self, close: usize) -> bool {
        let mut depth = 0;
        for i in (0..=close).rev() {
            match self.text(i) {
                ">" => depth += 1,
                "<" => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return i > 0 && self.text(i - 1) == "fun";
            }
        }
        false
    }

    /// Does this `)` close what follows an `if`?
    fn asked(&self, close: usize) -> bool {
        let mut depth = 0;
        for i in (0..=close).rev() {
            match self.text(i) {
                ")" => depth += 1,
                "(" => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return i > 0 && self.text(i - 1) == "if";
            }
        }
        false
    }

    /// `if (a) for (b in c) d.e()` calls `e` on the whole `if` for the grammar:
    /// braces around the loop, where blanks stand.
    fn hold(&mut self, i: usize) {
        let blank = |at: usize| self.source.as_bytes().get(at).is_some_and(u8::is_ascii_whitespace);
        let mut j = self.after(i + 1);
        let mut depth = 0i32;
        while j < self.tokens.len() {
            match self.text(j) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" if depth == 0 => break,
                ")" | "]" | "}" => depth -= 1,
                ";" | "else" if depth == 0 => break,
                word if depth == 0 && self.starts(j) && j > self.after(i + 1) && !matches!(word, "." | "?." | "?:" | "&&" | "||" | "as" | "else") => break,
                _ => {}
            }
            j += 1;
        }
        let (open, close) = (self.tokens[i].start - 1, self.tokens[j - 1].end);
        let line = self.source.as_bytes().get(close) == Some(&b'\n');
        // The line has to end after the brace.
        let last = self.text(j) == "}" || j >= self.tokens.len();
        if blank(open) && blank(close) && (!line || last || blank(close + 1)) {
            self.edits.extend([(open, b'{'), (close, b'}')]);
            if line && !last {
                self.edits.push((close + 1, b'\n'));
            }
        }
    }

    fn mend(&mut self) {
        for i in 0..self.tokens.len() {
            let Token { what, start, end } = self.tokens[i];
            let (text, next) = (self.text(i), self.text(i + 1));
            let last = i.checked_sub(1).map_or("", |i| self.text(i));
            match text {
                "}" if what == What::Sign && !self.starts(i) => {
                    // The next member would be on another line.
                    if self.tokens[i - 1].end < start && !matches!(last, "{" | ";" | "," | "->") {
                        self.edits.push((start - 1, b';'));
                    }
                }
                "]" if last == "[" && i > 1 && matches!(self.text(i - 2), "=" | "(" | ",") => {
                    self.edits.extend([(self.tokens[i - 1].start, b'"'), (start, b'"')]);
                }
                // `A?::b`
                "?" if next == "::" => self.edits.push((start, b' ')),
                "," if next == "]" => self.edits.push((start, b' ')),
                // `suspend { a -> … }`: the braces alone say as much here.
                "suspend" if next == "{" && !matches!(last, "." | "?." | "::" | "fun" | "val" | "var" | "@") => self.blank(start, self.tokens[i].end, None),
                "for" | "while" if (last == "else" || last == ")" && self.asked(i - 1)) && !self.starts(i) => self.hold(i),
                "constructor" => {
                    let from = self.before(i, true);
                    let class = from > 0 && (self.text(from - 1) == ">" || from > 1 && matches!(self.text(from - 2), "class"));
                    if class {
                        self.blank(self.tokens[from - 1].end, start, Some(b'\n'));
                    }
                }
                _ if what == What::Word && SOFT.contains(&text) => {
                    let named = matches!(last, "." | "?." | "::" | "fun" | "val" | "var") || last == ">" && next == "(" && !self.starts(i) && self.generic(i - 1);
                    let same = !self.starts(i + 1);
                    // `suspend (A) -> B` is a type.
                    let used = named
                        || text != "suspend"
                            && last != "@"
                            && (matches!(next, "." | "?.")
                                // `val a = b()`, then `set { … }` on its own line.
                                || same && next == "{"
                                || same && (USES.contains(&next) || matches!(next, "is" | "in" | "and" | "or"))
                                || matches!(next, ")" | "]" | "}") && !matches!(last, "private" | "internal" | "protected" | "public"));
                    if used && !named && next == "(" && matches!(text, "get" | "set") && self.is_accessor(i) {
                        let from = self.before(i, false);
                        self.blank(self.tokens[from].start, start, None);
                    } else if used {
                        self.edits.push((end - 1, b'_'));
                    }
                }
                word if what == What::Word && LATE.contains(&word) && (AFTER.contains(&next) || last == "=" && self.starts(i + 1)) && !(word == "dynamic" && matches!(last, ":" | "->" | "<" | ",")) => self.edits.push((end - 1, b'_')),
                // `}` and `catch (e: E) { … }` on lines of their own.
                "catch" | "finally" if last == "}" && self.starts(i) && self.source[self.tokens[i - 1].end..start].trim().is_empty() => self.blank(self.tokens[i - 1].end, start, Some(b'\n')),
                // `Lazy<\n    Store,\n>`
                "," if next == ">" => self.edits.push((start, b' ')),
                // `var a = 1; private set`
                ";" if matches!(next, "get" | "set") || matches!(next, "private" | "protected" | "internal") && matches!(self.text(i + 2), "get" | "set") => self.edits.push((start, b'\n')),
                _ if what == What::Word && self.starts(i) => {
                    let join = JOINS.iter().find(|j| text.strip_prefix(**j).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit() || c == '_')));
                    if let Some(join) = join {
                        self.edits.push((start + join.len(), b'x'));
                    }
                }
                _ => {}
            }
        }
    }
}

/// `f<A> { … }` is a comparison for the grammar, and `f<A?>{ … }` a call.
/// The `?` is read where the file has `>`: that type is not one that may be null.
pub fn generic_calls(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    for (at, _) in source.match_indices("> {") {
        let inside = bytes[..at].iter().rev().take_while(|b| part_of_word(**b) || **b == b'.').count();
        let Some(less) = (at - inside).checked_sub(1).filter(|i| inside > 0 && bytes[*i] == b'<') else { continue };
        let name = bytes[..less].iter().rev().take_while(|b| part_of_word(**b)).count();
        // `class A : B<C> {`
        if name > 0 && bytes[less - name].is_ascii_lowercase() {
            (out[at], out[at + 1]) = (b'?', b'>');
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| source.to_owned())
}

/// What follows an annotation is a declaration.
pub fn declarations(source: &str) -> String {
    if !source.contains('@') {
        return source.to_owned();
    }
    rewritten(source, |reader| {
        // Inside a class nothing is taken for an expression.
        let mut depth = 0;
        for i in 0..reader.tokens.len() {
            match reader.text(i) {
                "{" | "(" => depth += 1,
                "}" | ")" => depth -= 1,
                word if depth == 0 && DECLARES.contains(&word) => reader.apart(i),
                _ => {}
            }
        }
    })
}

pub fn easier(source: &str) -> String {
    rewritten(source, |reader| reader.mend())
}

fn rewritten(source: &str, change: impl FnOnce(&mut Reader<'_>)) -> String {
    let mut reader = Reader { source, tokens: Vec::new(), edits: Vec::new() };
    reader.scan();
    change(&mut reader);
    let mut out = source.as_bytes().to_vec();
    for (at, byte) in reader.edits {
        // Whole letters only: what is written is one byte, and so is what it replaces.
        if out[at].is_ascii() {
            out[at] = byte;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| source.to_owned())
}
