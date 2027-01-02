//! What a file does when another one loads it: a function kept in a script cannot be imported from there.
use sci_engine::pair::Text;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree};

/// What only a program that was started reads: its arguments and what is typed to it.
const GIVEN: [&str; 7] = ["process.argv", "sys.argv", "process.stdin", "sys.stdin", "ARGV", "STDIN", "$stdin"];

/// Calls that leave a trace, or that wait for somebody.
const LEAVES: [&str; 14] = [
    "writeFileSync", "appendFileSync", "writeFile", "unlinkSync", "rmSync", "execSync", "execFileSync", "spawnSync", "process.exit", "sys.exit", "os.remove", "shutil.rmtree", "subprocess.run", "listen",
];

/// The line where loading the file starts its work: a call of one of its own functions, or a wait, outside any function and
/// outside what runs only when the file is started; what listens, writes, or goes by the arguments. A table filled by a
/// helper is no such work, nor a setting of a library.
pub fn starts(text: &Text) -> Option<u32> {
    let tree = &text.tree;
    if !matches!(tree.lang, Lang::Python | Lang::JavaScript | Lang::TypeScript | Lang::Ruby | Lang::Php) {
        return None;
    }
    let own = at_the_top(text);
    let source = |n: NodeId| text.source.get(tree.node(n).start as usize..tree.node(n).end as usize).unwrap_or("");
    let started = |n: NodeId| tree.node(n).kind == Kind::If && ["__main__", "require.main", "import.meta", "process.argv[1]", "$0", "$PROGRAM_NAME"].iter().any(|w| source(tree.child(n, Role::Cond).unwrap_or(n)).contains(w));
    let stores = |n: NodeId| matches!(tree.node(n).kind, Kind::Let | Kind::Assign);
    let called = |k: NodeId| tree.child(k, Role::Callee).filter(|_| tree.node(k).kind == Kind::Call);
    // `const file = process.argv[2]`: who goes by it goes by what was given.
    let tops = tree.tops();
    let given: Vec<&str> = tops.iter().filter(|n| stores(**n) && GIVEN.iter().any(|w| source(**n).contains(w))).flat_map(|n| tree.with_role(*n, Role::Target)).map(|t| tree.name(t)).filter(|n| !n.is_empty()).collect();
    let asked = |n: NodeId| GIVEN.iter().any(|w| source(n).contains(w)) || tree.subtree(n).any(|k| tree.node(k).kind == Kind::Name && given.contains(&tree.name(k)));
    let leaves = |k: NodeId| called(k).is_some_and(|c| LEAVES.iter().any(|w| source(c).strip_suffix(w).is_some_and(|b| b.is_empty() || b.ends_with('.'))));
    // `(async () => { … })()`, unless it only wraps what the module gives.
    let wraps = |n: NodeId| ["module.exports", "exports", "define("].iter().any(|w| source(n).contains(w));
    let at_once = |k: NodeId| called(k).is_some_and(|c| tree.node(c).kind == Kind::Function && tree.child(c, Role::Body).is_some_and(|b| tree.subtree(b).any(|n| tree.node(n).kind == Kind::Call)) && !wraps(k));
    let works = |n: &NodeId| {
        let run = outside(tree, *n);
        let calls = || run.iter().any(|k| tree.node(*k).kind == Kind::Call);
        !started(*n) && (run.iter().any(|k| tree.node(*k).op == Op::Await || !stores(*n) && (callee(tree, *k).is_some_and(|c| own.contains(&c)) || leaves(*k) || at_once(*k))) || !stores(*n) && tree.node(*n).kind != Kind::Import && calls() && asked(*n))
    };
    let first = tops.iter().copied().find(works)?;
    Some(1 + text.source.get(..tree.node(first).start as usize)?.matches('\n').count() as u32)
}

