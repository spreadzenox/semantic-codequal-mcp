//! Every function named `yes…` has one finding, every one named `no…` none:
//! each of these is a trap that somebody fell into.
use sci_slow::{explained, Calls, Same};
use sci_uast::Tree;

fn read(file: &str) -> (Tree, String) {
    let path = format!("{}/tests/cases/{file}", env!("CARGO_MANIFEST_DIR"));
    let source = std::fs::read_to_string(path).unwrap();
    (sci_langs::read(file, &source).unwrap(), source)
}

fn check(files: &[&str]) {
    let read: Vec<_> = files.iter().map(|f| read(f)).collect();
    let mut calls = Calls::default();
    for (tree, source) in &read {
        calls.learn(tree, source);
    }
    let asked: Vec<_> = read.iter().zip(files).flat_map(|((tree, source), file)| calls.asked(tree, source, file)).collect();
    calls.ask(asked);
    for ((tree, source), file) in read.iter().zip(files) {
        one(tree, source, file, (files.len() > 1).then_some(&calls), true);
    }
}

fn one(tree: &Tree, source: &str, file: &str, calls: Option<&Calls>, any_size: bool) {
    let (found, silent) = explained(tree, source, calls, any_size);
    let line = |at: u32| source[..at as usize].matches('\n').count() as u32 + 1;
    let mut wrong = Vec::new();
    for f in tree.functions() {
        let name = tree.name(f).rsplit('.').next().unwrap_or("").trim_start_matches("get").trim_start_matches('_').to_owned();
        let node = tree.node(f);
        if !name.to_lowercase().starts_with(['y', 'n']) {
            continue;
        }
        let inside: Vec<_> = found.iter().filter(|x| node.start <= x.start && x.end <= node.end).collect();
        let expected = name.to_lowercase().starts_with("yes") as usize;
        if inside.len() != expected {
            let why: Vec<_> = silent.iter().filter(|s| (line(node.start)..=line(node.end)).contains(&s.line)).collect();
            wrong.push(format!("{name}: {} findings {:?} {why:?}", inside.len(), inside.iter().map(|x| &x.message).collect::<Vec<_>>()));
        }
    }
    // Where no function holds the finding, its line says YES.
    let marked: Vec<u32> = source.lines().enumerate().filter(|(_, l)| l.contains("YES")).map(|(i, _)| i as u32 + 1).collect();
    for m in &marked {
        if !found.iter().any(|f| f.line == *m) {
            wrong.push(format!("line {m}: nothing"));
        }
    }
    let yes = marked.len() + tree.functions().filter(|f| tree.name(*f).rsplit('.').next().unwrap_or("").trim_start_matches("get").trim_start_matches('_').to_lowercase().starts_with("yes")).count();
    assert!(wrong.is_empty(), "{file}\n{}", wrong.join("\n"));
    assert_eq!(found.len(), yes, "{file}");
    for f in &found {
        assert!(f.gain.order_before > f.gain.order_after || f.fix.is_empty(), "{file} {}", f.message);
        assert!(!matches!(&f.same, Same::Untold { why } if why.is_empty()), "{file} {}", f.message);
    }
}

