//! A class of Java, written back as Java.
use crate::class::*;
use crate::Out;

/// Reads the types of a signature: `Ljava/util/List<+TT;>;`.
struct Types<'a> {
    of: &'a Class,
    s: &'a [u8],
    at: usize,
    out: &'a mut Out,
}

impl Types<'_> {
    fn peek(&self) -> u8 {
        self.s.get(self.at).copied().unwrap_or(0)
    }

    fn next(&mut self) -> u8 {
        let c = self.peek();
        self.at += 1;
        c
    }

    fn until(&mut self, stops: &[u8]) -> String {
        let from = self.at.min(self.s.len());
        while self.at < self.s.len() && !stops.contains(&self.s[self.at]) {
            self.at += 1;
        }
        String::from_utf8_lossy(&self.s[from..self.at.min(self.s.len())]).into_owned()
    }

    fn one(&mut self) -> String {
        match self.next() {
            b'B' => "byte".into(),
            b'C' => "char".into(),
            b'D' => "double".into(),
            b'F' => "float".into(),
            b'I' => "int".into(),
            b'J' => "long".into(),
            b'S' => "short".into(),
            b'Z' => "boolean".into(),
            b'V' => "void".into(),
            b'[' => self.one() + "[]",
            b'T' => (self.until(b";"), self.next()).0,
            b'L' => {
                let mut full = self.until(b"<;.");
                self.out.names.insert(full.clone());
                let mut said = self.of.dotted(&full);
                loop {
                    match self.next() {
                        b'<' => said += &self.arguments(),
                        // `Outer<A>.Inner`
                        b'.' => {
                            let name = self.until(b"<;.");
                            full = format!("{full}${name}");
                            said = format!("{said}.{name}");
                        }
                        _ => return said,
                    }
                }
            }
            _ => "java.lang.Object".into(),
        }
    }

    fn arguments(&mut self) -> String {
        let mut out = Vec::new();
        while self.at < self.s.len() && self.peek() != b'>' {
            out.push(match self.peek() {
                b'*' => (self.next(), "?".to_owned()).1,
                b'+' => (self.next(), format!("? extends {}", self.one())).1,
                b'-' => (self.next(), format!("? super {}", self.one())).1,
                _ => self.one(),
            });
        }
        self.next();
        format!("<{}>", out.join(", "))
    }

    /// `<T:Ljava/lang/Object;U::Ljava/util/List<TT;>;>`
    fn parameters(&mut self) -> String {
        if self.peek() != b'<' {
            return String::new();
        }
        self.next();
        let mut out = Vec::new();
        while self.at < self.s.len() && self.peek() != b'>' {
            let mut said = self.until(b":");
            let mut word = " extends ";
            while self.peek() == b':' {
                self.next();
                if self.peek() != b':' {
                    let bound = self.one();
                    if bound != "java.lang.Object" {
                        said = format!("{said}{word}{bound}");
                        word = " & ";
                    }
                }
            }
            out.push(said);
        }
        self.next();
        format!("<{}>", out.join(", "))
    }
}

fn types<'a>(of: &'a Class, s: &'a str, out: &'a mut Out) -> Types<'a> {
    Types { of, s: s.as_bytes(), at: 0, out }
}

fn plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(|c| c == '_' || c == '$' || c.is_alphanumeric())
}

fn seen(flags: u16) -> Option<&'static str> {
    match flags {
        f if f & SYNTHETIC != 0 => None,
        f if f & PUBLIC != 0 => Some("public "),
        f if f & PROTECTED != 0 => Some("protected "),
        _ => None,
    }
}

