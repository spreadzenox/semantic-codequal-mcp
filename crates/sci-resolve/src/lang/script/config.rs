//! `package.json` and `tsconfig.json`: how a project names its own modules.
use super::{bare, join, package_of, untyped};
use crate::unit::{Ex, Name, Unit};
use sci_uast::{Lang, Op};

/// The little JSON these files need, comments and trailing commas allowed.
#[derive(Clone, Debug, PartialEq)]
enum Json {
    Other,
    Text(String),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> &Json {
        match self {
            Json::Map(all) => all.iter().find(|(k, _)| k == key).map_or(&Json::Other, |(_, v)| v),
            _ => &Json::Other,
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Json::Text(text) => Some(text),
            _ => None,
        }
    }

    fn entries(&self) -> &[(String, Json)] {
        match self {
            Json::Map(all) => all,
            _ => &[],
        }
    }

    /// Every text inside, in order.
    fn texts(&self, out: &mut Vec<String>) {
        match self {
            Json::Text(text) => out.push(text.clone()),
            Json::List(all) => all.iter().for_each(|j| j.texts(out)),
            Json::Map(all) => all.iter().for_each(|(_, j)| j.texts(out)),
            Json::Other => {}
        }
    }
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn space(&mut self) {
        loop {
            let rest = &self.text[self.at..];
            let blank = rest.len() - rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',' || c == '\u{feff}').len();
            self.at += blank;
            let rest = &rest[blank..];
            self.at += if rest.starts_with("//") {
                rest.find('\n').unwrap_or(rest.len())
            } else if rest.starts_with("/*") {
                rest.find("*/").map_or(rest.len(), |e| e + 2)
            } else {
                return;
            };
        }
    }

    fn string(&mut self) -> String {
        let mut out = String::new();
        self.at += 1;
        let mut chars = self.text[self.at..].char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    self.at += i + 1;
                    return out;
                }
                '\\' => out.extend(chars.next().map(|c| c.1)),
                _ => out.push(c),
            }
        }
        self.at = self.text.len();
        out
    }

    fn value(&mut self, depth: u32) -> Json {
        self.space();
        let first = self.text[self.at..].chars().next();
        match first {
            Some('"') => Json::Text(self.string()),
            Some(open @ ('{' | '[')) if depth < 40 => {
                self.at += 1;
                let (mut map, mut list) = (Vec::new(), Vec::new());
                loop {
                    self.space();
                    match self.text[self.at..].chars().next() {
                        None => break,
                        Some('}' | ']') => {
                            self.at += 1;
                            break;
                        }
                        Some('"') if open == '{' => {
                            let key = self.string();
                            self.space();
                            if self.text[self.at..].starts_with(':') {
                                self.at += 1;
                            }
                            map.push((key, self.value(depth + 1)));
                        }
                        Some(_) if open == '{' => self.at = self.text.len(),
                        Some(_) => list.push(self.value(depth + 1)),
                    }
                }
                if open == '{' { Json::Map(map) } else { Json::List(list) }
            }
            Some(c) => {
                let rest = &self.text[self.at..];
                let end = rest.find([',', '}', ']', '\n']).unwrap_or(rest.len());
                self.at += end.max(c.len_utf8());
                Json::Other
            }
            None => Json::Other,
        }
    }
}

/// Kinds of facts, each an export of the unit: what is written, then where to look.
pub const PACKAGE: &str = "package:";
pub const PATHS: &str = "paths:";
pub const EXTENDS: &str = "extends:";
pub const TYPES: &str = "types:";

pub fn wanted(name: &str) -> bool {
    name == "package.json" || (name.starts_with("tsconfig") || name.starts_with("jsconfig")) && name.ends_with(".json")
}