/// The functions of the top level of a file: those that can be imported.
pub fn at_the_top(text: &Text) -> Vec<&str> {
    text.tree.tops().into_iter().flat_map(|n| declared(&text.tree, n)).collect()
}

/// From where the function that starts at a line can be called.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    Top,
    /// Written inside another function, of this name: seen from there only.
    Inside(String),
    /// Called on the class itself.
    Class(String),
    /// Called on an object of the class. `idle`: it reads nothing of that object.
    Object { class: String, idle: bool },
}

pub fn reach(text: &Text, line: u32) -> Option<Reach> {
    let tree = &text.tree;
    let f = text.at_line(line)?;
    let parents = tree.parents();
    let around = std::iter::successors(Some(parents[f as usize]), |n| parents.get(*n as usize).copied()).take_while(|n| *n != sci_uast::NONE);
    for n in around {
        match tree.node(n).kind {
            Kind::Function => return Some(Reach::Inside(tree.name(n).to_owned())),
            Kind::Class if tree.node(n).op != Op::Namespace => {
                let class = tree.name(n).to_owned();
                if class.is_empty() {
                    return None;
                }
                return Some(if tree.node(f).is(flag::STATIC) { Reach::Class(class) } else { Reach::Object { class, idle: idle(tree, f) } });
            }
            _ => {}
        }
    }
    // `func (r *Report) mean()`.
    if let Some((class, _)) = tree.name(f).rsplit_once('.') {
        return Some(Reach::Object { class: class.to_owned(), idle: false });
    }
    at_the_top(text).contains(&tree.name(f)).then_some(Reach::Top)
}

/// Said only where a language writes the object each time it reads it.
fn idle(tree: &Tree, f: NodeId) -> bool {
    let own = match tree.lang {
        Lang::Python => tree.with_role(f, Role::Param).next().map_or("self", |p| tree.name(p)),
        Lang::JavaScript | Lang::TypeScript => "this",
        _ => return false,
    };
    let body = tree.child(f, Role::Body);
    body.is_some_and(|b| !tree.subtree(b).any(|n| matches!(tree.node(n).kind, Kind::This | Kind::Super) || tree.name(n) == own))
}

/// Whether loading the file declares tests: `describe(…)`, `it(…)`, `test(…)` of the top level.
pub fn tests(text: &Text) -> bool {
    text.tree.tops().into_iter().any(|n| callee(&text.tree, n).is_some_and(|c| ["describe", "it", "test"].contains(&c)))
}

/// The functions a statement of the top level names: itself, or the variables that hold them.
fn declared(tree: &Tree, n: NodeId) -> Vec<&str> {
    match tree.node(n).kind {
        Kind::Function => vec![tree.name(n)],
        Kind::Let if tree.with_role(n, Role::Value).any(|v| tree.node(v).kind == Kind::Function) => tree.with_role(n, Role::Target).map(|t| tree.name(t)).collect(),
        _ => Vec::new(),
    }
}

/// The nodes of a statement that run with it: not those of the functions and classes it holds.
fn outside(tree: &Tree, n: NodeId) -> Vec<NodeId> {
    let (range, mut out) = (tree.subtree(n), Vec::new());
    let mut at = range.start;
    while at < range.end {
        if matches!(tree.node(at).kind, Kind::Function | Kind::Class) {
            at += tree.node(at).size;
        } else {
            out.push(at);
            at += 1;
        }
    }
    out
}

fn callee(tree: &Tree, call: NodeId) -> Option<&str> {
    tree.child(call, Role::Callee).filter(|c| tree.node(*c).kind == Kind::Name).map(|c| tree.name(c))
}

#[cfg(test)]
mod tests {
    use super::starts;
    use sci_engine::pair::Text;

