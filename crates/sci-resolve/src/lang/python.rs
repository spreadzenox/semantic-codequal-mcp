//! Python.
use crate::rules::{Bare, Rules, BASE};
use sci_uast::{Kind, Lang, NodeId, Op, Role, Tree};
use std::collections::HashSet;

pub const RULES: Rules = Rules {
    lang: Lang::Python,
    block_scope: false,
    assign_declares: true,
    self_param: true,
    enters: true,
    linear: true,
    bare_import: Bare::First,
    constructors: &["__init__", "__new__"],
    builtins: "builtins",
    natives: [
        "builtins.str",
        "builtins.int",
        "builtins.float",
        "builtins.bool",
        "builtins.bytes",
        "builtins.list",
        "builtins.dict",
        "builtins.set",
        "typing.Generator",
        "types.FunctionType",
    ],
    usual: &[
        ("builtins", "str"),
        ("builtins", "dict"),
        ("builtins", "list"),
        ("builtins", "set"),
        ("pathlib", "Path"),
        ("datetime", "datetime"),
        ("re", "Match"),
    ],
    module_of,
    places,
    candidates,
    ..BASE
};

/// Where a module may be: a package of stubs, then what is written next to the code.
fn places(module: &str) -> Vec<String> {
    let path = module.replace('.', "/");
    let (top, rest) = path.split_once('/').map_or((&*path, ""), |(t, r)| (t, r));
    let stubs = format!("{top}-stubs/{rest}");
    let stubs = stubs.trim_end_matches('/');
    let mut out = vec![format!("{stubs}/__init__.pyi")];
    if !rest.is_empty() {
        out.push(format!("{stubs}.pyi"));
    }
    for ending in ["/__init__.pyi", ".pyi", "/__init__.py", ".py"] {
        out.push(format!("{path}{ending}"));
    }
    out
}

fn module_of(path: &str, paths: &HashSet<&str>) -> String {
    let dir = super::dir(path);
    // The package starts below the last directory without `__init__`.
    let mut root = dir;
    let package = |d: &str| {
        paths.contains(format!("{d}/__init__.py").as_str())
            || paths.contains(format!("{d}/__init__.pyi").as_str())
    };
    while !root.is_empty() && package(root) {
        root = root.rsplit_once('/').map_or("", |(d, _)| d);
    }
    let inner = super::stem(path[root.len()..].trim_start_matches('/'));
    let inner = inner
        .strip_suffix("/__init__")
        .map_or(inner.clone(), str::to_owned);
    if inner == "__init__" {
        return root.rsplit('/').next().unwrap_or("").to_owned();
    }
    inner.replace('/', ".")
}

/// The module as it is called from the top of the project, whatever the folders
/// hold: `lib/text.py` is `lib.text` to a script run from there.
pub fn from_top(path: &str) -> String {
    let stem = super::stem(path);
    stem.strip_suffix("/__init__").unwrap_or(&stem).replace('/', ".")
}

fn candidates(module: &str, path: &str, written: &str) -> Vec<String> {
    let dots = written.len() - written.trim_start_matches('.').len();
    let rest = &written[dots..];
    let package = path.ends_with("/__init__.py") || path.ends_with("/__init__.pyi");
    let alone = !package && !module.contains('.');
    let full = from_top(path);
    if dots == 0 {
        // What runs from the folder of a file sees what is below that folder.
        let mut above: Vec<String> = Vec::new();
        let mut folder = if package { &*full } else { up(&full) };
        while !folder.is_empty() {
            above.push(format!("{folder}.{written}"));
            folder = up(folder);
        }
        let near = up(module);
        let near = (!near.is_empty() && path.contains('/')).then(|| format!("{near}.{written}"));
        let own = [written.to_owned()].into_iter().chain(near);
        return if alone { above.into_iter().chain(own).collect() } else { own.chain(above).collect() };
    }
    let from = |module: &str| {
        let mut base: Vec<&str> = module.split('.').collect();
        for _ in 0..dots - usize::from(package) {
            base.pop();
        }
        if !rest.is_empty() {
            base.push(rest);
        }
        base.join(".")
    };
    if alone { vec![from(&full), from(module)] } else { vec![from(module)] }
}

fn up(module: &str) -> &str {
    module.rsplit_once('.').map_or("", |(up, _)| up)
}

/// Decorators that say something about a function without replacing it.
pub fn qualifies(name: &str) -> bool {
    matches!(
        name.rsplit('.').next().unwrap_or(name),
        "staticmethod"
            | "classmethod"
            | "property"
            | "abstractmethod"
            | "abstractproperty"
            | "overload"
            | "override"
            | "final"
            | "wraps"
            | "fixture"
            | "setter"
            | "getter"
            | "deleter"
            | "contextmanager"
            | "asynccontextmanager"
            | "deprecated"
            | "type_check_only"
            | "no_type_check"
    )
}