/// The facts of one file, as a unit without code.
pub fn read(path: &str, text: &str) -> Unit {
    let json = Reader { text, at: 0 }.value(0);
    let dir = super::super::dir(path);
    let mut exports: Vec<(Name, Ex)> = Vec::new();
    let mut stars = Vec::new();
    let mut say = |kind: &str, what: &str, places: Vec<String>| {
        let places = places.into_iter().map(|p| Ex::Exact(Op::Str, p.into())).collect();
        exports.push((format!("{kind}{what}").into(), Ex::Tuple(places)));
    };
    if path.ends_with("package.json") {
        let library = package_of(path).is_some();
        if let Some(name) = json.get("name").text().map(untyped) {
            let mut places = Vec::new();
            for key in ["source", "types", "typings", "module", "main"] {
                json.get(key).texts(&mut places);
            }
            let exported = json.get("exports");
            let subs = exported.entries().iter().any(|(k, _)| k.starts_with('.'));
            if subs {
                exported.get(".").texts(&mut places);
            } else {
                exported.texts(&mut places);
            }
            let mut all = sources(dir, &places);
            let usual: &[&str] = if library { &["index"] } else { &["src/index", "index", "lib/index", "src/main", "src"] };
            all.extend(usual.iter().map(|p| join(dir, p)));
            say(PACKAGE, &name, all);
            for (sub, target) in exported.entries().iter().filter(|(k, _)| k.starts_with("./")) {
                let mut places = Vec::new();
                target.texts(&mut places);
                say(PACKAGE, &format!("{name}{}", &sub[1..]), sources(dir, &places));
            }
            say(PACKAGE, &format!("{name}/*"), ["*", "src/*", "lib/*"].map(|p| join(dir, p)).to_vec());
        }
        for key in ["dependencies", "devDependencies", "peerDependencies"] {
            stars.extend(json.get(key).entries().iter().map(|(k, _)| Name::from(k.as_str())));
        }
    } else {
        let options = json.get("compilerOptions");
        let base = options.get("baseUrl").text().map(|b| join(dir, b));
        for (pattern, targets) in options.get("paths").entries() {
            let mut places = Vec::new();
            targets.texts(&mut places);
            let from = base.as_deref().unwrap_or(dir);
            say(PATHS, pattern, places.iter().map(|p| bare(&join(from, p)).to_owned()).collect());
        }
        let mut types = Vec::new();
        options.get("types").texts(&mut types);
        types.iter().for_each(|t| say(TYPES, t, vec![]));
        if let Some(base) = &base {
            say(PATHS, "*", vec![join(base, "*")]);
        }
        let mut above = Vec::new();
        json.get("extends").texts(&mut above);
        for one in above.iter().filter(|a| a.starts_with('.')) {
            say(EXTENDS, &join(dir, one), vec![]);
        }
    }
    Unit {
        manifest: true,
        exports,
        uses: stars.clone(),
        stars,
        ..Unit::new(Lang::TypeScript, path, "", true)
    }
}

/// Modules `places` may have been built from: `dist/x.js` comes from `src/x.ts`.
fn sources(dir: &str, places: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for place in places {
        let place = place.trim_start_matches("./");
        if place.ends_with(".css") || place.ends_with(".json") {
            continue;
        }
        let whole = bare(place);
        let whole = whole.strip_suffix(".d").unwrap_or(whole);
        let mut tries = vec![whole.to_owned()];
        let parts: Vec<&str> = whole.split('/').collect();
        for skip in 1..parts.len().min(4) {
            let tail = parts[skip..].join("/");
            tries.push(format!("src/{tail}"));
            tries.push(tail);
        }
        for one in tries {
            let one = join(dir, &one);
            if !out.contains(&one) {
                out.push(one);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_commas() {
        let unit = read(
            "app/tsconfig.json",
            "{ // c\n \"compilerOptions\": { \"baseUrl\": \".\", /* d */ \"paths\": { \"@/*\": [\"./src/*\",], }, \"strict\": true } }",
        );
        assert_eq!(&*unit.exports[0].0, "paths:@/*");
        assert_eq!(unit.exports[0].1, Ex::Tuple(vec![Ex::Exact(Op::Str, "app/src/*".into())].into()));
        for broken in ["", "{", "{\"a", "[1,", "{a:1}", "\"\\", "{\"exports\":[{\"a\""] {
            read("package.json", broken);
        }
    }
}
