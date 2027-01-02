//! What PHP and Laravel reach without writing the name in full.

use crate::read::Decl;
use crate::{text, Text};
use std::collections::{HashMap, HashSet};

/// Traits and bases that call nothing but names already known.
const PLAIN: [&str; 24] = [
    "SoftDeletes", "HasFactory", "Notifiable", "Queueable", "Dispatchable", "InteractsWithQueue", "SerializesModels", "Authenticatable", "Authorizable", "CanResetPassword", "Macroable", "HasApiTokens",
    "HasRoles", "InteractsWithSockets", "Conditionable", "Model", "Pivot", "Controller", "Exception", "RuntimeException", "ServiceProvider", "HasUuids", "HasUlids", "AuthorizesRequests",
];

/// Spaces that belong to a library: a class written here under one of them
/// takes the place of the class of the library.
const LIBRARIES: [&str; 14] = ["Illuminate", "Laravel", "Symfony", "Doctrine", "Twig", "Monolog", "GuzzleHttp", "League", "Psr", "Carbon", "Composer", "PHPUnit", "Livewire", "Filament"];

pub struct Php {
    /// `'App\\Sensors\\' . $name`: the spaces whose classes are named in two parts.
    spaces: HashSet<String>,
    /// `<x-link.hover>`: what the pages of Laravel ask for.
    pieces: HashSet<String>,
    /// For a trait or a class, what stands with it in the classes that take it.
    beside: HashMap<String, HashSet<String>>,
    /// The traits written here.
    traits: HashSet<String>,
    /// `get_class_methods(Api::class)`, `Api::$order()`: classes whose methods
    /// are reached by a name found on the way.
    searched: HashSet<String>,
    /// `$step = "upgrade" . $version; $step();`: how such names begin.
    begun: HashSet<String>,
    /// Laravel says in full which method answers an address.
    routed: bool,
}

impl Php {
    pub fn new(texts: &[Text]) -> Self {
        let (mut spaces, mut pieces, mut traits, mut beside) = (HashSet::new(), HashSet::new(), HashSet::new(), HashMap::<String, HashSet<String>>::new());
        let (mut searched, mut begun, mut routed) = (HashSet::new(), HashSet::new(), false);
        for t in texts.iter().filter(|t| t.path.ends_with(".php")) {
            spaces.extend(cut_names(&t.text));
            traits.extend(t.text.lines().filter_map(|l| l.trim_start().strip_prefix("trait ")).filter_map(|n| text::words(n).next().map(|w| w.1.to_owned())));
            for (at, _) in t.text.match_indices("<x-") {
                let rest = &t.text[at + 3..];
                pieces.insert(rest[..rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '.' | '_' | ':'))).unwrap_or(rest.len())].to_owned());
            }
            searched.extend(searched_in(&t.text));
            begun.extend(begun_in(&t.text));
            routed |= t.text.contains("Route::");
            let taken = taken(&t.text);
            for one in &taken {
                beside.entry(one.clone()).or_default().extend(taken.iter().filter(|o| *o != one).cloned());
            }
        }
        Self { spaces, pieces, beside, traits, searched, begun, routed }
    }

    pub fn doubt(&self, path: &str, source: &str, decl: &Decl, owner: Option<&str>, ours: impl Fn(&str) -> bool) -> Option<String> {
        let space = source.lines().find_map(|l| l.trim_start().strip_prefix("namespace ")).map_or("", |n| n.trim_end_matches([';', '{', ' ', '\r']));
        if LIBRARIES.contains(&space.split('\\').next().unwrap_or("")) || path.split('/').any(|d| matches!(d.to_ascii_lowercase().as_str(), "overrides" | "polyfill" | "polyfills" | "patches")) {
            return Some("it takes the place of a class of a library, which others call".into());
        }
        if matches!(decl.kind, "class" | "type") {
            if self.spaces.contains(&space.to_ascii_lowercase()) {
                return Some(format!("code here writes `{space}\\` and adds a name to it"));
            }
            if let Some((_, inside)) = path.split_once("View/Components/") {
                let piece = inside.trim_end_matches(".php").split('/').map(kebab).collect::<Vec<_>>().join(".");
                if self.pieces.contains(&piece) || piece.rsplit_once('.').is_some_and(|(up, last)| up.rsplit('.').next() == Some(last) && self.pieces.contains(up)) {
                    return Some(format!("a page asks for `<x-{piece}>`"));
                }
            }
            return None;
        }
        if !decl.member && decl.kind == "function" {
            let next = |rest: &str, b: &str| b.ends_with('_') || rest.starts_with(|c: char| c == '_' || c.is_ascii_digit() || c.is_uppercase());
            if let Some(b) = self.begun.iter().filter(|b| decl.name.strip_prefix(b.as_str()).is_some_and(|r| next(r, b))).min() {
                return Some(format!("code here makes names that begin with `{b}`, and calls them"));
            }
        }
        // `$this->{'_' . $order}()`, `$this->$order()`: methods of its own, by a name made on the way.
        if decl.member {
            let made = source.match_indices("$this->").any(|(at, m)| {
                let rest = &source[at + m.len()..];
                match rest.strip_prefix("{'").or(rest.strip_prefix("{\"")) {
                    Some(name) => decl.name.starts_with(name.split(['\'', '"', '$', '{']).next().unwrap_or("")),
                    None => rest.strip_prefix(['$', '{']).is_some_and(|r| r.trim_start_matches('$').trim_start_matches(|c: char| c.is_alphanumeric() || c == '_').trim_start_matches('}').starts_with('(')),
                }
            });
            if made {
                return Some("its class calls methods by a name made on the way".into());
            }
        }
        if let Some(owner) = owner.filter(|_| decl.member && decl.kind == "function") {
            // Yii, CakePHP and the like find `actionGo` by the address.
            if owner.ends_with("Controller") && decl.public && (!self.routed || decl.name.strip_prefix("action").is_some_and(|r| r.starts_with(char::is_uppercase))) {
                return Some("a controller: an address may ask for it".into());
            }
            if self.searched.contains(owner) || searched_in(source).iter().any(|s| s == "self") {
                return Some(format!("code here calls methods of {owner} by a name found on the way"));
            }
        }
        // `use Validating, UniqueNames;`: one may call what the other gives.
        let owner = owner.filter(|_| decl.member)?;
        let own = if source.contains(&format!("trait {owner}")) { self.beside.get(owner).cloned().unwrap_or_default() } else { taken(source) };
        let mut others: Vec<String> = own.into_iter().filter(|o| !PLAIN.contains(&o.as_str()) && !self.traits.contains(o) && !ours(o)).collect();
        others.sort();
        let other = others.first()?;
        Some(format!("its class also takes {other}, which may call it"))
    }
}