macro_rules! cases {
    ($($name:ident $feature:literal $($file:literal)+),+ $(,)?) => {
        $(#[cfg(feature = $feature)] #[test] fn $name() { check(&[$($file),+]) })+
    };
}

cases! {
    python "python" "python.py",
    typescript "typescript" "typescript.ts",
    go "go" "go.go",
    ruby "ruby" "ruby.rb",
    php "php" "php.php",
    swift "swift" "swift.swift",
    csharp "csharp" "csharp.cs",
    java "java" "java.java",
    kotlin "kotlin" "kotlin.kt",
    rust "rust" "rust.rs",
    cpp "c" "cpp.cpp",
    django_project "python" "django/models.py" "django/jobs.py" "django/admin.py",
    rails_project "ruby" "rails/models.rb" "rails/report.rb",
    laravel_project "php" "laravel/models.php" "laravel/report.php",
    typescript_project "typescript" "nest/users.ts" "nest/orders.ts" "nest/resolver.ts",
}

/// Every caller gives a set, in another file: no search from the start. A
/// caller that gives a list keeps the finding.
#[cfg(feature = "csharp")]
#[test]
fn a_set_given_by_a_caller_in_another_file() {
    let callee = "using System.Collections.Generic;\nclass Cases\n{\n    public int Count(List<Order> orders, ICollection<string> blockedIds)\n    {\n        var n = 0;\n        foreach (var order in orders)\n        {\n            if (blockedIds.Contains(order.UserId)) n++;\n        }\n        return n;\n    }\n}\n";
    let read = |source: &str| (sci_langs::read("a.cs", source).unwrap(), source.to_owned());
    let (tree, source) = read(callee);
    let mut calls = Calls::default();
    calls.learn(&tree, &source);
    let go = |arg: &str| format!("using System.Collections.Generic;\nclass Job\n{{\n    void Go(List<Order> orders, List<string> lines)\n    {{\n        new Cases().Count(orders, {arg});\n    }}\n}}\n");
    for arg in ["new HashSet<string>(lines)", "new List<string>(lines)"] {
        let (t2, s2) = read(&go(arg));
        let mut with = Calls::default();
        with.merge(calls.clone());
        with.learn(&t2, &s2);
        let (found, _) = explained(&tree, &source, Some(&with), true);
        if arg.contains("HashSet") {
            assert!(found.is_empty(), "{found:#?}");
        } else {
            assert_eq!(found.len(), 1, "{found:#?}");
        }
    }
}

/// A parameter declared `Collection` or `Container` says nothing of how it
/// is searched: its callers do. Sets, a map, a view and an empty tuple from
/// every caller say nothing; a list or tuple from one keeps the finding and
/// names that caller; no caller read at all says nothing either.
#[cfg(feature = "python")]
#[test]
fn a_collection_is_judged_by_its_callers() {
    let callee = "from collections.abc import Collection, Container\n\ndef named_in(names: Collection[str], others: list[str]) -> list[str]:\n    return [n for n in others if n in names]\n\ndef held_in(items: Container[str], others: list[str]) -> list[str]:\n    return [n for n in others if n in items]\n";
    let read = |source: &str| (sci_langs::read("a.py", source).unwrap(), source.to_owned());
    let (tree, source) = read(callee);
    let project = |caller: &str| {
        let (t2, s2) = read(caller);
        let mut calls = Calls::default();
        calls.learn(&tree, &source);
        calls.learn(&t2, &s2);
        explained(&tree, &source, Some(&calls), true).0
    };
    let sets = "def check_one(items, others):\n    return named_in(set(items), others) and held_in(frozenset(items), others)\n\ndef check_two(items, others):\n    return named_in({'a': 1}, others) and held_in((), others)\n\ndef check_three(items, others):\n    named = {x for x in items}\n    return named_in(named, others) and held_in({x: x for x in items}.keys(), others)\n";
    assert!(project(sets).is_empty(), "{:?}", project(sets));
    for given in ["list(items)", "tuple(items)", "items"] {
        let caller = format!("def check_one(items: list[str], others: list[str]):\n    return named_in({given}, others) and held_in(set(items), others)\n");
        let found = project(&caller);
        assert_eq!(found.len(), 1, "{given}: {found:#?}");
        assert_eq!(found[0].function, "named_in");
        assert!(found[0].message.contains("`check_one` passes a list there"), "{}", found[0].message);
    }
    // No caller read: the callee file learned on its own, and no project.
    let mut calls = Calls::default();
    calls.learn(&tree, &source);
    assert!(explained(&tree, &source, Some(&calls), true).0.is_empty());
    assert!(explained(&tree, &source, None, true).0.is_empty());
    // The same file, without a project: its own callers are read.
    let both = format!("{callee}\ndef check_one(items, others):\n    return named_in(set(items), others) and held_in((), others)\n");
    let (t2, s2) = read(&both);
    assert!(explained(&t2, &s2, None, true).0.is_empty());
    let both = format!("{callee}\ndef check_one(items: list[str], others: list[str]):\n    return named_in(items, others) and held_in(set(items), others)\n");
    let (t2, s2) = read(&both);
    let found = explained(&t2, &s2, None, true).0;
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.contains("`check_one` passes a list there"), "{}", found[0].message);
}

