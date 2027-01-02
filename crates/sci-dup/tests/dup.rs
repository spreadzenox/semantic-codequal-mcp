//! Written on hand-made trees and on Python, the reference adapter:
//! `cargo test -p sci-dup -p sci-langs --no-default-features --features sci-langs/python`
use sci_dup::{ingest, record::What, Family, Index, Level, Log, Options, Rank, Record};

fn index(files: &[(&str, &str)]) -> Index {
    let mut out = Index::default();
    for (path, source) in files {
        out.add(path, &sci_langs::read(path, source).expect("an adapter"), source);
    }
    out
}

fn of(index: &Index, level: Level) -> Vec<Family> {
    index.families(&Options::default()).families.into_iter().filter(|f| f.level == level).collect()
}

const TOTAL: &str = "
def total(rows, limit):
    amount = 0
    for row in rows:
        if row.price > limit:
            amount += row.price * row.count
            audit(row)
    report(amount)
    return amount
";

#[test]
fn a_copy_is_found_at_the_level_of_its_edits() {
    let renamed = TOTAL.replace("amount", "acc").replace("row", "item").replace("limit", "top");
    let gapped = TOTAL.replace("    report(amount)\n", "    if amount < 0:\n        amount = 0\n    report(amount)\n");
    let other = TOTAL.replace("report", "publish");
    let one = |b: &str, level| {
        let i = index(&[("a.py", TOTAL), ("b.py", &format!("import os\n{b}"))]);
        let found = of(&i, level);
        assert_eq!(found.len(), 1, "{level:?}");
        // Six statements with two more in the middle: too little in common.
        let rank = if level == Level::Gapped { Rank::Weak } else { Rank::Code };
        assert_eq!((found[0].members.len(), found[0].rank), (2, rank));
        i.diff(level, &found[0].members[0], &found[0].members[1])
    };
    assert_eq!(one(&TOTAL.replace("    amount = 0\n", "    # start\n    amount  =  0\n"), Level::Exact), Default::default());
    let d = one(&renamed, Level::Renamed);
    assert!(d.one_to_one() && d.only_a.is_empty() && d.only_b.is_empty());
    assert!(d.swaps.iter().any(|s| (s.what, s.a.as_str(), s.b.as_str()) == (Some(What::Local), "amount", "acc")));
    let d = one(&gapped, Level::Gapped);
    assert_eq!((d.only_a.len(), d.only_b.len(), d.swaps.len()), (0, 2, 0), "{d:?}");
    let d = one(&other, Level::Shape);
    assert_eq!((d.swaps.len(), d.swaps[0].what), (1, Some(What::Name)));
}

#[test]
fn swapped_locals_are_not_a_renaming() {
    let i = index(&[
        ("a.py", "def f(a, b):\n    c = a - b\n    log(c)\n    return c\n"),
        ("b.py", "def f(a, b):\n    c = b - a\n    log(c)\n    return c\n"),
    ]);
    assert!(of(&i, Level::Renamed).is_empty());
    assert_eq!(of(&i, Level::Shape).len(), 1);
}

const BLOCK: &str = "
    path = root / name
    text = path.read_text()
    lines = text.splitlines()
    for line in lines:
        if line:
            handle(line)
    path.unlink()
";

#[test]
fn a_block_copied_into_larger_functions_is_a_region() {
    let a = format!("def first(root, name):\n    check(root)\n    x = compute(root, 1, 2)\n    send(x)\n    wait(x, 3)\n    stop(x)\n    y = x.a.b.c(4)\n    z = join(y, x)\n{BLOCK}    return z\n");
    let b = format!("def second(root, name, flag):\n    while flag:\n        flag = poll(name)\n        push(flag, name, root)\n        pull(flag)\n    try:\n        open(name)\n    except OSError:\n        fail(name)\n        raise\n{BLOCK}    return [flag for _ in range(9)]\n");
    let i = index(&[("a.py", &a), ("b.py", &b)]);
    let found = of(&i, Level::Region);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].statements, 7);
    let lines = |m: usize, s: &str| {
        let (from, to) = found[0].members[m].lines;
        s.lines().skip(from as usize - 1).take((to - from + 1) as usize).collect::<Vec<_>>().join("\n")
    };
    assert_eq!(lines(0, &a), BLOCK.trim_matches('\n'));
    assert_eq!(lines(1, &b), BLOCK.trim_matches('\n'));
}

