//! A C and C++ token scanner that also knows what every brace holds.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Is {
    Word,
    Number,
    Text,
    Punct,
    /// A whole `#…` line, continuations included.
    Directive,
}

#[derive(Clone, Copy, Debug)]
pub struct Token {
    pub is: Is,
    pub start: usize,
    pub end: usize,
}

/// What the innermost bracket around a token holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inside {
    /// The file, a namespace, `extern "C"`.
    File,
    Class,
    Enum,
    /// `= { … }`
    Values,
    Code,
    Paren,
    Square,
}

pub const NOT_FOUND: usize = usize::MAX;

/// The tokens of `text`; comments and white space are left out.
pub fn scan(text: &[u8]) -> Vec<Token> {
    let mut out = Vec::with_capacity(text.len() / 4);
    let at = |i: usize| text.get(i).copied().unwrap_or(0);
    let (mut i, mut line_start) = (0, true);
    while i < text.len() {
        let start = i;
        let byte = text[i];
        let is = match byte {
            b'\n' => {
                line_start = true;
                i += 1;
                continue;
            }
            b'\\' => {
                // A continued line: the next one starts no directive.
                i += match (at(i + 1), at(i + 2)) {
                    (b'\n', _) => 2,
                    (b'\r', b'\n') => 3,
                    _ => 1,
                };
                continue;
            }
            _ if byte.is_ascii_whitespace() || byte == 0x0b => {
                i += 1;
                continue;
            }
            b'/' if matches!(at(i + 1), b'/' | b'*') => {
                i = comment(text, i);
                continue;
            }
            // A `;` written by the repair may stand for the new line.
            b'#' if line_start
                || out
                    .last()
                    .is_some_and(|t: &Token| matches!(text[t.start], b';' | b',')) =>
            {
                i = directive(text, i);
                Is::Directive
            }
            b'"' | b'\'' => {
                i = quoted(text, i);
                Is::Text
            }
            _ if byte.is_ascii_digit() || (byte == b'.' && at(i + 1).is_ascii_digit()) => {
                i = number(text, i);
                Is::Number
            }
            _ if wordy(byte) => {
                while i < text.len() && wordy(text[i]) {
                    i += 1;
                }
                match (&text[start..i], at(i)) {
                    (b"R" | b"LR" | b"uR" | b"UR" | b"u8R", b'"') => {
                        i = raw(text, i);
                        Is::Text
                    }
                    (b"L" | b"u" | b"U" | b"u8", b'"' | b'\'') => {
                        i = quoted(text, i);
                        Is::Text
                    }
                    _ => Is::Word,
                }
            }
            _ => {
                let pair = [byte, at(i + 1)];
                i += match &pair {
                    b"::" | b"->" | b"&&" | b"||" | b"==" | b"!=" | b"<=" | b">=" | b"+="
                    | b"-=" | b"*=" | b"/=" | b"|=" | b"&=" | b"^=" | b"%=" | b"++" | b"--"
                    | b"##" => 2,
                    b".." if at(i + 2) == b'.' => 3,
                    _ => 1,
                };
                Is::Punct
            }
        };
        line_start = false;
        out.push(Token { is, start, end: i });
    }
    out
}