/// An `f64` cannot be put in a `HashSet`: the place is told with the
/// sorted advice, and with no fix and no `must implement`. An `i64` can:
/// the set, its precondition and the checked fix stay.
#[cfg(feature = "rust")]
#[test]
fn a_search_of_floats_gets_no_set() {
    let run = |source: &str| explained(&sci_langs::read("a.rs", source).unwrap(), source, None, true).0;
    let floats = "pub fn f(items: &[f64], wanted: &[f64]) -> Vec<f64> {\n    let mut out = Vec::new();\n    for x in items {\n        if wanted.contains(x) {\n            out.push(*x);\n        }\n    }\n    out\n}\n";
    let found = run(floats);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(
        found[0].message.contains("`f64` cannot be put in a set: keep it sorted and use `binary_search`, if it is long"),
        "{}",
        found[0].message
    );
    assert!(!found[0].message.contains("set built once"), "{}", found[0].message);
    assert_eq!(found[0].provided, None);
    assert!(found[0].fix.is_empty(), "{found:#?}");
    assert!(matches!(&found[0].same, Same::Untold { .. }), "{found:#?}");
    let found = run(&floats.replace("f64", "i64"));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.contains("set built once answers directly"), "{}", found[0].message);
    assert_eq!(found[0].provided.as_deref(), Some("`x` must implement `Hash` and `Eq`"));
    assert!(!found[0].fix.is_empty(), "{found:#?}");
    assert!(matches!(&found[0].same, Same::Checked { .. }), "{found:#?}");
}

/// Keys that cannot be put in a set (a type of the project with no `Hash`
/// or `Hashable`, a Python list, a Go slice) get no set advice and no fix;
/// the same search on keys that can is told with the set as before.
#[cfg(all(feature = "rust", feature = "swift", feature = "python", feature = "go"))]
#[test]
fn unhashable_keys_get_no_set_advice() {
    let searches = |file: &str, source: &str| {
        let tree = sci_langs::read(file, source).unwrap();
        let cx = sci_slow::facts::Cx::new(&tree, source);
        sci_slow::find::candidates(&cx)
            .into_iter()
            .filter(|c| c.what == sci_slow::find::What::Search)
            .collect::<Vec<_>>()
    };
    let no_set = |file: &str, source: &str| {
        let found = searches(file, source);
        assert!(!found.is_empty(), "{file}: {source}");
        assert!(
            found.iter().all(|c| c.then.is_empty() && c.provided.is_none() && c.edits.0.is_empty()),
            "{file}: {found:#?}"
        );
    };
    let with_set = |file: &str, source: &str| {
        let found = searches(file, source);
        assert!(
            found.iter().any(|c| c.then.contains("set") && !c.edits.0.is_empty()),
            "{file}: {found:#?}"
        );
    };
    let item = "pub struct Item {\n    n: i64,\n}\npub fn f(items: &[Item], wanted: &[Item]) -> Vec<Item> {\n    let mut out = Vec::new();\n    for x in items {\n        if wanted.contains(x) {\n            out.push(Item { n: x.n });\n        }\n    }\n    out\n}\n";
    no_set("a.rs", item);
    with_set("a.rs", &item.replace("pub struct Item", "#[derive(Hash, Eq, PartialEq)]\npub struct Item"));
    let point = "struct Point {\n    let x: Int\n}\nfunc f(_ items: [Point], _ seen: [Point]) -> Int {\n    var n = 0\n    for item in items {\n        if seen.contains(item) {\n            n += 1\n        }\n    }\n    return n\n}\n";
    no_set("a.swift", point);
    with_set("a.swift", &point.replace("struct Point {", "struct Point: Hashable {"));
    let rows = "def f(items: list[list[int]], seen: list[list[int]]):\n    return [x for x in items if x in seen]\n";
    no_set("a.py", rows);
    with_set("a.py", &rows.replace("list[list[int]]", "list[int]"));
    let cells = "package m\n\nimport \"slices\"\n\nfunc F(items [][]string, seen [][]string) int {\n\tn := 0\n\tfor _, item := range items {\n\t\tif slices.Contains(seen, item) {\n\t\t\tn++\n\t\t}\n\t}\n\treturn n\n}\n";
    no_set("a.go", cells);
    with_set("a.go", &cells.replace("[][]string", "[]string"));
}