/// The end of one function and the start of the next are no block, however alike.
#[test]
fn a_block_stands_in_one_function() {
    let one = |first: &str, own: &str, next: &str, kind: &str, rest: &str| format!("  const {first} = {own} => {{\n    {rest}\n    const search = window.location.search.slice(1);\n    const hash = window.location.hash.trim();\n    const href = join(base, search, hash);\n    current.value = href;\n    save('last', href);\n  }};\n  const {next} = (event: {kind}) => {{\n    if (event.metaKey || event.ctrlKey || event.shiftKey) return;\n    event.preventDefault();\n    go(event.target, base);\n");
    let source = format!("export function shell(base: string) {{\n{}    toggle(base);\n  }};\n{}    while (more(event)) step(event);\n  }};\n  return [remember, toggled, leave, jump];\n}}\n",
        one("remember", "()", "toggled", "MouseEvent", "log(base);"), one("leave", "(to: string)", "jump", "KeyboardEvent", "for (const x of to) push(x);"));
    let Some(tree) = sci_langs::read("shell.ts", &source) else { return };
    let mut i = Index::default();
    i.add("shell.ts", &tree, &source);
    let ends: Vec<u32> = source.lines().zip(1..).filter(|(l, _)| *l == "  };").map(|(_, n)| n).collect();
    let found: Vec<(u32, u32)> = i.families(&Options::default()).families.iter().flat_map(|f| &f.members).map(|m| m.lines).collect();
    assert!(!found.is_empty());
    let astride: Vec<&(u32, u32)> = found.iter().filter(|(from, to)| from.min(to) > &1 && ends.iter().any(|e| from < e && e < to) && !source.lines().nth(*from as usize - 1).unwrap().starts_with("  const")).collect();
    assert!(astride.is_empty(), "{astride:?} of {found:?}\n{source}");
}

/// What ends with the function it hands over is whole.
#[test]
fn a_statement_that_ends_with_a_function_is_whole() {
    let one = |name: &str, file: &str| format!("const {name} = new Writer({{\n  pattern: config.pattern,\n  file: '{file}',\n  folder: folder,\n  kept: config.kept,\n  largest: config.largest,\n  packed: config.packed,\n  label: config.label,\n  form: ({{ data, at }}) => `${{at}} ${{data.level}}: ${{data.message}}`\n}});\n");
    let source = format!("start(folder);\n{}report(folder, 1);\n{}export default [errors, reports];\n", one("errors", "errors.log"), one("reports", "reports.log"));
    let Some(tree) = sci_langs::read("log.js", &source) else { return };
    let mut i = Index::default();
    i.add("log.js", &tree, &source);
    let found: Vec<u32> = i.families(&Options::default()).families.iter().flat_map(|f| &f.members).map(|m| m.lines.0).collect();
    assert_eq!(found, [2, 13]);
}

#[test]
fn many_trivial_functions_are_one_family_ranked_last() {
    let getters: String = (0..500).map(|i| format!("class C{i}:\n    def get(self):\n        return self.field{i}\n")).collect();
    let i = index(&[("getters.py", &getters), ("a.py", TOTAL), ("b.py", &format!("import os\n{TOTAL}"))]);
    let all = i.families(&Options::default()).families;
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!((all[0].level, all[0].rank), (Level::Exact, Rank::Code));
    assert_eq!((all[1].rank, all[1].members.len(), all[1].pairs), (Rank::Boilerplate, 500, 500 * 499 / 2));
}

/// Every pair at the threshold is inside some family, whatever the grouping.
#[test]
fn no_pair_is_lost_between_the_join_and_the_families() {
    let mut files = Vec::new();
    let mut x = 7u32;
    for n in 0..60 {
        let mut body = String::new();
        for s in 0..12 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            // Half the statements come from a short list: many near misses.
            let k = if x >> 16 & 1 == 0 { s } else { x >> 20 };
            body += &format!("    v{s} = call{k}(v{s}, other.m{k}, {k})\n");
        }
        files.push((format!("f{n}.py"), format!("def f{n}():\n{body}    return v3\n")));
    }
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let i = index(&refs);
    let options = Options { alike: 0.4, ..Options::default() };
    let (ids, bags) = i.bags(&options);
    let brute = sci_dup::join::Sets::new(&bags).brute(options.alike);
    assert!(brute.len() > 20, "the test must have something to lose: {}", brute.len());
    let report = i.families(&options);
    // One file, two units: the module and its function.
    let file = |u: u32| ids[u as usize] / 2;
    for (a, b) in brute {
        let holds = |f: &Family, u| f.members.iter().any(|m| m.file == file(u));
        assert!(report.families.iter().any(|f| holds(f, a) && holds(f, b)), "{a} {b}");
    }
    assert_eq!(report.families, i.families(&Options { threads: 1, ..options }).families);
}

