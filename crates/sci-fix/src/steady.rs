//! May this value be the default of a parameter? Each language has its own idea of when it is worked out, and of what it may name.
use crate::project::{words, Project};
use crate::view::{slice, Func, Held};
use sci_uast::{Kind, Lang, NodeId, Role, NONE};

pub fn stands(project: &Project, kept: &Func, place: NodeId) -> Result<(), String> {
    let (text, tree) = (kept.text, &kept.text.tree);
    let n = tree.node(place);
    if matches!(n.kind, Kind::Literal | Kind::Unary) {
        return Ok(());
    }
    let written = slice(text, place);
    let last = tree.name(place).rsplit(['.', ':', '\\']).next().unwrap_or("");
    let upper = last.starts_with(char::is_uppercase);
    let method = kept.held != Held::Free;
    let fine = match tree.lang {
        Lang::CSharp => compiled(project, kept, place),
        Lang::Php => !written.contains('$'),
        // Worked out once, where the function is declared: what is set again later would be missed.
        Lang::Python => {
            let root = words(written).next().unwrap_or("");
            match n.kind {
                Kind::Name => settled(kept, root),
                _ => (upper || n.role == Role::Callee) && settled(kept, root),
            }
        }
        // No object is there yet.
        Lang::Cpp => !method || written.contains("::") || last.len() > 1 && !last.contains(char::is_lowercase) || last.starts_with('k') && last[1..].starts_with(char::is_uppercase),
        Lang::Swift => !method || written.starts_with(|c: char| c.is_uppercase() || c == '.'),
        _ => true,
    };
    if fine { Ok(()) } else { Err(format!("`{written}` cannot be the default of a parameter")) }
}

/// C#: a `const`, a value of an `enum`, a limit of a number.
fn compiled(project: &Project, kept: &Func, place: NodeId) -> bool {
    const NUMBERS: [&str; 11] = ["int", "uint", "long", "ulong", "short", "ushort", "byte", "sbyte", "float", "double", "char"];
    let tree = &kept.text.tree;
    let name = tree.name(place);
    let constant = |source: &str| source.lines().any(|l| {
        let mut all = words(l.split('=').next().unwrap_or(""));
        l.contains('=') && all.any(|w| w == "const") && all.last() == Some(name)
    });
    let Some(of) = tree.child(place, Role::Object) else { return constant(&kept.text.source) };
    let owner = slice(kept.text, of);
    if NUMBERS.contains(&owner) {
        return matches!(name, "MaxValue" | "MinValue" | "Epsilon" | "NaN" | "PositiveInfinity" | "NegativeInfinity");
    }
    project.class(owner.rsplit('.').next().unwrap_or(owner)).is_some_and(|(unit, class)| {
        let there = project.text(&unit.path);
        (*there).as_ref().is_some_and(|t| {
            let whole = slice(t, class.node);
            words(whole.split('{').next().unwrap_or("")).any(|w| w == "enum") || constant(whole)
        })
    })
}

/// Python: is this name of the file bound once, above the function? One that the file does not bind is of the language.
fn settled(kept: &Func, name: &str) -> bool {
    let (text, tree) = (kept.text, &kept.text.tree);
    let from = tree.node(kept.node).start;
    let mut times = 0;
    for id in 0..tree.nodes.len() as NodeId {
        let n = tree.node(id);
        let up = text.parents[id as usize];
        let binds = match n.kind {
            Kind::Name => n.role == Role::Target && tree.name(id) == name,
            Kind::Function | Kind::Class => tree.name(id) == name,
            Kind::Import => words(slice(text, id)).any(|w| w == name),
            _ => false,
        };
        // Inside of a function it is another name, unless it says `global`.
        let global = |f: NodeId| slice(text, f).lines().any(|l| {
            let mut w = words(l);
            w.next() == Some("global") && w.any(|w| w == name)
        });
        let around = || std::iter::successors(Some(up).filter(|p| *p != NONE), |p| Some(text.parents[*p as usize]).filter(|p| *p != NONE)).find(|p| tree.node(*p).kind == Kind::Function);
        let again = n.kind == Kind::Import && up != NONE && tree.node(up).kind == Kind::Import;
        if !binds || again || around().is_some_and(|f| !global(f)) {
            continue;
        }
        if n.start >= from {
            return false;
        }
        times += 1;
    }
    times < 2
}