/// Several searches of one container in one function are one finding, at the
/// first line, with the others named in it; another container is its own.
#[cfg(feature = "python")]
#[test]
fn several_searches_of_one_container_are_one_finding() {
    let source = "def deferred_delta(before: list[str], ever: list[str], now: list[str]):\n    joined = [x for x in now if x not in before]\n    new = [n for n in joined if n not in ever]\n    back = [n for n in joined if n in ever]\n    return new, back\n";
    let (found, _) = explained(&sci_langs::read("a.py", source).unwrap(), source, None, true);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found.iter().any(|f| f.line == 3 && f.message.contains("and at line 4")), "{found:#?}");
    assert!(found.iter().any(|f| f.line == 2 && f.message.contains("`before`")));
}

/// Two searches of one list in one turn: each fix alone spares half of the time
/// only, both together nearly all of it. Weighed as one.
#[cfg(feature = "typescript")]
#[test]
fn two_searches_in_one_turn_are_weighed_together() {
    let source = "type S = { a: string; b: string };\nexport function run(rows: S[], scoped: S[]) {\n  return rows.flatMap((t) => {\n    const owner = scoped.find((s) => s.a === t.a) ?? scoped.find((s) => s.b === t.b);\n    if (owner === undefined) return [];\n    return [{ a: t.a, b: owner.b }];\n  });\n}\n";
    let (found, silent) = explained(&sci_langs::read("a.ts", source).unwrap(), source, None, true);
    assert!(found.len() == 1 && found[0].message.contains("and again on the same line"), "{found:#?} {silent:#?}");
}

/// Told unasked: what is large for sure, and costs more than the rest of its turn.
#[cfg(feature = "python")]
#[test]
fn unasked() {
    let (tree, source) = read("unasked.py");
    one(&tree, &source, "unasked.py", None, false);
}

/// A block of one value gives it no longer once something stands before it.
#[cfg(feature = "swift")]
#[test]
fn what_is_written_in_swift_is_swift() {
    let (tree, source) = read("swift.swift");
    let (found, _) = explained(&tree, &source, None, true);
    let mut written = String::new();
    for f in &found {
        let mut text = source.clone();
        let mut fix = f.fix.clone();
        fix.sort_by_key(|e| std::cmp::Reverse((e.start, e.end)));
        fix.iter().for_each(|e| text.replace_range(e.start as usize..e.end as usize, &e.text));
        let new = text.lines().filter(|l| !source.lines().any(|o| o == *l)).map(|l| format!("{}\n", l.trim()));
        written.extend(new);
    }
    for line in [
        "let blockedSet = Set(blocked)",
        "if !blockedSet.contains(row) {",
        "let usersById = Dictionary(grouping: users) { $0.id }",
        "return orders.map { order in",
        "usersById[order.userID]?.first?.name ?? \"nobody\"",
        "let usersIds = Set(users.map { $0.id })",
        "var queueHead = 0",
        "while queueHead < queue.count {",
        "let next = queue[queueHead]",
        "queueHead += 1",
        "out += row + \"\\n\"",
    ] {
        assert!(written.lines().any(|l| l == line), "{line}\n---\n{written}");
    }
}