#[test]
fn a_record_survives_the_disk_and_an_interruption() {
    let source = format!("{TOTAL}{BLOCK}x: int = 3\n");
    let record = Record::of(&sci_langs::read("a.py", &source).expect("python"), &source);
    assert_eq!(Record::decode(&record.encode()).as_ref(), Some(&record));
    let bytes = record.encode();
    for cut in 0..bytes.len() {
        assert_ne!(Record::decode(&bytes[..cut]).as_ref(), Some(&record));
    }

    let dir = tempfile::tempdir().expect("a directory");
    let files: Vec<_> = (0..20)
        .map(|n| {
            let path = dir.path().join(format!("{n}.py"));
            std::fs::write(&path, format!("{TOTAL}\ny = {n}\n")).expect("written");
            (format!("{n}.py"), path)
        })
        .collect();
    let log = dir.path().join("log");
    let run = |files: &[(String, std::path::PathBuf)]| {
        let log = Log::open(&log).expect("a log");
        ingest(files, Some(&log), 3, sci_langs::read)
    };
    let (_, told) = run(&files[..12]);
    assert_eq!((told.read, told.reused), (12, 0));
    // Killed in the middle of a write: the last record is cut short.
    let size = std::fs::metadata(&log).expect("a log").len();
    std::fs::OpenOptions::new().write(true).open(&log).expect("a log").set_len(size - 5).expect("cut");
    let (whole, told) = run(&files);
    assert_eq!((told.read, told.reused), (9, 11));
    let (fresh, _) = ingest(&files, None, 1, sci_langs::read);
    let records = |i: &Index| i.files.iter().map(|f| (f.path.clone(), f.record.clone())).collect::<Vec<_>>();
    assert_eq!(records(&whole), records(&fresh));
}

/// A file that an adapter chokes on must not stop the others.
#[test]
fn a_panic_costs_one_file() {
    let dir = tempfile::tempdir().expect("a directory");
    let files: Vec<_> = ["a.py", "bad.py", "b.py"]
        .iter()
        .map(|n| {
            std::fs::write(dir.path().join(n), TOTAL).expect("written");
            (n.to_string(), dir.path().join(n))
        })
        .collect();
    let (index, told) = ingest(&files, None, 2, |path, source| {
        assert!(path != "bad.py", "on purpose");
        sci_langs::read(path, source)
    });
    assert_eq!((index.files.len(), told.unreadable), (2, vec!["bad.py".to_owned()]));
}

/// One tree for all languages: the same function is one family across them.
#[test]
fn a_function_is_found_across_languages() {
    let all = [
        ("a.py", "def f(rows, top):\n    n = 0\n    for row in rows:\n        if row.price > top:\n            n = n + row.price * row.count\n        else:\n            log(row.name)\n    if n == 0:\n        return 0\n    return n / top\n"),
        ("b.js", "function f(rows, top) { let n = 0; for (const row of rows) { if (row.price > top) { n = n + row.price * row.count; } else { log(row.name); } } if (n === 0) { return 0; } return n / top; }"),
        ("c.rb", "def f(rows, top)\n  n = 0\n  for row in rows\n    if row.price > top\n      n = n + row.price * row.count\n    else\n      log(row.name)\n    end\n  end\n  if n == 0\n    return 0\n  end\n  return n / top\nend\n"),
        ("d.cs", "class A { static double g(List<Row> rows, double top) { double n = 0; foreach (var row in rows) { if (row.price > top) { n = n + row.price * row.count; } else { log(row.name); } } if (n == 0) { return 0; } return n / top; } }"),
    ];
    // The languages compiled into this test.
    let read: Vec<_> = all.into_iter().filter(|(p, s)| sci_langs::read(p, s).is_some()).collect();
    let mut found = of(&index(&read), Level::Renamed);
    if read.len() > 1 {
        assert_eq!(found.pop().map(|f| f.members.len()), Some(read.len()));
    }
}

