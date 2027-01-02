//! A function recognised by what it answers.
//!
//! `chunk`, `inPairs` and `split_by` do not look alike, and a standard library
//! rarely comes with a body to compare with. But a pure function that answers
//! `[[1,2],[3,4],[5]]` to `[1,2,3,4,5], 2`, and as well to every other question
//! of its block in `std/answers.txt`, does the work of `itertools.batched`,
//! whatever its language. The draft is interpreted by `sci-run`, which can open
//! nothing and stops after a count of steps.
use sci_engine::pair::Side;
use sci_run::{Budget, Outcome, Value};
use sci_uast::{Kind, Lang, Role};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

struct Block {
    tries: Vec<(Vec<Value>, Value)>,
    /// `(language, name)`, best first.
    names: Vec<(&'static str, &'static str)>,
}

fn value(v: &serde_json::Value) -> Value {
    use serde_json::Value as J;
    match v {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => n.as_i64().map_or_else(|| Value::Float(n.as_f64().unwrap_or(0.0)), |i| Value::Int(i.into())),
        J::String(s) => Value::Str(s.clone()),
        J::Array(a) => Value::List(a.iter().map(value).collect()),
        J::Object(o) => Value::Map(o.iter().map(|(k, v)| (Value::Str(k.clone()), value(v))).collect()),
    }
}

fn blocks() -> &'static [Block] {
    static BLOCKS: OnceLock<Vec<Block>> = OnceLock::new();
    BLOCKS.get_or_init(|| {
        let mut out: Vec<Block> = Vec::new();
        for block in include_str!("../std/answers.txt").split("\n\n") {
            let mut b = Block { tries: Vec::new(), names: Vec::new() };
            for line in block.lines().filter(|l| !l.starts_with('#')) {
                if let Some((args, answer)) = line.starts_with('[').then(|| line.rsplit_once(" = ")).flatten() {
                    let read = |t: &str| serde_json::from_str::<serde_json::Value>(t).ok().map(|v| value(&v));
                    if let (Some(Value::List(args)), Some(answer)) = (read(args), read(answer)) {
                        b.tries.push((args, answer));
                    }
                } else if let Some((lang, names)) = line.split_once(": ") {
                    b.names.extend(names.split(", ").map(|n| (lang, n)));
                }
            }
            if !b.tries.is_empty() {
                out.push(b);
            }
        }
        out
    })
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(i), Value::Float(f)) | (Value::Float(f), Value::Int(i)) => (*i as f64 - f).abs() < 1e-9,
        (Value::Float(a), Value::Float(b)) => (a - b).abs() < 1e-9 * a.abs().max(1.0),
        (Value::List(a), Value::List(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        // An empty map and an empty list are one thing in PHP.
        (Value::Map(m), Value::List(l)) | (Value::List(l), Value::Map(m)) => m.is_empty() && l.is_empty(),
        (Value::Map(a), Value::Map(b)) => a.len() == b.len() && a.iter().all(|(k, v)| b.iter().any(|(q, w)| same(k, q) && same(v, w))),
        _ => a == b,
    }
}

/// Whether a parameter written with this type may be given `v`.
fn takes(ty: &str, v: &Value) -> bool {
    let ty = ty.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| ty.contains(w));
    // `T`, `any`: anything.
    let open = ty.is_empty() || ty.trim_start_matches(['&', '*']).len() == 1 || has(&["any", "object", "mixed", "unknown", "auto", "interface{}", "comparable"]);
    let many = has(&["[", "list", "vec", "array", "iter", "seq", "slice", "enumerable", "collection", "set", "span", "deque", "range"]);
    open || match v {
        Value::Bool(_) => ty.contains("bool"),
        Value::Int(_) | Value::Float(_) => !many && has(&NUMBERS),
        Value::Str(_) => !many && has(&["str", "char", "path"]),
        Value::List(items) => many && items.iter().all(|i| holds(&ty, i)),
        Value::Map(_) => has(&["map", "dict", "record", "hash", "{", "array"]),
        Value::Null | Value::Other(_) => true,
    }
}

