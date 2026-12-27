//! Ruby.
use crate::rules::{Rules, BASE};
use crate::unit::{Name, Unit};
use sci_uast::Lang;

pub mod rbs;

pub const RULES: Rules = Rules {
    lang: Lang::Ruby,
    block_scope: false,
    assign_declares: true,
    implicit_this: true,
    shared_module: true,
    constructors: &["initialize"],
    // One table of constants, no module: `link` looks natives up by name.
    natives: [
        "String", "Integer", "Float", "TrueClass", "String", "Array", "Hash", "Set", "Enumerator", "Proc",
    ],
    ..BASE
};

pub const MANIFEST: &str = "Gemfile.lock";

pub fn manifest(path: &str, text: &str) -> Unit {
    let gems = text.lines().filter_map(|l| l.split_whitespace().next());
    Unit { manifest: true, uses: gems.map(Name::from).collect(), ..Unit::new(Lang::Ruby, path, "", false) }
}

/// Gems that a file asks for, or that its name implies.
pub fn uses(path: &str, text: &str) -> Vec<Name> {
    let file = path.rsplit('/').next().unwrap_or("");
    let manifest = file == "Gemfile" || file.ends_with(".gemspec") || file == "metadata.rb";
    let implied = [("Gemfile", "bundler"), ("metadata.rb", "chef"), ("Rakefile", "rake"), ("config.ru", "rack")];
    let mut out: Vec<Name> = implied.iter().filter(|(named, _)| *named == file).map(|(_, gem)| (*gem).into()).collect();
    if file.ends_with(".rake") {
        out.push("rake".into());
    }
    for line in text.lines().map(str::trim_start) {
        let quoted = || line.split(['"', '\'']).nth(1);
        if manifest && (line.starts_with("gem ") || line.starts_with("gem(") || line.contains("_dependency")) {
            out.extend(quoted().map(Name::from));
        } else if let Some(name) = quoted().filter(|_| line.starts_with("require ")) {
            let first = name.split('/').next().unwrap_or("");
            out.extend([first.into(), first.replace('_', "").into(), name.replace('/', "-").into()]);
        }
    }
    out
}

/// `versions` -> `Version`, `api_key` -> `ApiKey`.
pub(crate) fn camel(name: &str) -> String {
    name.split('_')
        .map(|w| {
            let mut rest = w.chars();
            rest.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default() + rest.as_str()
        })
        .collect()
}

pub(crate) fn singular(name: &str) -> String {
    let cut = |end: &str, by: &str| name.strip_suffix(end).map(|s| format!("{s}{by}"));
    cut("people", "person")
        .or_else(|| cut("ies", "y"))
        .or_else(|| cut("sses", "ss"))
        .or_else(|| cut("uses", "us"))
        .or_else(|| cut("xes", "x"))
        .or_else(|| cut("ches", "ch"))
        .or_else(|| cut("shes", "sh"))
        .or_else(|| cut("ss", "ss"))
        .or_else(|| cut("s", ""))
        .unwrap_or_else(|| name.to_owned())
}