#[test]
fn a_generator_is_not_a_generated_file() {
    let marked = |source: &str| {
        let i = index(&[("a.py", source)]);
        i.files[0].record.units[0].traits & sci_dup::record::trait_::GENERATED != 0
    };
    assert!(marked("# Licence\n# Code generated by x. DO NOT EDIT.\na = 1\n"));
    assert!(!marked("HEADER = \"\"\"\\\n# Code generated by x. DO NOT EDIT.\n\"\"\"\n"));
}

#[test]
fn a_file_that_speaks_of_generated_things_was_written_by_hand() {
    use sci_dup::record::by_a_tool;
    for line in [
        "# This file is auto-generated from the current state of the database. Instead", "// Code generated by protoc-gen-go. DO NOT EDIT.", "// <auto-generated />", " * @generated SignedSource<<1>>",
        "// Generated from Expr.g4 by ANTLR 4.13", "# Autogenerated by Thrift Compiler (0.19)", "/* This is an automatically generated file */", "# Generated by Django 5.1 on 2026-01-02", "* The file was generated with x", "# Makefile.in generated by automake 1.15.1 from Makefile.am.",
        "// Generated by sync.py from ranges.py. Do not edit.", "// Written by tools/gen.py. Do not edit.", "// Built by gen.py: do not edit.", "// Compiled from the spec. Do not edit.",
    ] {
        assert!(by_a_tool(line), "{line}");
    }
    for line in [
        "/// unknown-verb error on stderr are generated from it. Adding a verb to", "\"\"\"Compare two bundles generated from one brief", "// The fixtures beside this file are generated by application/fixtures_test.go,",
        " * Remove a content type generated by leap:content", "/// A prose document cannot be generated from the catalog", "// generated from it, one for each verb", "// The help is auto-generated from this list", "",
        " * Frozen baseline from v1. Do not edit these; they are the baseline.", "// Do not edit this file.", "// Written by hand. Do not edit.",
    ] {
        assert!(!by_a_tool(line), "{line}");
    }
}

#[test]
fn what_few_would_merge_is_kept_below_the_code() {
    let short = |a: &str, b: &str| format!("def {a}(n):\n    if n:\n        return {b}(n)\n    return {b}(None)\n");
    let i = index(&[("a.py", &short("f", "one")), ("b.py", &short("g", "two"))]);
    let found = of(&i, Level::Shape);
    assert_eq!((found.len(), found[0].rank), (1, Rank::Weak));
    // The readable half of a build, told by its minified twin.
    let i = index(&[("x.py", TOTAL), ("x.min.py", TOTAL), ("src/x.py", TOTAL)]);
    assert!(i.families(&Options::default()).families.iter().all(|f| f.rank == Rank::Foreign));
}

#[test]
fn what_a_decompiler_named_is_not_for_merging() {
    let named = |a: &str, b: &str| index(&[("a.py", &TOTAL.replace("total", a)), ("b.py", &TOTAL.replace("total", b))]);
    let rank = |a: &str, b: &str| of(&named(a, b), Level::Exact)[0].rank;
    assert_eq!(rank("sub_401A20", "sub_401B80"), Rank::Foreign);
    assert_eq!(rank("sub_total", "sub_account"), Rank::Code);
    // Its first real copy is still one place, and merging needs two.
    assert_eq!(rank("total", "sub_401B80"), Rank::Foreign);
}