/// A query in a branch runs for the elements that reach it; on the failure side it is not told.
#[cfg(feature = "python")]
#[test]
fn a_query_in_a_branch_runs_for_the_elements_that_reach_it() {
    let source = r#"
from sqlalchemy import text

def calculate(species_id):
    return {"species_id": species_id}

def diagnose(conn, sid):
    return conn.execute(text("SELECT name FROM species WHERE species_id = :sid"), {"sid": sid}).fetchone()

def recalc(conn, species_list):
    out = []
    for species_id in species_list:
        metrics = calculate(species_id)
        if metrics:
            conn.execute(text("INSERT INTO evaluation (species_id) VALUES (:sid)"), {"sid": species_id})
            out.append(species_id)
        else:
            out.append(diagnose(conn, species_id))
    return out

def straight(conn, species_list):
    out = []
    for species_id in species_list:
        out.append(conn.execute(text("SELECT name FROM species WHERE species_id = :sid"), {"sid": species_id}).fetchone())
    return out

def after_guard(conn, species_list):
    out = []
    for species_id in species_list:
        if species_id is None:
            continue
        out.append(conn.execute(text("SELECT name FROM species WHERE species_id = :sid"), {"sid": species_id}).fetchone())
    return out

def in_except(conn, species_list):
    out = []
    for species_id in species_list:
        try:
            out.append(species_id)
        except Exception:
            out.append(conn.execute(text("SELECT name FROM species WHERE species_id = :sid"), {"sid": species_id}).fetchone())
    return out
"#;
    let (found, _) = explained(&sci_langs::read("a.py", source).unwrap(), source, None, true);
    let in_fn = |name: &str| found.iter().filter(|f| f.function == name).map(|f| f.message.as_str()).collect::<Vec<_>>();
    assert_eq!(in_fn("recalc").len(), 1, "{found:#?}");
    assert!(in_fn("recalc")[0].contains("for each element of `species_list` that reaches it"), "{found:#?}");
    assert!(in_fn("straight").iter().any(|m| m.contains("once per element of `species_list`")), "{found:#?}");
    assert!(in_fn("after_guard").iter().any(|m| m.contains("that reaches it")), "{found:#?}");
    assert!(in_fn("in_except").is_empty(), "{found:#?}");
}

/// Cut to a bound that is read before the loop: few is not told as growing, many says its bound.
#[cfg(feature = "python")]
#[test]
fn a_list_cut_before_the_loop_is_bounded() {
    let source = r#"
from sqlalchemy import text
MAX_SPECIES = 20
MAX_WIDE = 200

def allowed(conn, name):
    return conn.execute(text("SELECT 1 FROM species WHERE scientific_name = :name"), {"name": name}).fetchone()

def allowed_guarded(conn, name, is_admin):
    if is_admin:
        return True
    return conn.execute(text("SELECT 1 FROM species WHERE scientific_name = :name"), {"name": name}).fetchone()

def prepare_bounded(conn, names):
    if len(names) > MAX_SPECIES:
        return "at most"
    out = []
    for name in names:
        out.append(allowed(conn, name))
    return out

def prepare_wide(conn, names):
    if len(names) > MAX_WIDE:
        return "at most"
    out = []
    for name in names:
        out.append(allowed(conn, name))
    return out

def prepare_sliced(conn, names):
    out = []
    for name in names[:20]:
        out.append(allowed(conn, name))
    return out

def prepare_sliced_wide(conn, names):
    out = []
    for name in names[:MAX_WIDE]:
        out.append(allowed(conn, name))
    return out

def prepare_free(conn, names, is_admin):
    out = []
    for name in names:
        out.append(allowed_guarded(conn, name, is_admin))
    return out
"#;
    let (found, _) = explained(&sci_langs::read("a.py", source).unwrap(), source, None, true);
    let in_fn = |name: &str| found.iter().filter(|f| f.function == name).map(|f| f.message.as_str()).collect::<Vec<_>>();
    assert!(in_fn("prepare_bounded").is_empty(), "{found:#?}");
    assert!(in_fn("prepare_sliced").is_empty(), "{found:#?}");
    assert!(in_fn("prepare_wide").iter().any(|m| m.contains("at most 200")), "{found:#?}");
    assert!(in_fn("prepare_sliced_wide").iter().any(|m| m.contains("at most 200")), "{found:#?}");
    assert!(!in_fn("prepare_free").is_empty(), "{found:#?}");
}