pub fn wordy(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

/// First byte after the comment at `i`.
fn comment(text: &[u8], mut i: usize) -> usize {
    if text[i + 1] == b'*' {
        return find(text, i + 2, b"*/").map_or(text.len(), |e| e + 2);
    }
    while i < text.len() && text[i] != b'\n' {
        i += if text[i] == b'\\' && text.get(i + 1) == Some(&b'\n') {
            2
        } else {
            1
        };
    }
    i
}

/// First byte after the line at `i`, its new line left out.
fn directive(text: &[u8], mut i: usize) -> usize {
    while i < text.len() && text[i] != b'\n' {
        i = match (text[i], text.get(i + 1)) {
            (b'\\', Some(b'\n')) => i + 2,
            (b'\\', Some(b'\r')) if text.get(i + 2) == Some(&b'\n') => i + 3,
            (b'/', Some(b'*' | b'/')) => comment(text, i),
            (b'"', _) => quoted(text, i),
            _ => i + 1,
        };
    }
    i.min(text.len())
}

fn quoted(text: &[u8], mut i: usize) -> usize {
    let quote = text[i];
    i += 1;
    while i < text.len() && text[i] != b'\n' {
        match text[i] {
            b'\\' if text.get(i + 1) == Some(&b'\r') => i += 3,
            b'\\' => i += 2,
            byte if byte == quote => return i + 1,
            _ => i += 1,
        }
    }
    i.min(text.len())
}

/// `R"tag( … )tag"`, from its quote.
fn raw(text: &[u8], i: usize) -> usize {
    let Some(open) = find(text, i, b"(").filter(|o| o - i <= 17) else {
        return quoted(text, i);
    };
    let mut close = vec![b')'];
    close.extend(&text[i + 1..open]);
    close.push(b'"');
    find(text, open, &close).map_or(text.len(), |e| e + close.len())
}

fn number(text: &[u8], mut i: usize) -> usize {
    while i < text.len() {
        let next = text.get(i + 1).copied().unwrap_or(0);
        i += match text[i] {
            b'e' | b'E' | b'p' | b'P' if matches!(next, b'+' | b'-') => 2,
            b'\'' if next.is_ascii_alphanumeric() => 2,
            b'.' => 1,
            byte if wordy(byte) => 1,
            _ => break,
        };
    }
    i
}

pub fn find(text: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    let rest = text.get(from..)?;
    rest.windows(what.len())
        .position(|w| w == what)
        .map(|p| p + from)
}

/// The tokens with their brackets matched and their statements found.
pub struct Page {
    pub tokens: Vec<Token>,
    /// The other bracket, or `NOT_FOUND`.
    pub mate: Vec<usize>,
    pub inside: Vec<Inside>,
    /// First token of the statement, declaration or list element around.
    pub head: Vec<usize>,
    /// The bracket open around, or `NOT_FOUND`.
    pub around: Vec<usize>,
}

impl Page {
    pub fn new(text: &[u8], cpp: bool) -> Self {
        let tokens = scan(text);
        let count = tokens.len();
        let mut page = Self {
            tokens,
            mate: vec![NOT_FOUND; count],
            inside: vec![Inside::File; count],
            head: vec![0; count],
            around: vec![NOT_FOUND; count],
        };
        // Open brackets: the token, what surrounds it, the statement it is in.
        let mut open: Vec<(usize, Inside, Option<usize>)> = Vec::new();
        let (mut now, mut head) = (Inside::File, None);
        for i in 0..count {
            page.inside[i] = now;
            page.head[i] = head.unwrap_or(i);
            page.around[i] = open.last().map_or(NOT_FOUND, |o| o.0);
            if page.tokens[i].is == Is::Directive {
                continue;
            }
            let word = page.of(text, i);
            let first = *head.get_or_insert(i);
            match word {
                b"(" | b"[" | b"{" => {
                    open.push((i, now, head));
                    now = match word {
                        b"(" => Inside::Paren,
                        b"[" => Inside::Square,
                        _ => page.brace(text, i, first, now, cpp),
                    };
                    head = None;
                }
                b")" | b"]" | b"}" => {
                    let kind = |k: Inside| match k {
                        Inside::Paren => b")",
                        Inside::Square => b"]",
                        _ => b"}",
                    };
                    // A stray `)` closes nothing; a `}` closes forgotten `(`.
                    let found = if word == b"}" {
                        let mut at = now;
                        while matches!(at, Inside::Paren | Inside::Square) && !open.is_empty() {
                            at = open.pop().map_or(Inside::File, |(_, around, _)| around);
                        }
                        now = at;
                        !open.is_empty()
                    } else {
                        kind(now) == word && !open.is_empty()
                    };
                    if !found {
                        head = if word == b"}" { None } else { head };
                        continue;
                    }
                    let Some((start, around, outer)) = open.pop() else {
                        continue;
                    };
                    let held = std::mem::replace(&mut now, around);
                    page.mate[start] = i;
                    page.mate[i] = start;
                    page.inside[i] = around;
                    head = outer;
                    page.head[i] = head.unwrap_or(i);
                    let ends = match held {
                        Inside::File => true,
                        Inside::Code => !matches!(around, Inside::Values | Inside::Paren),
                        Inside::Paren => {
                            start > 0
                                && matches!(
                                    page.of(text, start - 1),
                                    b"if" | b"while" | b"for" | b"switch" | b"constexpr"
                                )
                        }
                        _ => false,
                    };
                    if ends {
                        head = None;
                    }
                }
                b";" => head = None,
                b"," if matches!(now, Inside::Enum | Inside::Values | Inside::Paren) => head = None,
                b":" if matches!(now, Inside::Code | Inside::Class | Inside::File)
                    && (i == first + 1
                        || matches!(
                            page.of(text, first),
                            b"case" | b"default" | b"public" | b"private" | b"protected"
                        )) =>
                {
                    head = None
                }
                b"else" | b"do" => head = None,
                _ => {}
            }
        }
        page
    }

    pub fn of<'t>(&self, text: &'t [u8], i: usize) -> &'t [u8] {
        self.tokens.get(i).map_or(b"", |t| &text[t.start..t.end])
    }

    pub fn is(&self, i: usize, is: Is) -> bool {
        self.tokens.get(i).is_some_and(|t| t.is == is)
    }

    /// Token before `i`, directives left out.
    pub fn before(&self, i: usize) -> Option<usize> {
        (0..i).rev().find(|p| self.tokens[*p].is != Is::Directive)
    }

    /// What the brace at `i` holds, from the statement that starts at `first`.
    fn brace(&self, text: &[u8], i: usize, first: usize, now: Inside, cpp: bool) -> Inside {
        let Some(last) = self.before(i).filter(|_| i > first) else {
            return match now {
                Inside::Values | Inside::Enum => Inside::Values,
                Inside::Paren if cpp => Inside::Values,
                _ => Inside::Code,
            };
        };
        let end = self.of(text, last);
        let lambda = |close: usize| {
            let open = self.mate[close];
            open != NOT_FOUND && open > 0 && matches!(self.of(text, open - 1), b"]" | b">")
        };
        // `(T){ … }`, not `f(…) { … }`.
        let literal = |close: usize| {
            let open = self.mate[close];
            open != NOT_FOUND
                && (open == 0
                    || (self.tokens[open - 1].is == Is::Punct
                        && !matches!(self.of(text, open - 1), b")" | b"]" | b">" | b"}"))
                    || self.of(text, open - 1) == b"return")
        };
        if matches!(now, Inside::Values | Inside::Paren | Inside::Square) {
            return match end {
                b")" if lambda(last) => Inside::Code,
                b"]" | b"mutable" | b"noexcept" => Inside::Code,
                _ => Inside::Values,
            };
        }
        let (mut from, mut tagged, mut listed, mut called, mut equal) =
            (first, false, false, false, false);
        if self.of(text, from) == b"template" {
            from = self.angle(text, from + 1).map_or(from, |e| e + 1);
        }
        let mut k = from;
        while k < i {
            match self.of(text, k) {
                b"struct" | b"class" | b"union" | b"__interface" => tagged = true,
                b"enum" => listed = true,
                b"namespace" => return Inside::File,
                b"extern" if self.is(k + 1, Is::Text) && k + 2 == i => return Inside::File,
                b"operator" => {
                    called = true;
                    k += 1;
                    if self.of(text, k) == b"(" && self.mate[k] != NOT_FOUND {
                        k = self.mate[k];
                    }
                }
                b"=" => equal = true,
                b"(" | b"[" | b"{" => {
                    called |= self.of(text, k) == b"(";
                    if self.mate[k] != NOT_FOUND {
                        k = self.mate[k];
                    }
                }
                _ => {}
            }
            k += 1;
        }
        let returned = self.of(text, first) == b"return";
        let ident = self.is(last, Is::Word);
        match end {
            b")" if lambda(last) => Inside::Code,
            b")" if literal(last) && (equal || returned) => Inside::Values,
            b")" => Inside::Code,
            b"=" | b"," | b"(" => Inside::Values,
            b"else" | b"do" | b"try" | b"const" | b"noexcept" | b"override" | b"mutable" => {
                Inside::Code
            }
            b"]" if equal || returned => Inside::Code,
            b"]" => Inside::Values,
            _ if listed && !equal => Inside::Enum,
            _ if tagged && !equal => Inside::Class,
            _ if equal || returned => Inside::Values,
            _ if ident && !called && last > first => Inside::Values,
            b">" if !called => Inside::Values,
            _ => Inside::Code,
        }
    }

    /// Token that closes the `<` at `i`, when it reads as template arguments.
    pub fn angle(&self, text: &[u8], i: usize) -> Option<usize> {
        if self.of(text, i) != b"<" || i > 0 && self.of(text, i - 1) == b"operator" {
            return None;
        }
        let (mut depth, mut k) = (0usize, i);
        while k < self.tokens.len() && k < i + 400 {
            match self.of(text, k) {
                b"<" => depth += 1,
                b">" => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(k);
                    }
                }
                b"(" | b"[" | b"{" => {
                    k = Some(self.mate[k]).filter(|m| *m != NOT_FOUND)?;
                }
                b";" | b")" | b"]" | b"}" | b"||" => return None,
                _ if self.tokens[k].is == Is::Directive => return None,
                _ => {}
            }
            k += 1;
        }
        None
    }
}