/// Every pair of equal runs of at least six statements, found naively, must
/// lie in a family. Runs of four like statements or more count as one symbol.
#[test]
fn no_copied_region_is_lost() {
    let mut x = 7u64;
    let mut random = |n: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x % n
    };
    let mut checked = 0;
    for _ in 0..60 {
        // Symbols of a few functions: (statement, times).
        let bodies: Vec<Vec<(u64, u32)>> = (0..4)
            .map(|_| {
                let mut body: Vec<(u64, u32)> = Vec::new();
                for _ in 0..14 {
                    let s = random(3);
                    let times = [1, 1, 1, 4, 7][random(5) as usize];
                    if body.last().is_none_or(|l| l.0 != s) {
                        body.push((s, times));
                    }
                }
                body
            })
            .collect();
        let mut source = String::new();
        let mut line = 0;
        let mut at = Vec::new();
        for (f, body) in bodies.iter().enumerate() {
            source += &format!("def f{f}(a):\n");
            line += 1;
            at.push(Vec::new());
            for (s, times) in body {
                at[f].push(line + 1);
                for _ in 0..*times {
                    source += &format!("    go{s}(a)\n");
                    line += 1;
                }
            }
            at[f].push(line + 1);
        }
        let i = index(&[("a.py", &source)]);
        let told: Vec<(u32, u32)> =
            i.families(&Options::default()).families.iter().flat_map(|f| f.members.iter().map(|m| m.lines)).collect();
        let runs: Vec<(usize, usize, usize)> = (0..4)
            .flat_map(|f| (0..bodies[f].len()).flat_map(move |a| (a + 1..=14).map(move |b| (f, a, b))))
            .filter(|(f, a, b)| *b <= bodies[*f].len() && at[*f][*b] - at[*f][*a] >= 6)
            .collect();
        let text = |r: &(usize, usize, usize)| -> Vec<(u64, bool)> {
            bodies[r.0][r.1..r.2].iter().map(|(s, n)| (*s, *n >= 4)).collect()
        };
        for a in &runs {
            if runs.iter().any(|b| (b.0 != a.0 || b.1 >= a.2 || a.1 >= b.2) && text(a) == text(b)) {
                let lines = |r: &(usize, usize, usize)| (at[r.0][r.1], at[r.0][r.2] - 1);
                let is_told = |r| told.iter().any(|t| t.0 <= lines(r).0 && lines(r).1 <= t.1);
                // `x y x y x` holds `x y x` twice, one over the other: one is told.
                let over = |b: &&(usize, usize, usize)| b.0 == a.0 && b.1 < a.2 && a.1 < b.2 && text(a) == text(b);
                checked += 1;
                assert!(is_told(a) || runs.iter().filter(over).any(is_told), "{:?} of\n{source}", lines(a));
            }
        }
    }
    assert!(checked > 1000, "{checked}");
}

#[test]
fn a_run_of_equal_statements_stays_in_its_function() {
    // The function inside ends with the statement its parent goes on with.
    let source = |own: &str, more: &str| {
        let shared = format!("        head = title(name)\n        check(head, name)\n{}", "        out.append(1)\n".repeat(4));
        format!("def outer(out):\n    def inner(name):\n{own}{shared}{}{more}", "    out.append(1)\n".repeat(3))
    };
    let a = source("        start(name)\n", "    return inner\n");
    let b = source(
        "        while busy():\n            wait(name, 1)\n            turn = turns[name] + 1\n            if turn > most:\n                raise Late(turn)\n        with lock(name) as key:\n            keys.add(key.id)\n",
        "    for key in out.keys():\n        if key.old:\n            drop(key, 1)\n        else:\n            count = size(key) + 1\n            keep(key, count)\n    try:\n        save(out)\n    except OSError:\n        raise Lost(out)\n",
    );
    let i = index(&[("a.py", &a), ("b.py", &b)]);
    let families = i.families(&Options::default()).families;
    assert!(families.iter().any(|f| f.level == Level::Region && f.members[0].lines == (4, 9)), "{families:?}");
    for f in &families {
        for m in &f.members {
            let unit = &i.files[m.file as usize].record.units[m.unit as usize];
            assert!(unit.steps.0 <= m.steps.0 && m.steps.1 <= unit.steps.1, "{f:?}");
        }
        i.diff(f.level, &f.members[0], &f.members[1]);
    }
}

/// A function that is one call with a block, and that block, are one place.
#[test]
fn a_function_and_its_block_are_told_once() {
    if sci_langs::read("a.kt", "").is_none() {
        return; // Built with Python alone.
    }
    let f = |name: &str, middle: &str| {
        format!("fun {name}(app: App) = serve(app) {{ http ->\n    val page = http.get(\"/a\")\n    check(page.status == 200)\n    val body = page.body.trim()\n    {middle}\n    for (line in body.lines()) {{\n        if (line.isBlank()) {{ skip(line) }} else {{ keep(line) }}\n    }}\n    http.close()\n    report(page, body)\n}}\n\n")
    };
    let source = format!("package a\n\n{}{}{}", f("one", "log(body)"), f("two", "log(page)\n    count(page)"), f("three", "store(body, page)"));
    let index = index(&[("a.kt", &source)]);
    let told = of(&index, Level::Gapped);
    assert!(!told.is_empty());
    for family in &told {
        for m in &family.members {
            let around = family.members.iter().any(|o| o.unit != m.unit && o.lines.0 <= m.lines.0 && m.lines.1 <= o.lines.1);
            assert!(!around, "{family:?}");
        }
    }
}