/// `.slice(0, MAX)` before the loop, by a bound that is read.
#[cfg(feature = "typescript")]
#[test]
fn a_list_cut_by_slice_before_the_loop_is_bounded() {
    let source = "const MAX = 20;\nconst WIDE = 200;\nexport async function bounded(ids: string[]) {\n  const out = [];\n  for (const id of ids.slice(0, MAX)) {\n    out.push(await prisma.user.findUnique({ where: { id } }));\n  }\n  return out;\n}\nexport async function wide(ids: string[]) {\n  const out = [];\n  for (const id of ids.slice(0, WIDE)) {\n    out.push(await prisma.user.findUnique({ where: { id } }));\n  }\n  return out;\n}\n";
    let (found, _) = explained(&sci_langs::read("a.ts", source).unwrap(), source, None, true);
    let in_fn = |name: &str| found.iter().filter(|f| f.function == name).collect::<Vec<_>>();
    assert!(in_fn("bounded").is_empty(), "{found:#?}");
    assert!(in_fn("wide").iter().any(|f| f.message.contains("at most 200")), "{found:#?}");
}

/// A PHP builder chain sends its query at its end, in the loop as through a helper.
#[cfg(feature = "php")]
#[test]
fn a_php_builder_chain_in_a_loop_is_one_query_each_turn() {
    let find = |source: &str| explained(&sci_langs::read("a.php", source).unwrap(), source, None, true).0;
    let in_fn = |found: &[sci_slow::Finding], name: &str| found.iter().filter(|f| f.function.rsplit('.').next() == Some(name)).map(|f| f.message.clone()).collect::<Vec<String>>();
    let direct = r#"<?php
class Svc {
  public function viaBuilder(array $ids, $db) {
    $out = [];
    foreach ($ids as $id) {
      $out[] = $db->newSelectQueryBuilder()->select(['x'])->from('t')->where(['id' => $id])->fetchRow();
    }
    return $out;
  }
}
"#;
    let found = find(direct);
    assert!(in_fn(&found, "viaBuilder").iter().any(|m| m.contains("once per element of `$ids`") && m.contains("WHERE id IN")), "{found:#?}");
    let helper = r#"<?php
class Repo {
  public function findByBuilder($db, $id) {
    return $db->newSelectQueryBuilder()->select(['x'])->from('t')->where(['id' => $id])->fetchRow();
  }
  public function viaHelper(array $ids, $db) {
    $out = [];
    foreach ($ids as $id) {
      $out[] = $this->findByBuilder($db, $id);
    }
    return $out;
  }
}
"#;
    let found = find(helper);
    assert!(!in_fn(&found, "viaHelper").is_empty(), "{found:#?}");
    let memory = r#"<?php
function noColl($items) {
  foreach ($items as $it) {
    show($items->first());
  }
}
function noCollect($ids) {
  foreach ($ids as $id) {
    show(collect($ids)->count());
  }
}
"#;
    let found = find(memory);
    assert!(in_fn(&found, "noColl").is_empty() && in_fn(&found, "noCollect").is_empty(), "{found:#?}");
}