    #[test]
    fn it_is_known_from_where_a_function_is_called() {
        use super::{reach, Reach};
        let at = |path: &str, text: &str, line| reach(&Text::read(path, text.to_owned()).unwrap(), line);
        let object = |class: &str, idle| Some(Reach::Object { class: class.into(), idle });
        let py = "def build(x):\n    def slug(t):\n        return t.lower()\n    return slug(x)\nclass Report:\n    def mean(self, rows):\n        return sum(rows)\n    def top(self):\n        return self.rows[0]\n    @staticmethod\n    def least(rows):\n        return min(rows)\n";
        assert_eq!((at("a.py", py, 1), at("a.py", py, 2)), (Some(Reach::Top), Some(Reach::Inside("build".into()))));
        assert_eq!((at("a.py", py, 6), at("a.py", py, 8)), (object("Report", true), object("Report", false)));
        assert_eq!(at("a.py", py, 10).or(at("a.py", py, 11)), Some(Reach::Class("Report".into())));
        let js = "class Report {\n  mean(rows) {\n    return rows.length;\n  }\n  top() {\n    return this.rows[0];\n  }\n}\n";
        assert_eq!((at("a.js", js, 2), at("a.js", js, 5)), (object("Report", true), object("Report", false)));
        assert_eq!(at("a.go", "package a\nfunc (r *Report) Mean() int {\n\treturn r.n\n}\n", 2), object("Report", false));
    }

    #[test]
    fn a_script_is_told_from_a_module() {
        let at = |path: &str, source: &str| starts(&Text::read(path, source.to_owned()).unwrap());
        assert_eq!(at("a.mjs", "import fs from 'node:fs';\nfunction main() { return 1; }\nmain()\n  .catch((e) => { throw e; });\n"), Some(3));
        assert_eq!(at("a.mjs", "export const port = async () => 1;\nconst PORT = await port();\n"), Some(2));
        assert_eq!(at("a.ts", "const go = () => 1;\ntry { go(); } catch (e) {}\n"), Some(2));
        assert_eq!(at("a.py", "def main():\n    return 1\n\nmain()\n"), Some(4));
        assert_eq!(at("a.py", "def main():\n    return 1\n\nif __name__ == '__main__':\n    main()\n"), None);
        assert_eq!(at("a.js", "function main() { return 1; }\nif (require.main === module) main();\n"), None);
        assert_eq!(at("a.mjs", "export function table() { return []; }\nconst T = table();\nexport const go = async () => { await table(); };\n"), None);
        assert_eq!(at("a.js", "import x from './x.js';\nx.use(() => 1);\nexport function f() { return 1; }\n"), None);
        let copy = "function query(o) { return o; }\n";
        for work in [
            "process.stdin.on('end', () => { process.exit(0); });\n",
            ";(async () => { fs.writeFileSync('a', 'b'); })()\n",
            "(function () { console.log(1); })();\n",
            "if (process.argv[2]) { fs.unlinkSync(process.argv[2]); }\n",
            "for (const f of process.argv.slice(2)) { fs.readFile(f); }\n",
            "app.listen(3000);\n",
            "fs.writeFileSync('a', 'b');\n",
        ] {
            assert_eq!(at("a.js", &format!("{copy}{work}")), Some(2), "{work}");
        }
        assert_eq!(at("a.js", &format!("const file = process.argv[2];\n{copy}if (file) {{ show(file); }}\n")), Some(3));
        assert_eq!(at("a.py", "import sys\ndef a():\n    return 1\nfor line in sys.stdin:\n    print(line)\n"), Some(4));
        for quiet in [
            "(function (root) { root.exports = make(); module.exports = root; })(this);\n",
            "if (process.argv[1] === __filename) { show(process.argv[2]); }\n",
            "const color = process.argv.includes('--color');\n",
            "module.exports = { query, listen: (x) => x.listen(1) };\n",
            "if (!Array.prototype.at) { install(); }\n",
        ] {
            assert_eq!(at("a.js", &format!("{copy}{quiet}")), None, "{quiet}");
        }
        assert_eq!(at("a.go", "package main\n\nfunc main() { run() }\n"), None);
    }
}