/// Asked about one file, the families that have a place in it are found as they are among all.
#[test]
fn families_of_one_file_are_those_among_all() {
    let part = "    for row in rows:\n        key = row.city.strip().lower()\n        if key in known:\n            known[key].append(row.price * row.count)\n        else:\n            known[key] = [row.price * row.count]\n    best = sorted(known, key=lambda k: sum(known[k]) / len(known[k]))\n    out.write(', '.join(best))\n";
    let one = |name: &str, more: &str| format!("def {name}(rows, known, out):\n    print('{name}')\n    {more}\n{part}    return len(out)\n");
    let other = "def total(rows):\n    amount = 0\n    for row in rows:\n        amount += row.price * row.count\n        if amount > 100:\n            amount -= row.discount\n    return round(amount, 2)\n";
    let i = index(&[("a.py", &one("report", "out.seek(0)")), ("b.py", &one("export", "log(rows, known)")), ("c.py", other), ("d.py", &other.replace("amount", "sum_of"))]);
    let all = i.families(&Options::default()).families;
    let of = i.families_of(&Options::default(), Some(&|path, _| path == "a.py")).families;
    let has = |f: &&sci_dup::Family| f.members.iter().any(|m| i.files[m.file as usize].path == "a.py");
    assert!(!of.is_empty() && of.len() < all.len());
    assert_eq!(of, all.into_iter().filter(|f| has(&f)).collect::<Vec<_>>());
}

/// A literal that differs entry by entry: every piece inside it is noted.
#[test]
fn pieces_of_a_changed_literal_are_noted() {
    let make = |kind: &str, name: &str, plural: &str, description: &str, icon: &str, position: u32, comments: bool, system: bool, tags: &str, rest: &str| {
        format!("    existing = find_one(slug=\"{kind}\")\n    if existing:\n        return existing\n    made = make({{\n        \"name\": \"{name}\", \"slug\": \"{kind}\", \"singular\": \"{name}\", \"plural\": \"{plural}\",\n        \"description\": \"{description}\", \"icon\": \"{icon}\", \"menu_position\": {position},\n        \"hierarchical\": False, \"comments\": {comments}, \"revisions\": True,\n        \"is_system\": {system}, \"supports\": [\"thumbnail\", {tags}],\n        \"rest_base\": \"{rest}\", \"capability\": \"{kind}\",\n    }})\n    return save(made)\n")
    };
    let a = format!("def create_story(admin_id):\n{}", make("story", "Story", "Stories", "blog posts", "book", 5, false, true, "\"excerpt\"", "stories"));
    let b = format!("def create_event(admin_id):\n{}", make("event", "Event", "Events", "blog comments", "calendar", 6, true, false, "\"comments\", \"tags\"", "events"));
    let i = index(&[("a.py", &a), ("b.py", &b)]);
    let found = of(&i, Level::Gapped);
    assert_eq!(found.len(), 1, "{found:?}");
    let d = i.diff(Level::Gapped, &found[0].members[0], &found[0].members[1]);
    assert!(!d.changed.is_empty(), "{d:?}");
    assert!(d.inner.iter().any(|s| s.a == "\"Story\"" && s.b == "\"Event\""), "{d:?}");
    assert!(d.inner.iter().any(|s| s.a == "5" && s.b == "6"), "{d:?}");
    assert!(d.extra.iter().any(|e| e.text.contains("\"tags\"")), "{d:?}");
    assert!(d.inner.len() >= 8, "{d:?}");
}

/// `void setup() {}`: two empty functions have nothing in common.
#[test]
fn empty_functions_are_no_copies() {
    let i = index(&[("a.cpp", "struct Screen { virtual void draw() {} };\nstatic void on_tick() {}\nvoid setup() {}\nvoid loop() {}\n"), ("b.js", "export function a() {}\nexport function b() {}\nclass X {\n  open() {}\n  close() {}\n}\n")]);
    assert!(i.families(&Options::default()).families.is_empty());
}