const NUMBERS: [&str; 20] = ["int", "long", "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "size", "short", "byte", "number", "num", "float", "double", "f32", "f64", "decimal"];

/// Whether a list written with this type may hold `v`: `[]string`, `Vec<T>`.
fn holds(ty: &str, v: &Value) -> bool {
    let (number, text) = (NUMBERS.iter().any(|w| ty.contains(w)), ty.contains("str") || ty.contains("char"));
    match v {
        Value::Int(_) | Value::Float(_) => number || !text,
        Value::Str(_) => text || !number,
        Value::Bool(_) => !number && !text,
        _ => true,
    }
}

const STOPS: usize = 12;
/// Most functions take two milliseconds; a slow machine, or a busy one, must give the same answer as a fast one.
const PATIENCE: Duration = Duration::from_millis(300);
const ORDERS: [&[&[usize]]; 4] = [&[&[]], &[&[0]], &[&[0, 1], &[1, 0]], &[&[0, 1, 2], &[0, 2, 1], &[1, 0, 2], &[1, 2, 0], &[2, 0, 1], &[2, 1, 0]]];

/// Names of the functions that answer as `side` does to every question put to
/// it, in its language: `slices.Contains`. Several when they cannot be told apart.
pub fn answered(side: &Side) -> Vec<&'static str> {
    let (tree, node) = (&side.text.tree, side.node);
    let count = sci_run::parameters((tree, node));
    // A long function is not one call of a library.
    // `return path.length();` is one already.
    if tree.node(node).kind != Kind::Function || !(1..=3).contains(&count) || !(14..=70).contains(&tree.node(node).size) {
        return Vec::new();
    }
    let lang = if tree.lang.family() == Lang::TypeScript { "typescript" } else { tree.lang.word() };
    let speaks = |l: &str| l == lang || tree.lang == Lang::Cpp && l == "c";
    let given: Vec<_> = tree.with_role(node, Role::Param).filter(|p| !matches!(tree.name(*p), "*" | "/")).collect();
    if given.iter().any(|p| matches!(tree.name(*p).trim_start_matches(['&', '*']), "self" | "this" | "cls")) {
        return Vec::new();
    }
    let types: Vec<&str> = given.iter().map(|p| tree.child(*p, Role::Type).map_or("", |t| tree.name(t))).collect();
    let budget = Budget { steps: 4_000, memory: 1 << 18, ..Budget::default() };
    let mut out = Vec::new();
    // What the interpreter cannot do once, it will not do later.
    let blocks = blocks();
    let (mut stopped, start) = (0, Instant::now());
    for block in blocks {
        let mut names = block.names.iter().filter(|n| speaks(n.0)).map(|n| n.1).peekable();
        if names.peek().is_none() || block.tries[0].0.len() != count {
            continue;
        }
        let mut agrees = |order: &&[usize]| {
            let (mut asked, mut bits) = (0, 0);
            let all = block.tries.iter().all(|(args, answer)| {
                let args: Vec<Value> = order.iter().map(|i| args[*i].clone()).collect();
                if !types.iter().zip(&args).all(|(t, v)| takes(t, v)) {
                    return true;
                }
                asked += 1;
                bits += if matches!(answer, Value::Bool(_)) { 1 } else { 3 };
                let outcome = if stopped < STOPS && start.elapsed() < PATIENCE { sci_run::run((tree, node), &args, &budget) } else { return false };
                stopped += usize::from(matches!(outcome, Outcome::Stopped(_)));
                matches!(outcome, Outcome::Returned(v) if same(&v, answer))
            });
            // Yes and no are easily right by chance.
            all && asked > 1 && bits > 5
        };
        if ORDERS[count].iter().any(|o| agrees(o)) {
            out.extend(names);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use sci_engine::pair::Text;

    fn of(path: &str, code: &str) -> Vec<&'static str> {
        answered(&Text::read(path, code.into()).unwrap().longest().unwrap())
    }

    #[test]
    fn a_function_is_known_by_what_it_answers() {
        assert_eq!(of("a.py", "def in_groups(n, items):\n    out = []\n    for i in range(0, len(items), n):\n        out.append(items[i:i + n])\n    return out\n")[0], "itertools.batched");
        assert_eq!(of("a.go", "package a\nfunc has(list []string, x string) bool {\n\tfor _, v := range list {\n\t\tif v == x {\n\t\t\treturn true\n\t\t}\n\t}\n\treturn false\n}\n"), ["slices.Contains"]);
        assert_eq!(of("a.ts", "export function limit(v: number, low: number, high: number) {\n  if (v < low) return low;\n  return v > high ? high : v;\n}\n"), ["lodash.clamp"]);
    }

    #[test]
    fn a_function_that_differs_once_is_not() {
        // The last group is dropped when it is not full.
        assert!(of("a.py", "def groups(items, n):\n    return [items[i:i + n] for i in range(0, len(items) - n + 1, n)]\n").is_empty());
        // Known by its answers, unless it is given something else than a number.
        assert_eq!(of("a.cs", "class A { static bool Leap(int y) { return y % 4 == 0 && (y % 100 != 0 || y % 400 == 0); } }"), ["DateTime.IsLeapYear"]);
        assert!(of("a.cs", "class A { static bool Leap(Rule y) { return y % 4 == 0 && (y % 100 != 0 || y % 400 == 0); } }").is_empty());
        assert!(of("a.py", "def f(path):\n    return open(path).read()\n").is_empty());
    }

    #[test]
    fn every_block_can_be_read() {
        assert!(blocks().iter().all(|b| b.tries.len() > 1 && !b.names.is_empty() && b.tries.iter().all(|t| t.0.len() == b.tries[0].0.len())));
        assert_eq!(blocks().len(), include_str!("../std/answers.txt").split("\n\n").count() - 1);
    }
}