/// Whether a test on the version or the platform holds, on a recent Python under Linux.
pub fn truth(tree: &Tree, id: NodeId) -> Option<bool> {
    let node = tree.node(id);
    let side = |role| tree.child(id, role);
    match (node.kind, node.op) {
        (Kind::Name | Kind::Member, _) if tree.name(id) == "TYPE_CHECKING" => Some(true),
        (Kind::Unary, Op::Not) => truth(tree, side(Role::Value)?).map(|t| !t),
        (Kind::Binary, op @ (Op::And | Op::Or)) => {
            let sides = [truth(tree, side(Role::Left)?), truth(tree, side(Role::Right)?)];
            let settles = op == Op::Or;
            if sides.contains(&Some(settles)) {
                Some(settles)
            } else {
                (!sides.contains(&None)).then_some(!settles)
            }
        }
        (Kind::Binary, op) => {
            let (left, right) = (side(Role::Left)?, side(Role::Right)?);
            let system = |id: NodeId, name: &str| {
                tree.node(id).kind == Kind::Member
                    && tree.name(id) == name
                    && tree.child(id, Role::Object).is_some_and(|o| tree.name(o) == "sys")
            };
            if system(left, "platform") && tree.node(right).kind == Kind::Literal {
                let linux = tree.name(right).trim_matches(['"', '\'']) == "linux";
                return match op {
                    Op::Eq => Some(linux),
                    Op::Ne => Some(!linux),
                    _ => None,
                };
            }
            let first = tree.node(left).kind == Kind::Index;
            let base = if first { tree.child(left, Role::Object)? } else { left };
            if !system(base, "version_info") {
                return None;
            }
            let number = |id: NodeId| tree.name(id).parse::<u32>().ok();
            let asked: Vec<u32> = if tree.node(right).kind == Kind::Tuple {
                tree.children(right).map(number).collect::<Option<_>>()?
            } else {
                vec![number(right)?]
            };
            let have: &[u32] = if first { &VERSION[..1] } else { &VERSION };
            Some(match op {
                Op::Lt => have < asked.as_slice(),
                Op::Le => have <= asked.as_slice(),
                Op::Gt => have > asked.as_slice(),
                Op::Ge => have >= asked.as_slice(),
                Op::Eq => have == asked,
                Op::Ne => have != asked,
                _ => return None,
            })
        }
        _ => None,
    }
}

const VERSION: [u32; 3] = [3, 13, 0];

/// The method behind an operator, without its underscores.
pub fn method(op: Op) -> Option<&'static str> {
    Some(match op {
        Op::Add => "add",
        Op::Sub => "sub",
        Op::Mul => "mul",
        Op::Div => "truediv",
        Op::IntDiv => "floordiv",
        Op::Mod => "mod",
        Op::Pow => "pow",
        Op::MatMul => "matmul",
        Op::Shl => "lshift",
        Op::Shr => "rshift",
        Op::BitAnd => "and",
        Op::BitOr => "or",
        Op::BitXor => "xor",
        Op::Eq => "eq",
        Op::Ne => "ne",
        Op::Lt => "lt",
        Op::Le => "le",
        Op::Gt => "gt",
        Op::Ge => "ge",
        _ => return None,
    })
}

fn string(tree: &Tree, id: NodeId) -> Option<&str> {
    let node = tree.node(id);
    let text = (node.kind == Kind::Literal && node.op == Op::Str).then(|| tree.name(id))?;
    Some(text.trim_matches(['"', '\'']))
}

/// Name of the class that `namedtuple("Point", …)` makes.
pub fn makes_class(tree: &Tree, id: NodeId) -> Option<String> {
    let callee = tree.child(id, Role::Callee)?;
    if !matches!(tree.name(callee), "namedtuple" | "NamedTuple") {
        return None;
    }
    let name = string(tree, tree.child(id, Role::Arg)?)?;
    name.chars().all(|c| c.is_alphanumeric() || c == '_').then(|| name.to_owned())
}

/// Its fields, with their types when they are written.
pub fn made_fields(tree: &Tree, id: NodeId) -> Vec<(String, Option<NodeId>)> {
    let Some(list) = tree.with_role(id, Role::Arg).nth(1) else { return Vec::new() };
    if let Some(names) = string(tree, list) {
        let names = names.split([' ', ',']).filter(|n| !n.is_empty());
        return names.map(|n| (n.to_owned(), None)).collect();
    }
    tree.children(list)
        .filter_map(|field| match string(tree, field) {
            Some(name) => Some((name.to_owned(), None)),
            None => {
                let mut pair = tree.children(field);
                Some((string(tree, pair.next()?)?.to_owned(), pair.next()))
            }
        })
        .collect()
}
