//! SQL, read as far as the rows it goes through depend on it: tables, tests on
//! columns, order. What is not understood is `Other`, never an error.
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    /// A bare word, or a quoted name (`true`).
    Word(String, bool),
    Text(String),
    Number(String),
    /// `?`, `$1`, `:name`, `%s`.
    Param,
    /// What the program puts there: it may be anything.
    Hole,
    Sign(&'static str),
}

/// What stands in the text for a value computed by the program.
pub const HOLE: char = '\u{1}';

const SIGNS: &[&str] = &["->>", "#>>", "<=>", "!~*", "->", "#>", "::", "||", "&&", "<=", ">=", "<>", "!=", "==", "~*", "!~", "@>", "<@", "(", ")", ",", ";", ".", "=", "<", ">", "+", "-", "*", "/", "%", "~", "|", "&", "[", "]", "{", "}", ":", "!", "^", "#", "@"];

fn tokens(sql: &str) -> Vec<Tok> {
    let s: Vec<char> = sql.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let at = |i: usize| s.get(i).copied().unwrap_or('\0');
    while i < s.len() {
        let c = s[i];
        let from = i;
        match c {
            _ if c.is_whitespace() => i += 1,
            HOLE => {
                i += 1;
                // `orders_{year}` is a name that nobody knows.
                while i < s.len() && (word(s[i]) || s[i] == HOLE) {
                    i += 1;
                }
                out.push(Tok::Hole);
            }
            '-' if at(i + 1) == '-' => {
                while i < s.len() && s[i] != '\n' {
                    i += 1;
                }
            }
            '/' if at(i + 1) == '*' => {
                i += 2;
                while i < s.len() && !(s[i] == '*' && at(i + 1) == '/') {
                    i += 1;
                }
                i += 2;
            }
            '\'' => {
                let mut text = String::new();
                i += 1;
                while i < s.len() {
                    if s[i] == '\'' && at(i + 1) == '\'' {
                        text.push('\'');
                        i += 2;
                    } else if s[i] == '\'' {
                        break;
                    } else {
                        text.push(s[i]);
                        i += 1;
                    }
                }
                i += 1;
                out.push(Tok::Text(text));
            }
            '"' | '`' => {
                i += 1;
                while i < s.len() && s[i] != c {
                    i += 1;
                }
                out.push(Tok::Word(s[from + 1..i].iter().collect(), true));
                i += 1;
            }
            '[' if at(i + 1).is_alphabetic() && !matches!(out.last(), Some(Tok::Word(..) | Tok::Sign(")"))) => {
                while i < s.len() && s[i] != ']' {
                    i += 1;
                }
                out.push(Tok::Word(s[from + 1..i].iter().collect(), true));
                i += 1;
            }
            '$' if at(i + 1) == '$' || at(i + 1).is_alphabetic() || at(i + 1) == '_' => {
                // `$$ … $$` holds the body of a function.
                let mut j = i + 1;
                while j < s.len() && word(s[j]) && s[j] != '$' {
                    j += 1;
                }
                if at(j) != '$' {
                    i = j;
                    out.push(Tok::Param);
                    continue;
                }
                let mark: Vec<char> = s[i..=j].to_vec();
                i = j + 1;
                while i < s.len() && !s[i..].starts_with(&mark) {
                    i += 1;
                }
                i += mark.len();
                out.push(Tok::Text(String::new()));
            }
            '?' | '$' => {
                i += 1;
                while at(i).is_ascii_digit() {
                    i += 1;
                }
                out.push(Tok::Param);
            }
            ':' | '@' if at(i + 1) == ':' && c == ':' => {
                i += 2;
                out.push(Tok::Sign("::"));
            }
            ':' | '@' if at(i + 1).is_alphabetic() || at(i + 1) == '_' => {
                i += 1;
                while i < s.len() && word(s[i]) {
                    i += 1;
                }
                out.push(Tok::Param);
            }
            '%' if at(i + 1) == 's' && !word(at(i + 2)) => {
                i += 2;
                out.push(Tok::Param);
            }
            '%' if at(i + 1) == '(' => {
                while i < s.len() && s[i] != ')' {
                    i += 1;
                }
                i += 2;
                out.push(Tok::Param);
            }
            _ if c.is_ascii_digit() => {
                while i < s.len() && (word(s[i]) || s[i] == '.') {
                    i += 1;
                }
                out.push(Tok::Number(s[from..i].iter().collect()));
            }
            _ if word(c) => {
                while i < s.len() && word(s[i]) {
                    i += 1;
                }
                if at(i) == HOLE {
                    while i < s.len() && (word(s[i]) || s[i] == HOLE) {
                        i += 1;
                    }
                    out.push(Tok::Hole);
                    continue;
                }
                let text: String = s[from..i].iter().collect();
                // `E'…'`, `N'…'`
                if at(i) != '\'' || text.len() > 1 {
                    out.push(Tok::Word(text, false));
                }
            }
            _ => {
                let rest: String = s[i..s.len().min(i + 3)].iter().collect();
                match SIGNS.iter().find(|t| rest.starts_with(**t)) {
                    Some(t) => {
                        i += t.len();
                        out.push(Tok::Sign(t));
                    }
                    None => i += 1,
                }
            }
        }
    }
    out
}