/// The class `c`, called `name`, with `inside` it what `nested` writes.
pub fn write(c: &Class, name: &str, flags: u16, out: &mut Out, nested: &mut dyn FnMut(&mut Out)) {
    let interface = c.flags & INTERFACE != 0;
    let kind = match c.flags {
        f if f & ANNOTATION != 0 => "@interface",
        _ if interface => "interface",
        f if f & ENUM != 0 => "enum",
        _ => "class",
    };
    let word = |on: bool, word: &'static str| if on { word } else { "" };
    let lone = kind == "class";
    let mut head = format!("public {}{}{}{kind} {name}", word(flags & STATIC != 0 && lone, "static "), word(c.flags & ABSTRACT != 0 && lone, "abstract "), word(c.flags & FINAL != 0 && lone, "final "));
    let (mut above, mut promised) = (String::new(), Vec::new());
    match &c.signature {
        Some(s) => {
            let mut t = types(c, s, out);
            head += &t.parameters();
            above = t.one();
            while t.at < t.s.len() {
                promised.push(t.one());
            }
        }
        None => {
            if !c.above.is_empty() {
                out.names.insert(c.above.clone());
                above = c.dotted(&c.above);
            }
            for i in &c.interfaces {
                out.names.insert(i.clone());
                promised.push(c.dotted(i));
            }
        }
    }
    out.above.extend([&c.above].into_iter().chain(&c.interfaces).filter(|n| !n.is_empty()).cloned());
    if lone && above != "java.lang.Object" && !above.is_empty() {
        head += &format!(" extends {above}");
    }
    if kind == "@interface" {
        promised.clear();
    }
    if !promised.is_empty() {
        head += &format!(" {} {}", if interface { "extends" } else { "implements" }, promised.join(", "));
    }
    out.line(&format!("{head} {{"));
    if kind == "enum" {
        let all: Vec<&str> = c.fields.iter().filter(|f| f.flags & ENUM != 0).map(|f| &*f.name).filter(|n| plain(n)).collect();
        out.line(&format!("{};", all.join(", ")));
    }
    for f in c.fields.iter().filter(|f| f.flags & ENUM == 0 && plain(&f.name)) {
        let Some(seen) = seen(f.flags) else { continue };
        let ty = types(c, f.signature.as_ref().unwrap_or(&f.descriptor), out).one();
        out.line(&format!("{seen}{}{}{ty} {};", word(f.flags & STATIC != 0, "static "), word(f.flags & FINAL != 0, "final "), f.name));
    }
    for m in &c.methods {
        let Some(seen) = seen(m.flags) else { continue };
        let maker = m.name == "<init>";
        // The compiler writes these two for every enum.
        if maker && kind == "enum" || !maker && !plain(&m.name) || kind == "enum" && (m.name == "values" || m.name == "valueOf") {
            continue;
        }
        let mut t = types(c, m.signature.as_ref().unwrap_or(&m.descriptor), out);
        let vars = t.parameters();
        t.next();
        let mut params = Vec::new();
        while t.at < t.s.len() && t.peek() != b')' {
            params.push(t.one());
        }
        t.next();
        let ret = t.one();
        // Without a signature, the first parameter of an inner class is the one around.
        let inner = maker && m.signature.is_none() && flags & STATIC == 0 && c.inner.get(&c.name).is_some_and(|(outer, ..)| !outer.is_empty());
        if inner && !params.is_empty() {
            params.remove(0);
        }
        let last = params.len().wrapping_sub(1);
        if let Some(p) = params.get_mut(last).filter(|_| m.flags & VARARGS != 0) {
            if let Some(one) = p.strip_suffix("[]") {
                *p = format!("{one}...");
            }
        }
        let params: Vec<String> = params.iter().enumerate().map(|(i, p)| format!("{p} p{i}")).collect();
        let open = m.flags & ABSTRACT != 0;
        let words = [word(m.flags & STATIC != 0, "static "), word(open && !interface, "abstract "), word(interface && !open && m.flags & STATIC == 0, "default ")].concat();
        let vars = if vars.is_empty() { vars } else { vars + " " };
        let called = if maker { name.to_owned() } else { format!("{ret} {}", m.name) };
        out.line(&format!("{seen}{words}{vars}{called}({}){}", params.join(", "), if open { ";" } else { " { }" }));
    }
    nested(out);
    out.line("}");
}