#[cfg(feature = "php")]
#[test]
fn a_php_db_facade_in_a_loop_is_one_query_each_turn() {
    let find = |source: &str| explained(&sci_langs::read("a.php", source).unwrap(), source, None, true).0;
    let in_fn = |found: &[sci_slow::Finding], name: &str| found.iter().filter(|f| f.function.rsplit('.').next() == Some(name)).map(|f| f.message.clone()).collect::<Vec<String>>();
    let direct = r#"<?php
class Svc {
  public function viaSelect(array $ids) {
    $out = [];
    foreach ($ids as $id) {
      $out[] = DB::select('select * from items where order_id = ?', [$id]);
    }
    return $out;
  }
  public function viaTable(array $ids) {
    $out = [];
    foreach ($ids as $id) {
      $out[] = DB::table('items')->where('order_id', $id)->value('id');
    }
    return $out;
  }
}
"#;
    let found = find(direct);
    assert!(in_fn(&found, "viaSelect").iter().any(|m| m.contains("once per element of `$ids`")), "{found:#?}");
    assert!(in_fn(&found, "viaTable").iter().any(|m| m.contains("once per element of `$ids`")), "{found:#?}");
    // Outside a loop, and on a collection in memory: nothing is one query each.
    let outside = r#"<?php
class Svc {
  public function once($id) {
    return DB::select('select * from items where order_id = ?', [$id]);
  }
  public function memory(array $ids) {
    foreach ($ids as $id) {
      show(collect($ids)->count());
    }
  }
}
"#;
    let found = find(outside);
    assert!(in_fn(&found, "once").is_empty() && in_fn(&found, "memory").is_empty(), "{found:#?}");
}

/// One implementation of an interface is the function behind the call; two are not known.
#[cfg(feature = "php")]
#[test]
fn a_php_builder_behind_one_interface_implementation_is_told() {
    let one = r#"<?php
interface RowRepo {
  public function findRow($id);
}
class SqlRepo implements RowRepo {
  public function findRow($id) {
    return $this->db->newSelectQueryBuilder()->select(['x'])->from('t')->where(['id' => $id])->fetchRow();
  }
}
class Svc {
  public function viaIface(array $ids, $repo) {
    $out = [];
    foreach ($ids as $id) {
      $out[] = $repo->findRow($id);
    }
    return $out;
  }
}
"#;
    let told = |source: &str| {
        let tree = sci_langs::read("a.php", source).unwrap();
        let mut calls = Calls::default();
        calls.learn(&tree, source);
        let asked = calls.asked(&tree, source, "a.php");
        calls.ask(asked);
        explained(&tree, source, Some(&calls), true).0
    };
    let found = told(one);
    assert!(found.iter().any(|f| f.function.rsplit('.').next() == Some("viaIface")), "{found:#?}");
    let two = one.replace("class Svc", r#"class OtherRepo implements RowRepo {
  public function findRow($id) {
    return $this->db->newSelectQueryBuilder()->select(['x'])->from('t')->where(['id' => $id])->fetchRow();
  }
}
class Svc"#);
    let found = told(&two);
    assert!(!found.iter().any(|f| f.function.rsplit('.').next() == Some("viaIface")), "{found:#?}");
}

/// A name made of itself: the walk back to its value has to end.
#[cfg(feature = "typescript")]
#[test]
fn a_name_made_of_itself() {
    let source = "let q = q as string;\nexport function all(db: Db, ids: number[]) {\n  for (const id of ids) {\n    db.query(q, id);\n  }\n}\n";
    explained(&sci_langs::read("a.ts", source).unwrap(), source, None, true);
}