/// A column, as it is written.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Col {
    pub table: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Side {
    Col(Col),
    /// Computed from columns: `lower(email)`.
    Made { by: String, text: String, of: Vec<Col> },
    /// Known before the table is read.
    Value(Option<String>),
    /// Rows of another block.
    Rows,
    Hole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    In,
    Range,
    /// `LIKE 'x%'`
    Prefix,
    /// `LIKE ?`
    Like,
    /// `LIKE '%x%'`: no order helps.
    Within,
    Null,
    /// `<>`, `NOT IN`, `IS NOT NULL`: most rows.
    Not,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cond {
    And(Vec<Cond>),
    Or(Vec<Cond>),
    Test { left: Side, cmp: Cmp, right: Side },
    /// Text of the program: it may add any condition.
    Hole,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct From {
    pub name: String,
    pub alias: String,
    /// Joined after those written before it.
    pub after: bool,
}

/// One `SELECT`, or the rows that an `UPDATE` or a `DELETE` looks for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub from: Vec<From>,
    /// All must hold.
    pub cond: Vec<Cond>,
    pub group: Vec<Side>,
    pub order: Vec<(Side, bool)>,
    pub limit: Option<Limit>,
    /// Answers with one row computed from all.
    pub totals: bool,
    /// Asks only whether a row is there, or for one of them.
    pub picks: Vec<Col>,
    /// Block that this one stands in.
    pub within: Option<usize>,
    /// The program writes a part of it.
    pub open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    Rows(u32),
    Some,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Verb {
    Select,
    Insert,
    /// Insert or replace, or change what is there.
    Upsert,
    Update,
    Delete,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    pub verb: Verb,
    /// The table written, empty for a `SELECT`.
    pub into: String,
    /// The columns an `UPDATE` changes.
    pub sets: Vec<String>,
    pub blocks: Vec<Block>,
}

/// A column or an expression of an index.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub text: String,
    /// A plain column.
    pub plain: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Define {
    Table { name: String, cols: Vec<Column>, keys: Vec<(Vec<String>, bool)>, foreign: Vec<Vec<String>>, special: Option<String>, exists: bool },
    Column { table: String, col: Column },
    Index { name: String, table: String, on: Vec<Key>, unique: bool, partial: bool, exists: bool },
    DropIndex(String),
    DropTable(String),
    Rename(String, String),
    /// The name that the code gives to a table.
    Model { model: String, table: String, maker: super::orm::Maker },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: String,
    /// `PRIMARY KEY`, and its rows are kept in its order.
    pub primary: bool,
    pub unique: bool,
    pub indexed: bool,
    pub refers: Option<String>,
    /// Its name in the base, when the model gives it another.
    pub also: Option<String>,
}

struct P {
    t: Vec<Tok>,
    i: usize,
    blocks: Vec<Block>,
    /// Names of `WITH`.
    made: Vec<String>,
    depth: u32,
}

const ENDS: &[&str] = &["WHERE", "GROUP", "ORDER", "LIMIT", "HAVING", "UNION", "INTERSECT", "EXCEPT", "WINDOW", "FETCH", "OFFSET", "FOR", "RETURNING", "ON", "USING", "JOIN", "LEFT", "RIGHT", "INNER", "CROSS", "FULL", "NATURAL", "SET", "VALUES", "AND", "OR", "WHEN", "THEN", "ELSE", "END", "AS", "ASC", "DESC", "NULLS", "NOT", "IN", "IS", "LIKE", "ILIKE", "BETWEEN", "COLLATE", "ESCAPE", "GLOB", "REGEXP", "FROM", "INDEXED", "USE", "FORCE", "TABLESAMPLE", "STRAIGHT_JOIN", "DO", "SELECT", "OUTER", "LATERAL", "OPTION"];

impl P {
    fn new(sql: &str) -> P {
        P { t: tokens(sql), i: 0, blocks: Vec::new(), made: Vec::new(), depth: 0 }
    }
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn word_at(&self, at: usize) -> Option<String> {
        match self.t.get(at) {
            Some(Tok::Word(w, false)) => Some(w.to_ascii_uppercase()),
            _ => None,
        }
    }
    fn is(&self, w: &str) -> bool {
        matches!(self.peek(), Some(Tok::Word(t, false)) if t.eq_ignore_ascii_case(w))
    }
    fn sign(&self, s: &str) -> bool {
        matches!(self.peek(), Some(Tok::Sign(t)) if *t == s)
    }
    fn eat(&mut self, w: &str) -> bool {
        let yes = self.is(w);
        self.i += yes as usize;
        yes
    }
    fn eats(&mut self, all: &[&str]) -> bool {
        let yes = all.iter().enumerate().all(|(k, w)| self.word_at(self.i + k).as_deref() == Some(w));
        self.i += if yes { all.len() } else { 0 };
        yes
    }
    fn mark(&mut self, s: &str) -> bool {
        let yes = self.sign(s);
        self.i += yes as usize;
        yes
    }
    fn done(&self) -> bool {
        self.i >= self.t.len() || self.sign(";")
    }
    /// After the parenthesis that closes the one just opened.
    fn close(&mut self) {
        let mut depth = 1;
        while self.i < self.t.len() && depth > 0 {
            if self.sign("(") {
                depth += 1;
            } else if self.sign(")") {
                depth -= 1;
            }
            self.i += 1;
        }
    }

    /// `schema.name`: the last part names the table.
    fn name(&mut self) -> Option<String> {
        let mut last = match self.peek()? {
            Tok::Word(w, q) if *q || !ENDS.contains(&w.to_ascii_uppercase().as_str()) => w.clone(),
            Tok::Hole => String::from(HOLE),
            _ => return None,
        };
        self.i += 1;
        while self.sign(".") {
            self.i += 1;
            match self.peek() {
                Some(Tok::Word(w, _)) => last = w.clone(),
                Some(Tok::Hole) => last = HOLE.into(),
                _ => break,
            }
            self.i += 1;
        }
        Some(last)
    }

    // ---- conditions ---------------------------------------------------------

    fn cond(&mut self, b: usize) -> Cond {
        self.depth += 1;
        let mut any = vec![self.all(b)];
        while self.depth < 60 && (self.eat("OR") || self.mark("||")) {
            any.push(self.all(b));
        }
        self.depth -= 1;
        if any.len() == 1 { any.remove(0) } else { Cond::Or(any) }
    }

    fn all(&mut self, b: usize) -> Cond {
        let mut all = vec![self.test(b)];
        // `WHERE a = ? {more}`: the text of the program goes on.
        while self.eat("AND") || self.mark("&&") || matches!(self.peek(), Some(Tok::Hole)) {
            all.push(self.test(b));
        }
        if all.len() == 1 { all.remove(0) } else { Cond::And(all) }
    }

    fn test(&mut self, b: usize) -> Cond {
        if self.eat("NOT") {
            self.test(b);
            return Cond::Other;
        }
        if self.eat("EXISTS") {
            self.side(b);
            return Cond::Other;
        }
        if self.sign("(") && !matches!(self.word_at(self.i + 1).as_deref(), Some("SELECT" | "WITH")) {
            let (from, blocks) = (self.i, self.blocks.len());
            self.i += 1;
            let c = self.cond(b);
            if self.mark(")") && !self.compares() {
                return c;
            }
            self.i = from;
            self.blocks.truncate(blocks);
        }
        let lone = matches!(self.peek(), Some(Tok::Hole));
        let from = self.i;
        let left = self.side(b);
        if self.i == from {
            self.i += 1;
            return Cond::Other;
        }
        let not = self.eat("NOT");
        let c = match self.peek() {
            Some(Tok::Sign(s)) => match *s {
                "=" | "==" | "<=>" => Some(Cmp::Eq),
                "<" | "<=" | ">" | ">=" => Some(Cmp::Range),
                "<>" | "!=" => Some(Cmp::Not),
                "~" | "~*" | "!~" | "!~*" | "@>" | "<@" => {
                    self.i += 1;
                    self.side(b);
                    return Cond::Other;
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(cmp) = c {
            self.i += 1;
            let _ = self.eat("ANY") || self.eat("ALL") || self.eat("SOME");
            let right = self.side(b);
            // `= NULL` never holds; `= ANY($1)` is a list.
            return Cond::Test { left, cmp, right };
        }
        if self.eat("IS") {
            let not = self.eat("NOT") || not;
            if self.eats(&["DISTINCT", "FROM"]) {
                let right = self.side(b);
                return Cond::Test { left, cmp: if not { Cmp::Eq } else { Cmp::Not }, right };
            }
            let null = self.is("NULL");
            let right = self.side(b);
            return Cond::Test { left, cmp: if not { Cmp::Not } else if null { Cmp::Null } else { Cmp::Eq }, right };
        }
        if self.eat("IN") {
            let right = self.list(b);
            return Cond::Test { left, cmp: if not { Cmp::Not } else { Cmp::In }, right };
        }
        if self.eat("LIKE") || self.eat("ILIKE") || self.eat("GLOB") || self.eat("REGEXP") || self.eat("SIMILAR") || self.eat("MATCH") {
            let how = self.word_at(self.i - 1).unwrap_or_default();
            self.eat("TO");
            let right = self.side(b);
            if self.eat("ESCAPE") {
                self.side(b);
            }
            let cmp = match (&right, how.as_str()) {
                _ if not => Cmp::Not,
                // The index of the text itself.
                (_, "MATCH") => return Cond::Other,
                (_, "REGEXP" | "SIMILAR") => Cmp::Within,
                (Side::Value(Some(t)), _) if t.starts_with(['%', '_', '*']) => Cmp::Within,
                (Side::Value(Some(_)), "LIKE" | "GLOB") => Cmp::Prefix,
                (Side::Hole, _) | (Side::Value(None), "LIKE") => Cmp::Like,
                _ => Cmp::Within,
            };
            return Cond::Test { left, cmp, right };
        }
        if self.eat("BETWEEN") {
            let right = self.side(b);
            self.eat("AND");
            self.side(b);
            return Cond::Test { left, cmp: if not { Cmp::Not } else { Cmp::Range }, right };
        }
        match left {
            // `WHERE active`
            Side::Col(_) => Cond::Test { left, cmp: Cmp::Eq, right: Side::Value(Some("1".into())) },
            _ if lone => Cond::Hole,
            Side::Hole => Cond::Hole,
            _ => Cond::Other,
        }
    }

    fn compares(&self) -> bool {
        matches!(self.peek(), Some(Tok::Sign("=" | "<" | ">" | "<=" | ">=" | "<>" | "!=" | "->" | "->>" | "::" | "+" | "-" | "*" | "/" | "||" | ",")))
            || ["IN", "IS", "LIKE", "ILIKE", "BETWEEN", "NOT"].iter().any(|w| self.is(w))
    }

    fn list(&mut self, b: usize) -> Side {
        if !self.sign("(") {
            return self.side(b);
        }
        if matches!(self.word_at(self.i + 1).as_deref(), Some("SELECT" | "WITH")) {
            return self.side(b);
        }
        self.i += 1;
        self.close();
        Side::Value(None)
    }

    /// One operand, with the arithmetic around it.
    fn side(&mut self, b: usize) -> Side {
        self.depth += 1;
        let from = self.i;
        let mut s = if self.depth > 60 { Side::Value(None) } else { self.one(b) };
        loop {
            let sign = match self.peek() {
                Some(Tok::Sign(s @ ("+" | "-" | "*" | "/" | "%" | "||" | "->" | "->>" | "#>" | "#>>" | "::" | "|" | "&"))) => *s,
                Some(Tok::Word(w, false)) if w.eq_ignore_ascii_case("COLLATE") => "COLLATE",
                Some(Tok::Sign("[")) => {
                    while self.i < self.t.len() && !self.mark("]") {
                        self.i += 1;
                    }
                    continue;
                }
                _ => break,
            };
            self.i += 1;
            if sign == "COLLATE" {
                self.i += 1;
                continue;
            }
            let right = if sign == "::" {
                let ty = self.name().unwrap_or_default();
                if self.mark("(") {
                    self.close();
                }
                while self.mark("[") || self.mark("]") {}
                // `id::text` still wants its own index; a value is a value.
                Side::Value(Some(ty))
            } else {
                self.one(b)
            };
            let by = if let ("::", Side::Value(Some(ty))) = (sign, &right) { ty.to_ascii_lowercase() } else { sign.to_owned() };
            s = match (s, right) {
                (Side::Value(_), Side::Value(_)) => Side::Value(None),
                (Side::Hole, Side::Value(_) | Side::Hole) | (Side::Value(_), Side::Hole) => Side::Hole,
                (a, c) => {
                    let mut of = cols(&a);
                    of.extend(cols(&c));
                    Side::Made { by, text: self.written(from), of }
                }
            };
        }
        self.depth -= 1;
        s
    }

    fn written(&self, from: usize) -> String {
        let mut out = String::new();
        for t in &self.t[from..self.i.min(self.t.len())] {
            let last = out.chars().last().unwrap_or(' ');
            let piece = t.to_string();
            let glue = piece.starts_with([')', ',', '.', '(']) || last == '(' || last == '.' || out.is_empty() || piece.starts_with("->") || last == '>' || piece == "::" || last == ':';
            if !glue {
                out.push(' ');
            }
            out.push_str(&piece);
        }
        out
    }

    fn one(&mut self, b: usize) -> Side {
        let from = self.i;
        let Some(t) = self.peek().cloned() else { return Side::Value(None) };
        match t {
            Tok::Param => {
                self.i += 1;
                Side::Value(None)
            }
            Tok::Number(n) => {
                self.i += 1;
                Side::Value(Some(n))
            }
            Tok::Text(s) => {
                self.i += 1;
                Side::Value(Some(s))
            }
            Tok::Hole => {
                self.i += 1;
                Side::Hole
            }
            Tok::Sign("-" | "+") => {
                self.i += 1;
                self.one(b)
            }
            Tok::Sign("*") => {
                self.i += 1;
                Side::Value(None)
            }
            Tok::Sign("(") => {
                self.i += 1;
                if self.is("SELECT") || self.is("WITH") {
                    self.select(Some(b));
                    self.close();
                    return Side::Rows;
                }
                let s = self.side(b);
                if self.sign(",") {
                    self.close();
                    return Side::Made { by: "row".into(), text: String::new(), of: Vec::new() };
                }
                if !self.mark(")") {
                    self.close();
                    return Side::Made { by: "?".into(), text: String::new(), of: cols(&s) };
                }
                s
            }
            Tok::Word(w, quoted) => {
                let up = if quoted { String::new() } else { w.to_ascii_uppercase() };
                if up == "CASE" {
                    let mut of = Vec::new();
                    self.i += 1;
                    let mut depth = 1;
                    while self.i < self.t.len() && depth > 0 {
                        match self.word_at(self.i).as_deref() {
                            Some("CASE") => depth += 1,
                            Some("END") => depth -= 1,
                            Some("SELECT") => {
                                self.select(Some(b));
                                continue;
                            }
                            _ => {}
                        }
                        self.i += 1;
                    }
                    of.clear();
                    return Side::Made { by: "case".into(), text: String::new(), of };
                }
                if matches!(up.as_str(), "NULL" | "TRUE" | "FALSE" | "CURRENT_TIMESTAMP" | "CURRENT_DATE" | "CURRENT_TIME" | "DEFAULT") {
                    self.i += 1;
                    return Side::Value(Some(up.to_ascii_lowercase()));
                }
                if up == "INTERVAL" || up == "DISTINCT" || up == "BINARY" {
                    self.i += 1;
                    return self.one(b);
                }
                if ENDS.contains(&up.as_str()) {
                    return Side::Value(None);
                }
                self.i += 1;
                if self.sign("(") && !quoted {
                    return self.call(b, &w, from);
                }
                if matches!((up.as_str(), self.peek()), ("DATE" | "TIMESTAMP" | "TIME", Some(Tok::Text(_)))) {
                    self.i += 1;
                    return Side::Value(None);
                }
                let mut parts = vec![w];
                while self.sign(".") {
                    self.i += 1;
                    match self.peek() {
                        Some(Tok::Word(w, _)) => parts.push(w.clone()),
                        Some(Tok::Hole) => {
                            self.i += 1;
                            return Side::Hole;
                        }
                        Some(Tok::Sign("*")) => {}
                        _ => break,
                    }
                    self.i += 1;
                }
                let name = parts.pop().unwrap_or_default();
                Side::Col(Col { table: parts.pop(), name })
            }
            Tok::Sign(_) => Side::Value(None),
        }
    }

    fn call(&mut self, b: usize, name: &str, from: usize) -> Side {
        self.i += 1;
        let mut of = Vec::new();
        let mut hole = false;
        while self.i < self.t.len() && !self.mark(")") {
            if self.is("SELECT") {
                self.select(Some(b));
                continue;
            }
            let at = self.i;
            let s = self.side(b);
            hole |= s == Side::Hole;
            of.extend(cols(&s));
            if self.i == at {
                self.i += 1;
            }
        }
        if self.eat("FILTER") || self.eat("OVER") {
            if self.mark("(") {
                self.close();
            } else {
                self.i += 1;
            }
        }
        match (of.is_empty(), hole) {
            (true, true) => Side::Hole,
            (true, false) if !TOTALS.contains(&name.to_ascii_lowercase().as_str()) => Side::Value(None),
            _ => Side::Made { by: name.to_ascii_lowercase(), text: self.written(from), of },
        }
    }

    // ---- statements ---------------------------------------------------------

    fn with(&mut self) {
        self.eat("RECURSIVE");
        loop {
            let Some(name) = self.name() else { break };
            self.made.push(name.to_ascii_lowercase());
            if self.mark("(") {
                self.close();
            }
            self.eat("AS");
            let _ = self.eats(&["NOT", "MATERIALIZED"]) || self.eat("MATERIALIZED");
            if self.mark("(") {
                self.statement_in(None);
                self.close();
            }
            if !self.mark(",") {
                break;
            }
        }
    }

    fn select(&mut self, within: Option<usize>) {
        self.depth += 1;
        if self.depth > 60 {
            self.i = self.t.len();
            self.depth -= 1;
            return;
        }
        if self.eat("WITH") {
            self.with();
        }
        if self.mark("(") {
            self.select(within);
            self.mark(")");
        }
        if self.eat("SELECT") {
            let b = self.blocks.len();
            self.blocks.push(Block { within, ..Block::default() });
            self.picks(b);
            if self.eat("FROM") {
                self.from(b);
            }
            self.rest(b);
        }
        for w in ["UNION", "INTERSECT", "EXCEPT"] {
            if self.eat(w) {
                let _ = self.eat("ALL") || self.eat("DISTINCT");
                self.select(within);
                break;
            }
        }
        self.depth -= 1;
    }

    fn picks(&mut self, b: usize) {
        let distinct = self.eat("DISTINCT");
        let _ = self.eat("ALL");
        if self.eat("TOP") {
            self.i += 1;
            self.blocks[b].limit = Some(Limit::Some);
        }
        let mut totals = true;
        let mut any = false;
        loop {
            let from = self.i;
            let s = self.side(b);
            if self.i == from {
                if self.done() || self.is("FROM") || self.sign(")") {
                    break;
                }
                self.i += 1;
            }
            // `a = b AS same`, or anything else up to the next one.
            let mut depth = 0;
            while !self.done() && !(depth == 0 && (self.sign(",") || self.is("FROM") || self.sign(")"))) {
                depth += self.sign("(") as i32 - self.sign(")") as i32;
                self.i += 1;
            }
            any = true;
            totals &= matches!(&s, Side::Made { by, text, .. } if TOTALS.contains(&by.as_str()) || TOTALS.iter().any(|t| text.to_ascii_lowercase().contains(&format!("{t}("))));
            self.blocks[b].picks.extend(cols(&s));
            if !self.mark(",") {
                break;
            }
        }
        self.blocks[b].totals = any && totals && !distinct;
    }

    fn from(&mut self, b: usize) {
        let mut after = false;
        loop {
            let _ = self.eat("ONLY") || self.eat("LATERAL");
            if self.mark("(") {
                if self.is("SELECT") || self.is("WITH") || self.is("VALUES") {
                    self.select(Some(b));
                    self.close();
                } else {
                    // `(a JOIN b)`
                    self.from(b);
                    self.mark(")");
                }
                self.alias();
            } else if let Some(name) = self.name() {
                if self.mark("(") {
                    // `json_each(…)`
                    self.close();
                    self.alias();
                } else {
                    let alias = self.alias().unwrap_or_else(|| name.clone());
                    if name.contains(HOLE) {
                        self.blocks[b].open = true;
                    } else if !self.made.contains(&name.to_ascii_lowercase()) {
                        self.blocks[b].from.push(From { name, alias, after });
                    }
                }
            } else {
                break;
            }
            while self.eat("INDEXED") || self.eat("FORCE") || self.eat("USE") {
                let _ = self.eat("BY") || self.eat("INDEX");
                if self.mark("(") {
                    self.close();
                } else {
                    self.i += 1;
                }
            }
            if self.eat("ON") {
                let c = self.cond(b);
                self.add(b, c);
            } else if self.eat("USING") && self.mark("(") {
                while let Some(name) = self.name() {
                    let last = self.blocks[b].from.len();
                    if last >= 2 {
                        let side = |f: &From| Side::Col(Col { table: Some(f.alias.clone()), name: name.clone() });
                        let (l, r) = (side(&self.blocks[b].from[last - 2]), side(&self.blocks[b].from[last - 1]));
                        self.blocks[b].cond.push(Cond::Test { left: l, cmp: Cmp::Eq, right: r });
                    }
                    if !self.mark(",") {
                        break;
                    }
                }
                self.mark(")");
            }
            if self.mark(",") {
                after = false;
                continue;
            }
            after = self.is("LEFT") || self.is("FULL");
            let from = self.i;
            while ["NATURAL", "LEFT", "RIGHT", "FULL", "INNER", "OUTER", "CROSS"].iter().any(|w| self.is(w)) {
                self.i += 1;
            }
            if !self.eat("JOIN") && !self.eat("STRAIGHT_JOIN") {
                self.i = from;
                break;
            }
        }
        // A piece of the program in the middle: joins, conditions, anything.
        while matches!(self.peek(), Some(Tok::Hole)) {
            self.i += 1;
            self.blocks[b].open = true;
        }
    }

    fn alias(&mut self) -> Option<String> {
        let said = self.eat("AS");
        let name = match self.peek() {
            Some(Tok::Word(w, q)) if *q || said || !ENDS.contains(&w.to_ascii_uppercase().as_str()) => w.clone(),
            _ => return None,
        };
        self.i += 1;
        if self.sign("(") && said {
            self.i += 1;
            self.close();
        }
        Some(name)
    }

    fn add(&mut self, b: usize, c: Cond) {
        match c {
            Cond::And(all) => all.into_iter().for_each(|c| self.add(b, c)),
            Cond::Hole => self.blocks[b].open = true,
            c => self.blocks[b].cond.push(c),
        }
    }

    fn rest(&mut self, b: usize) {
        if self.eat("WHERE") {
            let c = self.cond(b);
            self.add(b, c);
        }
        while !self.done() && !self.sign(")") {
            if self.eats(&["GROUP", "BY"]) {
                loop {
                    let s = self.side(b);
                    self.blocks[b].group.push(s);
                    if !self.mark(",") {
                        break;
                    }
                }
                self.blocks[b].totals = false;
            } else if self.eats(&["ORDER", "BY"]) {
                loop {
                    let s = self.side(b);
                    let desc = self.eat("DESC");
                    self.eat("ASC");
                    if self.eat("NULLS") {
                        self.i += 1;
                    }
                    self.blocks[b].order.push((s, desc));
                    if !self.mark(",") {
                        break;
                    }
                }
            } else if self.eat("LIMIT") || self.eat("FETCH") {
                let _ = self.eat("FIRST") || self.eat("NEXT");
                let n = if let Some(Tok::Number(n)) = self.peek() { n.parse().ok() } else { None };
                self.blocks[b].limit = Some(n.map_or(Limit::Some, Limit::Rows));
                self.side(b);
            } else if self.eat("HAVING") {
                self.cond(b);
            } else if self.is("UNION") || self.is("INTERSECT") || self.is("EXCEPT") || self.is("ON") {
                break;
            } else {
                self.blocks[b].open |= matches!(self.peek(), Some(Tok::Hole));
                self.i += 1;
            }
        }
    }

    fn statement_in(&mut self, within: Option<usize>) -> Option<(Verb, String, Vec<String>)> {
        if self.eat("WITH") {
            self.with();
        }
        if self.is("SELECT") || self.sign("(") {
            self.select(within);
            return Some((Verb::Select, String::new(), Vec::new()));
        }
        if self.eat("INSERT") || self.eat("REPLACE") {
            let mut verb = if self.word_at(self.i - 1).as_deref() == Some("REPLACE") { Verb::Upsert } else { Verb::Insert };
            if self.eat("OR") {
                verb = if self.is("REPLACE") { Verb::Upsert } else { verb };
                self.i += 1;
            }
            self.eat("IGNORE");
            self.eat("INTO");
            let table = self.name()?;
            self.alias();
            if self.mark("(") {
                self.close();
            }
            if self.is("SELECT") || self.is("WITH") {
                self.select(within);
            }
            while !self.done() {
                if self.eats(&["DO", "UPDATE"]) || self.eats(&["DUPLICATE", "KEY"]) {
                    verb = Verb::Upsert;
                }
                self.i += 1;
            }
            return Some((verb, table, Vec::new()));
        }
        if self.eat("UPDATE") {
            if self.eat("OR") {
                self.i += 1;
            }
            self.eat("ONLY");
            let table = self.name()?;
            let alias = self.alias().unwrap_or_else(|| table.clone());
            let b = self.blocks.len();
            self.blocks.push(Block { within, from: vec![From { name: table.clone(), alias, after: false }], ..Block::default() });
            let mut sets = Vec::new();
            if self.eat("SET") {
                loop {
                    if let Some(c) = self.name() {
                        sets.push(c);
                    }
                    if self.mark("=") {
                        self.side(b);
                    } else {
                        self.blocks[b].open |= matches!(self.peek(), Some(Tok::Hole));
                    }
                    if !self.mark(",") {
                        break;
                    }
                }
            }
            if self.eat("FROM") {
                self.from(b);
            }
            self.rest(b);
            return Some((Verb::Update, table, sets));
        }
        if self.eat("DELETE") {
            self.eat("FROM");
            let table = self.name()?;
            let alias = self.alias().unwrap_or_else(|| table.clone());
            let b = self.blocks.len();
            self.blocks.push(Block { within, from: vec![From { name: table.clone(), alias, after: false }], ..Block::default() });
            if self.eat("USING") {
                self.from(b);
            }
            self.rest(b);
            return Some((Verb::Delete, table, Vec::new()));
        }
        None
    }

    // ---- definitions --------------------------------------------------------

    fn define(&mut self, out: &mut Vec<Define>) {
        if self.eat("CREATE") {
            let _ = self.eats(&["OR", "REPLACE"]);
            while self.eat("TEMP") || self.eat("TEMPORARY") || self.eat("GLOBAL") || self.eat("UNLOGGED") {}
            let special = self.eat("VIRTUAL");
            let unique = self.eat("UNIQUE");
            let _ = self.eat("CLUSTERED") || self.eat("NONCLUSTERED") || self.eat("FULLTEXT") || self.eat("SPATIAL");
            if self.eat("TABLE") {
                let exists = self.eats(&["IF", "NOT", "EXISTS"]);
                let Some(name) = self.name() else { return };
                if special {
                    self.eat("USING");
                    let module = self.name();
                    out.push(Define::Table { name, cols: Vec::new(), keys: Vec::new(), foreign: Vec::new(), special: module, exists });
                } else if self.mark("(") {
                    self.table(name, out, exists);
                }
            } else if self.eat("INDEX") {
                self.eat("CONCURRENTLY");
                let exists = self.eats(&["IF", "NOT", "EXISTS"]);
                let name = if self.is("ON") { String::new() } else { self.name().unwrap_or_default() };
                if !self.eat("ON") {
                    return;
                }
                self.eat("ONLY");
                let Some(table) = self.name() else { return };
                if self.eat("USING") {
                    self.i += 1;
                }
                if self.mark("(") {
                    let on = self.keys();
                    let mut partial = false;
                    while !self.done() {
                        partial |= self.is("WHERE");
                        self.i += 1;
                    }
                    out.push(Define::Index { name, table, on, unique, partial, exists });
                }
            }
        } else if self.eats(&["ALTER", "TABLE"]) {
            self.eat("ONLY");
            self.eats(&["IF", "EXISTS"]);
            let Some(table) = self.name() else { return };
            loop {
                if self.eats(&["RENAME", "TO"]) {
                    if let Some(to) = self.name() {
                        out.push(Define::Rename(table.clone(), to));
                    }
                } else if self.eat("ADD") {
                    let (mut keys, mut foreign) = Default::default();
                    if !self.constraint(&mut keys, &mut foreign, &table, out) {
                        self.eat("COLUMN");
                        self.eats(&["IF", "NOT", "EXISTS"]);
                        if let Some(col) = self.column() {
                            out.push(Define::Column { table: table.clone(), col });
                        }
                    }
                    for (on, primary) in keys {
                        let on = on.into_iter().map(|text| Key { text, plain: true }).collect();
                        out.push(Define::Index { name: if primary { "primary key" } else { "unique" }.into(), table: table.clone(), on, unique: true, partial: false, exists: false });
                    }
                }
                while !self.done() && !self.sign(",") {
                    if self.mark("(") {
                        self.close();
                    } else {
                        self.i += 1;
                    }
                }
                if !self.mark(",") {
                    break;
                }
            }
        } else if self.eat("DROP") {
            let index = self.eat("INDEX");
            if index || self.eat("TABLE") {
                self.eat("CONCURRENTLY");
                self.eats(&["IF", "EXISTS"]);
                if let Some(name) = self.name() {
                    out.push(if index { Define::DropIndex(name) } else { Define::DropTable(name) });
                }
            }
        }
    }

    /// The columns of an index, up to its closing parenthesis.
    fn keys(&mut self) -> Vec<Key> {
        let mut out = Vec::new();
        self.blocks.push(Block::default());
        while self.i < self.t.len() && !self.mark(")") {
            let from = self.i;
            let s = self.side(0);
            if self.i > from {
                out.push(match s {
                    Side::Col(c) => Key { text: c.name, plain: true },
                    _ => Key { text: self.written(from), plain: false },
                });
            }
            // `DESC`, an operator class, the length of a prefix.
            while self.i < self.t.len() && !self.sign(",") && !self.sign(")") {
                self.i += 1;
            }
            self.mark(",");
        }
        self.blocks.pop();
        out
    }

    fn table(&mut self, name: String, out: &mut Vec<Define>, exists: bool) {
        let (mut cols, mut keys, mut foreign) = (Vec::new(), Vec::new(), Vec::new());
        while self.i < self.t.len() && !self.mark(")") {
            if !self.constraint(&mut keys, &mut foreign, &name, out) {
                match self.column() {
                    Some(c) => cols.push(c),
                    None => self.i += 1,
                }
            }
            while self.i < self.t.len() && !self.sign(",") && !self.sign(")") {
                if self.mark("(") {
                    self.close();
                } else {
                    self.i += 1;
                }
            }
            self.mark(",");
        }
        out.insert(0, Define::Table { name, cols, keys, foreign, special: None, exists });
    }

    fn constraint(&mut self, keys: &mut Vec<(Vec<String>, bool)>, foreign: &mut Vec<Vec<String>>, table: &str, out: &mut Vec<Define>) -> bool {
        let from = self.i;
        if self.eat("CONSTRAINT") {
            self.name();
        }
        let list = |p: &mut P| {
            while !p.done() && !p.sign("(") {
                p.i += 1;
            }
            p.mark("(");
            p.keys()
        };
        let names = |k: Vec<Key>| k.into_iter().map(|k| k.text).collect::<Vec<String>>();
        if self.eats(&["PRIMARY", "KEY"]) {
            keys.push((names(list(self)), true));
        } else if self.eat("UNIQUE") {
            keys.push((names(list(self)), false));
        } else if self.eats(&["FOREIGN", "KEY"]) {
            foreign.push(names(list(self)));
        } else if matches!(self.word_at(self.i).as_deref(), Some("KEY" | "INDEX")) && matches!(self.t.get(self.i + 1), Some(Tok::Word(..) | Tok::Sign("("))) {
            // `KEY name (a, b)` of MySQL; a column may also be named `key`.
            let named = matches!(self.t.get(self.i + 2), Some(Tok::Sign("("))) && !matches!(self.word_at(self.i + 1).as_deref(), Some("VARCHAR" | "CHAR" | "DECIMAL"));
            if !named && !matches!(self.t.get(self.i + 1), Some(Tok::Sign("("))) {
                self.i = from;
                return false;
            }
            let on = list(self);
            out.push(Define::Index { name: "key".into(), table: table.to_owned(), on, unique: false, partial: false, exists: false });
        } else if self.is("CHECK") || self.is("EXCLUDE") || self.is("LIKE") {
            self.i += 1;
        } else {
            self.i = from;
            return false;
        }
        true
    }

    fn column(&mut self) -> Option<Column> {
        let name = match self.peek()? {
            Tok::Word(w, _) => w.clone(),
            _ => return None,
        };
        self.i += 1;
        let mut c = Column { name, ..Column::default() };
        if let Some(Tok::Word(w, _)) = self.peek() {
            c.ty = w.to_ascii_lowercase();
        }
        while !self.done() && !self.sign(",") && !self.sign(")") {
            if self.eats(&["PRIMARY", "KEY"]) {
                c.primary = true;
            } else if self.eat("UNIQUE") {
                c.unique = true;
            } else if self.eat("REFERENCES") {
                c.refers = self.name();
            } else if self.mark("(") {
                self.close();
            } else {
                self.i += 1;
            }
        }
        Some(c)
    }
}

const TOTALS: &[&str] = &["count", "sum", "min", "max", "avg", "total", "group_concat", "array_agg", "json_agg", "string_agg", "bool_or", "bool_and", "jsonb_agg", "json_group_array"];

/// The columns a side is made of.
pub fn cols(s: &Side) -> Vec<Col> {
    match s {
        Side::Col(c) => vec![c.clone()],
        Side::Made { of, .. } => of.clone(),
        _ => Vec::new(),
    }
}

impl fmt::Display for Tok {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tok::Word(w, true) => write!(f, "\"{w}\""),
            Tok::Word(w, false) | Tok::Number(w) => f.write_str(w),
            Tok::Text(t) => write!(f, "'{}'", t.replace('\'', "''")),
            Tok::Param => f.write_str("?"),
            Tok::Hole => f.write_str("…"),
            Tok::Sign(s) => f.write_str(s),
        }
    }
}

/// Everything a text says: what it asks, and what it defines.
pub fn read(sql: &str) -> (Vec<Statement>, Vec<Define>) {
    let mut p = P::new(sql);
    let (mut asks, mut defines) = (Vec::new(), Vec::new());
    while p.i < p.t.len() {
        let from = p.i;
        let _ = p.eat("EXPLAIN");
        p.blocks.clear();
        p.made.clear();
        p.depth = 0;
        match p.statement_in(None) {
            Some((verb, into, sets)) => asks.push(Statement { verb, into, sets, blocks: std::mem::take(&mut p.blocks) }),
            None => {
                let mut some = Vec::new();
                p.define(&mut some);
                defines.extend(some);
            }
        }
        while p.i < p.t.len() && !p.sign(";") {
            p.i += 1;
        }
        p.mark(";");
        if p.i == from {
            p.i += 1;
        }
    }
    (asks, defines)
}

/// Is this text a statement of SQL, and not a sentence?
pub fn looks(text: &str) -> bool {
    let mut words = text.trim_start_matches(|c: char| c.is_whitespace() || c == '(').split(|c: char| c.is_whitespace() || c == '(').filter(|w| !w.is_empty());
    let first = words.next().unwrap_or("").to_ascii_uppercase();
    let upper = |w: &str| text.split(|c: char| !c.is_alphanumeric()).any(|x| x.eq_ignore_ascii_case(w));
    match first.as_str() {
        "SELECT" => upper("FROM"),
        "WITH" => upper("AS") && upper("SELECT"),
        "INSERT" | "REPLACE" => upper("INTO") && (upper("VALUES") || upper("SELECT")) || text.contains("INSERT INTO"),
        "UPDATE" => upper("SET"),
        "DELETE" => upper("FROM"),
        "CREATE" | "ALTER" | "DROP" => words.take(5).any(|w| ["TABLE", "INDEX"].contains(&w.to_ascii_uppercase().as_str())),
        _ => first.starts_with("--") && text.lines().any(|l| looks_line(l)),
    }
}

fn looks_line(l: &str) -> bool {
    let up = l.trim_start().to_ascii_uppercase();
    ["SELECT ", "CREATE TABLE", "CREATE INDEX", "CREATE UNIQUE INDEX", "ALTER TABLE", "INSERT INTO", "UPDATE ", "DELETE FROM"].iter().any(|w| up.starts_with(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(sql: &str) -> Statement {
        read(sql).0.remove(0)
    }

    #[test]
    fn conditions_are_read_apart() {
        let q = one("SELECT id FROM touches t WHERE t.contact_id=? AND status IN ('sent','done') AND created_at LIKE ? ORDER BY created_at DESC LIMIT 20");
        let b = &q.blocks[0];
        assert_eq!((b.from[0].name.as_str(), b.from[0].alias.as_str()), ("touches", "t"));
        let cmp: Vec<Cmp> = b.cond.iter().map(|c| if let Cond::Test { cmp, .. } = c { *cmp } else { panic!("{c:?}") }).collect();
        assert_eq!(cmp, [Cmp::Eq, Cmp::In, Cmp::Like]);
        assert_eq!((b.order.len(), b.order[0].1, b.limit), (1, true, Some(Limit::Rows(20))));
    }

    #[test]
    fn functions_around_columns_are_kept_as_written() {
        let q = one("SELECT 1 FROM inbound WHERE json_extract(payload,'$.id')=? OR lower(email) = lower(?)");
        let Cond::Or(any) = &q.blocks[0].cond[0] else { panic!() };
        let text = |c: &Cond| if let Cond::Test { left: Side::Made { text, .. }, .. } = c { text.clone() } else { panic!("{c:?}") };
        assert_eq!((text(&any[0]), text(&any[1])), ("json_extract(payload, '$.id')".into(), "lower(email)".into()));
    }

    #[test]
    fn subqueries_and_names_of_with_are_blocks() {
        let q = one("WITH late AS (SELECT * FROM orders WHERE due < ?) SELECT count(*) FROM late JOIN users u ON u.id = late.user_id WHERE u.id IN (SELECT user_id FROM bans)");
        let from: Vec<Vec<&str>> = q.blocks.iter().map(|b| b.from.iter().map(|f| f.name.as_str()).collect()).collect();
        assert_eq!(from, [vec!["orders"], vec!["users"], vec!["bans"]]);
        assert!(q.blocks[1].totals && q.blocks[2].within == Some(1));
    }

    #[test]
    fn what_the_program_adds_leaves_the_block_open() {
        assert!(one(&format!("SELECT * FROM a WHERE {HOLE}")).blocks[0].open);
        assert!(one(&format!("SELECT * FROM a {HOLE}")).blocks[0].open);
        assert!(!one(&format!("SELECT * FROM a WHERE x IN ({HOLE}) AND y = {HOLE} LIMIT {HOLE}")).blocks[0].open);
    }

    #[test]
    fn definitions_give_columns_and_keys() {
        let (_, d) = read("CREATE TABLE IF NOT EXISTS t (id INTEGER PRIMARY KEY, a TEXT NOT NULL DEFAULT '{}', b NUMERIC(10,2), UNIQUE(a, b), FOREIGN KEY (a) REFERENCES z(id)); CREATE UNIQUE INDEX i ON t(a DESC, lower(b)) WHERE a > 1; ALTER TABLE t ADD COLUMN c TEXT UNIQUE");
        let Define::Table { cols, keys, foreign, exists, .. } = &d[0] else { panic!("{d:?}") };
        assert_eq!(cols.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["id", "a", "b"]);
        assert!(cols[0].primary && keys == &[(vec!["a".to_owned(), "b".to_owned()], false)] && foreign.len() == 1 && *exists);
        assert!(matches!(&d[1], Define::Index { on, unique: true, partial: true, exists: false, .. } if on[1].text == "lower(b)" && !on[1].plain));
        assert!(matches!(&d[2], Define::Column { col, .. } if col.unique));
    }

    #[test]
    fn sentences_are_not_statements() {
        assert!(looks("SELECT a FROM b") && looks("\n  insert into t(a) values (?)"));
        assert!(!looks("Select an item") && !looks("Update your profile") && !looks("Delete this"));
    }
}