fn begun_in(source: &str) -> Vec<String> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let called = source.match_indices('$').any(|(at, _)| {
        let rest = source[at + 1..].trim_start_matches(word);
        rest.starts_with('(') && !source[..at].ends_with(['>', ':', '$']) && !source[..at].trim_end().ends_with("function")
    });
    if !called && !source.contains("call_user_func($") && !source.contains("call_user_func_array($") && !source.contains("get_defined_functions(") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (at, _) in source.match_indices(['\'', '"']) {
        let rest = &source[at + 1..];
        let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
        let after = &rest[end..];
        let joined = after.starts_with("{$") || after.starts_with('$') || after.strip_prefix(['\'', '"']).is_some_and(|a| a.trim_start().strip_prefix('.').is_some_and(|a| a.trim_start().starts_with('$')));
        if end > 3 && joined {
            out.push(rest[..end].to_owned());
        }
    }
    out
}

fn searched_in(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let own = |w: &str| if matches!(w, "this" | "$this" | "self" | "static" | "__CLASS__") { "self".to_owned() } else { w.to_owned() };
    for call in ["get_class_methods(", "ReflectionClass("] {
        for (at, m) in source.match_indices(call) {
            let given = source[at + m.len()..].split(')').next().unwrap_or("");
            out.extend(text::words(given).map(|w| w.1).filter(|w| *w != "class").last().map(own));
        }
    }
    for (at, _) in source.match_indices("::$") {
        let called = source[at + 3..].trim_start_matches(|c: char| c.is_alphanumeric() || c == '_').starts_with('(');
        let from = source[..at].rfind(|c: char| !text::is_word(c)).map_or(0, |i| i + 1);
        if called && from < at {
            out.push(own(&source[from..at]));
        }
    }
    out
}

/// `LinkHover`: `link-hover`.
fn kebab(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_uppercase() && !out.is_empty() {
            out.push('-');
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// The traits that the classes of a file take: `use A, B;` inside a class.
fn taken(source: &str) -> HashSet<String> {
    let lines = source.lines().filter(|l| l.starts_with([' ', '\t'])).filter_map(|l| l.trim_start().strip_prefix("use ")).filter(|l| !l.contains('('));
    lines.flat_map(|l| l.split([';', '{']).next().unwrap_or("").split(',')).filter_map(|n| text::words(n).last().map(|w| w.1.to_owned())).collect()
}

/// The names of a space cut short, in small letters: what comes before the
/// quote or the variable in `'App\\Sensors\\'`, `"App\\Sensors\\{$name}"`.
fn cut_names(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in source.lines().filter(|l| l.contains('\\') && !l.trim_start().starts_with("use ")) {
        for end in ["\\\\'", "\\\\\"", "\\{", "\\$"] {
            for (at, _) in line.match_indices(end) {
                let from = line[..at].rfind(['\'', '"']).map_or(0, |q| q + 1);
                let name = line[from..at].replace("\\\\", "\\").trim_matches('\\').to_ascii_lowercase();
                if from > 0 && name.contains('\\') && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '\\' | '_')) {
                    out.push(name);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cut_in_two() {
        let cut = |s: &str| cut_names(s);
        assert_eq!(cut(r"$c = 'App\\Sensors\\' . $name;"), [r"app\sensors"]);
        assert_eq!(cut(r#"$c = "\\App\\Jobs\\{$name}";"#), [r"app\jobs"]);
        assert_eq!(cut(r"$c = 'App\\' . $name . 'a\\b';"), Vec::<String>::new());
        assert_eq!(searched_in("Api::$order($a); get_class_methods(Old::class); self::$one; static::$two();"), ["Old", "Api", "self"]);
        assert_eq!(begun_in("$step = 'upgrade'.$v; $step();"), ["upgrade"]);
        assert_eq!(begun_in("$f = \"load_{$v}\"; call_user_func($f);"), ["load_"]);
        assert!(begun_in("echo 'upgrade'.$v; run($v);").is_empty());
        assert_eq!(kebab("LinkHover"), "link-hover");
        assert_eq!(taken("use App\\A;\nclass B {\n    use C, \\D\\E;\n}\n"), HashSet::from(["C".to_owned(), "E".to_owned()]));
    }
}