/// `in_array` walks the values of an array, map-shaped or not; `isset` on a key does not walk.
#[cfg(feature = "php")]
#[test]
fn in_array_walks_even_a_map() {
    let source = r#"<?php
function yes_map(array $items)
{
    $seen = ['a' => 'x', 'b' => 'y', 'c' => 'z'];
    $n = 0;
    foreach ($items as $item) {
        if (in_array($item, $seen)) { $n++; }
    }
    return $n;
}
function no_isset(array $items, array $seen)
{
    $n = 0;
    foreach ($items as $item) {
        if (isset($seen[$item])) { $n++; }
    }
    return $n;
}
"#;
    let (found, silent) = explained(&sci_langs::read("a.php", source).unwrap(), source, None, true);
    let in_fn = |name: &str| found.iter().filter(|f| f.function.rsplit('.').next() == Some(name)).count();
    // Seen as a walk; kept quiet only because these three values are written there.
    assert!(silent.iter().any(|s| s.line == 7 && s.why.starts_with("size")) && silent.len() == 1, "{found:#?} {silent:#?}");
    assert_eq!(in_fn("yes_map"), 0, "{found:#?}");
    assert_eq!(in_fn("no_isset"), 0, "{found:#?}");
}

#[cfg(feature = "php")]
#[test]
fn an_object_searched_in_php_is_no_set_of_texts() {
    let said = |source: &str| {
        let (found, _) = explained(&sci_langs::read("a.php", source).unwrap(), source, None, true);
        found.iter().find(|f| f.kind == sci_slow::find::What::Search).map(|f| (f.message.clone(), f.provided.clone(), f.fix.clone()))
    };
    let strict = "<?php\nclass Item {}\nclass Cleaner {\n    public array $items = [];\n    public function prune(array $remove): array {\n        $kept = array_filter($this->items, static fn(Item $existing): bool => !in_array($existing, $remove, true));\n        return array_values($kept);\n    }\n}\n";
    let (message, provided, fix) = said(strict).expect("the strict search of an object");
    assert!(message.contains("SplObjectStorage"), "{message}");
    assert!(!message.contains("set built once") && !message.contains("must be a number or a string"), "{message}");
    assert_eq!(provided, None);
    assert!(fix.is_empty());
    let loose = strict.replace(", true", "");
    let (message, provided, _) = said(&loose).expect("the loose search of an object");
    assert!(!message.contains("SplObjectStorage") && !message.contains("set built once"), "{message}");
    assert_eq!(provided, None);
    let text = "<?php\nclass Cleaner {\n    public array $items = [];\n    public function prune(array $remove): array {\n        $kept = array_filter($this->items, static fn(string $name): bool => in_array($name, $remove, true));\n        return array_values($kept);\n    }\n}\n";
    let (message, provided, _) = said(text).expect("the strict search of a text");
    assert!(message.contains("set built once"), "{message}");
    assert_eq!(provided.as_deref(), Some("`$name` must be a number or a string"));
    let unknown = "<?php\nfunction f(array $items, array $remove): array {\n    $out = [];\n    foreach ($items as $name) {\n        if (in_array($name, $remove, true)) { $out[] = $name; }\n    }\n    return $out;\n}\n";
    let (message, provided, _) = said(unknown).expect("the strict search of unknown values");
    assert!(message.contains("set built once"), "{message}");
    assert_eq!(provided.as_deref(), Some("`$name`: if all are texts, or all are numbers"));
}

/// `all.map(…)` gives a list, whatever its name says: each search of it is told.
#[test]
fn a_list_made_by_map_is_a_list() {
    for (path, source) in [
        ("a.js", "export function gone(pieces, all) {\n  const registered = all.map((r) => r.path);\n  return pieces.filter((p) => !registered.includes(p.path));\n}\n"),
        ("a.ts", "export function gone(pieces: P[], all: P[]) {\n  const registered = all.filter((r) => r.on).map((r) => r.path);\n  return pieces.filter((p) => !registered.includes(p.path));\n}\n"),
        ("A.kt", "fun gone(pieces: List<P>, all: List<P>): List<P> {\n    val registered = all.map { it.path }\n    return pieces.filter { it.path !in registered }\n}\n"),
    ] {
        let Some(tree) = sci_langs::read(path, source) else { continue };
        let (found, silent) = explained(&tree, source, None, true);
        assert!(found.iter().any(|f| f.kind == sci_slow::find::What::Search), "{path}: {silent:?}");
    }
}
