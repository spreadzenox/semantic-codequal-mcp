use sci_app::{App, Tool};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Project(PathBuf);

impl Project {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("sci-app-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let project = Self(root);
        for (path, text) in files {
            project.write(path, text);
        }
        project.git(&["init", "-q"]);
        project.git(&["add", "-A"]);
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        project.git(&[&who[..], &["commit", "-qm", "one"]].concat());
        project
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn git(&self, args: &[&str]) {
        assert!(Command::new("git").arg("-C").arg(&self.0).args(args).status().unwrap().success());
    }

    fn run(&self, tool: Tool, input: Value) -> Value {
        let app = App::open(&self.0, Some(&self.0.join(".git/sci-test"))).unwrap();
        app.run(tool, input).map_err(|_| "failed").unwrap()
    }

    fn attempt(&self, tool: Tool, input: Value) -> Result<Value, String> {
        let app = App::open(&self.0, Some(&self.0.join(".git/sci-test"))).unwrap();
        app.run(tool, input).map_err(|e| format!("{e:?}"))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const PRICES: &str = "def total_price(rows, rate):
    total = 0
    for row in rows:
        if row['paid']:
            continue
        total += row['price'] * row['count']
    if total > 100:
        total -= 10
    return round(total * rate, 2)
";

fn renamed() -> String {
    PRICES
        .replace("total_price", "invoice_sum")
        .replace("rows", "lines")
        .replace("total", "amount")
}

/// The same with a loop more: long enough for a copy of it to be an alert.
fn longer(prices: &str) -> String {
    let more = "    for name in ('vat', 'eco', 'port'):\n        if settings.has(name):\n            rate += settings.tax(name) * 100\n    if rate < 0:\n        raise ValueError('a rate is positive')\n    return round(";
    prices.replace("    return round(", more)
}

#[test]
fn copies_are_found_across_files_and_not_across_languages() {
    let js = "function totalPrice(rows, rate) {
  let total = 0
  for (const row of rows) {
    if (row['paid']) continue
    total += row['price'] * row['count']
  }
  if (total > 100) total -= 10
  return round(total * rate, 2)
}
";
    let project = Project::new(
        "copies",
        &[("a/prices.py", PRICES), ("b/invoice.py", &renamed()), ("c/prices.js", js)],
    );
    let found = project.run(Tool::Duplicates, json!({}));
    let families = found["families"].as_array().unwrap();
    assert_eq!(families.len(), 1, "{found}");
    let names: Vec<_> = families[0]["places"].as_array().unwrap().iter().map(|p| &p["name"]).collect();
    assert_eq!(names, ["total_price", "invoice_sum"]);
    assert!(families[0]["chance"].as_f64().unwrap() >= 0.5);
    let elsewhere = project.run(Tool::Duplicates, json!({"under": "c"}));
    assert_eq!(elsewhere["total"], 0);
}

#[test]
fn declared_properties_are_accepted_and_bounds_are_refused() {
    let chunk = "def chunk_list(items, size):\n    out = []\n    for i in range(0, len(items), size):\n        out.append(items[i:i + size])\n    return out\n";
    let project = Project::new("declared", &[("util.py", chunk)]);
    for prop in ["all", "wide", "decided"] {
        assert!(Tool::Audit.info().input["properties"][prop].is_object(), "{prop}");
    }
    assert_eq!(Tool::Callers.info().input["required"], json!(["name"]));
    for tool in Tool::ALL.into_iter().filter(|t| *t != Tool::Callers) {
        assert!(tool.info().input.get("required").is_none(), "{tool:?}");
    }
    assert!(project.attempt(Tool::Callers, json!({})).unwrap_err().contains("missing field `name`"));
    let base = |tool: Tool| match tool {
        Tool::Find => json!({"words": "split a list into chunks"}),
        Tool::Callers => json!({"name": "chunk_list"}),
        _ => json!({}),
    };
    let sample = |tool: Tool, prop: &str| match (tool, prop) {
        (_, "limit") => json!(5),
        (_, "least_chance") => json!(0.5),
        (_, "all" | "wide" | "list" | "correct") => json!(true),
        (_, "skip") => json!(0),
        (_, "under") => json!("util.py"),
        (Tool::Find, "code") => json!("def f(x):\n    return x + 1\n"),
        (Tool::Find, "path") => json!("new.py"),
        (Tool::Find, "words") => json!("split a list into chunks"),
        (Tool::Check, "base") => json!("HEAD"),
        (Tool::Duplicates, "name") => json!("x=y"),
        (Tool::Callers, "name") => json!("chunk_list"),
        (Tool::Callers, "path") => json!("util.py"),
        (Tool::Audit, "decided") => json!(["x"]),
        _ => json!(null),
    };
    for tool in Tool::ALL {
        let props = tool.info().input["properties"].as_object().unwrap().clone();
        for prop in props.keys() {
            let mut input = base(tool);
            input[prop.as_str()] = sample(tool, prop.as_str());
            if let Err(why) = project.attempt(tool, input) {
                assert!(!why.contains("unknown field") && !why.contains("missing field"), "{tool:?} {prop}: {why}");
            }
        }
    }
    for (tool, input, needle) in [
        (Tool::Find, json!({"words": "split a list into chunks", "limit": 0}), "`limit` takes a number from 1 to 20, not 0"),
        (Tool::Find, json!({"words": "split a list into chunks", "limit": 21}), "`limit` takes a number from 1 to 20, not 21"),
        (Tool::Check, json!({"least_chance": -0.5}), "`least_chance` takes a number from 0 to 1, not -0.5"),
        (Tool::Check, json!({"least_chance": 1.5}), "`least_chance` takes a number from 0 to 1, not 1.5"),
        (Tool::Duplicates, json!({"limit": 0}), "`limit` takes a number from 1 to 200, not 0"),
        (Tool::Duplicates, json!({"limit": 201}), "`limit` takes a number from 1 to 200, not 201"),
        (Tool::Duplicates, json!({"list": true, "limit": 401}), "`limit` takes a number from 1 to 400, not 401"),
        (Tool::Duplicates, json!({"least_chance": 2}), "`least_chance` takes a number from 0 to 1, not 2"),
        (Tool::Audit, json!({"limit": 0}), "`limit` takes a number from 1 to 100, not 0"),
        (Tool::Audit, json!({"limit": 101}), "`limit` takes a number from 1 to 100, not 101"),
        (Tool::Slow, json!({"limit": 0}), "`limit` takes a number from 1 to 300, not 0"),
        (Tool::Slow, json!({"limit": 301}), "`limit` takes a number from 1 to 300, not 301"),
    ] {
        let why = project.attempt(tool, input).expect_err("outside the bounds");
        assert!(why.contains(needle), "{tool:?}: {why}");
    }
    assert!(project.attempt(Tool::Find, json!({"words": "split a list into chunks", "limit": 20})).is_ok());
    assert!(project.attempt(Tool::Audit, json!({"limit": 100})).is_ok());
}

#[test]
fn constants_and_rules_are_told_apart_from_copies() {
    let labels = "KINDS = {\n    'send_mail': 'Mail to send',\n    'call_back': 'Customer to call',\n    'write_quote': 'Quote to write',\n    'close_deal': 'Deal to close',\n}\n";
    let yaml = "kinds:\n  send_mail: Mail to send\n  call_back: Customer to call\n  write_quote: Quote to send\n  close_deal: Deal to close\n";
    let project = Project::new("data", &[("a/labels.py", labels), ("b/labels.yaml", yaml), ("a/prices.py", PRICES), ("b/invoice.py", &renamed()), ("c/other.py", "x = 1\n")]);
    let quiet = project.run(Tool::Duplicates, json!({}));
    assert_eq!((&quiet["data_total"], &quiet["data_left_out"]), (&json!(1), &json!(1)), "{quiet}");
    let found = project.run(Tool::Duplicates, json!({"all": true}));
    assert_eq!((&found["total"], &found["data_total"]), (&json!(1), &json!(1)), "{found}");
    let data = &found["data"][0];
    assert_eq!((&data["kind"], &data["what"], &data["count"]), (&json!("data"), &json!("table"), &json!(2)));
    assert_eq!((&data["read"], &data["chance"]), (&json!({"useful": 64, "of": 110}), &json!(null)));
    assert_eq!(data["drift"][0], "`write_quote` is `Quote to write` in a/labels.py:1 and `Quote to send` in b/labels.yaml:2");
    let elsewhere = project.run(Tool::Duplicates, json!({"under": "c"}));
    assert_eq!(elsewhere["data_total"], 0);
}

#[test]
fn counts_do_not_change_with_all() {
    let a = "import os\nMODE = \"alex\"\nLIMIT = 32\ndef fa():\n    return os.environ.get(\"APP_MODE\") or \"alex\"\n";
    let b = a.replace("def fa", "def fb");
    let project = Project::new("counts", &[("a.py", &a), ("b.py", &b)]);
    let quiet = project.run(Tool::Duplicates, json!({}));
    let all = project.run(Tool::Duplicates, json!({"all": true}));
    assert_eq!(quiet["data_total"], 2, "{quiet}");
    assert_eq!(all["data_total"], 2, "{all}");
    assert_eq!(all["data"].as_array().unwrap().len(), 1, "{all}");
    assert_eq!(all["data_left_out"], 1, "{all}");
    let less = |asked| project.run(Tool::Audit, asked)["less_sure"].clone();
    assert_eq!(less(json!({})), less(json!({"all": true})));
}

/// What nobody has judged is for the list alone: pages, and values without a name.
#[test]
fn an_agent_can_ask_for_all_of_it_one_line_each() {
    let card = "<div class=\"card\">\n  <h2>{{ chart.name }}</h2>\n  <p class=\"muted\">Created by {{ chart.creator.name }}</p>\n  <p class=\"muted\">Updated {{ chart.updated_at }}</p>\n</div>\n";
    let project = Project::new(
        "list",
        &[("a/prices.py", PRICES), ("a/invoice.py", &renamed()), ("views/a.twig", card), ("views/b.twig", &card.replace("chart", "board")), ("c/day.py", "BOX = dict(south=29, north=34, east=36)\n"), ("c/week.py", "def inside(l):\n    return l.lat >= 29 and l.lat <= 34 and l.lng <= 36\n")],
    );
    let found = project.run(Tool::Duplicates, json!({"list": true}));
    let lines = |found: &Value| -> Vec<String> { found["list"].as_array().unwrap().iter().flat_map(|g| g["lines"].as_array().unwrap()).map(|l| l.as_str().unwrap().to_owned()).collect() };
    let told = lines(&found);
    assert_eq!((told.len(), &found["total"], &found["next"]), (3, &json!(3), &json!(null)), "{found}");
    assert!(told[0].starts_with("1* same, names changed | a/") && told[0].contains(" ; ./"), "{found}");
    assert!(told.iter().any(|l| l.contains(" lines: ") && l.ends_with("| views/a.twig:1-5 ; ./b.twig:1-5")), "{found}");
    assert!(told[2].ends_with("values: 29, 34, 36 | c/day.py:1 ; ./week.py:2"), "{found}");
    assert_eq!(found["list"][2]["path"], "c/day.py");
    assert_eq!(lines(&project.run(Tool::Duplicates, json!({"list": true, "skip": 2}))), told[2..]);
    let first = project.run(Tool::Duplicates, json!({"list": true, "limit": 1}));
    assert_eq!((lines(&first), &first["next"]), (told[..1].to_vec(), &json!(1)));
    assert_eq!(project.run(Tool::Duplicates, json!({"list": true, "under": "views"}))["total"], 1);
    assert_eq!(project.run(Tool::Duplicates, json!({"list": true, "under": "views/a.twig"}))["total"], 1);
    // A person asking for everything is not shown them.
    let all = project.run(Tool::Duplicates, json!({"all": true}));
    assert_eq!((&all["total"], &all["data_total"]), (&json!(1), &json!(0)), "{all}");
}

/// The same for slow code: what `sci slow --list` tells, with the words to sort it.
#[test]
fn an_agent_can_ask_for_all_that_may_be_slow() {
    let project = Project::new(
        "slow-list",
        &[
            ("shop.py", "import requests\n\n\ndef names(ids):\n    out = []\n    for one in ids:\n        out.append(requests.get(f'https://a.example/{one}').json())\n    return out\n\n\ndef stock(ids):\n    for one in ids:\n        requests.post('https://a.example/stock', json=one)\n"),
            ("tools/build.sh", "for f in *.png; do\n  curl -s https://a.example/$f\ndone\n"),
        ],
    );
    let found = project.run(Tool::Slow, json!({}));
    let list = found["list"].as_array().unwrap();
    assert!(list.iter().any(|l| l.as_str().unwrap().contains("shop.py:4-8 names")), "{found}");
    assert!(found["how"].as_str().unwrap().contains("Keep A and B."), "{found}");
    assert_eq!((found["total"].as_u64().unwrap() as usize, &found["next"]), (list.len(), &json!(null)));
    let first = project.run(Tool::Slow, json!({"limit": 1}));
    assert_eq!((&first["list"][0], &first["next"]), (&list[0], &json!(1)));
    assert_eq!(project.run(Tool::Slow, json!({"skip": 1}))["list"][0], list[1]);
    // A folder that holds nothing but scripts.
    assert_eq!(project.run(Tool::Slow, json!({"under": "tools"}))["total"], 1);
}

/// A file written by a tool is not read for `slow`, however many calls it
/// holds, and is counted with what was left out; ordinary code is still read.
#[test]
fn a_file_written_by_a_tool_is_counted_and_not_read_for_slow() {
    let bundle = ("a(b);".repeat(500) + "\n").repeat(160);
    let project = Project::new(
        "slow-bundle",
        &[
            ("shop.py", "import requests\n\n\ndef names(ids):\n    out = []\n    for one in ids:\n        out.append(requests.get(f'https://a.example/{one}').json())\n    return out\n"),
            ("assets/bundle.js", &bundle),
        ],
    );
    let found = project.run(Tool::Slow, json!({}));
    assert!(found["list"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("shop.py:4-8 names")), "{found}");
    assert_eq!(found["not_read"], "written by a tool: assets/bundle.js", "{found}");
}

/// `slow` reads scripts line by line: they are not counted with what was not
/// read, though a language it does not read still is.
#[test]
fn a_script_slow_reads_is_not_counted_as_not_read() {
    let project = Project::new(
        "slow-scripts",
        &[
            ("check.sh", "#!/bin/bash\nfor f in *.txt; do\n    grep -q \"foo\" \"$f\"\n    grep -q \"bar\" \"$f\"\ndone\n"),
            ("main.c", "int main(void) { return 0; }\n"),
            ("app/main.dart", "void main() {}\n"),
        ],
    );
    let found = project.run(Tool::Slow, json!({}));
    assert!(found["list"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("check.sh")), "{found}");
    assert_eq!(found["not_read"], "1 file in Dart", "{found}");
}

/// A minified bundle is not read as code for `callers`: its calls are not
/// linked, and the calls of ordinary code still are.
#[test]
fn a_minified_bundle_is_not_read_for_callers() {
    let bundle = ("function b(){return helper(41)};".repeat(600) + "\n").repeat(20);
    let project = Project::new(
        "callers-bundle",
        &[
            ("src/util.js", "export function helper(x) { return x + 1; }\nexport function mainFn(items) { let t = 0; for (const it of items) { t += helper(it); } return t; }\n"),
            ("public/vite/assets/index.js", &bundle),
        ],
    );
    let found = project.run(Tool::Callers, json!({"name": "helper"}));
    assert_eq!(found["found"][0]["callers"][0]["path"], "src/util.js", "{found}");
    assert!(found.get("not_linked").is_none(), "{found}");
}

/// With nothing sure, `slow` and `slow --all` point to the list, with its
/// number; a sure place is still told as one place.
#[test]
fn slow_with_nothing_sure_points_to_the_list() {
    let project = Project::new(
        "slow-nothing",
        &[("app.py", "import json\nfrom pathlib import Path\n\ndef load_all(names):\n    out = []\n    for n in names:\n        out.append(json.loads(Path(n).read_text()))\n    return out\n\ndef total_size(paths):\n    total = 0\n    for p in paths:\n        total += len(Path(p).read_bytes())\n    return total\n")],
    );
    let cli = |project: &Project, args: &[&str]| {
        let said = Command::new(env!("CARGO_BIN_EXE_sci")).args(args).arg("--repo").arg(&project.0).env("XDG_CACHE_HOME", project.0.join(".git")).output().unwrap();
        String::from_utf8(said.stdout).unwrap()
    };
    for args in [&["slow", "--all"][..], &["slow"][..]] {
        let text = cli(&project, &args);
        assert!(text.contains("nothing sure in 1 file outside tests; 2 functions may be slow, for an agent to open and sort: sci slow --list"), "{args:?}: {text}");
    }
    let sure = Project::new("slow-sure", &[("a.py", "def kept(users, banned: list):\n    out = []\n    for user in users:\n        if user not in banned:\n            out.append(user)\n    return out\n")]);
    let text = cli(&sure, &["slow", "--all"]);
    assert!(text.contains("1 place in 1 file outside tests"), "{text}");
    assert!(!text.contains("nothing sure"), "{text}");
}

/// The script of a page is code as any other, where it is written; the page around it is left alone.
#[test]
fn scripts_inside_pages_are_seen_by_every_command() {
    let body = |n: &str| format!("export function {n}(rows: number[], rate: number): number {{\n  let total = 0;\n  for (const row of rows) {{\n    if (row > 3) {{\n      total += row * rate;\n    }}\n    total -= 1;\n  }}\n  return Math.round(total * 100) / 100;\n}}\n");
    let page = |script: &str| format!("<template>\n  <p @click=\"totalPrice(rows, 2)\">é</p>\n</template>\n<script lang=\"ts\">\n{script}</script>\n<style>\np {{ color: red }}\n</style>\n");
    let (a, b) = (page(&body("totalPrice")), page(&body("invoiceSum")));
    let project = Project::new("pages", &[("src/A.vue", &a), ("src/B.vue", &b), ("src/use.ts", "import { totalPrice } from './A.vue';\nexport const shown = totalPrice([1, 5], 2);\n"), ("about.html", "<h1>About</h1>\n")]);
    let found = project.run(Tool::Find, json!({"code": body("sumOf"), "path": "src/New.vue"}));
    assert_eq!((&found["found"][0]["lines"], &found["searched"]["scripts_only"]), (&json!([5, 14]), &json!(2)), "{found}");
    assert!(found["found"][0]["source"].as_str().is_some_and(|s| s.starts_with("export function")), "{found}");
    assert!(found["advice"].as_str().is_some_and(|a| a.ends_with("stays inside its component: move it to a module that both import.")), "{found}");
    let copies = project.run(Tool::Duplicates, json!({"all": true, "correct": true}));
    assert_eq!((&copies["total"], &copies["families"][0]["places"][0]["path"]), (&json!(1), &json!("src/A.vue")), "{copies}");
    assert!(copies["families"][0]["correction"].is_null() && copies["families"][0]["no_correction"].as_str().is_some_and(|w| w.contains("is a page")), "{copies}");
    let callers = project.run(Tool::Callers, json!({"name": "totalPrice"}));
    assert_eq!((&callers["found"][0]["callers"][0]["path"], &callers["not_linked"]["count"]), (&json!("src/use.ts"), &json!(2)), "{callers}");
    assert_eq!(callers["not_linked"]["calls"][0]["line"], 2, "{callers}");
}

/// A component file of the name asked for, with no function or class of
/// that name: its importers and their tags are sure; nobody importing it is
/// said, with no verdict; a function of that name is told as before.
#[test]
fn callers_of_a_component_file_tell_where_it_is_imported_and_used() {
    let panel = "<script setup lang=\"ts\">\nimport { ref } from 'vue'\nconst items = ref<string[]>(['one'])\nfunction renderItem(index: number): string { return items.value[index] ?? '' }\n</script>\n<template>\n  <div>{{ renderItem(0) }}</div>\n</template>\n";
    let app = "<script setup lang=\"ts\">\nimport AlphaPanel from './components/AlphaPanel.vue'\n</script>\n<template>\n  <AlphaPanel />\n  <alpha-panel />\n</template>\n";
    let project = Project::new("component-callers", &[("src/components/AlphaPanel.vue", panel), ("src/App.vue", app)]);
    let found = project.run(Tool::Callers, json!({"name": "AlphaPanel"}));
    assert_eq!(found["component"], json!({"path": "src/components/AlphaPanel.vue"}), "{found}");
    assert_eq!(found["uses"], json!([{"path": "src/App.vue", "line": 2, "in": ""}, {"path": "src/App.vue", "line": 5, "in": ""}, {"path": "src/App.vue", "line": 6, "in": ""}]), "{found}");
    assert_eq!(found["total"], 0, "{found}");
    let lonely = Project::new("component-lonely", &[("src/Lonely.vue", "<script setup>\nconst x = 1\n</script>\n<template><p>hi</p></template>\n"), ("src/App.vue", "<template><p>hi</p></template>\n")]);
    let found = lonely.run(Tool::Callers, json!({"name": "Lonely"}));
    assert_eq!(found["component"], json!({"path": "src/Lonely.vue"}), "{found}");
    assert_eq!(found["uses"], json!([]), "{found}");
    let named = Project::new("component-named", &[("src/TagTree.vue", "<script setup>\nconst x = 1\n</script>\n<template><p>hi</p></template>\n"), ("src/tags.ts", "export function TagTree() { return 1; }\n")]);
    let found = named.run(Tool::Callers, json!({"name": "TagTree"}));
    assert!(found["component"].is_null() && found["total"] == 1, "{found}");
}

/// What was not compared is not passed over.
#[test]
fn copies_in_files_of_others_are_counted_as_not_compared() {
    let project = Project::new("aside", &[("app/a.py", PRICES), ("vendor/x/a.py", PRICES), ("app/gen_pb2.py", &format!("# Generated by the protocol buffer compiler.  DO NOT EDIT!\n{PRICES}"))]);
    let found = project.run(Tool::Duplicates, json!({"all": true}));
    assert_eq!((&found["total"], &found["not_compared"]), (&json!(0), &json!({"other people's code": 1, "written by a tool": 1})), "{found}");
    assert_eq!(project.run(Tool::Duplicates, json!({"under": "app"}))["not_compared"], json!({"written by a tool": 1}));
}

/// No definition was read, but the name stands in code that was left out:
/// where it stands, and why that code was not read, are said.
#[test]
fn a_name_only_in_files_of_others_is_located() {
    let driver = |name: &str| format!("typedef struct {{ void (*process_report)(int); }} drv_t;\nstatic void {name}(int x) {{ (void)x; }}\nconst drv_t {name}_driver = {{ .process_report = {name} }};\n");
    let (mouse, pad) = (driver("mouse_process_report"), driver("pad_process_report"));
    let project = Project::new("vendored-name", &[("src/generic/mouse.c", &mouse), ("src/vendors/sony/pad.c", &pad)]);
    let found = project.run(Tool::Callers, json!({"name": "pad_process_report"}));
    assert_eq!(found["total"], 0, "{found}");
    assert_eq!(found["no_definition"], json!("pad_process_report"), "{found}");
    assert!(found["written_in"].as_array().is_some_and(|p| p.iter().any(|w| w["path"] == "src/vendors/sony/pad.c" && w["line"] == 3)), "{found}");
    assert!(found["left_out_why"].as_array().is_some_and(|w| w.iter().any(|i| i["folder"] == "src/vendors" && i["what"] == "other people's code")), "{found}");
    // The same name in the project's own code is still found as before.
    let control = project.run(Tool::Callers, json!({"name": "mouse_process_report"}));
    assert_eq!(control["total"], 1, "{control}");
    assert!(control.get("no_definition").is_none(), "{control}");
    let searched = project.run(Tool::Find, json!({"words": "pad process report"}));
    assert!(searched["searched"]["not_searched"].as_array().is_some_and(|a| a.iter().any(|i| i["count"] == 1 && i["what"] == "other people's code" && i["folder"] == "src/vendors")), "{searched}");
}

#[test]
fn nothing_left_out_is_nothing_told() {
    let project = Project::new("all-read", &[("a.py", "def f(x):\n    return x + 1\n")]);
    let found = project.run(Tool::Find, json!({"words": "add one to a number"}));
    assert!(found["searched"].get("not_searched").is_none(), "{found}");
}

#[test]
fn kotlin_library_is_not_proposed_without_kotlin() {
    let java = "package app;\nimport java.util.List;\npublic class FilterUtil {\n    public List<String> filterItems(List<String> items) {\n        return items.stream().filter(s -> !s.isEmpty()).toList();\n    }\n}\n";
    let named = |found: &Value| found["libraries"].as_array().cloned().unwrap_or_default().iter().map(|l| l["name"].as_str().unwrap_or("").to_owned()).collect::<Vec<_>>();
    let project = Project::new("kotlin-absent", &[("FilterUtil.java", java)]);
    let found = project.run(Tool::Find, json!({"words": "filter elements matching condition"}));
    assert!(named(&found).iter().all(|n| !n.starts_with("kotlin.")), "{found}");
    // A project with Kotlin lines of its own may be proposed Kotlin.
    let kotlin = "fun main() {\n    val items = listOf(\"a\", \"\")\n    val kept = items.filter { it.isNotEmpty() }\n    println(kept)\n    println(kept.size)\n    println(items.size)\n}\n";
    let project = Project::new("kotlin-present", &[("FilterUtil.java", java), ("Main.kt", kotlin)]);
    let found = project.run(Tool::Find, json!({"words": "filter elements matching condition"}));
    assert!(named(&found).iter().any(|n| n.starts_with("kotlin.")), "{found}");
}

/// An `execute` arrow answers for the words of the object it stands in and
/// of the constant that receives it, not only for its own body.
#[test]
fn an_execute_answers_for_the_words_of_its_object() {
    let slack = "const summarizeThread = createTool({\n  id: \"summarize-thread\",\n  description: \"Summarize a Slack thread into a short digest\",\n  execute: async ({ threadId }) => {\n    const thread = await fetchThread(threadId);\n    return summarize(thread);\n  },\n});\nfunction fetchThread(id) { return id; }\nfunction summarize(t) { return t; }\nfunction unrelatedAlpha(x) { return x + 1; }\n";
    let other = slack.replace("summarizeThread", "mangleInvoice").replace("summarize-thread", "mangle-invoice").replace("Summarize a Slack thread into a short digest", "Mangle a paper invoice").replace("threadId", "invoiceId").replace("fetchThread", "fetchInvoice").replace("summarize(thread)", "mangle(invoice)");
    let invoice = Project::new("tool-invoice", &[("tool.ts", &other)]);
    let by_other_words = invoice.run(Tool::Find, json!({"words": "summarize a slack thread"}));
    assert_ne!(by_other_words["found"][0]["name"], "execute", "{by_other_words}");
    let project = Project::new("tool-slack", &[("tool.ts", slack)]);
    let found = project.run(Tool::Find, json!({"words": "summarize a slack thread"}));
    assert_eq!(found["found"][0]["name"], "execute", "{found}");
    assert_eq!(found["found"][0]["path"], "tool.ts", "{found}");
}

/// A function that exists only in the tests is never the closest for code
/// that is not a test: it comes after the others, marked.
#[test]
fn a_function_of_the_tests_is_not_the_closest() {
    let source = "fn render_row_form(row: &Row, compact: bool) -> Vec<String> {\n    let mut lines = vec![format!(\"{} {}\", row.name, row.value)];\n    if compact {\n        lines.push(\"more\".to_string());\n    }\n    lines\n}\n\n#[cfg(test)]\nfn render_row(row: &Row, opts: &Opts) -> Vec<String> {\n    render_row_form(row, opts.compact)\n}\n\nstruct Row {\n    name: String,\n    value: i32,\n}\nstruct Opts {\n    compact: bool,\n}\n";
    let project = Project::new("tests-only", &[("src/lib.rs", source)]);
    let found = project.run(Tool::Find, json!({"words": "render a row for a pane"}));
    assert_eq!(found["found"][0]["name"], "render_row_form", "{found}");
    assert_eq!(found["found"][1]["name"], "render_row", "{found}");
    assert_eq!(found["found"][1]["tests_only"], true, "{found}");
    assert!(!found["advice"].as_str().unwrap().contains("The closest is `render_row`"), "{found}");
    // The same draft, meant for a file of the tests, keeps it first.
    let draft = "fn render_row(row: &Row, opts: &Opts) -> Vec<String> {\n    render_row_form(row, opts.compact)\n}\n";
    let prod = project.run(Tool::Find, json!({"code": draft, "path": "src/new.rs"}));
    assert_eq!(prod["found"][0]["name"], "render_row_form", "{prod}");
    assert_eq!(prod["found"][1]["tests_only"], true, "{prod}");
    let test = project.run(Tool::Find, json!({"code": draft, "path": "tests/render_row.rs"}));
    assert_eq!(test["found"][0]["name"], "render_row", "{test}");
}

/// An exact copy of a function of the tests is the closest for code that is
/// not a test, marked as tests only: it can be moved, not called there.
#[test]
fn an_exact_copy_of_a_test_function_is_the_closest() {
    let close = "def teardown(self):\n    self.shell.stop()\n    for name in self.names:\n        os.environ.pop(name, None)\n    self.names = []\n    self.shell = None\n    os.chdir(self.home)\n";
    let util = "def human_size(n):\n    names = ['B', 'kB', 'MB']\n    i = 0\n    while n >= 1000 and i < len(names) - 1:\n        n /= 1000\n        i += 1\n    return f'{n:.1f} {names[i]}'\n\n\ndef other_helper(x):\n    total = 0\n    for i in range(x):\n        total += i * 2\n    return total\n";
    let project = Project::new("exact-from-tests", &[("tests/test_close.py", &format!("import os\n\n\n{close}")), ("src/util.py", util)]);
    let found = project.run(Tool::Find, json!({"code": close, "path": "src/close.py"}));
    assert_eq!(found["found"][0]["name"], "teardown", "{found}");
    assert_eq!(found["found"][0]["tests_only"], true, "{found}");
    assert!(found["advice"].as_str().unwrap().contains("`teardown` in tests/test_close.py:4 (tests only)"), "{found}");
}

/// A function that gives other results is said to do so first, even when it
/// is not exported: moving it is advice only once it may be called as it is.
#[test]
fn other_results_are_said_before_moving_a_private_function() {
    let draft = "export function retryWaitMs(attempt: number, baseMs = 250, maxMs = 5000): number {\n  const exponential = Math.pow(2, attempt) * baseMs;\n  const capped = Math.min(maxMs, exponential);\n  return Math.floor(capped * (0.5 + Math.random() * 0.5));\n}\n";
    let kept = "function backoffDelay(attempt: number, cfg: Required<RetryCfg>): number {\n  const exponential = cfg.baseDelayMs * Math.pow(2, attempt - 1);\n  const capped = Math.min(cfg.maxDelayMs, exponential);\n  return Math.floor(Math.random() * capped);\n}\n";
    let project = Project::new("private-differs", &[("retry.ts", kept)]);
    let found = project.run(Tool::Find, json!({"code": draft, "path": "other.ts"}));
    let advice = found["advice"].as_str().unwrap();
    assert!(advice.contains("gave other results") && advice.contains("Do not call it as it is"), "{found}");
    assert!(!advice.contains("move it where both can call it"), "{found}");
    // The same function word for word may still be moved.
    let same = project.run(Tool::Find, json!({"code": kept, "path": "other.ts"}));
    assert!(same["advice"].as_str().unwrap().contains("move it where both can call it"), "{same}");
    // And one of the tests: other results are said there too.
    let tests = Project::new("tests-differ", &[("retry.test.ts", &kept.replace("function backoffDelay", "export function backoffDelay"))]);
    let found = tests.run(Tool::Find, json!({"code": draft, "path": "other.ts"}));
    let advice = found["advice"].as_str().unwrap();
    assert!(advice.contains("gave other results") && advice.contains("Do not call it as it is"), "{found}");
}

/// A function shown with a situation where it gives something else is not
/// advised as a plain call: the advice says the results are not all the same.
#[test]
fn the_advice_says_so_when_the_example_differs() {
    let kept = "package mini\n\nimport \"net/url\"\n\nfunc EscapePathSeg(s string) string {\n\treturn url.PathEscape(s)\n}\n";
    let draft = "package mini\n\nimport \"net/url\"\n\nfunc MyEscape(s string) string {\n\treturn url.QueryEscape(s)\n}\n";
    let project = Project::new("example-differs", &[("esc.go", kept)]);
    let found = project.run(Tool::Find, json!({"code": draft, "path": "newesc.go"}));
    let advice = found["advice"].as_str().unwrap();
    assert!(!advice.contains("Call it, or extend it"), "{found}");
    assert!(advice.contains("not every result is the same") || advice.contains("gave other results"), "{found}");
}

/// A function inside what holds it is not advised as a call to that name:
/// the name holds an object, and the function is the callback inside it.
#[test]
fn a_function_inside_what_holds_it_is_not_advised_by_that_name() {
    let body = "  const keyFormats = ['pem-key', 'pkcs12'];\n  if (keyFormats.includes(data.format) && data.encryptPrivateKey && !data.password) {\n    return false;\n  }\n  return true;\n";
    let kept = format!("export const downloadCertificateSchema = z.object({{\n  id: z.string(),\n}}).refine((data) => {{\n{body}}});\n");
    let draft = format!("export function checkDownload(data) {{\n{body}}}\n");
    let project = Project::new("inside-holder", &[("schemas.ts", &kept)]);
    let found = project.run(Tool::Find, json!({"code": draft, "path": "other.ts"}));
    let advice = found["advice"].as_str().unwrap();
    assert!(advice.contains("the function inside `downloadCertificateSchema`"), "{found}");
    assert!(!advice.contains("Call downloadCertificateSchema"), "{found}");
    // Bound to itself, the same body is advised by its name as before.
    let bound = format!("export const checkFormat = (data) => {{\n{body}}};\n");
    let project = Project::new("inside-bound", &[("schemas.ts", &bound)]);
    let found = project.run(Tool::Find, json!({"code": draft, "path": "other.ts"}));
    let advice = found["advice"].as_str().unwrap();
    assert!(advice.contains("checkFormat") && !advice.contains("the function inside"), "{found}");
}

/// A copy that calls itself under its own name is called, not given a
/// parameter for its own name, in `find --code` and in `duplicates`.
#[test]
fn a_copy_calling_itself_by_its_own_name_is_the_same() {
    let draft = "func checkGone(_ e: Error) -> Bool {\n    switch e {\n    case .partial(let kids):\n        return kids.contains { checkGone($0) }\n    default:\n        return true\n    }\n}\n";
    let kept = "enum ZonePolicy {\n    static func isZoneMissing(_ error: Error) -> Bool {\n        switch error {\n        case .partial(let children):\n            return children.contains { isZoneMissing($0) }\n        default:\n            return true\n        }\n    }\n}\n";
    let project = Project::new("itself", &[("zone.swift", kept)]);
    let found = project.run(Tool::Find, json!({"code": draft, "path": "draft.swift"}));
    assert_eq!(found["advice"], "Call isZoneMissing from zone.swift instead.", "{found}");
    let both = Project::new("itself-both", &[("zone.swift", kept), ("a.swift", draft)]);
    let dups = both.run(Tool::Duplicates, json!({"all": true}));
    let why = dups["families"][0]["why"].as_str().unwrap_or("");
    assert!(why.contains("same results") && !why.contains("is a parameter"), "{dups}");
}

/// A message is a text, not a query; its place is its class, not the constructor.
#[cfg(feature = "all-languages")]
#[test]
fn a_message_default_is_a_text_of_its_class() {
    let ends = "<?php\nfinal class EndsWith {\n    public string $message = 'This value must end with one of: {{ values }}.';\n    public string $notMessage = 'This value must not end with any of: {{ values }}.';\n    public function __construct(\n        public readonly array $values,\n        public readonly bool $match = true,\n        ?string $message = null,\n        ?string $notMessage = null,\n    ) {\n        if (!\\in_array($this->values, explode(',', $match ? 'x' : 'y'))) {\n            throw new \\InvalidArgumentException('no');\n        }\n        $this->message = $message ?? $this->message;\n        $this->notMessage = $notMessage ?? $this->notMessage;\n    }\n}\n";
    let starts = ends.replace("EndsWith", "StartsWith").replace("must end with", "must start with").replace("must not end with", "must not start with");
    let project = Project::new("message-text", &[("EndsWith.php", ends), ("StartsWith.php", &starts)]);
    let dups = project.run(Tool::Duplicates, json!({"all": true}));
    let family = &dups["families"][0];
    let why = family["why"].as_str().unwrap_or("");
    assert!(why.contains("same code around two different texts:"), "{dups}");
    assert!(!why.contains("two different queries"), "{dups}");
    let names: Vec<&str> = family["places"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["EndsWith", "StartsWith"], "{dups}");
    assert_eq!(family["places"][0]["lines"][0], json!(2), "{dups}");
    // A difference inside the constructor itself stays the constructor's place.
    let one = ends.replace("throw new \\InvalidArgumentException('no')", "throw new \\InvalidArgumentException('yes')");
    let other = Project::new("message-inside", &[("A.php", ends), ("B.php", &one)]);
    let dups = other.run(Tool::Duplicates, json!({"all": true}));
    let names: Vec<&str> = dups["families"][0]["places"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert!(names.iter().all(|n| *n != "EndsWith"), "{dups}");
}

/// A draft holding only a class of data is told the class of the project
/// whose fields it shares, names and types together.
#[test]
fn a_draft_of_only_a_class_of_data_is_compared_by_its_fields() {
    let kept = "from dataclasses import dataclass, field\n\n\n@dataclass\nclass TaskRef:\n    task_id: str\n    root_id: str\n    parent_id: str | None = None\n";
    let draft = "from dataclasses import dataclass, field\n\n\n@dataclass\nclass JobRef:\n    job_id: str\n    root_id: str\n    parent_id: str | None = None\n";
    let project = Project::new("data-class", &[("models.py", kept)]);
    let found = project.run(Tool::Find, json!({"code": draft, "path": "replacement.py"}));
    assert_eq!(found["advice"], "JobRef looks like TaskRef in models.py:5: the same 3 fields", "{found}");
    assert_eq!(found["looks_like"], "JobRef looks like TaskRef in models.py:5: the same 3 fields", "{found}");
    // Fields of other names and types are not alike.
    let other = Project::new("data-class-other", &[("models.py", "@dataclass\nclass Other:\n    alpha: int\n    beta: int\n    gamma: int\n")]);
    let found = other.run(Tool::Find, json!({"code": draft, "path": "replacement.py"}));
    assert!(!found["advice"].as_str().unwrap().contains("JobRef looks like"), "{found}");
}

/// Methods made by `define_method`, `attr_reader`, `scope` and `delegate`
/// are found by their names, as the callers index already knows them.
#[test]
fn ruby_methods_made_by_calls_are_found_by_their_names() {
    let defined = "class Defined\n  define_method(:via_define_method_target) { 123 }\n\n  def regular_method\n    via_define_method_target\n  end\nend\n";
    let model = "class Model\n  attr_reader :display_name\n\n  delegate :title, to: :author\n\n  scope :active_users, -> { where(active: true) }\nend\n";
    let project = Project::new("ruby-made", &[("lib/dynamic.rb", defined), ("lib/model.rb", model)]);
    let names = |words: &str| {
        let found = project.run(Tool::Find, json!({"words": words}));
        found["found"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert!(names("via define method target").iter().any(|n| n == "via_define_method_target"));
    assert!(names("display name").iter().any(|n| n == "display_name"));
    assert!(names("title").iter().any(|n| n == "title"));
    assert!(names("active users").iter().any(|n| n == "active_users"));
}

/// Outside of `vendor`, their licence says whose they are.
#[test]
fn a_library_copied_with_its_licence_is_not_compared() {
    let project = Project::new("licensed", &[("LICENSE", "Copyright (c) 2026 Ann Lee\n"), ("mesh/LICENSE", "Copyright (c) 2015 Denis Moreau\n"), ("mesh/total.py", PRICES), ("mesh/again.py", PRICES), ("app/main.py", "print(1)\n"), ("app/more.py", "import os\n"), ("app/last.py", "def one(a):\n    return a\n")]);
    let found = project.run(Tool::Duplicates, json!({"all": true}));
    assert_eq!((&found["total"], &found["not_compared"]), (&json!(0), &json!({"other people's code": 2})), "{found}");
}

#[test]
fn callers_follow_imports_and_types() {
    let project = Project::new(
        "callers",
        &[
            ("shop.py", "class Cart:\n    def total(self):\n        return 1\n\n\ndef total(x):\n    return x\n"),
            ("use.py", "from shop import Cart\n\n\ndef pay():\n    cart = Cart()\n    return cart.total()\n"),
        ],
    );
    let found = project.run(Tool::Callers, json!({"name": "Cart.total"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["callers"], json!([{"path": "use.py", "line": 6, "in": "pay"}]));
    let class = project.run(Tool::Callers, json!({"name": "Cart"}));
    assert_eq!(class["found"][0]["count"], 1, "{class}");
    assert_eq!(project.run(Tool::Callers, json!({"name": "total", "path": "shop.py"}))["total"], 2);
}

/// `endpointCount: _countEndpoints` and `export { _count as count }`: the other
/// name finds the function, with the calls made through it.
#[test]
fn callers_find_a_function_exported_under_another_name() {
    let project = Project::new(
        "callers-alias",
        &[
            ("package.json", "{\"name\": \"demo\", \"private\": true, \"main\": \"app.js\"}\n"),
            ("service.js", "function _countEndpoints(list) {\n  return list.length;\n}\n\nmodule.exports = {\n  endpointCount: _countEndpoints,\n};\n"),
            ("app.js", "const { endpointCount } = require(\"./service\");\n\nfunction main(items) {\n  return endpointCount(items) + require(\"./service\").endpointCount(items);\n}\n\nmain([]);\n"),
        ],
    );
    let found = project.run(Tool::Callers, json!({"name": "endpointCount", "path": "service.js"}));
    assert_eq!(found["total"], 1, "{found}");
    assert!(found["found"][0]["name"].as_str().unwrap_or("").ends_with("_countEndpoints"), "{found}");
    assert_eq!(found["found"][0]["count"], 2, "{found}");
    assert_eq!(found["found"][0]["callers"][0]["in"], "main", "{found}");
    let dotted = Project::new(
        "callers-alias-dotted",
        &[
            ("package.json", "{\"name\": \"demo\", \"private\": true, \"main\": \"app.js\"}\n"),
            ("service.js", "function _countEndpoints(list) {\n  return list.length;\n}\n\nexports.endpointCount = _countEndpoints;\n"),
            ("app.js", "const service = require(\"./service\");\n\nservice.endpointCount([]);\n"),
        ],
    );
    let found = dotted.run(Tool::Callers, json!({"name": "endpointCount", "path": "service.js"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    let esm = Project::new(
        "callers-alias-esm",
        &[
            ("service.js", "function _count(list) {\n  return list.length;\n}\n\nexport { _count as count };\n"),
            ("app.js", "import { count } from \"./service.js\";\n\ncount([]);\n"),
        ],
    );
    let found = esm.run(Tool::Callers, json!({"name": "count", "path": "service.js"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    assert_eq!(project.run(Tool::Callers, json!({"name": "missing", "path": "service.js"}))["total"], 0);
}

/// A package-level variable holding a function is its definition, and the
/// same at the top in python, rust, C# and swift.
#[test]
fn callers_find_a_function_held_by_a_top_level_variable() {
    let project = Project::new("callers-go-var", &[
        ("go.mod", "module exb\n\ngo 1.22\n"),
        ("a.go", "package exb\n\nvar probeFn = func() bool { return true }\n\nvar (\n    otherFn = func() bool { return false }\n)\n\nfunc UseIt() bool {\n    return probeFn() && otherFn()\n}\n"),
    ]);
    let found = project.run(Tool::Callers, json!({"name": "probeFn"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["name"], "probeFn", "{found}");
    assert_eq!(found["found"][0]["line"], 3, "{found}");
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    assert_eq!(found["found"][0]["callers"][0]["in"], "UseIt", "{found}");
    let grouped = project.run(Tool::Callers, json!({"name": "otherFn"}));
    assert_eq!(grouped["total"], 1, "{grouped}");
    assert_eq!(grouped["found"][0]["count"], 1, "{grouped}");
    // A name with no definition there is still told as such.
    assert_eq!(project.run(Tool::Callers, json!({"name": "missing"}))["total"], 0);
    let py = Project::new("callers-py-lambda", &[("a.py", "probe = lambda x: x + 1\n\ndef use_it():\n    return probe(1)\n")]);
    let found = py.run(Tool::Callers, json!({"name": "probe"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    let rs = Project::new("callers-rs-static", &[("a.rs", "static PROBE: fn() -> bool = || true;\n\nfn use_it() -> bool { PROBE() }\n")]);
    assert_eq!(rs.run(Tool::Callers, json!({"name": "PROBE"}))["total"], 1);
    let cs = Project::new("callers-cs-field", &[
        ("a.cs", "namespace Ex;\npublic static class C {\n    public static readonly System.Func<int> F = () => 1;\n    public static int G() { return F(); }\n}\n"),
        ("a.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>"),
    ]);
    let found = cs.run(Tool::Callers, json!({"name": "F"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["name"], "Ex.C.F", "{found}");
    let sw = Project::new("callers-sw-let", &[("a.swift", "let f: () -> Int = { 1 }\nfunc g() -> Int { return f() }\n")]);
    assert_eq!(sw.run(Tool::Callers, json!({"name": "f"}))["total"], 1);
    let kt = Project::new("callers-kt-val", &[("a.kt", "val f = { 1 }\nfun g(): Int { return f() }\n")]);
    assert_eq!(kt.run(Tool::Callers, json!({"name": "f"}))["total"], 1);
}

/// A name with its package or folder in front finds what the short name
/// finds; with a front that agrees with none, it is told where the short one is.
#[test]
fn callers_find_a_name_with_its_package_in_front() {
    let project = Project::new("callers-qualified", &[
        ("go.mod", "module exc\n\ngo 1.22\n"),
        ("main.go", "package exc\n\nimport \"exc/sub\"\n\nfunc Use() int {\n    w := sub.Widget{N: 21}\n    return w.Double()\n}\n"),
        ("sub/sub.go", "package sub\n\ntype Widget struct{ N int }\n\nfunc (w Widget) Double() int { return w.N * 2 }\n"),
    ]);
    for name in ["sub.Widget.Double", "Widget.Double"] {
        let found = project.run(Tool::Callers, json!({"name": name}));
        assert_eq!(found["total"], 1, "{name}: {found}");
        assert_eq!(found["found"][0]["count"], 1, "{name}: {found}");
    }
    let found = project.run(Tool::Callers, json!({"name": "sub.Widget"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["name"], "Widget", "{found}");
    let wrong = project.run(Tool::Callers, json!({"name": "other.Widget.Double"}));
    assert_eq!(wrong["total"], 0, "{wrong}");
    assert_eq!(wrong["elsewhere"]["name"], "Widget.Double", "{wrong}");
    assert_eq!(wrong["elsewhere"]["in"], "other", "{wrong}");
    assert_eq!(wrong["elsewhere"]["path"], "sub/sub.go", "{wrong}");
    assert_eq!(wrong["elsewhere"]["line"], 5, "{wrong}");
}

/// `Error` is the type and its method: both are named, the type first. A
/// constructor named after its class stays the class entry, as before.
#[test]
fn callers_name_a_type_and_its_method_of_the_same_name() {
    let project = Project::new("callers-error", &[
        ("go.mod", "module exg\n\ngo 1.22\n"),
        ("err.go", "package exg\n\nimport \"fmt\"\n\ntype Error struct{ Code int }\n\nfunc (e *Error) Error() string { return fmt.Sprintf(\"exit %d\", e.Code) }\n\nfunc Make(code int) error { return &Error{Code: code} }\n"),
        ("use.go", "package exg\n\nfunc Describe(err error) string { return err.Error() }\n"),
    ]);
    let found = project.run(Tool::Callers, json!({"name": "Error"}));
    assert_eq!(found["total"], 2, "{found}");
    assert_eq!(found["found"][0]["name"], "Error", "{found}");
    assert_eq!(found["found"][1]["name"], "Error.Error", "{found}");
    let cpp = Project::new("callers-ctor", &[("a.cpp", "struct Foo { Foo(); };\nFoo::Foo() {}\nint main() { Foo f; return 0; }\n")]);
    let found = cpp.run(Tool::Callers, json!({"name": "Foo"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["name"], "Foo", "{found}");
}

/// `Factory.create` is the create of its companion, named or not, and of an
/// object nested in the class; a nested class of the same name is not.
#[test]
fn callers_find_a_companion_by_its_class() {
    let make = |holder: &str| format!("package demo\n\nclass Factory {{\n    {holder} {{\n        fun create(): String = \"made\"\n    }}\n    fun make() = create()\n}}\n\nclass Uses {{\n    fun go(): String = Factory.create()\n}}\n\nfun main() {{\n    println(Uses().go())\n}}\n");
    for (holder, name) in [("companion object", "demo.Factory.Companion.create"), ("companion object Utils", "demo.Factory.Utils.create"), ("object Maker", "demo.Factory.Maker.create")] {
        let project = Project::new("companion", &[("demo/Factory.kt", &make(holder))]);
        let found = project.run(Tool::Callers, json!({"name": "Factory.create"}));
        assert_eq!(found["total"], 1, "{holder}: {found}");
        assert_eq!(found["found"][0]["name"], name, "{holder}: {found}");
    }
    let plain = Project::new("nested-class", &[("demo/Factory.kt", &make("class Inner"))]);
    let found = plain.run(Tool::Callers, json!({"name": "Factory.create"}));
    assert_eq!(found["total"], 0, "{found}");
}

/// A definition is named by the line of its name, by every command: what stands
/// above it, an annotation or a decorator, is not the definition.
#[test]
fn a_definition_is_named_by_the_line_of_its_name() {
    let java = "package demo;\n\npublic class Service {\n    @Deprecated\n    public String greet(String name) {\n        return name;\n    }\n\n    public String plain(String name) { return name; }\n}\n";
    let project = Project::new("named-java", &[("Service.java", java), ("Main.java", "package demo;\n\npublic class Main {\n    public static void main(String[] args) {\n        new Service().greet(\"bob\");\n    }\n}\n")]);
    let found = project.run(Tool::Callers, json!({"name": "Service.greet"}));
    assert_eq!(found["found"][0]["line"], 5, "{found}");
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    let plain = project.run(Tool::Callers, json!({"name": "Service.plain"}));
    assert_eq!(plain["found"][0]["line"], 9, "{plain}");
    let by_words = project.run(Tool::Find, json!({"words": "greet a name and return it"}));
    assert_eq!(by_words["found"][0]["line"], 5, "{by_words}");
    let py = Project::new("named-python", &[("a.py", "def deco(f):\n    return f\n\n@deco\ndef greet(name):\n    return name\n\nprint(greet(\"bob\"))\n")]);
    let found = py.run(Tool::Callers, json!({"name": "greet"}));
    assert_eq!(found["found"][0]["line"], 5, "{found}");
}

/// Named without a call: a symbol, a page, a read of a property. The definition and comments are not places.
#[test]
fn a_name_given_without_a_call_is_told() {
    let ruby = "class WidgetController\n  before_action :check_widget\n\n  def index\n    render plain: \"ok\"\n  end\n\n  private\n\n  def check_widget\n    head :forbidden unless params[:ok]\n  end\nend\n";
    let project = Project::new("named-ruby", &[("widget_controller.rb", ruby), ("notes.rb", "# check_widget is not called here\nputs 1\n")]);
    let found = project.run(Tool::Callers, json!({"name": "check_widget"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    assert_eq!(found["found"][0]["named"], json!([{"path": "widget_controller.rb", "line": 2, "text": "before_action :check_widget"}]), "{found}");
    let swift = "struct Definition {\n    var norad: UInt\n}\n\nstruct ElementSet {\n    var definition: Definition\n    var norad: UInt { definition.norad }\n}\n\nfunc rebuild(_ elements: [ElementSet], ids: [UInt]) -> [UInt] {\n    var byID = Dictionary(elements.map { ($0.norad, $0) }, uniquingKeysWith: { a, _ in a })\n    return ids.filter { byID[$0] != nil }.map { byID[$0]!.norad }\n}\n\nfunc summary(_ elements: [ElementSet]) -> [UInt] {\n    elements.map(\\.norad)\n}\n";
    let project = Project::new("named-swift", &[("store.swift", swift)]);
    let found = project.run(Tool::Callers, json!({"name": "ElementSet.norad"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    let lines: Vec<Value> = found["found"][0]["named"].as_array().unwrap().iter().map(|n| n["line"].clone()).collect();
    assert_eq!(json!(lines), json!([11, 12, 16]), "{found}");
    // Called for sure, or named nowhere: nothing more is said.
    let project = Project::new("named-called", &[("a.py", "def slug(x):\n    return x\n\ndef lost(x):\n    return x\n\nprint(slug(1))\n")]);
    let called = project.run(Tool::Callers, json!({"name": "slug"}));
    assert!(called["found"][0]["named"].is_null(), "{called}");
    let lost = project.run(Tool::Callers, json!({"name": "lost"}));
    assert_eq!(lost["found"][0]["count"], 0, "{lost}");
    assert!(lost["found"][0]["named"].is_null(), "{lost}");
}

/// A type of the language is not a naming of a method of that name; a
/// callable given by its path still is.
#[test]
fn a_type_of_the_language_is_not_a_naming_of_a_method_of_that_name() {
    let config = "<?php\nclass Config {\n    public function string(string $key): string {\n        return $key;\n    }\n}\n";
    let other = "<?php\nfunction greet(string $name): string {\n    return $name;\n}\nfunction keep() {\n    return 'Config::string';\n}\n";
    let project = Project::new("named-php-string", &[("Config.php", config), ("other.php", other)]);
    let found = project.run(Tool::Callers, json!({"name": "Config.string"}));
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert_eq!(named.len(), 1, "{found}");
    assert_eq!(named[0]["path"], "other.php", "{found}");
    assert_eq!(named[0]["line"], 6, "{found}");
}

/// A word in a backtick title, a key, a string under a key and a parameter
/// name no method; the method given under its type still does.
#[test]
fn a_backtick_title_and_a_key_are_not_namings_of_a_method() {
    let store = "pub struct Store;\nimpl Store {\n    pub fn outbox(&self) -> Vec<i32> { vec![] }\n}\npub fn keep() -> fn(&Store) -> Vec<i32> { Store::outbox }\n";
    let test = "class StoreTest {\n    fun `empty outbox returns zero rows`() {\n        val ok = true\n    }\n}\n";
    let project = Project::new("named-backtick", &[("store.rs", store), ("StoreTest.kt", test)]);
    let found = project.run(Tool::Callers, json!({"name": "Store.outbox"}));
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert_eq!(named.len(), 1, "{found}");
    assert_eq!((named[0]["path"].as_str().unwrap(), named[0]["line"].as_u64().unwrap()), ("store.rs", 5), "{found}");
    let task = "export class Task {\n  complete(): boolean { return true; }\n}\n";
    let app = "import { Task } from './task';\nconst schema = { complete: z.boolean() };\nconst state = { status: 'complete' };\nconst f = Task.complete;\nfunction run(complete: boolean): boolean {\n  return complete;\n}\n";
    let project = Project::new("named-key", &[("task.ts", task), ("app.ts", app)]);
    let found = project.run(Tool::Callers, json!({"name": "Task.complete"}));
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert_eq!(named.len(), 1, "{found}");
    assert_eq!(named[0]["line"], 4, "{found}");
}

/// A call inside a template tag counts, unsure: the class around it is not
/// read. Jinja is no such template.
#[test]
fn a_call_in_a_template_tag_counts_unsure() {
    let helper = "module ItemsHelper\n  def format_badge(label)\n    \"<span>#{label}</span>\"\n  end\nend\n";
    let erb = "<div><%= format_badge(@item.name) %></div>\n<p><%= format_badge @item.name %></p>\n<% format_badge %>\n<p>format_badge in prose</p>\n";
    let jinja = "<div>{{ format_badge(label) }}</div>\n";
    let haml = "%p= format_badge(@item.name)\n%p= format_badge\n";
    let project = Project::new("template-call", &[("app/helpers/items_helper.rb", helper), ("app/views/show.html.erb", erb), ("app/views/show.html.haml", haml), ("app/views/show.jinja", jinja)]);
    let found = project.run(Tool::Callers, json!({"name": "format_badge"}));
    assert_eq!(found["found"][0]["count"], 5, "{found}");
    let lines: Vec<Value> = found["found"][0]["callers"].as_array().unwrap().iter().map(|c| c["line"].clone()).collect();
    assert_eq!(json!(lines), json!([1, 2, 3, 1, 2]), "{found}");
    assert!(found["found"][0]["callers"].as_array().unwrap().iter().all(|c| c["sure"] == false), "{found}");
    let bladed = Project::new("blade-call", &[("src/helpers.php", "<?php\nfunction badge($x) { return $x; }\n"), ("resources/views/show.blade.php", "<p>{{ badge($x) }}</p>\n")]);
    let found = bladed.run(Tool::Callers, json!({"name": "badge"}));
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    assert_eq!(found["found"][0]["callers"][0]["sure"], false, "{found}");
}

/// A name inside an annotation or an attribute names it, before its own
/// declaration as after it.
#[test]
fn a_name_in_an_annotation_before_its_declaration_is_told() {
    let kt = "package demo\nimport kotlinx.serialization.Serializable\nimport kotlinx.serialization.KSerializer\n\n@Serializable(with = MsgSerializer::class)\ndata class Msg(val text: String)\n\ninternal object MsgSerializer : KSerializer<Msg>\n";
    let project = Project::new("annotation-name", &[("src/Msg.kt", kt)]);
    let found = project.run(Tool::Callers, json!({"name": "MsgSerializer"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert_eq!(named.len(), 1, "{found}");
    assert_eq!(named[0]["line"], 5, "{found}");
    let cs = "using System;\nclass Converter : Attribute {}\n[Converter(typeof(MsgSerializer))]\nclass Msg {}\nclass MsgSerializer {}\n";
    let project = Project::new("attribute-name", &[("A.cs", cs)]);
    let found = project.run(Tool::Callers, json!({"name": "MsgSerializer"}));
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert!(named.iter().any(|p| p["line"] == 3), "{found}");
}

/// A name given to reflection as a literal is named, not called.
#[test]
fn a_name_given_to_reflection_is_named_not_called() {
    let java = "package probe;\nclass A {\n  public String reflectionTarget() { return \"refl\"; }\n  public String viaReflection() throws Exception {\n    Object o = Class.forName(\"probe.A\").getMethod(\"reflectionTarget\").invoke(this);\n    return (String) o;\n  }\n}\n";
    let project = Project::new("reflection-name", &[("src/main/java/probe/A.java", java)]);
    let found = project.run(Tool::Callers, json!({"name": "probe.A.reflectionTarget"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert_eq!(named.len(), 1, "{found}");
    assert_eq!(named[0]["line"], 5, "{found}");
    let cs = "using System;\nclass Shown { internal int Scanned() { return 4; } }\nclass Program { static void Main() { var m = typeof(Shown).GetMethod(\"Scanned\"); } }\n";
    let project = Project::new("reflection-name-cs", &[("Program.cs", cs)]);
    let found = project.run(Tool::Callers, json!({"name": "Scanned"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    assert!(found["found"][0]["named"].as_array().expect("named places").iter().any(|p| p["line"] == 3), "{found}");
}

/// Members the language writes by itself are definitions: the accessors of
/// a Java record, `copy` and `component1` of a Kotlin data class, and the
/// `values` of an enum.
#[test]
fn members_written_by_the_language_have_callers() {
    let java = "package probe;\nenum Color { RED, GREEN, BLUE }\nrecord Point(int x, int y) {\n  public String label() { return x + \",\" + y; }\n}\nclass Use {\n  public String run() {\n    Color[] all = Color.values();\n    Point p = new Point(1, 2);\n    return all.length + \"\" + p.x() + p.y() + p.label();\n  }\n}\n";
    let kotlin = "data class Point(val x: Int, val y: Int)\n\nfun use(p: Point): Int = p.copy(x = 0).component1()\n";
    let project = Project::new("made-members", &[("src/main/java/probe/B.java", java), ("Point.kt", kotlin)]);
    let found = project.run(Tool::Callers, json!({"name": "probe.Point.x"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["line"], 3, "{found}");
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    let found = project.run(Tool::Callers, json!({"name": "probe.Color.values"}));
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    let found = project.run(Tool::Callers, json!({"name": "Point.copy"}));
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    let found = project.run(Tool::Callers, json!({"name": "Point.component1"}));
    assert_eq!(found["found"][0]["count"], 1, "{found}");
}

/// `send(:m)` and its family call `m`, unsure; a name that is not written
/// as a literal calls nothing that can be told.
#[test]
fn a_literal_symbol_sent_counts_as_a_call() {
    let ruby = "class Target\n  def entry(obj, dynamic_name)\n    send(:via_send)\n    obj.public_send(:via_public)\n    obj.__send__(:via_dunder)\n    obj.try(:via_try)\n    method(:via_method).call\n    send(dynamic_name)\n  end\n\n  def via_send\n    1\n  end\n\n  def via_public\n    2\n  end\n\n  def via_dunder\n    3\n  end\n\n  def via_try\n    4\n  end\n\n  def via_method\n    5\n  end\n\n  def never_sent\n    6\n  end\nend\n";
    let project = Project::new("ruby-send", &[("lib/a.rb", ruby)]);
    for (name, line) in [("Target.via_send", 3), ("Target.via_public", 4), ("Target.via_dunder", 5), ("Target.via_try", 6), ("Target.via_method", 7)] {
        let found = project.run(Tool::Callers, json!({"name": name}));
        assert_eq!(found["found"][0]["count"], 1, "{name}: {found}");
        assert_eq!(found["found"][0]["callers"][0]["line"], line, "{name}: {found}");
        assert_eq!(found["found"][0]["callers"][0]["sure"], false, "{name}: {found}");
    }
    let found = project.run(Tool::Callers, json!({"name": "Target.never_sent"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
}

/// `call_user_func` with a callable written as a string or a pair calls it,
/// unsure; `is_callable` only asks.
#[test]
fn call_user_func_counts_as_a_call() {
    let php = "<?php\nnamespace Probe4;\nclass CallableTargets {\n  public static function staticTarget($x) { return $x * 2; }\n  public function instanceTarget($x) { return $x * 3; }\n  public function viaThis() { return call_user_func([$this, 'instanceTarget'], 1); }\n}\nclass CallableUser {\n  public function run(CallableTargets $t) {\n    $a = call_user_func('Probe4\\\\CallableTargets::staticTarget', 2);\n    $b = call_user_func([$t, 'instanceTarget'], 3);\n    $f = call_user_func([CallableTargets::class, 'staticTarget'], 5);\n    $g = call_user_func_array([$t, 'instanceTarget'], [6]);\n    $h = is_callable('Probe4\\\\CallableTargets::staticTarget');\n    return [$a, $b, $f, $g, $h];\n  }\n}\n";
    let project = Project::new("php-callable", &[("src/a.php", php)]);
    let found = project.run(Tool::Callers, json!({"name": "Probe4.CallableTargets.staticTarget"}));
    assert_eq!(found["found"][0]["count"], 2, "{found}");
    assert!(found["found"][0]["callers"].as_array().unwrap().iter().all(|c| c["sure"] == false), "{found}");
    let found = project.run(Tool::Callers, json!({"name": "Probe4.CallableTargets.instanceTarget"}));
    assert_eq!(found["found"][0]["count"], 3, "{found}");
}

/// A header declaration is the definition it announces: one entry, with its calls.
#[test]
fn a_header_declaration_is_the_definition_it_announces() {
    let project = Project::new("callers-c", &[
        ("codec.h", "int decode_v2(int x);\n"),
        ("codec.c", "#include \"codec.h\"\nint decode_v2(int x) { return x + 1; }\n"),
        ("main.c", "#include \"codec.h\"\nint use_it(void) { return decode_v2(3); }\n"),
    ]);
    let found = project.run(Tool::Callers, json!({"name": "decode_v2"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["path"], json!("codec.c"), "{found}");
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    assert!(found["found"][0]["named"].is_null(), "{found}");
    // No call: the declaration and definition lines are not named places.
    let project = Project::new("callers-c-named", &[
        ("codec.h", "int decode_v2(int x);\n"),
        ("codec.c", "#include \"codec.h\"\nint decode_v2(int x) { return x + 1; }\n"),
        ("main.c", "#include \"codec.h\"\nvoid *keep_it(void) { return (void *)decode_v2; }\n"),
    ]);
    let found = project.run(Tool::Callers, json!({"name": "decode_v2"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert!(!named.is_empty() && named.iter().all(|p| p["path"] != "codec.h" && p["path"] != "codec.c"), "{found}");
    // A declaration alone is shown as before.
    let project = Project::new("callers-c-decl", &[
        ("codec.h", "int decode_v2(int x);\n"),
        ("main.c", "#include \"codec.h\"\nint use_it(void) { return decode_v2(3); }\n"),
    ]);
    let found = project.run(Tool::Callers, json!({"name": "decode_v2"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["path"], json!("codec.h"), "{found}");
    assert_eq!(found["found"][0]["count"], 1, "{found}");
}

/// Calls through the interface a method implements are told under the sure
/// count, unsure, naming that method.
#[test]
fn callers_of_an_implementation_include_the_interface_calls() {
    let source = "interface Resolver {\n    fun childrenOf(c: String): List<String>\n}\nclass MyResolver : Resolver {\n    override fun childrenOf(c: String): List<String> = listOf(c)\n}\nclass Renderer {\n    fun resolver(): Resolver = MyResolver()\n}\nfun useDirect() {\n    MyResolver().childrenOf(\"x\")\n}\nfun useIface(r: Renderer) {\n    r.resolver().childrenOf(\"y\")\n}\nfun useParam(resolver: Resolver) {\n    resolver.childrenOf(\"z\")\n}\n";
    let project = Project::new("iface", &[("A.kt", source)]);
    let found = project.run(Tool::Callers, json!({"name": "MyResolver.childrenOf"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    let through = &found["found"][0]["through"][0];
    assert_eq!(through["name"], "Resolver.childrenOf", "{found}");
    assert_eq!(through["count"], 2, "{found}");
    let lines: Vec<Value> = through["callers"].as_array().unwrap().iter().map(|c| c["line"].clone()).collect();
    assert_eq!(json!(lines), json!([14, 17]), "{found}");
    assert!(through["callers"].as_array().unwrap().iter().all(|c| c["sure"] == false), "{found}");
    let iface = project.run(Tool::Callers, json!({"name": "Resolver.childrenOf"}));
    assert_eq!(iface["found"][0]["count"], 2, "{iface}");
    assert!(iface["found"][0]["through"].is_null(), "{iface}");
}

/// The same through a C# interface and a C# base class; a method group
/// given as an argument stays named, not called.
#[test]
fn callers_through_a_csharp_interface_are_likely_calls() {
    let csproj = "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>";
    let source = "using System;\nusing System.Collections.Generic;\nusing System.Linq;\npublic interface IService { int Compute(int x); }\npublic class ServiceImpl : IService { public int Compute(int x) { return x + 41; } }\npublic static class Caller { public static int CallViaInterface(IService s, int x) { return s.Compute(x); } }\npublic static class Helper { public static int PlusOne(int x) { return x + 1; } }\npublic static class UseLinq {\n    public static List<int> Go(List<int> xs) { return xs.Select(Helper.PlusOne).ToList(); }\n    public static List<int> Go2(List<int> xs) { return xs.Select(v => Helper.PlusOne(v)).ToList(); }\n}\nclass Program { static void Main() { } }\n";
    let project = Project::new("callers-csharp-iface", &[("Program.cs", source), ("p.csproj", csproj)]);
    let found = project.run(Tool::Callers, json!({"name": "ServiceImpl.Compute"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    let through = &found["found"][0]["through"][0];
    assert_eq!(through["name"], "IService.Compute", "{found}");
    assert_eq!(through["count"], 1, "{found}");
    assert!(through["callers"].as_array().unwrap().iter().all(|c| c["sure"] == false), "{found}");
    assert!(found["found"][0]["named"].is_null(), "{found}");
    let group = project.run(Tool::Callers, json!({"name": "Helper.PlusOne"}));
    assert_eq!(group["found"][0]["count"], 1, "{group}");
    let named = group["found"][0]["named"].as_array().expect("named places");
    assert_eq!(named.len(), 1, "{group}");
    assert_eq!(named[0]["line"], 9, "{group}");
    let base = "public class BaseSvc { public virtual int Compute(int x) { return x; } }\npublic class ImplSvc : BaseSvc { public override int Compute(int x) { return x + 41; } }\npublic static class Caller { public static int CallViaBase(BaseSvc s, int x) { return s.Compute(x); } }\nclass Program { static void Main() { } }\n";
    let project = Project::new("callers-csharp-base", &[("Program.cs", base), ("p.csproj", csproj)]);
    let found = project.run(Tool::Callers, json!({"name": "ImplSvc.Compute"}));
    assert_eq!(found["found"][0]["through"][0]["name"], "BaseSvc.Compute", "{found}");
    assert_eq!(found["found"][0]["through"][0]["count"], 1, "{found}");
}

/// A string holding the word is a naming of the method only when the
/// string is the word; in a test it is not a naming at all.
#[test]
fn a_string_holding_the_word_is_not_a_naming() {
    let csproj = "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>";
    let source = "public interface IService { int Compute(int x); }\npublic class ServiceImpl : IService { public int Compute(int x) { return x + 41; } }\nclass Program { static void Main() { var s = \"Compute\"; } }\n";
    let tests = "public class ServiceTests {\n    public void Words() { var s = \"Compute\"; }\n}\n";
    let project = Project::new("callers-test-string", &[("Program.cs", source), ("ServiceTests.cs", tests), ("p.csproj", csproj)]);
    let found = project.run(Tool::Callers, json!({"name": "ServiceImpl.Compute"}));
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert_eq!(named.len(), 1, "{found}");
    assert_eq!(named[0]["path"], "Program.cs", "{found}");
    assert_eq!(named[0]["line"], 3, "{found}");
}

/// Code before prose in `named, not called`, and the rest counted by kind.
#[test]
fn named_places_put_code_first_and_count_the_rest() {
    let docs = "# Notes\nframe_handler row one\nframe_handler row two\nframe_handler row three\nframe_handler row four\nframe_handler row five\nframe_handler row six\nframe_handler row seven\nframe_handler row eight\n";
    let code = "typedef void (*handler_t)(int);\nstruct reg { handler_t callback; };\nstatic struct reg my_reg;\nstatic void frame_handler(int x) { (void)x; }\nvoid init(void) { my_reg.callback = frame_handler; }\n";
    let project = Project::new("named-order", &[("src/h.c", code), ("docs.md", docs)]);
    let found = project.run(Tool::Callers, json!({"name": "frame_handler"}));
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert_eq!(named[0]["path"], "src/h.c", "{found}");
    assert_eq!(named.len(), 5, "{found}");
    assert_eq!(found["found"][0]["named_more"], 4, "{found}");
    assert_eq!(found["found"][0]["named_documents"], 4, "{found}");
    // A prose word alone is not hidden by the count: it is still told.
    let prose = Project::new("named-prose", &[("src/h.c", "static void frame_handler(int x) { (void)x; }\n"), ("docs.md", docs)]);
    let found = prose.run(Tool::Callers, json!({"name": "frame_handler"}));
    assert_eq!(found["found"][0]["named"][0]["path"], "docs.md", "{found}");
}

/// A dotted common method name under another word is not a naming of the
/// class's method; under the class, or a word that reads as its instance, it
/// is, and code is told before a document that names it so.
#[test]
fn a_common_method_under_another_word_is_not_a_naming_of_the_class_method() {
    let java = "package demo;\n\npublic class ThingController {\n    public String create(String name) {\n        if (name == null || name.isBlank()) return \"bad\";\n        return \"created:\" + name;\n    }\n}\n";
    let use_java = "package demo;\n\nclass Use {\n    Object keep(ThingController thingController) {\n        return thingController.create;\n    }\n}\n";
    let vue = "<template><div>{{ $t('settings.users.create') }}</div></template>\n<script>\nconst make = thingController.create;\nconst also = controller.create;\n</script>\n";
    let readme = "# Demo\n\nRun scripts.create-target=now to create the tables.\nThingController.create is told here.\n";
    let project = Project::new("named-dotted", &[("src/demo/ThingController.java", java), ("src/demo/Use.java", use_java), ("src/web/View.vue", vue), ("README.md", readme)]);
    let found = project.run(Tool::Callers, json!({"name": "ThingController.create"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    let named = found["found"][0]["named"].as_array().expect("named places");
    let places: Vec<(String, u64)> = named.iter().map(|p| (p["path"].as_str().unwrap().to_owned(), p["line"].as_u64().unwrap())).collect();
    assert!(!places.contains(&("README.md".to_owned(), 3)) && !places.contains(&("src/web/View.vue".to_owned(), 1)), "{found}");
    assert!(places.contains(&("src/demo/Use.java".to_owned(), 5)), "{found}");
    assert!(places.contains(&("src/web/View.vue".to_owned(), 3)) && places.contains(&("src/web/View.vue".to_owned(), 4)), "{found}");
    let doc = places.iter().position(|p| p == &("README.md".to_owned(), 4)).expect("the class named in the document");
    let code = places.iter().position(|p| p == &("src/web/View.vue".to_owned(), 3)).unwrap();
    assert!(code < doc, "{found}");
}

/// With calls, namings in code are still told; calls, definitions and
/// imports already told are not repeated.
#[test]
fn named_places_in_code_are_told_with_the_calls() {
    let swift = "import Foundation\nfinal class Player {\n    @objc func playbackStateChanged(_ notification: Notification) {\n        print(notification.name)\n    }\n    func start() {\n        NotificationCenter.default.addObserver(self, selector: #selector(Player.playbackStateChanged(_:)), name: nil, object: nil)\n        playbackStateChanged(Notification())\n    }\n}\n";
    let project = Project::new("named-with-calls", &[("Player.swift", swift)]);
    let found = project.run(Tool::Callers, json!({"name": "playbackStateChanged"}));
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert_eq!(named.len(), 1, "{found}");
    assert_eq!(named[0]["line"], 7, "{found}");
    // The call line, the definition line and the import line are not namings.
    let py = Project::new("named-no-import", &[("a.py", "def slug(x):\n    return x\n\ndef use():\n    return slug(1)\n"), ("b.py", "from a import slug\n\nx = slug\n")]);
    let found = py.run(Tool::Callers, json!({"name": "slug"}));
    let lines: Vec<Value> = found["found"][0]["named"].as_array().unwrap().iter().map(|n| n["line"].clone()).collect();
    assert_eq!(json!(lines), json!([3]), "{found}");
}

/// A call of a same-named function defined in its own file is neither a call
/// of this one nor a naming of it; one imported from its file still is.
#[test]
fn a_call_of_another_function_of_the_same_name_is_not_a_naming() {
    let a = "def _nearest(word, names, aliases):\n    return aliases.get(word)\n\ndef suggest(value, names):\n    return _nearest(value, names, {})\n";
    let b = "def _nearest(spans, anchor):\n    return spans\n\ndef run(actions, anchor):\n    for action in _nearest(actions, anchor):\n        print(action)\n";
    let c = "from a import _nearest\n\nkeep = _nearest\n";
    let project = Project::new("named-other", &[("a.py", a), ("b.py", b), ("c.py", c)]);
    let found = project.run(Tool::Callers, json!({"name": "_nearest", "path": "a.py"}));
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert!(named.iter().all(|p| p["path"] != "b.py"), "{found}");
    assert!(named.iter().any(|p| p["path"] == "c.py" && p["line"] == 3), "{found}");
}

/// A line in a scope that declares the word is a naming of that declaration.
#[test]
fn a_name_in_its_own_scope_is_not_a_naming_of_the_other() {
    let main = "namespace Debug { void Init(); }\nvoid Init() { }\nvoid register_hook(void (*f)()) { (void)f; }\nvoid boot() { register_hook(Init); }\n";
    let debug = "namespace Debug {\n    void Init() { }\n    void reg(void (*f)()) { (void)f; }\n    struct Adapter { Adapter() { reg(Init); } } adapter;\n}\n";
    let project = Project::new("named-scope", &[("src/main.cpp", main), ("src/a.cpp", debug)]);
    fn at<'a>(found: &'a Value, name: &str) -> &'a Value {
        found["found"].as_array().unwrap().iter().find(|f| f["name"] == name).expect(name)
    }
    let debug_init = project.run(Tool::Callers, json!({"name": "Debug.Init"}));
    let lines: Vec<Value> = at(&debug_init, "Debug.Init")["named"].as_array().unwrap().iter().map(|n| n["line"].clone()).collect();
    assert_eq!(json!(lines), json!([4]), "{debug_init}");
    let plain = project.run(Tool::Callers, json!({"name": "Init"}));
    let lines: Vec<Value> = at(&plain, "Init")["named"].as_array().unwrap().iter().map(|n| n["line"].clone()).collect();
    assert_eq!(at(&plain, "Init")["path"], "src/main.cpp", "{plain}");
    assert_eq!(json!(lines), json!([4]), "{plain}");
    // Another declaration in the file, in neither scope: both may be meant.
    let free = "namespace Debug { void Init(); }\nnamespace Other { void Init() {} }\nvoid register_hook(void (*f)()) { (void)f; }\nvoid boot() { register_hook(Init); }\n";
    let project = Project::new("named-scope-free", &[("src/main.cpp", free), ("src/a.cpp", debug)]);
    let found = project.run(Tool::Callers, json!({"name": "Debug.Init"}));
    let named = at(&found, "Debug.Init")["named"].as_array().expect("named places");
    let boot = named.iter().find(|n| n["path"] == "src/main.cpp").expect("the boot line");
    assert_eq!(boot["sure"], false, "{found}");
}

/// A word of a string in code, a local of that name, and a call of another
/// definition are not namings; a value given still is.
#[test]
fn named_places_are_bound_by_scope_not_by_the_word() {
    let rs = "pub fn load() -> i32 { 1 }\npub fn other() -> i32 {\n    let load = 2;\n    load\n}\npub fn handed() -> i32 {\n    let handler = load;\n    handler\n}\npub fn prose() -> i32 {\n    let _a = \"snapshots load with an empty label\";\n    0\n}\n";
    let project = Project::new("named-bound", &[("src/lib.rs", rs)]);
    let found = project.run(Tool::Callers, json!({"name": "load"}));
    let named = found["found"][0]["named"].as_array().expect("named places");
    let lines: Vec<Value> = named.iter().map(|n| n["line"].clone()).collect();
    assert_eq!(json!(lines), json!([7]), "{found}");
    // A call of the other definition, in its own file, is neither a call of
    // this one nor a naming of it.
    let a = "function processQueue(s) { return s.length; }\nfunction enqueue(s) { return processQueue(s); }\n";
    let b = "function processQueue(s) { return s.length + 1; }\nfunction enqueue(s) { return processQueue(s); }\n";
    let project = Project::new("named-other-call", &[("a.js", a), ("b.js", b)]);
    let found = project.run(Tool::Callers, json!({"name": "processQueue", "path": "a.js"}));
    assert!(found["found"][0]["named"].is_null(), "{found}");
}

/// A name written under another type is not a naming of this one: `Value::as_str` beside
/// `ActionKind.as_str`. Under this type, under `Self` inside it, under a variable of its
/// type or with no qualifier at all, it still is.
#[test]
fn a_name_under_another_type_is_not_a_naming_of_this_one() {
    let rs = "pub enum ActionKind {\n    Click,\n    Wait,\n}\n\nimpl ActionKind {\n    pub const fn as_str(self) -> &'static str {\n        match self {\n            Self::Click => \"CLICK\",\n            Self::Wait => \"WAIT\",\n        }\n    }\n    fn keep_self() -> fn(ActionKind) -> &'static str { Self::as_str }\n}\n\npub fn use_kind(k: ActionKind) -> &'static str {\n    k.as_str()\n}\n\npub fn keep() -> fn(ActionKind) -> &'static str {\n    ActionKind::as_str\n}\n\npub fn keep_bare() -> fn(ActionKind) -> &'static str {\n    as_str\n}\n\npub fn use_external(items: &[serde_json::Value]) -> Vec<&'static str> {\n    items.iter().filter_map(serde_json::Value::as_str).collect()\n}\n";
    let project = Project::new("named-other-type", &[("src/lib.rs", rs)]);
    let found = project.run(Tool::Callers, json!({"name": "ActionKind.as_str"}));
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    let lines: Vec<Value> = found["found"][0]["named"].as_array().unwrap().iter().map(|n| n["line"].clone()).collect();
    assert_eq!(json!(lines), json!([13, 21, 25]), "{found}");

    // Through a variable of known type it names only that type; through an unknown one, either.
    let guard = "class RepeatGuard:\n    def register_hooks(self, registry):\n        registry.add_callback(AfterEvent, self._after)\n\n    def _after(self, event):\n        return event\n";
    let sink = "class MediaSink:\n    def register_hooks(self, registry):\n        registry.add_callback(AfterEvent, self._after)\n\n    def _after(self, event):\n        return event\n";
    let hook = "from guard import RepeatGuard\nfrom sink import MediaSink\n\ndef hook(reg):\n    g = RepeatGuard()\n    m = MediaSink()\n    reg.add(g._after)\n    reg.add(m._after)\n    reg.add(unknown._after)\n";
    let project = Project::new("named-typed-variable", &[("guard.py", guard), ("sink.py", sink), ("hook.py", hook)]);
    let places = |found: &Value| {
        let mut out: Vec<(String, u64, bool)> = found["found"][0]["named"].as_array().unwrap().iter().map(|n| (n["path"].as_str().unwrap().to_owned(), n["line"].as_u64().unwrap(), n["sure"].as_bool().unwrap_or(true))).collect();
        out.sort();
        out
    };
    let found = project.run(Tool::Callers, json!({"name": "RepeatGuard._after"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    assert_eq!(places(&found), [("guard.py".into(), 3u64, true), ("hook.py".into(), 7u64, true), ("hook.py".into(), 9u64, false)], "{found}");
    let found = project.run(Tool::Callers, json!({"name": "MediaSink._after"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    assert_eq!(places(&found), [("hook.py".into(), 8u64, true), ("hook.py".into(), 9u64, false), ("sink.py".into(), 3u64, true)], "{found}");
}

/// The name of a package, namespace or module declaration is not a naming
/// of a function of that name; a value given to a variable still is.
#[test]
fn a_declaration_name_is_not_a_naming() {
    let go = "package main\n\nfunc main() { println(\"hi\") }\nfunc other() { _ = main }\n";
    let project = Project::new("named-package", &[("main.go", go), ("go.mod", "module exd\n\ngo 1.22\n")]);
    let found = project.run(Tool::Callers, json!({"name": "main"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert_eq!(named.len(), 1, "{found}");
    assert_eq!(named[0]["line"], 4, "{found}");
    let project = Project::new("named-package-java", &[("A.java", "package shop;\nclass A { void shop() { } }\n")]);
    let found = project.run(Tool::Callers, json!({"name": "shop"}));
    assert!(found["found"][0]["named"].is_null(), "{found}");
    let project = Project::new("named-module", &[("module-info.java", "module main { }\n"), ("A.java", "package probe;\nclass A { void main() { } }\n")]);
    let found = project.run(Tool::Callers, json!({"name": "main"}));
    assert!(found["found"][0]["named"].is_null(), "{found}");
    let csproj = "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>";
    let project = Project::new("named-namespace", &[("Program.cs", "namespace Main;\nclass A { static void Main() { } }\n"), ("p.csproj", csproj)]);
    let found = project.run(Tool::Callers, json!({"name": "Main"}));
    assert!(found["found"][0]["named"].is_null(), "{found}");
}

/// A value of a branch filter in a workflow is not a naming; a script or
/// entry named there still is, as is a filter value outside a workflow.
#[test]
fn a_branch_filter_value_is_not_a_naming() {
    let yml = "name: ci\non:\n  push:\n    branches: [main]\n    branches-ignore:\n      - main\n  pull_request:\n    tags:\n      - main\njobs:\n  run:\n    steps:\n      - run: main.py\n      - entrypoint: app.main\n";
    let project = Project::new("named-workflow", &[("main.go", "package main\n\nfunc main() { println(\"hi\") }\n"), ("go.mod", "module exd\n\ngo 1.22\n"), (".github/workflows/ci.yml", yml), ("ci.yml", "branches: [main]\n")]);
    let found = project.run(Tool::Callers, json!({"name": "main"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    let mut places: Vec<(String, u64)> = found["found"][0]["named"].as_array().expect("named places").iter().map(|p| (p["path"].as_str().unwrap().to_owned(), p["line"].as_u64().unwrap())).collect();
    places.sort();
    assert_eq!(places, [(".github/workflows/ci.yml".to_owned(), 13), (".github/workflows/ci.yml".to_owned(), 14), ("ci.yml".to_owned(), 1)], "{found}");
}

/// A place that may mean two definitions is told once, at the end; a long
/// line is cut to 160 characters around the word.
#[test]
fn a_place_of_two_definitions_is_told_once_and_cut() {
    let big = format!("{}var h = helper;{}\n", "y();".repeat(300), "z();".repeat(300));
    let project = Project::new("named-shared", &[("a.c", "int helper(void) { return 1; }\n"), ("b.c", "int helper(void) { return 2; }\n"), ("big.js", &big)]);
    let found = project.run(Tool::Callers, json!({"name": "helper"}));
    assert_eq!(found["total"], 2, "{found}");
    assert!(found["found"].as_array().unwrap().iter().all(|f| f["named"].is_null()), "{found}");
    let named = found["named"].as_array().expect("shared named places");
    assert_eq!(named.len(), 1, "{found}");
    assert_eq!((named[0]["path"].as_str().unwrap(), named[0]["line"].as_u64().unwrap()), ("big.js", 1), "{found}");
    let text = named[0]["text"].as_str().unwrap();
    assert!(text.chars().count() <= 160, "{found}");
    assert!(text.contains("helper"), "{found}");
    assert!(text.starts_with('…') && text.ends_with('…'), "{found}");
}

/// A method of a macro template answers to the type it was called with, as
/// made by the macro; by its own name, no metavariable stands as its owner.
#[test]
fn a_method_made_by_a_macro_answers_to_its_type() {
    let lib = "macro_rules! wire_enum {\n    ($vis:vis enum $Name:ident { $( $variant:ident => $wire:literal ),+ }) => {\n        $vis enum $Name { $( $variant ),+ }\n        impl $Name {\n            pub fn as_wire(self) -> &'static str {\n                match self { $( $Name::$variant => $wire ),+ }\n            }\n        }\n    };\n}\npub(crate) use wire_enum;\n\nwire_enum! {\n    #[derive(Clone, Copy)]\n    pub enum Color { Red => \"red\", Green => \"grn\" }\n}\n\npub fn label(c: Color) -> &'static str {\n    c.as_wire()\n}\n";
    let project = Project::new("made-by-macro", &[("src/lib.rs", lib)]);
    let found = project.run(Tool::Callers, json!({"name": "Color.as_wire"}));
    assert_eq!(found["found"][0]["name"], "Color.as_wire (made by wire_enum!)", "{found}");
    assert_eq!(found["found"][0]["path"], "src/lib.rs", "{found}");
    assert_eq!(found["found"][0]["line"], 5, "{found}");
    let direct = found["found"][0]["count"].as_u64().unwrap_or(0);
    let loose = found["not_linked"]["count"].as_u64().unwrap_or(0);
    assert_eq!(direct + loose, 1, "{found}");
    let plain = project.run(Tool::Callers, json!({"name": "as_wire"}));
    assert_eq!(plain["found"][0]["name"], "wire_enum.as_wire", "{plain}");
    assert!(plain["found"][0]["named"].is_null(), "{plain}");
    // A method written by hand keeps its type and its call.
    let handwritten = "pub enum Color { Red }\nimpl Color { pub fn as_wire(self) -> u8 { 1 } }\npub fn label(c: Color) -> u8 { c.as_wire() }\n";
    let project = Project::new("made-by-hand", &[("src/lib.rs", handwritten)]);
    let found = project.run(Tool::Callers, json!({"name": "Color.as_wire"}));
    assert_eq!(found["found"][0]["name"], "Color.as_wire", "{found}");
    assert_eq!(found["found"][0]["count"], 1, "{found}");
}

/// A nested object is at its own line, told once, and a qualified use is
/// a naming of the definition under that type only.
#[test]
fn a_nested_object_has_its_own_line_and_its_own_uses() {
    let strategy = "sealed interface FlowReadStrategy {\n    data object CacheOnly : FlowReadStrategy\n    data object NetworkFirst : FlowReadStrategy\n}\nsealed interface ReadStrategy {\n    class CacheOnly(val maxAge: Int? = null) : ReadStrategy\n}\n";
    let reader = "object Reader {\n    fun handle(s: FlowReadStrategy): Int = when (s) {\n        FlowReadStrategy.CacheOnly -> 1\n        FlowReadStrategy.NetworkFirst -> 0\n    }\n    fun isCacheOnly(s: FlowReadStrategy): Boolean = s == FlowReadStrategy.CacheOnly\n}\n";
    let project = Project::new("nested-object", &[("Strategy.kt", strategy), ("Reader.kt", reader)]);
    let found = project.run(Tool::Callers, json!({"name": "CacheOnly"}));
    assert_eq!(found["total"], 2, "{found}");
    let at = |name: &str| found["found"].as_array().unwrap().iter().find(|f| f["name"] == name).expect(name);
    assert_eq!(at("FlowReadStrategy.CacheOnly")["line"], 2, "{found}");
    assert_eq!(at("ReadStrategy.CacheOnly")["line"], 6, "{found}");
    let lines: Vec<Value> = at("FlowReadStrategy.CacheOnly")["named"].as_array().unwrap().iter().map(|n| n["line"].clone()).collect();
    assert_eq!(json!(lines), json!([3, 6]), "{found}");
    assert!(at("ReadStrategy.CacheOnly")["named"].is_null(), "{found}");
    // The same by a namespace in Rust: `a::X` is not a naming of `b::X`.
    let rs = "pub mod a { pub struct CacheOnly { pub max_age: Option<i32> } }\npub mod b { pub struct CacheOnly { pub x: i32 } }\npub fn make() -> a::CacheOnly { a::CacheOnly { max_age: None } }\npub fn make_b() -> b::CacheOnly { b::CacheOnly { x: 1 } }\n";
    let project = Project::new("qualified-rust", &[("lib.rs", rs)]);
    let found = project.run(Tool::Callers, json!({"name": "a.CacheOnly"}));
    let lines: Vec<Value> = found["found"][0]["named"].as_array().unwrap().iter().map(|n| n["line"].clone()).collect();
    assert_eq!(json!(lines), json!([3]), "{found}");
}

/// A chained call is at the line of the name it calls.
#[test]
fn a_chained_call_is_at_the_line_of_its_name() {
    let php = "<?php\ndeclare( strict_types = 1 );\nclass Mailer {\n\tpublic function sendCode( string $email, string $code ): void {}\n}\nclass TestHelper {\n\tprivate function sendCode( int $expiry = 10 ): void {\n\t\t$emailer = new Mailer();\n\t\t( new Mailer(\n\t\t) )->sendCode( $email, '123456' );\n\t}\n}\n";
    let project = Project::new("chain-php", &[("Mailer.php", php)]);
    let found = project.run(Tool::Callers, json!({"name": "Mailer.sendCode"}));
    assert_eq!(found["found"][0]["callers"][0]["line"], 10, "{found}");
    let one = Project::new("chain-one", &[("a.py", "class Mailer:\n    def send_code(self, email): pass\n\ndef run(email):\n    return Mailer().send_code(email)\n")]);
    let found = one.run(Tool::Callers, json!({"name": "Mailer.send_code"}));
    assert_eq!(found["found"][0]["callers"][0]["line"], 5, "{found}");
}

/// Calls through a Go interface may land on each type that has its methods.
#[test]
fn calls_through_a_go_interface_may_land_on_each_implementation() {
    let go = "package main\n\ntype Action interface {\n\tRevert(name string) bool\n}\n\ntype DeployImage struct{}\n\nfunc (d *DeployImage) Revert(name string) bool { return name != \"\" }\n\ntype Scale struct{}\n\nfunc (s *Scale) Revert(name string) bool { return name != \"\" }\n\nvar registry = map[string]Action{}\n\nfunc runAll() bool {\n\timpl := registry[\"deploy\"]\n\treturn impl.Revert(\"x\")\n}\n";
    let project = Project::new("go-iface", &[("go.mod", "module example.com/x\n\ngo 1.21\n"), ("main.go", go)]);
    let found = project.run(Tool::Callers, json!({"name": "DeployImage.Revert"}));
    let through = &found["found"][0]["through"][0];
    assert_eq!(through["name"], "example.com.x.Action.Revert", "{found}");
    assert_eq!(through["callers"][0]["line"], 19, "{found}");
    assert_eq!(through["callers"][0]["sure"], false, "{found}");
    // A type without every method of the interface cannot receive the call.
    let short = go.replace("Revert(name string) bool\n}", "Revert(name string) bool\n\tClose() bool\n}");
    let project = Project::new("go-iface-short", &[("go.mod", "module example.com/x\n\ngo 1.21\n"), ("main.go", &short)]);
    let found = project.run(Tool::Callers, json!({"name": "DeployImage.Revert"}));
    assert!(found["found"][0]["through"].is_null(), "{found}");
    // The same road for a Rust trait, a TypeScript interface, a Python Protocol.
    let rs = "trait Revert { fn revert(&self, name: &str) -> bool; }\nstruct DeployImage;\nimpl Revert for DeployImage { fn revert(&self, name: &str) -> bool { !name.is_empty() } }\nfn run_all(impl_: &dyn Revert) -> bool { impl_.revert(\"x\") }\nfn main() { run_all(&DeployImage); }\n";
    let project = Project::new("rust-trait", &[("main.rs", rs)]);
    let found = project.run(Tool::Callers, json!({"name": "DeployImage.revert"}));
    assert_eq!(found["found"][0]["through"][0]["name"], "main.Revert.revert", "{found}");
    let ts = "interface Action { revert(name: string): boolean; }\nclass DeployImage implements Action { revert(name: string): boolean { return name !== ''; } }\nfunction runAll(impl: Action): boolean { return impl.revert('x'); }\n";
    let project = Project::new("ts-iface", &[("main.ts", ts)]);
    let found = project.run(Tool::Callers, json!({"name": "DeployImage.revert"}));
    assert_eq!(found["found"][0]["through"][0]["name"], "main.Action.revert", "{found}");
    let py = "from typing import Protocol\nclass Action(Protocol):\n    def revert(self, name: str) -> bool: ...\nclass DeployImage:\n    def revert(self, name: str) -> bool: return name != ''\ndef run_all(impl: Action) -> bool:\n    return impl.revert('x')\n";
    let project = Project::new("py-protocol", &[("main.py", py)]);
    let found = project.run(Tool::Callers, json!({"name": "DeployImage.revert"}));
    assert_eq!(found["found"][0]["through"][0]["name"], "main.Action.revert", "{found}");
}

/// A Rust trait default is provided by the trait itself: a type that writes
/// only the required methods still receives the calls made through the trait,
/// from a default method and through `dyn` or a generic like the others.
#[test]
fn callers_through_a_rust_trait_with_a_default_method() {
    let source = "pub trait Store {\n    fn load(&self) -> i32;\n    fn load_or_default(&self) -> i32 {\n        self.load()\n    }\n}\npub struct Mem;\nimpl Store for Mem {\n    fn load(&self) -> i32 { 42 }\n}\npub fn use_dyn(s: &dyn Store) -> i32 { s.load() }\npub fn use_gen<T: Store>(s: &T) -> i32 { s.load() }\n";
    let project = Project::new("rust-trait-default", &[("main.rs", source)]);
    let found = project.run(Tool::Callers, json!({"name": "Mem.load"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    let through = &found["found"][0]["through"][0];
    assert_eq!(through["name"], "main.Store.load", "{found}");
    assert_eq!(through["count"], 3, "{found}");
    let lines: Vec<Value> = through["callers"].as_array().unwrap().iter().map(|c| c["line"].clone()).collect();
    assert_eq!(json!(lines), json!([4, 11, 12]), "{found}");
    assert!(through["callers"].as_array().unwrap().iter().all(|c| c["sure"] == false), "{found}");
    // A type without a required method cannot receive the call.
    let short = Project::new("rust-trait-short", &[("main.rs", &source.replace("fn load_or_default", "fn save(&self);\n    fn load_or_default"))]);
    let found = short.run(Tool::Callers, json!({"name": "Mem.load"}));
    assert!(found["found"][0]["through"].is_null(), "{found}");
}

/// A Swift protocol default in an extension fills the requirement: the calls
/// made through the protocol are told under it, unsure. A type that writes
/// the method itself, and one that does not conform at all, keep their own.
#[test]
fn callers_of_a_swift_protocol_default_include_the_protocol_calls() {
    let source = "public protocol Backend {\n    func generate(prompt: String) -> String\n    func generateWithTools(prompt: String, tools: [String]) -> String\n}\nextension Backend {\n    public func generateWithTools(prompt: String, tools: [String]) -> String {\n        return generate(prompt: prompt)\n    }\n}\npublic struct PlainBackend {\n    public func generateWithTools(prompt: String, tools: [String]) -> String { return prompt }\n}\npublic struct OverridingBackend: Backend {\n    public func generate(prompt: String) -> String { return prompt }\n    public func generateWithTools(prompt: String, tools: [String]) -> String { return tools.first ?? prompt }\n}\npublic func callIt(b: any Backend) -> String {\n    return b.generateWithTools(prompt: \"hi\", tools: [])\n}\n";
    let project = Project::new("swift-protocol-default", &[("Sources/Lib/Backend.swift", source)]);
    let found = project.run(Tool::Callers, json!({"name": "Backend.generateWithTools"}));
    let at = |line: u64| found["found"].as_array().unwrap().iter().find(|f| f["line"] == line).expect("a definition");
    assert_eq!(at(3)["count"], 1, "{found}");
    assert_eq!(at(6)["count"], 0, "{found}");
    let through = &at(6)["through"][0];
    assert_eq!(through["name"], "Backend.generateWithTools", "{found}");
    assert_eq!(through["count"], 1, "{found}");
    assert_eq!(through["callers"][0]["line"], 18, "{found}");
    assert_eq!(through["callers"][0]["in"], "callIt", "{found}");
    assert!(through["callers"].as_array().unwrap().iter().all(|c| c["sure"] == false), "{found}");
    let found = project.run(Tool::Callers, json!({"name": "OverridingBackend.generateWithTools"}));
    assert_eq!(found["found"][0]["through"][0]["count"], 1, "{found}");
    let found = project.run(Tool::Callers, json!({"name": "PlainBackend.generateWithTools"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    assert!(found["found"][0]["through"].is_null(), "{found}");
}

/// A C++ method written outside its class still receives the calls made
/// through the base class, unsure.
#[test]
fn callers_through_a_cpp_base_reach_an_out_of_line_override() {
    let source = "struct Service { virtual int compute(int x); };\nint Service::compute(int) { return 0; }\nstruct Impl : Service { int compute(int x) override; };\nint Impl::compute(int x) { return x + 41; }\nstruct Other { int compute(int x) { return x; } };\nint via(Service* s, int x) { return s->compute(x); }\nint direct(Impl* s, int x) { return s->compute(x); }\n";
    let project = Project::new("callers-cpp-out-of-line", &[("a.cpp", source)]);
    let found = project.run(Tool::Callers, json!({"name": "Impl.compute"}));
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    let through = &found["found"][0]["through"][0];
    assert_eq!(through["name"], "Service.compute", "{found}");
    assert_eq!(through["count"], 1, "{found}");
    assert_eq!(through["callers"][0]["line"], 6, "{found}");
    assert!(through["callers"].as_array().unwrap().iter().all(|c| c["sure"] == false), "{found}");
    let found = project.run(Tool::Callers, json!({"name": "Other.compute"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    assert!(found["found"][0]["through"].is_null(), "{found}");
}

/// A strong definition takes the calls of a weak one, which is then only
/// the default it replaces.
#[test]
fn a_weak_definition_is_replaced_by_the_strong_one() {
    let weak = "__attribute__((weak)) void hook_ready(int idx) { (void)idx; }\nvoid dispatch(void) { hook_ready(0); }\n";
    let strong = "void hook_ready(int idx) { (void)idx; }\n";
    let project = Project::new("weak-strong", &[("src/a.c", weak), ("src/b.c", strong)]);
    let found = project.run(Tool::Callers, json!({"name": "hook_ready"}));
    let at = |path: &str| found["found"].as_array().unwrap().iter().find(|f| f["path"] == path).expect(path);
    assert_eq!(at("src/b.c")["count"], 1, "{found}");
    assert_eq!(at("src/a.c")["count"], 0, "{found}");
    assert_eq!(at("src/a.c")["replaces"], json!({"path": "src/b.c", "line": 1}), "{found}");
    // Only weak definitions: the call stays with the one written.
    let project = Project::new("weak-only", &[("src/a.c", weak)]);
    let found = project.run(Tool::Callers, json!({"name": "hook_ready"}));
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    assert!(found["found"][0]["replaces"].is_null(), "{found}");
}

/// A bridged call is a call, unsure, when the caller's language has no
/// definition of the name.
#[test]
fn a_call_in_a_bridged_language_counts_unsure() {
    let kotlin = "class BridgeClient {\n    fun observe(query: String): Int = 0\n}\n";
    let swift = "final class Wrapper {\n    let core: BridgeClient\n    init(core: BridgeClient) { self.core = core }\n    func snapshots() { _ = core.observe(query: \"q\") }\n}\n";
    let project = Project::new("bridge-swift", &[("Bridge.kt", kotlin), ("Calls.swift", swift)]);
    let found = project.run(Tool::Callers, json!({"name": "BridgeClient.observe"}));
    assert_eq!(found["found"][0]["count"], 1, "{found}");
    assert_eq!(found["found"][0]["callers"][0]["path"], "Calls.swift", "{found}");
    assert_eq!(found["found"][0]["callers"][0]["sure"], false, "{found}");
    // A definition in the caller's own language takes the line instead.
    let own = "final class Other {\n    func observe(query: String) -> Int { 1 }\n}\n";
    let project = Project::new("bridge-own", &[("Bridge.kt", kotlin), ("Other.swift", own), ("Calls.swift", swift)]);
    let found = project.run(Tool::Callers, json!({"name": "BridgeClient.observe"}));
    assert_eq!(found["found"][0]["count"], 0, "{found}");
}

/// An argument of a type that cannot be read chooses no overload: each
/// that takes it may be called, unsure.
#[test]
fn an_overload_for_an_unreadable_argument_is_told_for_each() {
    let pack = "struct Native {\n    static unsigned long Slot(float value) { return 1; }\n    template<class T> static unsigned long Slot(T value) { return 2; }\n    template<class... T> unsigned long Call(T... values) const { return Slot(values)...; }\n};\n";
    let project = Project::new("overload-pack", &[("src/n.cpp", pack)]);
    let found = project.run(Tool::Callers, json!({"name": "Slot", "path": "src/n.cpp"}));
    assert_eq!(found["total"], 2, "{found}");
    for f in found["found"].as_array().unwrap() {
        assert_eq!(f["count"], 1, "{found}");
        assert_eq!(f["callers"][0]["sure"], false, "{found}");
    }
    // An argument of a known type still chooses.
    let plain = "struct Native {\n    static unsigned long Slot(float value) { return 1; }\n    template<class T> static unsigned long Slot(T value) { return 2; }\n};\nunsigned long use_it() { return Native::Slot(1.5f); }\n";
    let project = Project::new("overload-plain", &[("src/n.cpp", plain)]);
    let found = project.run(Tool::Callers, json!({"name": "Slot", "path": "src/n.cpp"}));
    let at = |line: u64| found["found"].as_array().unwrap().iter().find(|f| f["line"] == line).expect("an overload");
    assert_eq!(at(2)["count"], 1, "{found}");
    assert_ne!(at(2)["callers"][0]["sure"], false, "{found}");
    assert_eq!(at(3)["count"], 0, "{found}");
}

/// A top-level `def` is private: no call on an explicit receiver lands
/// there, while `self` and a bare call still reach it. Whether the class's
/// own method is found for a receiver of unknown type is not asked here:
/// the call on it is then simply not the top-level one.
#[test]
fn an_explicit_receiver_never_reaches_a_top_level_def() {
    let kem = "module Demo\n  class Kem\n    def self.open(alg)\n      yield new\n    end\n\n    def generate_keypair\n      :kem_result\n    end\n  end\nend\n";
    let top = "def generate_keypair\n  :script_result\nend\n\nrecord_key = generate_keypair\n";
    let project = Project::new(
        "ruby-top",
        &[
            ("kem.rb", kem),
            ("kem_spec.rb", "RSpec.describe Demo::Kem do\n  it \"frees after block\" do\n    kem = described_class.open(\"ML-KEM-512\") { _1 }\n\n    expect { kem.generate_keypair }.to raise_error(StandardError)\n  end\nend\n"),
            ("script.rb", top),
        ],
    );
    let found = project.run(Tool::Callers, json!({"name": "generate_keypair"}));
    let at = |path: &str| found["found"].as_array().unwrap().iter().find(|f| f["path"] == path).expect(path);
    // The only call of the top-level one is the bare one in its own file.
    let callers = at("script.rb")["callers"].as_array().unwrap();
    assert_eq!(callers.len(), 1, "{found}");
    assert_eq!(callers[0]["path"], "script.rb", "{found}");
    assert_ne!(callers[0]["sure"], false, "{found}");
    // On a receiver of known type the class method is sure.
    let project = Project::new(
        "ruby-direct",
        &[
            ("kem.rb", kem),
            ("use.rb", "kem = Demo::Kem.new\nkem.generate_keypair\n"),
            ("script.rb", top),
        ],
    );
    let found = project.run(Tool::Callers, json!({"name": "generate_keypair"}));
    let at = |path: &str| found["found"].as_array().unwrap().iter().find(|f| f["path"] == path).expect(path);
    assert_eq!(at("kem.rb")["callers"].as_array().unwrap().len(), 1, "{found}");
    assert_ne!(at("kem.rb")["callers"][0]["sure"], false, "{found}");
    assert_eq!(at("script.rb")["callers"].as_array().unwrap().len(), 1, "{found}");
    // `self` reaches the top-level one.
    let project = Project::new(
        "ruby-self",
        &[
            ("other.rb", "class Other\n  def run\n    self.generate_keypair\n  end\nend\n"),
            ("script.rb", top),
        ],
    );
    let found = project.run(Tool::Callers, json!({"name": "generate_keypair"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["count"], 2, "{found}");
    assert!(found["found"][0]["callers"].as_array().unwrap().iter().all(|c| c["sure"] != false), "{found}");
}

/// An object written in a function is no second definition of it, and a call
/// through a re-export counts for the one there is.
#[test]
fn an_object_in_a_function_is_no_second_definition() {
    let project = Project::new(
        "reexport",
        &[
            ("core.mjs", "export function parseVersion(value) {\n  return { major: Number(value) };\n}\n\nexport function normalizeVersion(value) {\n  return parseVersion(value);\n}\n"),
            ("updater.mjs", "export * from \"./core.mjs\";\n"),
            ("main.mjs", "import { parseVersion } from \"./updater.mjs\";\n\nexport function check(value) {\n  return parseVersion(value);\n}\n"),
        ],
    );
    let found = project.run(Tool::Callers, json!({"name": "parseVersion"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["name"], "parseVersion", "{found}");
    assert_eq!(found["found"][0]["count"], 2, "{found}");
}

/// An anonymous class keeps the path of the method around it, for its own
/// methods: it is still no second definition of that method.
#[test]
fn an_anonymous_class_is_no_second_definition() {
    let project = Project::new(
        "java-anon",
        &[("Main.java", "class Main {\n    void go() {\n        Runnable r = new Runnable() { public void run() { } };\n        r.run();\n    }\n}\n")],
    );
    let found = project.run(Tool::Callers, json!({"name": "Main.go"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["name"], "Main.go", "{found}");
}

/// `list(set(...))` keeps no order: it may stand for what keeps one, with
/// that said, never the other way round; sorted on both sides is the same.
#[test]
fn the_order_a_draft_leaves_to_chance_is_named() {
    let kept = "def dedupe(items):\n    seen = []\n    for it in items:\n        if it not in seen:\n            seen.append(it)\n    return seen\n";
    let fast = "def dedupe_fast(items):\n    return list(set(items))\n";
    let advice = |name: &str, existing: &str, draft: &str| {
        let project = Project::new(name, &[("helpers.py", existing)]);
        let found = project.run(Tool::Find, json!({"code": draft, "path": "new.py"}));
        found["advice"].as_str().unwrap().to_owned()
    };
    let said = advice("order-forward", kept, fast);
    assert!(said.contains("gave the same results, apart from the order, which your draft leaves to chance"), "{said}");
    let said = advice("order-reverse", fast, kept);
    assert!(!said.contains("gave the same results"), "{said}");
    let sorted_kept = "def dedupe_sorted(items):\n    seen = []\n    for it in items:\n        if it not in seen:\n            seen.append(it)\n    return sorted(seen)\n";
    let sorted_fast = "def dedupe_fast_sorted(items):\n    return sorted(set(items))\n";
    let said = advice("order-sorted", sorted_kept, sorted_fast);
    assert!(said.contains("gave the same results in all the"), "{said}");
    assert!(!said.contains("apart from the order"), "{said}");
    // What the draft cannot hold, the kept one takes.
    let typed = "def dedupe(items: list[list[int]]):\n    seen = []\n    for it in items:\n        if it not in seen:\n            seen.append(it)\n    return seen\n";
    let project = Project::new("order-unhashable", &[("helpers.py", typed)]);
    let found = project.run(Tool::Find, json!({"code": fast, "path": "new.py"}));
    let said = found["advice"].as_str().unwrap();
    assert!(!said.contains("gave the same results"), "{found}");
    // The draft raises on these items and the kept one does not, so they are
    // not the same: that is what is told. More is not: a verdict is computed
    // only when both did the same in every situation, `why` is not told
    // below the alert chance, and at 35 % the best is only named as the
    // closest. It may be named, but never "same", and never "call it".
    assert!(said.contains("sci is not sure of any of these"), "{found}");
    assert!(!said.contains("call it"), "{found}");
    assert_eq!(found["found"][0]["name"], "dedupe", "{found}");
}

/// A function is named by the line of its name, not of the annotation above
/// it: the range that leaves with it still starts at the annotation.
#[test]
fn an_annotated_function_is_named_at_its_name() {
    let project = Project::new(
        "annotated",
        &[("A.kt", "@Composable\nfun GreetingCard() {\n    println(\"hello\")\n}\nfun plainHelper() {\n    println(\"hello\")\n}\n")],
    );
    let found = project.run(Tool::Find, json!({"words": "GreetingCard hello"}));
    let at = |name: &str| found["found"].as_array().unwrap().iter().find(|f| f["name"] == name).expect(name);
    assert_eq!(at("GreetingCard")["line"], 2, "{found}");
    assert_eq!(at("GreetingCard")["lines"], json!([1, 4]), "{found}");
    assert_eq!(at("plainHelper")["line"], 5, "{found}");
}

/// "Nobody calls it" is only said when no call by that name is left unexplained.
#[test]
fn a_call_that_could_not_be_linked_is_shown() {
    let cases: [(&str, &[(&str, &str)], &[&str]); 7] = [
        ("slug", &[("lib/text.py", "def slug(t):\n    return t.lower()\n"), ("main.py", "from other.lib.text import slug as s\n\ns('A')\n")], &["main.py:3"]),
        ("slug", &[("lib/text.py", "def slug(t):\n    return t.lower()\n"), ("main.py", "def f(tools):\n    return tools.slug('A')\n")], &["main.py:2"]),
        ("slug", &[("lib/text.ts", "export function slug(t: string) { return t.toLowerCase() }\n"), ("main.ts", "import { slug } from '@/text'\nslug('A')\n")], &["main.ts:2"]),
        ("slug", &[("text.js", "function slug(t) { return t.toLowerCase() }\n"), ("main.js", "export function f(x) {\n  return x.slug('A')\n}\n")], &["main.js:2"]),
        ("Slug", &[("text/a.go", "package text\n\nfunc Slug(t string) string { return t }\n"), ("main.go", "package main\n\nimport \"example.com/x/text\"\n\nfunc main() { text.Slug(\"A\") }\n")], &["main.go:5"]),
        ("slug", &[("text.rb", "module Text\n  def slug(t)\n    t.downcase\n  end\nend\n"), ("main.rb", "def f(x)\n  x.slug('A')\nend\n")], &["main.rb:2"]),
        // A library is a target.
        ("dumps", &[("a.py", "def dumps(t):\n    return t\n"), ("b.py", "import json\njson.dumps(1)\n")], &[]),
    ];
    for (i, (name, files, expected)) in cases.into_iter().enumerate() {
        let found = Project::new(&format!("loose-{i}"), files).run(Tool::Callers, json!({"name": name}));
        let sure = found["found"].as_array().unwrap().iter().flat_map(|f| f["callers"].as_array().unwrap());
        let calls = sure.chain(found["not_linked"]["calls"].as_array().into_iter().flatten());
        let calls: Vec<String> = calls.map(|c| format!("{}:{}", c["path"].as_str().unwrap(), c["line"])).collect();
        assert_eq!(calls, expected, "{found}");
    }
}

/// Calls that could not be linked belong to the name: with two
/// definitions their number is said once, under the list, and not
/// beside each definition. With one definition it stays beside it.
#[test]
fn unlinked_calls_are_counted_once_for_the_name() {
    let source = "class A:\n    def run(self):\n        return \"a\"\n\n\nclass B:\n    def run(self):\n        return \"b\"\n\n\ndef f(x):\n    return x.run()\n";
    let project = Project::new("loose-name", &[("a.py", source)]);
    let found = project.run(Tool::Callers, json!({"name": "run"}));
    assert_eq!(found["total"], 2, "{found}");
    assert!(found["found"].as_array().unwrap().iter().all(|f| f["not_linked"] == 1), "{found}");
    assert_eq!(found["not_linked"]["count"], json!(1), "{found}");
    assert_eq!(found["not_linked"]["calls"][0]["line"], json!(12), "{found}");
    let cli = |args: &[&str]| {
        let said = Command::new(env!("CARGO_BIN_EXE_sci")).args(args).arg("--repo").arg(&project.0).env("XDG_CACHE_HOME", project.0.join(".git")).output().unwrap();
        String::from_utf8(said.stdout).unwrap()
    };
    let text = cli(&["callers", "run"]);
    assert!(!text.contains("1 not linked"), "{text}");
    assert!(text.contains("not linked: 1 call by that name") && text.matches("not linked").count() == 1, "{text}");
    let one = cli(&["callers", "A.run"]);
    assert!(one.contains("A.run  (0 sure, 1 not linked)") && one.contains("not linked: calls by that name"), "{one}");
}

#[test]
fn a_folder_is_understood_however_it_is_written_and_never_found_empty_by_mistake() {
    let project = Project::new("folders", &[("src/a/prices.py", PRICES), ("src/b/invoice.py", &renamed()), ("notes/read.txt", "nothing")]);
    let root = project.0.canonicalize().unwrap();
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let total = |under: &str| app.run(Tool::Duplicates, json!({"under": under})).ok().map(|v| v["total"].clone());
    let (all, src, file) = (root.display().to_string(), root.join("src/").display().to_string(), root.join("src/a/prices.py").display().to_string());
    for under in [".", "./", "", "src", "src/", "./src/a/..", "src//b/", &all, &src, &file] {
        assert_eq!(total(under), Some(json!(1)), "{under:?}");
        assert!(sci_app::slow(&app, Some(under), false).is_ok() && sci_app::fix(&app, Some(under), true, false, None, &[]).is_ok(), "{under:?}");
    }
    for under in ["srk", "notes", "..", "/", "src/a/none.py", "/nowhere"] {
        assert_eq!(total(under), None, "{under:?}");
        assert!(sci_app::slow(&app, Some(under), false).is_err() && sci_app::fix(&app, Some(under), true, false, None, &[]).is_err(), "{under:?}");
    }
    let callers = |path: &str| app.run(Tool::Callers, json!({"name": "total_price", "path": path})).ok().map(|v| v["total"].clone());
    assert_eq!((callers(&file), callers("src"), callers("src/none.py")), (Some(json!(1)), Some(json!(1)), None));
}

#[test]
fn from_a_folder_the_whole_repository_is_read_and_seen_from_there() {
    let project = Project::new("below", &[("lib/prices.py", PRICES), ("web/page.py", "from lib.prices import total_price\n\n\ndef page(rows):\n    return total_price(rows, 2)\n")]);
    let open = |folder: &str| App::open(&project.0.join(folder), Some(&project.0.join(".git/sci-test"))).unwrap();
    let app = open("web");
    let run = |tool, input| app.run(tool, input).map_err(|_| "failed").unwrap();
    let found = run(Tool::Find, json!({"code": renamed(), "path": "new.py"}));
    assert_eq!(found["found"][0]["path"], "../lib/prices.py", "{found}");
    assert!(found["advice"].as_str().unwrap().contains("../lib/prices.py"), "{found}");
    let called = run(Tool::Callers, json!({"name": "total_price", "path": "../lib/prices.py"}));
    assert_eq!(called["found"][0]["callers"][0]["path"], "page.py", "{called}");
    project.write("web/invoice.py", &renamed());
    let checked = run(Tool::Check, json!({}));
    assert_eq!((&checked["alerts"][0]["path"], &checked["alerts"][0]["repeats"]["path"]), (&json!("invoice.py"), &json!("../lib/prices.py")), "{checked}");
    let twice = run(Tool::Duplicates, json!({}));
    assert_eq!((&twice["total"], twice["note"].is_string()), (&json!(1), true), "{twice}");
    // What the repository leaves out is a project of its own.
    project.write(".gitignore", "scratch/\n");
    project.write("scratch/a.py", PRICES);
    let alone = open("scratch").run(Tool::Duplicates, json!({})).map_err(|_| "failed").unwrap();
    assert_eq!(alone["searched"]["files"], 1, "{alone}");
}

/// Whole files and classes are compared as they are written, with what they read beside them.
#[cfg(feature = "all-languages")]
#[test]
fn two_files_of_the_same_text_are_the_same_code() {
    let memo = "const cache = new Map();\nlet hits = 0;\n\nexport function memo(key, make) {\n  if (cache.has(key)) {\n    hits += 1;\n    return cache.get(key);\n  }\n  const value = make(key);\n  cache.set(key, value);\n  return value;\n}\n";
    let count = |name: &str, max: u32| format!("namespace T;\npublic static class {name}\n{{\n    private const int Max = {max};\n    private static int Count(string[] items)\n    {{\n        int n = 0;\n        foreach (var i in items)\n        {{\n            if (i.Length > Max) continue;\n            n += i.Length;\n        }}\n        return n;\n    }}\n    public static int Use(string[] a) => Count(a);\n}}\n");
    let told = |name: &str, files: [(&str, &str); 2]| {
        let found = Project::new(name, &files).run(Tool::Duplicates, json!({"all": true}));
        found["families"][0]["why"].as_str().unwrap_or_else(|| panic!("{found}")).to_owned()
    };
    assert!(told("files", [("a.mjs", memo), ("b.mjs", memo)]).starts_with("same code"));
    let classes = told("classes", [("A.cs", &count("A", 3)), ("B.cs", &count("B", 8))]);
    assert!(classes.contains("Max = 3 / Max = 8") && !classes.contains("same code"), "{classes}");
}

/// The same text is not the same function when it reads another constant, or what is beside its file.
#[test]
fn what_a_function_reads_of_its_file_is_compared() {
    let tax = |rate: &str| format!("RATE = {rate}\n\n\ndef with_tax(lines):\n    total = 0\n    for line in lines:\n        if line.price is None:\n            continue\n        total += line.price * line.count\n    return round(total * (1 + RATE), 2)\n");
    let version = "import { readFileSync } from 'node:fs';\nimport { fileURLToPath } from 'node:url';\n\nexport function version(): string {\n  const file = fileURLToPath(new URL('./rules.json', import.meta.url));\n  const data = JSON.parse(readFileSync(file, 'utf8'));\n  if (!data.version) {\n    return '0.0.0';\n  }\n  return String(data.version);\n}\n".to_owned();
    let count = |max: &str| format!("#define LIMIT {max}\n\nint clamp_sum(int *v, int n) {{\n    int sum = 0;\n    for (int i = 0; i < n; i++) {{\n        if (v[i] > LIMIT) continue;\n        sum += v[i];\n    }}\n    while (sum > 0 && v[sum % n] < 0) {{\n        sum -= v[sum % n] * 2;\n        n -= 1;\n    }}\n    printf(\"%d of %d\", sum, n);\n    return sum;\n}}\n");
    let cases = [
        ("eu.py", "us.py", longer(&tax("0.2")), longer(&tax("0.07")), "RATE = 0.07 / RATE = 0.2"),
        ("p/v.ts", "q/v.ts", version.clone(), version, "`import.meta` in q/v.ts / `import.meta` in p/v.ts"),
        ("a.c", "b.c", count("4"), count("9"), "LIMIT = 9 / LIMIT = 4"),
    ];
    for (i, (old, new, one, other, differs)) in cases.into_iter().enumerate() {
        let project = Project::new(&format!("around-{i}"), &[(old, &one)]);
        project.write(new, &other);
        let checked = project.run(Tool::Check, json!({}));
        for alert in checked["alerts"].as_array().unwrap() {
            let (why, fix) = (alert["repeats"]["why"].as_str().unwrap(), alert["fix"].as_str().unwrap());
            assert!(why.contains(differs) && !why.contains("same code") && !fix.starts_with("Call"), "{checked}");
        }
        // The same constant: the same function.
        if i != 1 {
            project.write(new, &one);
            let checked = project.run(Tool::Check, json!({}));
            assert!(checked["alerts"][0]["repeats"]["why"].as_str().unwrap().contains("same"), "{checked}");
        }
    }
}

/// Each question reads the languages that have the name, and those alone.
#[test]
fn callers_are_found_in_each_language() {
    let project = Project::new(
        "languages",
        &[
            ("a.py", "def here():\n    return 1\n\n\ndef f():\n    return here()\n"),
            ("a.js", "function there() { return 1 }\nfunction g() { return there() }\nfunction here() { return 2 }\nhere();\n"),
            ("b.go", "package b\n\nfunc far() int { return 1 }\n\nfunc h() int { return far() }\n"),
        ],
    );
    for (name, expected) in [("there", vec!["g"]), ("far", vec!["h"]), ("nowhere", vec![]), ("here", vec!["", "f"]), ("there", vec!["g"])] {
        let found = project.run(Tool::Callers, json!({"name": name}));
        let callers = found["found"].as_array().unwrap().iter().flat_map(|f| f["callers"].as_array().unwrap());
        let mut callers: Vec<_> = callers.map(|c| c["in"].as_str().unwrap_or("")).collect();
        callers.sort_unstable();
        assert_eq!(callers, expected, "{name}: {found}");
    }
}

/// Too short to save much, and the same but for what each says: the hook, `check` and `duplicates` answer alike.
#[test]
fn a_method_pasted_into_another_class_is_told() {
    let class = |name: &str, method: &str, said: &str| format!("export class {name} {{\n  rows = [];\n\n  async {method}(path) {{\n    try {{\n      const res = await fetch(path);\n      if (!res.ok) {{\n        return false;\n      }}\n      const body = await res.json();\n      this.rows = body.rows;\n      this.at = Date.now();\n      return true;\n    }} catch (error) {{\n      console.error('{said}', error);\n      return false;\n    }}\n  }}\n}}\n");
    let project = Project::new("pasted", &[("src/store.js", &class("Store", "load", "load failed"))]);
    project.write("src/feed.js", &class("Feed", "refresh", "refresh failed"));
    let checked = project.run(Tool::Check, json!({}));
    assert_eq!((&checked["alerts"][0]["repeats"]["path"], &checked["small"]), (&json!("src/store.js"), &json!([])), "{checked}");
    assert_eq!(project.run(Tool::Duplicates, json!({}))["total"], 1);
}

/// Of the versions of one function a build takes one: it is no copy of the others, and they hide no copy of it.
#[test]
fn a_version_for_another_build_hides_no_copy_and_is_none() {
    let rust = |name: &str, by: u32| format!("pub fn {name}(xs: &[i64]) -> i64 {{\n    let mut sum = 0;\n    for x in xs {{\n        if *x > 0 {{\n            sum += x * {by};\n        }}\n    }}\n    let top = sum.max(10);\n    top + 1\n}}\n");
    let project = Project::new("cfg", &[("src/other.rs", &rust("rank", 2))]);
    project.write("src/p.rs", &format!("#[cfg(windows)]\n{}\n#[cfg(not(windows))]\n{}", rust("score", 2), rust("score", 3)));
    let checked = project.run(Tool::Check, json!({}));
    assert_eq!((&checked["alerts"][0]["name"], &checked["alerts"][0]["repeats"]["name"]), (&json!("score"), &json!("rank")), "{checked}");
    let found = project.run(Tool::Duplicates, json!({}));
    let names = |found: &Value| found["families"][0]["places"].as_array().unwrap().iter().map(|p| (p["path"].as_str().unwrap().to_owned(), p["lines"][0].as_u64().unwrap())).collect::<Vec<_>>();
    assert_eq!((names(&found), &found["total"]), (vec![("src/other.rs".into(), 1), ("src/p.rs".into(), 1)], &json!(1)), "{found}");

    let sharp = |name: &str, by: u32| format!("    int {name}(List<Row> rows, int limit) {{\n        int best = 0;\n        foreach (var row in rows) {{\n            if (row.Size > limit) {{\n                best += row.Size * {by};\n            }} else {{\n                best -= row.Count;\n            }}\n            Note(row, best);\n        }}\n        var top = Math.Max(best, limit);\n        Report(top);\n        return top + 1;\n    }}\n");
    let both = format!("class C {{\n#if WINDOWS\n{}#else\n{}#endif\n}}\n", sharp("Score", 2), sharp("Score", 3));
    let project = Project::new("arms", &[("C.cs", both.as_str()), ("D.cs", &format!("class D {{\n{}}}\n", sharp("Rank", 4))), ("E.cs", &format!("class E {{\n{}}}\n", sharp("Grade", 5)))]);
    let found = project.run(Tool::Duplicates, json!({}));
    assert_eq!(names(&found).into_iter().map(|p| p.0).collect::<Vec<_>>(), ["C.cs", "D.cs", "E.cs"], "{found}");
}

const PERCENT: &str = "package rew\n\n// Percent says how much of total is done, from 0 to 100.\nfunc Percent(done, total int) int {\n\tif total <= 0 {\n\t\treturn 0\n\t}\n\tp := done * 100 / total\n\tif p < 0 {\n\t\treturn 0\n\t}\n\tif p > 100 {\n\t\treturn 100\n\t}\n\treturn p\n}\n";
const PROGRESS: &str = "package rew\n\nfunc Progress(finished, all int) int {\n\tresult := 0\n\tif all > 0 {\n\t\tresult = finished * 100 / all\n\t}\n\tif result > 100 {\n\t\tresult = 100\n\t}\n\tif result < 0 {\n\t\tresult = 0\n\t}\n\treturn result\n}\n";

/// The file of the draft is no answer to it, with its path or by its text alone.
#[test]
fn a_draft_kept_in_the_project_is_not_its_own_answer() {
    for name in ["draft.go", "mine.go"] {
        let project = Project::new("own-draft", &[("percent.go", PERCENT), (name, PROGRESS)]);
        for input in [json!({"code": PROGRESS, "path": name}), json!({"code": PROGRESS})] {
            let found = project.run(Tool::Find, input);
            assert_eq!(found["found"][0]["name"], "Percent", "{found}");
            assert!(!found["found"].to_string().contains(name) && !found["parts"].to_string().contains(name) && !found["does"].to_string().contains(name), "{found}");
        }
    }
}

/// Written otherwise, and the same results whatever it is given: `check` says it as `find` does.
#[test]
fn another_writing_that_does_the_same_is_told() {
    let project = Project::new("rewrite", &[("percent.go", PERCENT)]);
    project.write("progress.go", PROGRESS);
    let checked = project.run(Tool::Check, json!({}));
    assert_eq!((&checked["alerts"][0]["name"], &checked["alerts"][0]["repeats"]["name"]), (&json!("Progress"), &json!("Percent")), "{checked}");
    project.write("progress.go", &PROGRESS.replace("result > 100", "result > 90"));
    assert_eq!(project.run(Tool::Check, json!({}))["alerts"], json!([]));
}

/// What looks like it and never gives the same is not to be called.
#[test]
fn the_opposite_filter_is_not_said_to_do_the_job() {
    let project = Project::new("opposite", &[("text.go", "package opp\n\nimport \"strings\"\n\n// NonEmpty keeps the strings that are not blank.\nfunc NonEmpty(items []string) []string {\n\tout := make([]string, 0, len(items))\n\tfor _, item := range items {\n\t\tt := strings.TrimSpace(item)\n\t\tif t != \"\" {\n\t\t\tout = append(out, t)\n\t\t}\n\t}\n\treturn out\n}\n")]);
    let found = project.run(Tool::Find, json!({"code": "package opp\n\nimport \"strings\"\n\nfunc countBlank(items []string) int {\n\tout := make([]string, 0, len(items))\n\tfor _, item := range items {\n\t\tt := strings.TrimSpace(item)\n\t\tif t == \"\" {\n\t\t\tout = append(out, t)\n\t\t}\n\t}\n\treturn len(out)\n}\n", "path": "count.go"}));
    assert!(found["found"][0]["name"] == "NonEmpty" && !found["advice"].as_str().unwrap().contains("Call it"), "{found}");
}

/// A statement differs where the results agree: read it first, do not call
/// it instead, and try the paths that tell them apart.
#[test]
fn a_differing_statement_is_read_first_not_called() {
    let kept = "using System;\nusing System.Collections.Generic;\n\npublic static class PathFix\n{\n    public static string NormalizeLexically(string path)\n    {\n        var parts = new List<string>();\n        foreach (var segment in path.Split('/', StringSplitOptions.RemoveEmptyEntries))\n        {\n            if (segment == \".\")\n            {\n                continue;\n            }\n            if (segment == \"..\")\n            {\n                if (parts.Count > 0 && parts[^1] != \"..\")\n                {\n                    parts.RemoveAt(parts.Count - 1);\n                }\n                else\n                {\n                    parts.Add(segment);\n                }\n                continue;\n            }\n            parts.Add(segment);\n        }\n        return string.Join(\"/\", parts);\n    }\n}\n";
    let draft = "using System;\nusing System.Collections.Generic;\n\npublic static class PathDraft\n{\n    public static string Normalize(string path)\n    {\n        var parts = new List<string>();\n        foreach (var segment in path.Split('/', StringSplitOptions.RemoveEmptyEntries))\n        {\n            if (segment == \".\")\n            {\n                continue;\n            }\n            if (segment == \"..\")\n            {\n                if (parts.Count > 0)\n                {\n                    parts.RemoveAt(parts.Count - 1);\n                }\n                else\n                {\n                    parts.Add(segment);\n                }\n                continue;\n            }\n            parts.Add(segment);\n        }\n        return string.Join(\"/\", parts);\n    }\n}\n";
    let project = Project::new("path-read-first", &[("PathFix.cs", kept)]);
    let found = project.run(Tool::Find, json!({"code": draft, "path": "other.cs"}));
    let advice = found["advice"].as_str().unwrap();
    assert!(!advice.starts_with("Call NormalizeLexically instead"), "{found}");
    let why = found["found"][0]["why"].as_str().unwrap_or("");
    assert!(advice.contains("Read NormalizeLexically in PathFix.cs first: it gave the same results in ") || why.contains("not interchangeable"), "{found}");
}

/// What running both shows comes before what they look like.
#[test]
fn the_results_of_both_are_in_the_answer() {
    let join = "def join_path(base, name):\n    return base.rstrip(\"/\") + \"/\" + name.lstrip(\"/\")\n";
    let sum = "export function sum(values) {\n  return values.reduce((t, v) => t + v, 0);\n}\n";
    let project = Project::new("results", &[("join.py", join), ("sum.js", sum)]);
    let find = |path: &str, code: &str| project.run(Tool::Find, json!({"code": code, "path": path}));
    let swapped = find("new.py", "def upload(client, base, name):\n    client.open()\n    url = base.lstrip(\"/\") + \"/\" + name.rstrip(\"/\")\n    client.put(url)\n    client.close()\n");
    assert!(!swapped["advice"].as_str().unwrap().contains("Call it") && swapped["does"] == json!([]), "{swapped}");
    let product = "export function total(values) {\n  let total = 1;\n  for (const v of values) total *= v;\n  return total;\n}\n";
    let other = find("new.js", product);
    assert!(!other["advice"].as_str().unwrap().contains("Call it"), "{other}");
    let same = find("new.js", &product.replace("= 1", "= 0").replace("*=", "+="));
    let advice = same["advice"].as_str().unwrap();
    assert!(advice.starts_with("Read sum in sum.js first: it gave the same results in ") && advice.contains("statement"), "{same}");
    // Word for word, it is still called instead.
    let exact = find("new.js", &sum.replace("export function sum", "export function add"));
    assert_eq!(exact["advice"], "Call sum from sum.js instead.", "{exact}");
    // Little to win, and it does the job all the same.
    let project = Project::new("results-short", &[("util.js", "export const share = (part, whole) => (whole ? part / whole : 0);\n\nexport const words = (text) => text.split(' ').filter((w) => w);\n\nexport function area(w, h) {\n  return w * h;\n}\n")]);
    let short = project.run(Tool::Find, json!({"code": "function ratio(a, b) {\n  if (b === 0) {\n    return 0;\n  }\n  return a / b;\n}\n", "path": "new.js"}));
    assert!(short["advice"].as_str().unwrap().starts_with("`share` in util.js:1 gave the same results in all the "), "{short}");
}

/// A block and one inside it are not two copies.
#[test]
fn a_block_is_no_copy_of_what_it_holds() {
    let project = Project::new("nested", &[("walk.go", "package walk\n\nimport (\n\t\"os\"\n\t\"sort\"\n)\n\ntype Store struct{ root string }\n\nfunc (s *Store) Walk() ([]string, error) {\n\tvar out []string\n\tyears, err := s.list(\"photos\")\n\tif err != nil {\n\t\treturn nil, err\n\t}\n\tfor _, year := range years {\n\t\tif !year.IsDir() {\n\t\t\tcontinue\n\t\t}\n\t\tatYear := \"photos/\" + year.Name()\n\t\tmonths, err := s.list(atYear)\n\t\tif err != nil {\n\t\t\treturn nil, err\n\t\t}\n\t\tfor _, month := range months {\n\t\t\tif !month.IsDir() {\n\t\t\t\tcontinue\n\t\t\t}\n\t\t\tatMonth := atYear + \"/\" + month.Name()\n\t\t\tdays, err := s.list(atMonth)\n\t\t\tif err != nil {\n\t\t\t\treturn nil, err\n\t\t\t}\n\t\t\tfor _, day := range days {\n\t\t\t\tif !day.IsDir() {\n\t\t\t\t\tcontinue\n\t\t\t\t}\n\t\t\t\tatDay := atMonth + \"/\" + day.Name()\n\t\t\t\tfiles, err := s.list(atDay)\n\t\t\t\tif err != nil {\n\t\t\t\t\treturn nil, err\n\t\t\t\t}\n\t\t\t\tfor _, f := range files {\n\t\t\t\t\tname, ok := s.photo(year.Name(), month.Name(), day.Name(), f)\n\t\t\t\t\tif ok {\n\t\t\t\t\t\tout = append(out, name)\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n\tsort.Strings(out)\n\treturn out, nil\n}\n\nfunc (s *Store) list(at string) ([]os.DirEntry, error) { return os.ReadDir(s.root + \"/\" + at) }\n\nfunc (s *Store) photo(year, month, day string, f os.DirEntry) (string, bool) {\n\treturn year + month + day + f.Name(), !f.IsDir()\n}\n")]);
    for input in [json!({}), json!({"all": true})] {
        let found = project.run(Tool::Duplicates, input);
        for family in found["families"].as_array().unwrap() {
            let mut lines: Vec<(u64, u64)> = family["places"].as_array().unwrap().iter().map(|p| (p["lines"][0].as_u64().unwrap(), p["lines"][1].as_u64().unwrap())).collect();
            lines.sort_unstable();
            assert!(lines.windows(2).all(|w| w[0].1 < w[1].0), "{found}");
        }
    }
    let found = project.run(Tool::Audit, json!({"all": true})).to_string();
    assert!(!found.contains("the block they open goes on"), "{found}");
}

#[test]
fn a_question_is_understood_under_the_names_agents_use() {
    let p = Project::new("names", &[("shop/prices.py", PRICES)]);
    let place = |v: Value| p.run(Tool::Find, v)["found"][0]["path"].clone();
    for input in [
        json!({"words": "total price of paid rows"}),
        json!({"query": "total price of paid rows"}),
        json!({"code": renamed(), "path": "shop/new.py"}),
        json!({"code": renamed()}),
        json!({"code": renamed(), "words": "sum of an invoice"}),
    ] {
        assert_eq!(place(input), "shop/prices.py");
    }
}

#[test]
fn a_whole_copy_is_told_in_a_small_project() {
    let project = Project::new("small", &[("a/prices.py", &longer(PRICES)), ("greet.py", "def greet(name):\n    return 'hello ' + name\n")]);
    project.write("a/invoice.py", &longer(&renamed()));
    let checked = project.run(Tool::Check, json!({}));
    assert_eq!(checked["alerts"][0]["repeats"]["name"], "total_price", "{checked}");
    // What was there stays; what was just written goes.
    let diff = checked["alerts"][0]["correction"]["diff"].as_str().unwrap();
    assert!(diff.contains("+++ b/a/invoice.py") && !diff.contains("b/a/prices.py"), "{diff}");

    let price = "export function price(cents: number, unit: string): string {\n  const sign = cents < 0 ? '-' : '';\n  const abs = Math.abs(cents);\n  const whole = Math.floor(abs / 100);\n  if (!Number.isFinite(cents) || unit.length > 4) {\n    throw new RangeError('not a price');\n  }\n  const rest = String(abs % 100).padStart(2, '0');\n  return `${sign}${whole}.${rest} ${unit}`;\n}\n";
    let project = Project::new("smaller", &[("src/money.ts", price)]);
    project.write("src/invoice.ts", &price.replace("cents", "value").replace("price", "amount").replace("rest", "part"));
    assert_eq!(project.run(Tool::Check, json!({}))["alerts"][0]["repeats"]["name"], "price");
    assert_eq!(project.run(Tool::Duplicates, json!({}))["total"], 1);
}

#[test]
fn a_correction_of_a_change_does_not_touch_what_was_there() {
    let body = "def helper_block_f(v):\n    v = v.strip()\n    v = v.lower()\n    if not v:\n        v = \"fallback-name\"\n    v = v.replace(\" \", \"-\")\n    v = v.strip(\"-\")\n    return v\n";
    let both = format!("{body}\n{}", body.replace("helper_block_f", "helper_block_g"));
    let project = Project::new("before", &[("b.py", &both)]);
    project.write("c.py", &body.replace("helper_block_f", "slug_copy"));
    let checked = project.run(Tool::Check, json!({}));
    let alert = &checked["alerts"][0];
    let (kept, other) = if alert["repeats"]["name"] == "helper_block_f" { ("helper_block_f", "b.py:10 helper_block_g") } else { ("helper_block_g", "b.py:1 helper_block_f") };
    assert_eq!(alert["repeats"]["name"], kept, "{checked}");
    // What was just written goes; what was there stays, and is named as there before.
    let diff = alert["correction"]["diff"].as_str().unwrap();
    assert!(diff.contains("b/c.py") && !diff.contains("b/b.py"), "{diff}");
    assert_eq!(alert["correction"]["before"], format!("also there before your change: {other} (`sci fix` merges them)"), "{checked}");
    assert!(alert["fix"].as_str().unwrap().contains(&format!("Call {kept} from b.py instead")), "{checked}");
    // Opposite: one copy there before, the correction is as it was and says nothing of before.
    let project = Project::new("before-one", &[("b.py", &body)]);
    project.write("c.py", &body.replace("helper_block_f", "slug_copy"));
    let checked = project.run(Tool::Check, json!({}));
    let alert = &checked["alerts"][0];
    let diff = alert["correction"]["diff"].as_str().unwrap();
    assert!(diff.contains("b/c.py") && !diff.contains("b/b.py") && alert["correction"]["before"].is_null(), "{checked}");
}

/// A new function that repeats an old one whole: the old stays, the new calls
/// it. No patch makes the old call a function of sci's own naming.
#[cfg(feature = "all-languages")]
#[test]
fn a_whole_copy_calls_the_old_one_not_a_made_up_one() {
    let old = "import Foundation\n\nfunc extract(_ text: String) -> String {\n    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)\n    guard trimmed.hasPrefix(\"```\") else { return trimmed }\n    var lines = trimmed.split(separator: \"\\n\", omittingEmptySubsequences: false)\n    lines.removeFirst()\n    if lines.last?.trimmingCharacters(in: .whitespaces) == \"```\" {\n        lines.removeLast()\n    }\n    return lines.joined(separator: \"\\n\")\n}\n";
    let new = old.replacen("func extract(_ text: String)", "func strip(_ input: String)", 1).replace("text.trimmingCharacters", "input.trimmingCharacters");
    let project = Project::new("whole-copy-swift", &[("a.swift", old), ("greet.py", "def greet(name):\n    return 'hello ' + name\n")]);
    project.write("b.swift", &new);
    let checked = project.run(Tool::Check, json!({}));
    let alert = &checked["alerts"][0];
    let diff = alert["correction"]["diff"].as_str().unwrap_or("");
    assert!(diff.contains("return extract(input)"), "{checked}");
    assert!(!diff.contains("func get"), "{checked}");
    assert!(!diff.contains("a/a.swift"), "{checked}");
    assert!(!alert["fix"].as_str().unwrap_or("").contains("get holds"), "{checked}");
    // The old one private: nothing calls it, and no patch with a made-up name either.
    let plain = project.0.join("a.swift");
    let was = fs::read_to_string(&plain).unwrap();
    fs::write(&plain, was.replace("func extract", "private func extract")).unwrap();
    let checked = project.run(Tool::Check, json!({}));
    let alert = &checked["alerts"][0];
    let diff = alert["correction"]["diff"].as_str().unwrap_or("");
    assert!(!diff.contains("func get") && !alert["fix"].as_str().unwrap_or("").contains("get holds"), "{checked}");
}

/// In another Swift target that cannot use the old function, `check` never
/// says to call it: the new one is kept, or the modules do not see each other.
#[cfg(feature = "all-languages")]
#[test]
fn a_call_across_swift_targets_says_what_can_be_done() {
    let client = "import Foundation\n\npublic final class Client {\n    public static func extract(_ text: String) -> String {\n        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)\n        guard trimmed.hasPrefix(\"```\") else { return trimmed }\n        var lines = trimmed.split(separator: \"\\n\", omittingEmptySubsequences: false)\n        lines.removeFirst()\n        if lines.last?.trimmingCharacters(in: .whitespaces) == \"```\" {\n            lines.removeLast()\n        }\n        return lines.joined(separator: \"\\n\")\n    }\n}\n";
    let dup = "import Foundation\n\nfunc strip(_ input: String) -> String {\n    let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)\n    guard trimmed.hasPrefix(\"```\") else { return trimmed }\n    var lines = trimmed.split(separator: \"\\n\", omittingEmptySubsequences: false)\n    lines.removeFirst()\n    if lines.last?.trimmingCharacters(in: .whitespaces) == \"```\" {\n        lines.removeLast()\n    }\n    return lines.joined(separator: \"\\n\")\n}\n";
    let greet = "def greet(name):\n    return 'hello ' + name\n";
    let manifest = |app: &str, core: &str| format!("// swift-tools-version: 5.9\nimport PackageDescription\nlet package = Package(name: \"Demo\", targets: [.target(name: \"App\", dependencies: [{app}]), .target(name: \"Core\", dependencies: [{core}])])\n");
    let checked = |project: &Project| {
        project.write("Sources/Core/Dup.swift", dup);
        let said = project.run(Tool::Check, json!({}));
        fs::remove_file(project.0.join("Sources/Core/Dup.swift")).unwrap();
        said["alerts"][0]["fix"].as_str().unwrap_or("").to_owned()
    };
    // App depends on Core: keep the new one, and make it `public`.
    let project = Project::new("swift-modules-reverse", &[("Package.swift", &manifest("\"Core\"", "")), ("Sources/App/Client.swift", client), ("greet.py", greet)]);
    let fix = checked(&project);
    assert!(fix.contains("keep the new one and call it from extract"), "{fix}");
    assert!(fix.contains("make it `public`"), "{fix}");
    assert!(!fix.starts_with("Call extract"), "{fix}");
    let found = project.run(Tool::Find, json!({"code": dup, "path": "Sources/Core/Dup.swift"}));
    assert!(found["advice"].as_str().unwrap_or("").contains("keep the new one and call it from"), "{found}");
    // Core depends on App, and the old one is public: call it, as before.
    let project = Project::new("swift-modules-forward", &[("Package.swift", &manifest("", "\"App\"")), ("Sources/App/Client.swift", client), ("greet.py", greet)]);
    let fix = checked(&project);
    assert!(fix.starts_with("Call extract from Sources/App/Client.swift instead."), "{fix}");
    // Neither depends on the other, and the old one only internal.
    let plain = client.replace("public static func extract", "static func extract");
    let project = Project::new("swift-modules-apart", &[("Package.swift", &manifest("", "")), ("Sources/App/Client.swift", &plain), ("greet.py", greet)]);
    let fix = checked(&project);
    assert!(fix.contains("they are in modules that do not see each other: move it to one that both use"), "{fix}");
    assert!(!fix.starts_with("Call extract"), "{fix}");
    // No Package.swift: not known, and said as before.
    let project = Project::new("swift-modules-unknown", &[("Sources/App/Client.swift", &plain), ("greet.py", greet)]);
    let fix = checked(&project);
    assert!(fix.starts_with("Call extract from Sources/App/Client.swift instead."), "{fix}");
}

#[test]
fn a_draft_and_a_change_point_to_what_exists() {
    let other = "def greet(name):\n    return 'hello ' + name\n";
    // A word is rare or not among some others.
    let more: String = (0..40).map(|i| format!("def job_{i}(a, b):\n    if a > {i}:\n        return b.open_{i}(a)\n    return a.close_{i}\n\n\n")).collect();
    let project = Project::new("draft", &[("a/prices.py", &longer(PRICES)), ("greet.py", other), ("jobs.py", &more)]);
    let found = project.run(Tool::Find, json!({"code": renamed(), "path": "new.py"}));
    assert_eq!(found["found"][0]["name"], "total_price");
    assert!(found["found"][0]["source"].as_str().unwrap().contains("row['price']"));

    assert_eq!(project.run(Tool::Check, json!({}))["alerts"], json!([]));
    project.write("b/invoice.py", &longer(&renamed()));
    let checked = project.run(Tool::Check, json!({}));
    assert_eq!(checked["alerts"][0]["repeats"]["name"], "total_price", "{checked}");
    assert_eq!(checked["checked"], json!({"files": 1, "functions": 1}));
}

#[test]
fn what_is_not_worth_an_interruption_is_not_an_alert() {
    // Test code that holds what it tests is told apart.
    let project = Project::new("worth", &[("a/prices.py", &longer(PRICES))]);
    project.write("tests/test_prices.py", &longer(&renamed()));
    let checked = project.run(Tool::Check, json!({}));
    assert_eq!((&checked["alerts"], &checked["tests"][0]["repeats"]["name"]), (&json!([]), &json!("total_price")), "{checked}");

    // One line, twice; and a part taken out of a function, which calls it from now on.
    let line = "export const paid = (rows) => rows.filter((r) => r.paid && r.count > 0).map((r) => r.price * r.count).sort()\n";
    let project = Project::new("line", &[("src/a.js", line), ("a/prices.py", PRICES)]);
    project.write("src/b.js", &line.replace("paid =", "settled =").replace("rows", "lines"));
    let whole = PRICES.replace("total_price", "sum_of").replace("rate)", "rate=1)").replace("rate):", "rate=1):");
    project.write("a/prices.py", &format!("{whole}\n\n{}", PRICES.replace("    total = 0\n", "    total = 0 * sum_of(rows, 1)\n")));
    let checked = project.run(Tool::Check, json!({}));
    let told: Vec<_> = checked["alerts"].as_array().unwrap().iter().filter(|a| a["name"] != "total_price").collect();
    assert!(told.is_empty(), "{checked}");
}

#[test]
fn files_that_are_twins_repeat_each_other_on_purpose() {
    let prices = longer(PRICES);
    let two = |a: &str| format!("{prices}\n\n{}", prices.replace("total_price", a).replace("rows", "lines").replace("* rate", "- rate"));
    let copies = |checked: &Value| -> Vec<String> { checked["alerts"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap().to_owned()).collect() };
    let project = Project::new("twins", &[("app/prices.py", &two("rebate"))]);
    // One for another system; the same file in another folder: of 40 told once, two readers wanted none.
    project.write("app/prices_win32.py", &two("rebate"));
    let checked = project.run(Tool::Check, json!({}));
    assert!(copies(&checked).is_empty(), "{checked}");
    project.write("plugin/prices.py", &two("rebate"));
    let checked = project.run(Tool::Check, json!({}));
    assert!(copies(&checked).is_empty(), "{checked}");
    // Too little to be worth a change by itself: told on one line, no alert.
    let few = |name: &str| format!("export function {name}(rows) {{\n  const kept = rows.filter((r) => r.paid);\n  return kept.map((r) => r.price).sort();\n}}\n");
    let project = Project::new("small-first", &[("src/a.js", &few("paid")), ("app/prices.py", PRICES)]);
    project.write("src/b.js", &few("settled"));
    let checked = project.run(Tool::Check, json!({}));
    assert_eq!((copies(&checked), &checked["small"][0]["repeats"]["name"]), (vec![], &json!("paid")), "{checked}");
    // One function of a file is not the file.
    let project = Project::new("one-of-two", &[("app/prices.py", &two("rebate"))]);
    project.write("lib/prices.py", &prices);
    let checked = project.run(Tool::Check, json!({}));
    assert_eq!(copies(&checked), ["total_price"], "{checked}");
    // The same functions in a file of another name are written again.
    let project = Project::new("again", &[("app/prices.py", &two("rebate"))]);
    project.write("app/invoice.py", &two("rebate"));
    let checked = project.run(Tool::Check, json!({}));
    assert!(copies(&checked).contains(&"total_price".to_owned()), "{checked}");
}

#[test]
fn a_copy_is_corrected_and_uncommitted_work_is_never_touched() {
    let copy = PRICES.replace("total_price", "invoice_sum").replace("rows", "lines");
    let user = "from shop.invoice import invoice_sum\n\n\ndef show(lines):\n    return invoice_sum(lines, 2)\n";
    let project = Project::new("fix", &[("shop/__init__.py", ""), ("shop/price.py", PRICES), ("shop/invoice.py", &copy), ("shop/show.py", user)]);
    let ask = json!({"correct": true, "all": true});
    let told = project.run(Tool::Duplicates, ask);
    let diff = told["families"][0]["correction"]["diff"].as_str().unwrap_or_default();
    assert!(diff.contains("--- a/shop/"), "{told}");
    let run = |apply| {
        let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
        sci_app::fix(&app, Some("shop"), true, apply, None, &[]).unwrap()
    };
    let read = || ["price", "invoice"].map(|f| fs::read_to_string(project.0.join(format!("shop/{f}.py"))).unwrap());
    let before = read();
    // Out of time: it says how far it went, and writes nothing.
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let late = sci_app::fix_within(&app, None, true, true, None, &[], std::time::Duration::ZERO).unwrap();
    assert!(late["fixes"] == json!([]) && late["stopped"].as_str().is_some_and(|s| s.contains(": 0 of ")) && read() == before, "{late}");
    drop(app);
    let proposed = run(false);
    assert_eq!((proposed["fixes"].as_array().unwrap().len(), read()), (1, before.clone()), "{proposed}");
    assert!(proposed["stopped"].is_null(), "{proposed}");
    project.write("shop/invoice.py", &format!("{copy}\nX = 1\n"));
    project.write("shop/price.py", &format!("{PRICES}\nY = 1\n"));
    let kept = run(true);
    assert_eq!(kept["fixes"], json!([]), "{kept}");
    project.git(&["checkout", "-q", "."]);
    let done = run(true);
    let after = read();
    assert_eq!(done["fixes"].as_array().unwrap().len(), 1, "{done}");
    let bodies = after.iter().filter(|t| t.contains("total -= 10")).count();
    assert_eq!(bodies, 1, "{after:?}");
}

#[test]
fn a_correction_without_a_name_asks_for_one() {
    let same = "  const shop = (await api(`/shops?code=${code}`, token)).data[0];\n  if (!shop) {\n    console.error('no shop', code);\n    process.exit(1);\n  }\n  console.log('shop', shop.id, shop.name);\n";
    let source = format!(
        "import {{ api }} from './api.mjs';\n\nexport async function survey(code, token) {{\n{same}  const rows = await api(`/rows/${{shop.id}}`, token);\n  return rows.data.length;\n}}\n\nexport async function rename(code, token, title) {{\n{same}  shop.name = title;\n  return api(`/shops/${{shop.id}}`, token, shop);\n}}\n"
    );
    let project = Project::new("fix-name", &[("shops.mjs", &source), ("api.mjs", "export async function api(path, token, body) {\n  return (await fetch(path, { token, body })).json();\n}\n")]);
    let run = |apply, names: &[(String, String)]| {
        let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
        sci_app::fix(&app, None, false, apply, None, names).unwrap()
    };
    let asked = run(true, &[]);
    assert_eq!(asked["fixes"], json!([]), "{asked}");
    let question = &asked["questions"][0];
    let (id, names) = (question["id"].as_str().unwrap().to_owned(), question["names"].as_array().unwrap());
    assert!(names.iter().any(|n| n == "fetchShop") && names.iter().all(|n| n != "shop"), "{asked}");
    assert!(question["diff"].as_str().unwrap().contains(&format!("function {}(", question["name"].as_str().unwrap())), "{asked}");
    let taken = run(true, &[(id.clone(), "rename".into())]);
    assert!(taken["refused"][0]["why"].as_str().unwrap().contains("`rename` already means something there"), "{taken}");
    let wrong = run(true, &[(id.clone(), "shop of".into())]);
    assert!(wrong["refused"][0]["why"].as_str().unwrap().contains("cannot be the name"), "{wrong}");
    assert_eq!(run(true, &[("00000000".into(), "findShop".into())])["unknown"], json!(["00000000"]));
    let told = project.run(Tool::Duplicates, json!({"name": format!("{id}=findShop")}));
    assert!(told["families"][0]["correction"]["diff"].as_str().unwrap().contains("function findShop("), "{told}");
    let shown = |done: &Value| done["fixes"].as_array().unwrap().iter().map(|f| f["id"].clone()).collect::<Vec<_>>();
    let done = run(true, &[(id, "findShop".into())]);
    assert_eq!(done["named"], true, "the others were not looked at");
    assert!(shown(&run(true, &[])).is_empty(), "nothing is written that `sci fix` does not show");
    assert_eq!((done["fixes"].as_array().unwrap().len(), done["unknown"].as_array().unwrap().len()), (1, 0), "{done}");
    // Read by node where there is one, and said either way.
    assert!(done["fixes"][0]["built"].as_str().is_some_and(|b| b.contains("node")), "{done}");
    let after = fs::read_to_string(project.0.join("shops.mjs")).unwrap();
    assert_eq!((after.matches("findShop(").count(), after.matches("no shop").count()), (3, 1), "{after}");
}

/// A correction that another makes possible was not shown: it waits for the next call.
#[test]
fn what_is_written_is_what_was_shown() {
    let prices = longer(PRICES);
    let invoice = prices.replace("def total_price", "def _invoice_sum");
    let price = format!("{prices}\n{invoice}");
    let user = |file: &str, name: &str| format!("from shop.{file} import {name}\n\n\ndef show(lines):\n    first = {name}(lines, 2)\n    if first > 10:\n        first = 10\n    for line in lines:\n        print(line, first)\n    return first\n");
    let files = [("shop/__init__.py", String::new()), ("shop/price.py", price), ("shop/a.py", user("price", "total_price")), ("shop/b.py", user("price", "_invoice_sum"))];
    let project = Project::new("shown", &files.iter().map(|(p, t)| (*p, t.as_str())).collect::<Vec<_>>());
    let run = |apply| {
        let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
        let done = sci_app::fix(&app, None, true, apply, None, &[]).unwrap();
        done["fixes"].as_array().unwrap().iter().map(|f| f["places"].clone()).collect::<Vec<_>>()
    };
    let shown = run(false);
    let done = run(true);
    assert!(!done.is_empty() && done.iter().all(|f| shown.contains(f)), "{shown:?} {done:?}");
}

/// `--all` shows what is asked, and never writes a type that nobody gave.
#[test]
fn a_type_that_nobody_gave_is_never_written() {
    let part = "    let line = input.trim_end_matches('x').split(';').next_back();\n    note(1, line);\n    note(2, line);\n    note(3, line);\n    note(4, line);\n    note(5, line);\n    let total = weigh::all(line, 7);\n";
    let source = format!("use weigh::read;\n\npub fn one(n: usize) -> usize {{\n    let input = read(n, 1);\n{part}    total.first(n)\n}}\n\npub fn two(n: usize) -> usize {{\n    let input = read(n, 2);\n    note(9, n);\n{part}    total.last(n)\n}}\n");
    let project = Project::new("fix-types", &[("src/lib.rs", &source)]);
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let asked = sci_app::fix(&app, None, true, true, None, &[]).unwrap();
    assert_eq!((asked["fixes"].as_array().unwrap().len(), asked["questions"][0]["types"].as_array().unwrap().len()), (0, 2), "{asked}");
    assert_eq!(fs::read_to_string(project.0.join("src/lib.rs")).unwrap(), source);
}

#[cfg(unix)]
#[test]
fn what_the_command_of_the_user_refuses_is_taken_back() {
    let copy = PRICES.replace("total_price", "invoice_sum").replace("rows", "lines");
    let project = Project::new("fix-check", &[("shop/__init__.py", ""), ("shop/price.py", PRICES), ("shop/invoice.py", &copy)]);
    let run = |check: &str| {
        let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
        sci_app::fix(&app, None, true, true, Some(check), &[])
    };
    let read = || ["price", "invoice"].map(|f| fs::read_to_string(project.0.join(format!("shop/{f}.py"))).unwrap());
    let before = read();
    let both = "test $(grep -l 'total -= 10' shop/*.py | wc -l) = 2 || { echo 'one is gone' >&2; exit 1; }";
    let undone = run(both).unwrap();
    assert_eq!((undone["fixes"].as_array().unwrap().len(), read()), (0, before.clone()), "{undone}");
    assert_eq!(undone["undone"][0]["said"], "one is gone", "{undone}");
    assert!(run("false").unwrap_err().to_string().contains("before any correction"));
    assert_eq!(read(), before);
    let kept = run("true").unwrap();
    assert_eq!((kept["fixes"].as_array().unwrap().len(), kept["undone"].as_array().unwrap().len()), (1, 0), "{kept}");
    assert_ne!(read(), before);
}

#[cfg(feature = "all-languages")]
#[test]
fn a_php_draft_needs_no_mark() {
    let body = "function merge_ranges($ranges) {\n    $out = [];\n    foreach ($ranges as $r) {\n        if ($out && $r[0] <= $out[count($out) - 1][1]) {\n            $out[count($out) - 1][1] = max($r[1], $out[count($out) - 1][1]);\n        } else {\n            $out[] = $r;\n        }\n    }\n    return $out;\n}\n";
    let project = Project::new("php", &[("a.php", &format!("<?php\n{body}"))]);
    let found = project.run(Tool::Find, json!({"code": body.replace("merge_ranges", "joined"), "path": "b.php"}));
    assert!(found["found"][0]["why"].as_str().is_some_and(|w| w.starts_with("same results")), "{found}");
}

#[test]
fn a_language_that_failed_its_measure_is_not_written_without_a_check() {
    // The same text is of both; a measure may take one of them, or both, away.
    let Some(unsure) = sci_fix::UNSURE.iter().find(|u| u.name.starts_with('C') && u.name != "C#") else { return };
    let path = if unsure.name == "C" { "a.c" } else { "a.cc" };
    let sum = |n: &str| format!("static int {n}(const int *rows, int count) {{\n    int total = 0;\n    for (int i = 0; i < count; i++) {{\n        if (rows[i] > 3) {{\n            total += rows[i] * 2;\n        }}\n        total -= 1;\n    }}\n    return total;\n}}\n\n");
    let source = format!("{}{}int show(const int *rows) {{\n    return total_price(rows, 1) + invoice_sum(rows, 2);\n}}\n", sum("total_price"), sum("invoice_sum"));
    let project = Project::new("fix-unsure", &[(path, &source)]);
    let run = |check| {
        let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
        sci_app::fix(&app, None, true, true, check, &[]).unwrap()
    };
    let read = || fs::read_to_string(project.0.join(path)).unwrap();
    // A compiler is not a check: what is wrong may compile.
    assert!(run(Some("auto"))["fixes"].as_array().unwrap().is_empty());
    let held = run(None);
    assert_eq!((held["fixes"].as_array().unwrap().len(), read()), (0, source.clone()), "{held}");
    assert!(held["held"][0]["diff"].as_str().unwrap().contains(&format!("--- a/{path}")), "{held}");
    assert!(held["held_why"].as_str().unwrap().contains(&unsure.measured()), "{held}");
    let told = project.run(Tool::Duplicates, json!({"correct": true, "all": true}));
    assert!(told["families"][0]["correction"]["caution"].as_str().is_some_and(|c| c.starts_with("not built by sci")), "{told}");
    assert_eq!(run(Some("true"))["fixes"].as_array().unwrap().len(), 1);
    assert_ne!(read(), source);
}

#[test]
fn the_same_job_in_other_words_is_found() {
    let sizes = "def decimal(size, precision=1, separator=' '):\n    \"\"\"Convert a filesize in to a string (powers of 1000, SI prefixes).\"\"\"\n    suffixes = ('kB', 'MB', 'GB', 'TB', 'PB')\n    if size == 1:\n        return '1 byte'\n    if size < 1000:\n        return f'{size:,} bytes'\n    for i, suffix in enumerate(suffixes, 2):\n        unit = 1000 ** i\n        if size < unit:\n            break\n    return f'{1000 * size / unit:,.{precision}f}{separator}{suffix}'\n";
    let project = Project::new("other-words", &[("lib/sizes.py", sizes), ("lib/prices.py", PRICES)]);
    let draft = "def human_size(n):\n    \"\"\"Size in bytes as text for people, 1 kB is 1000 bytes.\"\"\"\n    units = ['bytes', 'kB', 'MB', 'GB', 'TB', 'PB']\n    i = 0\n    while n >= 1000 and i < len(units) - 1:\n        n /= 1000\n        i += 1\n    return f'{n:.1f} {units[i]}'\n";
    let found = project.run(Tool::Find, json!({"code": draft, "path": "app/show.py"}));
    assert_eq!(found["found"][0]["name"], "decimal", "{found}");
    assert!(!found["advice"].as_str().unwrap().starts_with("Nothing"), "{found}");
    let new = "def send_invoice(customer, amount, smtp):\n    msg = EmailMessage()\n    msg['To'] = customer.email\n    msg.set_content(f'You owe {amount}')\n    smtp.send_message(msg)\n";
    let found = project.run(Tool::Find, json!({"code": new, "path": "app/show.py"}));
    assert!(found["advice"].as_str().unwrap().starts_with("sci is not sure of any of these"), "{found}");
}

/// An answer is one only when it is sure: else the first words say so, and the rest is short.
#[test]
fn what_is_not_there_is_said_not_to_be() {
    let project = Project::new("absent", &[("lib/prices.py", PRICES), ("lib/place.py", "def bez_location(req, status):\n    if status == 3:\n        return req.headers['Location']\n    return None\n")]);
    let unsure = "sci is not sure of any of these.";
    for words in ["send an e-mail through SMTP with an attachment", "extract a zip archive to a folder", "play a sound file"] {
        let found = project.run(Tool::Find, json!({"words": words}));
        assert!(found["advice"].as_str().unwrap().starts_with(unsure) && found["sure"] == false && !found.to_string().contains("before writing"), "{words}: {found}");
        assert!(found["found"][0].get("source").is_none(), "{found}");
    }
    // No closest at all: only then is nothing here said to look like it.
    let absent = project.run(Tool::Find, json!({"words": "draw a QR code"}));
    assert_eq!(absent["advice"], "Nothing here looks like this.", "{absent}");
    let there = project.run(Tool::Find, json!({"words": "location of the request for a status"}));
    assert!(there["sure"] == true && there["advice"].as_str().unwrap().contains("bez_location"), "{there}");
    let cut = project.run(Tool::Find, json!({"code": "def ((((", "path": "x.py"}));
    assert!(cut["advice"].as_str().unwrap().starts_with(unsure) && cut["draft"].as_str().unwrap().starts_with("No function can be read in this draft. It cannot be read at line 1."), "{cut}");
}

/// A word in common is not an answer; what truly does it still is, and a
/// library at half or more is said before the closest of the project.
#[test]
fn a_shared_word_is_no_answer_but_the_job_done_is() {
    let absent = "sci is not sure of any of these.";
    let email = "def split(email):\n    parts = email.split('@')\n    return parts\n";
    let project = Project::new("shared-word", &[("emails.py", email)]);
    let found = project.run(Tool::Find, json!({"words": "split a list into chunks"}));
    let advice = found["advice"].as_str().unwrap();
    assert!(advice.starts_with(absent) && advice.contains("The closest, to open before you write it again: `split` in emails.py:1.") && found["sure"] == false, "{found}");
    assert!(!advice.contains("read it before writing"), "{found}");
    let chunks = "def split_into_chunks(items, size):\n    return [items[i:i + size] for i in range(0, len(items), size)]\n";
    let project = Project::new("true-chunks", &[("chunks.py", chunks), ("emails.py", email)]);
    let found = project.run(Tool::Find, json!({"words": "split a list into chunks"}));
    assert!(found["sure"] == true && found["advice"].as_str().unwrap().contains("split_into_chunks") && !found["advice"].as_str().unwrap().starts_with(absent), "{found}");
    let concat = "using System.Collections.Generic;\n\nnamespace Probe;\n\npublic static class Crypto\n{\n    public static byte[] Concat(IReadOnlyList<byte[]> chunks)\n    {\n        if (chunks == null || chunks.Count == 0) return null;\n        if (chunks.Count == 1) return chunks[0];\n        int total = 0;\n        foreach (var chunk in chunks) total += chunk?.Length ?? 0;\n        var result = new byte[total];\n        int offset = 0;\n        foreach (var chunk in chunks)\n        {\n            if (chunk == null || chunk.Length == 0) continue;\n            Buffer.BlockCopy(chunk, 0, result, offset, chunk.Length);\n            offset += chunk.Length;\n        }\n        return result;\n    }\n}\n";
    let project = Project::new("joining-chunks", &[("Crypto.cs", concat)]);
    let found = project.run(Tool::Find, json!({"words": "split a list into chunks"}));
    let advice = found["advice"].as_str().unwrap();
    let library = advice.find("System.Linq.Enumerable.Chunk").unwrap_or(usize::MAX);
    let closest = advice.find("`Concat`").unwrap_or(usize::MAX);
    assert!(advice.starts_with(absent) && library < closest && advice.contains("may do this"), "{found}");
}

/// None is sure: the closest are named together, and one whose body
/// only refuses an oversized input is named after the others.
#[test]
fn a_function_that_only_refuses_is_named_last() {
    let images = "def _pass_through(raw, media_type):\n    dims = (len(raw), len(raw))\n    w, h = dims\n    if w > 2000 or h > 2000:\n        raise ValueError('resize it to fit within 512 px and try again')\n    if len(raw) > 1000000:\n        raise ValueError('make it smaller and try again')\n    return (raw, media_type, dims, dims)\n\ndef _fit_dimensions(width, height):\n    max_w, max_h = 512, 512\n    if width > max_w:\n        height, width = round(height * max_w / width), max_w\n    if height > max_h:\n        width, height = round(width * max_h / height), max_h\n    return max(width, 1), max(height, 1)\n\ndef fit_image(raw, media_type):\n    return _pass_through(raw, media_type)\n";
    let project = Project::new("refusing-first", &[("images.py", images)]);
    let found = project.run(Tool::Find, json!({"words": "resize an image to a thumbnail preserving aspect ratio"}));
    let advice = found["advice"].as_str().unwrap();
    assert!(advice.starts_with("sci is not sure of any of these.") && advice.contains("The closest, to open before you write it again:") && found["sure"] == false, "{found}");
    let at = |name: &str| advice.find(name).unwrap_or(usize::MAX);
    assert!(at("fit_image") < at("_fit_dimensions") && at("_fit_dimensions") < at("_pass_through"), "{advice}");
    let slug = "def project_slug(path):\n    import re\n    slug = re.sub(r'[^a-zA-Z0-9]', '-', path)\n    if len(slug) <= 200:\n        return slug\n    return slug[:200] + '-hash'\n\ndef parse_plan_name(text):\n    import json, re\n    try:\n        name = json.loads(text).get('name')\n    except Exception:\n        return None\n    if not isinstance(name, str):\n        return None\n    name = re.sub(r'[^a-z0-9-]+', '-', name.strip().lower()).strip('-')\n    return name[:60] or None\n";
    let project = Project::new("slug-closest", &[("slug.py", slug)]);
    let found = project.run(Tool::Find, json!({"words": "convert a name to a slug lowercase letters digits hyphens truncated"}));
    let advice = found["advice"].as_str().unwrap();
    assert!(advice.contains("The closest, to open before you write it again:") && advice.contains("`project_slug` in slug.py:1") && advice.contains("`parse_plan_name` in slug.py:8") && found["sure"] == false, "{found}");
}

#[test]
fn slow_work_is_told_to_who_asks() {
    let text = "def report(users, orders):\n    out = []\n    for user in users:\n        out.append((user, orders.count(user)))\n    return out\n\n\ndef known(names, seen):\n    old = list(seen)\n    return [n for n in names if n in old]\n";
    let project = Project::new("slow", &[("shop.py", text)]);
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let silent = sci_app::slow(&app, None, false).unwrap();
    let asked = sci_app::slow(&app, None, true).unwrap();
    let n = asked["found"].as_array().unwrap().len();
    assert_eq!((&silent["found"], &silent["left"], &asked["left"]), (&json!([]), &json!(n), &json!(0)));
    // No tests with SQLite here: `--run` would count nothing.
    assert!(silent["about"].as_str().unwrap().ends_with("that may be slow, read in the source and not proven; give --all to see it") && silent["run"].is_null(), "{silent}");
    assert!(!asked["found"].as_array().unwrap().is_empty(), "{asked}");
    assert_eq!(asked["found"][0]["path"], "shop.py");
    // An accent of an older encoding hides neither the file nor its lines.
    fs::write(project.0.join("shop.py"), [b"# caf\xe9\n", text.as_bytes()].concat()).unwrap();
    let latin = sci_app::slow(&app, None, true).unwrap();
    assert_eq!(latin["found"].as_array().unwrap().len(), asked["found"].as_array().unwrap().len(), "{latin}");
}

#[test]
fn a_query_without_its_index_is_told_to_who_asks() {
    let schema = "CREATE TABLE events (id INTEGER PRIMARY KEY, account_id INTEGER, body TEXT, created_at TEXT);\n";
    let store = "def of_account(conn, account):\n    return conn.execute('SELECT body FROM events WHERE account_id = ?', (account,)).fetchall()\n";
    let web = "from flask import Flask\nfrom store import of_account\n\napp = Flask(__name__)\n\n\n@app.get('/events/<account>')\ndef events(account):\n    return of_account(connect(), account)\n";
    let project = Project::new("index", &[("schema.sql", schema), ("store.py", store), ("web.py", web)]);
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let told = sci_app::slow(&app, None, true).unwrap();
    let first = &told["found"][0];
    assert_eq!((&first["kind"], &first["path"], &first["line"]), (&json!("index"), &json!("store.py"), &json!(2)), "{told}");
    assert!(first["do"].as_str().unwrap().contains("events(account_id"), "{told}");
    // No size, no time, no rank: nothing was measured.
    assert!(first["gain"].is_null() && told["about"].as_str().unwrap().contains("not measured") && told["run"].is_null(), "{told}");
    let more = "import subprocess\nfrom flask import Flask\napp = Flask(__name__)\n@app.get('/state')\ndef state():\n    return subprocess.run(['uptime'])\n";
    let other = Project::new("guess", &[("web.py", more)]);
    let app2 = App::open(&other.0, Some(&other.0.join(".git/sci-test"))).unwrap();
    assert_eq!(sci_app::slow(&app2, None, true).unwrap()["found"][0]["kind"], "whole");
    // The same words on every run.
    assert_eq!(told, sci_app::slow(&app, None, true).unwrap());
}

#[test]
fn what_a_library_does_is_said_apart_from_what_the_project_has() {
    let project = Project::new(
        "library",
        &[
            ("a/prices.py", PRICES),
            ("pyproject.toml", "[project]\nname = \"x\"\ndependencies = [\"boltlib\"]\n"),
            (".venv/lib/python3.13/site-packages/boltlib-1.2.dist-info/RECORD", "boltlib.py,,\n"),
            (".venv/lib/python3.13/site-packages/boltlib.py", "def slugify(text):\n    '''Convert a title to a slug for its URL.'''\n    return '-'.join(text.lower().split())\n"),
        ],
    );
    let found = project.run(Tool::Find, json!({"words": "convert a title to a slug for its url"}));
    // Below twenty percent, a library is not shown, not even one of a package.
    assert!(found["libraries"].as_array().is_none_or(|l| l.iter().all(|f| f["chance"].as_f64().unwrap_or(0.0) >= 0.2)), "{found}");
    // A function recognised by its answers, whatever its words.
    let code = "def cut(xs, k):\n    out = []\n    for i in range(0, len(xs), k):\n        out.append(xs[i:i + k])\n    return out\n";
    let found = project.run(Tool::Find, json!({"code": code, "path": "a/new.py"}));
    let names: Vec<_> = found["libraries"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names[0], "itertools.batched", "{found}");
    let copy = project.run(Tool::Find, json!({"code": renamed(), "path": "new.py"}));
    assert_eq!(copy["found"][0]["name"], "total_price");
    assert!(copy["advice"].as_str().unwrap().contains("total_price"));
}

#[test]
fn before_the_first_commit_everything_is_new() {
    let project = Project(std::env::temp_dir().join(format!("sci-app-unborn-{}", std::process::id())));
    let _ = fs::remove_dir_all(&project.0);
    project.write("a.py", PRICES);
    project.write("b.py", &renamed());
    let app = || App::open(&project.0, Some(&project.0.join("kept"))).unwrap();
    let said = app().run(Tool::Check, json!({})).map_err(|e| format!("{e:?}")).unwrap_err();
    assert!(said.contains("not in a git repository"), "{said}");
    project.git(&["init", "-q"]);
    assert_eq!(project.run(Tool::Check, json!({}))["checked"]["functions"], 2);
    let said = app().run(Tool::Check, json!({"base": "nowhere"})).map_err(|e| format!("{e:?}")).unwrap_err();
    assert!(said.contains("does not know the commit `nowhere`"), "{said}");
}

#[test]
fn a_conversion_is_not_answered_by_its_opposite() {
    let there = "def int_to_bytes(num):\n    \"\"\"Convert an integer to bytes.\"\"\"\n    return num.to_bytes((num.bit_length() + 7) // 8, 'big')\n\n\n";
    let back = "def bytes_to_int(value):\n    return int.from_bytes(value, 'big')\n";
    let project = Project::new("ways", &[("codec.py", &format!("{there}{back}"))]);
    for (words, name) in [("convert bytes to integer", "bytes_to_int"), ("convert an integer to bytes", "int_to_bytes")] {
        let found = project.run(Tool::Find, json!({"words": words}));
        assert_eq!(found["found"][0]["name"], name, "{found}");
    }
}

#[test]
fn a_draft_of_several_functions_says_which_one_it_answered() {
    let there = "def int_to_bytes(num):\n    return num.to_bytes((num.bit_length() + 7) // 8, 'big')\n";
    let project = Project::new("several", &[("codec.py", there)]);
    let one = "def encode(number):\n    def size():\n        return (number.bit_length() + 7) // 8\n    return number.to_bytes(size(), 'big')\n";
    let alone = project.run(Tool::Find, json!({"code": one, "path": "new.py"}));
    assert!(alone["about"].is_null(), "{alone}");
    let two = project.run(Tool::Find, json!({"code": format!("{one}\n\ndef nothing():\n    pass\n"), "path": "new.py"}));
    let about = two["about"].as_str().unwrap();
    assert!(about.contains("2 functions") && about.contains("`encode`"), "{about}");
}

#[test]
fn what_waits_and_what_does_not_are_not_first_to_merge() {
    let body = |wait: &str, call: &str| format!("def {call}(client, url, retries):\n    seen = []\n    for attempt in range(retries):\n        response = {wait}client.get(url, timeout=attempt + 1)\n        seen.append(response.status)\n        if response.status < 500:\n            return response, seen\n    raise RuntimeError(f'{{url}}: {{seen}}')\n\n\n");
    let chance = |name: &str, a: &str, b: &str| {
        let project = Project::new(name, &[("one.py", a), ("two.py", b)]);
        let told = project.run(Tool::Duplicates, json!({"all": true}));
        told["families"][0]["chance"].as_f64().unwrap_or_else(|| panic!("{told}"))
    };
    let (plain, wait) = (body("", "fetch"), format!("async {}", body("await ", "afetch")));
    assert!(chance("waits-one", &plain, &wait) < 0.5);
    assert!(chance("waits-both", &wait, &wait.replace("afetch", "aload")) >= 0.45);
}

#[test]
fn a_sure_copy_is_told_beside_files_that_do_the_same_job() {
    // Three connectors of one shape, each with the same helper.
    let connector = |site: &str, list: &str, id: &str, title: &str| {
        format!(
            "export function header(fields: Record<string, string>): string {{
  const lines = ['---'];
  for (const key of Object.keys(fields)) {{
    const value = fields[key].replace(/\\n/g, ' ').trim();
    if (value.length === 0) continue;
    lines.push(`${{key}}: ${{value}}`);
  }}
  lines.push('---');
  return lines.join('\\n');
}}

export async function fetch{site}(token: string, since: string): Promise<any[]> {{
  const answer = await fetch(`https://api.{list}.example/{list}?since=${{since}}`, {{ headers: {{ Authorization: token }} }});
  if (!answer.ok) throw new Error(`{site} said ${{answer.status}}`);
  const body = await answer.json();
  return body.{list};
}}

export async function sync{site}(token: string, since: string, write: (name: string, text: string) => void) {{
  const rows = await fetch{site}(token, since);
  let written = 0;
  for (const row of rows) {{
    write(`{list}/${{row.{id}}}.md`, header({{ title: row.{title}, id: row.{id} }}) + '\\n' + row.text);
    written += 1;
  }}
  return written;
}}
"
        )
    };
    let files = [connector("Tickets", "issues", "key", "summary"), connector("Pages", "pages", "uuid", "name"), connector("Boards", "cards", "short", "label")];
    let project = Project::new("connectors", &[("src/tickets.ts", &files[0]), ("src/pages.ts", &files[1]), ("src/boards.ts", &files[2])]);
    for all in [false, true] {
        let out = project.run(Tool::Duplicates, json!({"all": all}));
        let families = out["families"].as_array().unwrap();
        let helper = families.iter().find(|f| f["places"].as_array().unwrap().iter().all(|p| p["name"] == "header"));
        assert_eq!(helper.expect("the copied helper")["count"], 3, "{out}");
        assert!(!all || families.iter().any(|f| f["kind"] == "module"), "the files are told too: {out}");
    }
}

/// Only what a commit brings: not what was there, moves, or is edited in place.
#[test]
fn a_commit_is_stopped_for_what_it_brings() {
    let (old, new) = (longer(PRICES), longer(&renamed()));
    let project = Project::new("guard", &[("a/prices.py", &old), ("greet.py", "def greet(name):\n    return 'hello ' + name\n")]);
    let guard = |base: &str| {
        let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
        sci_app::audit::guard::guard(&app, base, false, false).unwrap()
    };
    let stops = |base: &str| guard(base)["stop"].as_array().unwrap().len();
    let commit = || project.git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qam", "more"]);
    assert_eq!(stops("HEAD"), 0);
    project.write("b/invoice.py", &new);
    let told = guard("HEAD");
    let at: Vec<&str> = told["stop"][0]["at"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!((told["stop"].as_array().unwrap().len(), at), (1, vec!["b/invoice.py:1-14 invoice_sum", "a/prices.py:1-14 total_price"]), "{told}");
    // Another file is what is committed now.
    project.write("greet.py", "def greet(name):\n    return 'good day ' + name\n");
    project.git(&["add", "greet.py"]);
    assert_eq!(stops("HEAD"), 0);
    project.git(&["add", "-A"]);
    assert_eq!(stops("HEAD"), 1);
    // In the tests it is what the test needs.
    project.git(&["mv", "b/invoice.py", "b/test_invoice.py"]);
    assert_eq!(stops("HEAD"), 0);
    project.git(&["mv", "b/test_invoice.py", "b/invoice.py"]);
    commit();
    assert_eq!((stops("HEAD"), stops("HEAD~1")), (0, 1));
    // It only moves, then both are edited.
    fs::create_dir_all(project.0.join("c")).unwrap();
    project.git(&["mv", "b/invoice.py", "c/bill.py"]);
    assert_eq!(stops("HEAD"), 0);
    commit();
    project.write("c/joined.py", &format!("import settings\n\n\n{new}\n\ndef other(a):\n    return a\n"));
    fs::remove_file(project.0.join("c/bill.py")).unwrap();
    assert_eq!(stops("HEAD"), 0);
    project.write("a/prices.py", &old.replace("100", "200"));
    assert_eq!(stops("HEAD"), 0);
}

/// A name taken away, with no line written, stops the commit all the same.
#[test]
fn guard_tells_a_name_taken_away_with_no_line_written() {
    let calc = "def double(x):\n    return x * 2\n\n\ndef triple(x):\n    return x * 3\n";
    let project = Project::new("guard-lost", &[("calc.py", calc), ("app.py", "from calc import double, triple\n\nresult = double(21) + triple(3)\n")]);
    let guard = || {
        let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
        sci_app::audit::guard::guard(&app, "HEAD", false, false).unwrap()
    };
    // Only lines taken away: nothing is written.
    project.write("calc.py", "def triple(x):\n    return x * 3\n");
    let told = guard();
    assert_eq!(told["names"], json!([{"path": "app.py", "line": 1, "name": "double", "was": "declared in calc.py:1", "declared_file": "calc.py", "declared_line": 1}]), "{told}");
    assert_eq!(told["checked"]["files"], json!(1), "{told}");
    // The declaration back: nothing is lost.
    project.write("calc.py", calc);
    assert!(guard()["names"].is_null());
    // The whole file gone.
    fs::remove_file(project.0.join("calc.py")).unwrap();
    let told = guard();
    let names: Vec<&str> = told["names"].as_array().unwrap().iter().map(|n| n["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["double", "triple"], "{told}");
}

/// The strict level speaks when the new function can become a call of the old one.
#[cfg(feature = "all-languages")]
#[test]
fn a_strict_guard_needs_a_call_that_can_be_written() {
    let (old, new) = (longer(PRICES), longer(&renamed()));
    let project = Project::new("guard-strict", &[("a/prices.py", &old), ("greet.py", "def greet(name):\n    return 'hello ' + name\n")]);
    let stops = |path: &str, strict: bool| {
        project.write(path, &new);
        let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
        let told = sci_app::audit::guard::guard(&app, "HEAD", false, strict).unwrap();
        fs::remove_file(project.0.join(path)).unwrap();
        told["stop"].as_array().unwrap().len()
    };
    assert_eq!((stops("a/invoice.py", false), stops("a/invoice.py", true)), (1, 1));
    // A file packed for a browser is made from others: `x = 1;` a thousand times on one line.
    let price = "export function price(cents, unit) {\n  const sign = cents < 0 ? '-' : '';\n  const abs = Math.abs(cents);\n  const whole = Math.floor(abs / 100);\n  if (!Number.isFinite(cents) || unit.length > 4) {\n    throw new RangeError('not a price');\n  }\n  const rest = String(abs % 100).padStart(2, '0');\n  return `${sign}${whole}.${rest} ${unit}`;\n}\n";
    let page = Project::new("guard-packed", &[("src/money.js", price)]);
    let told = |more: &str| {
        page.write("docs/app.js", &format!("{}{more}", price.replace("price", "amount")));
        let app = App::open(&page.0, Some(&page.0.join(".git/sci-test"))).unwrap();
        sci_app::audit::guard::guard(&app, "HEAD", false, false).unwrap()["stop"].as_array().unwrap().len()
    };
    assert_eq!((told(""), told(&"x = 1;".repeat(1000))), (1, 0));
    // Nothing says that one of these folders can import from the other.
    assert_eq!((stops("b/invoice.py", false), stops("b/invoice.py", true)), (1, 0));
    // A static method is called by its class name, where a free function is.
    let swift = Project::new("guard-swift-static", &[("Sources/Lib/Client.swift", "import Foundation\n\npublic final class Client {\n    public static func extract(_ text: String) -> String {\n        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)\n        guard trimmed.hasPrefix(\"```\") else { return trimmed }\n        var lines = trimmed.split(separator: \"\\n\", omittingEmptySubsequences: false)\n        lines.removeFirst()\n        if lines.last?.trimmingCharacters(in: .whitespaces) == \"```\" {\n            lines.removeLast()\n        }\n        return lines.joined(separator: \"\\n\")\n    }\n}\n"), ("greet.py", "def greet(name):\n    return 'hello ' + name\n")]);
    let swift_new = "import Foundation\n\nfunc strip(_ input: String) -> String {\n    let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)\n    guard trimmed.hasPrefix(\"```\") else { return trimmed }\n    var lines = trimmed.split(separator: \"\\n\", omittingEmptySubsequences: false)\n    lines.removeFirst()\n    if lines.last?.trimmingCharacters(in: .whitespaces) == \"```\" {\n        lines.removeLast()\n    }\n    return lines.joined(separator: \"\\n\")\n}\n";
    let swift_stops = |strict: bool| {
        swift.write("Sources/Lib/Dup.swift", swift_new);
        let app = App::open(&swift.0, Some(&swift.0.join(".git/sci-test"))).unwrap();
        let told = sci_app::audit::guard::guard(&app, "HEAD", false, strict).unwrap();
        fs::remove_file(swift.0.join("Sources/Lib/Dup.swift")).unwrap();
        told["stop"].as_array().unwrap().len()
    };
    assert_eq!(swift_stops(false), 1);
    // Without `static` there is no call by the class name.
    let plain = swift.0.join("Sources/Lib/Client.swift");
    let was = fs::read_to_string(&plain).unwrap();
    fs::write(&plain, was.replace("public static func extract", "public func extract")).unwrap();
    assert_eq!(swift_stops(true), 0);
    fs::write(&plain, &was).unwrap();
    let python = Project::new("guard-py-static", &[("a/tools.py", "class Tool:\n    @staticmethod\n    def via(rows):\n        total = 0\n        count = 0\n        for row in rows:\n            if row.price < 0:\n                raise ValueError('negative price')\n            total += row.price * row.count\n            count += row.count\n        if count == 0:\n            return 0\n        if total < 0:\n            raise ValueError('negative')\n        return total\n"), ("greet.py", "def greet(name):\n    return 'hello ' + name\n")]);
    let py_new = "def via2(rows):\n    total = 0\n    count = 0\n    for row in rows:\n        if row.price < 0:\n            raise ValueError('negative price')\n        total += row.price * row.count\n        count += row.count\n    if count == 0:\n        return 0\n    if total < 0:\n        raise ValueError('negative')\n    return total\n";
    let py_stops = |strict: bool| {
        python.write("a/other.py", py_new);
        let app = App::open(&python.0, Some(&python.0.join(".git/sci-test"))).unwrap();
        let told = sci_app::audit::guard::guard(&app, "HEAD", false, strict).unwrap();
        fs::remove_file(python.0.join("a/other.py")).unwrap();
        told["stop"].as_array().unwrap().len()
    };
    assert_eq!((py_stops(false), py_stops(true)), (1, 1));
}

/// Lines repeated inside longer functions, which `check` does not tell.
#[test]
fn a_commit_is_stopped_for_lines_it_repeats() {
    let part = "    known = {}\n    for row in table.rows(name):\n        key = row.city.strip().lower()\n        if key in known:\n            known[key].append(row.price * row.count)\n        else:\n            known[key] = [row.price * row.count]\n    best = sorted(known, key=lambda k: sum(known[k]) / len(known[k]))\n    for city in best[:10]:\n        out.append((city, max(known[city]), min(known[city])))\n";
    let one = format!("def report(table, name, out):\n    print('report', name)\n    if not name:\n        raise ValueError(name)\n{part}    out.flush()\n    return len(out)\n");
    let two = format!("def export(table, name, path):\n    out = Sheet(path, mode='w')\n    out.title(name.upper())\n    out.columns('city', 'max', 'min')\n{part}    with open(path + '.done', 'w') as mark:\n        mark.write(str(out.size))\n");
    let project = Project::new("guard-part", &[("a.py", &one), ("b.py", "def greet(name):\n    return 'hello ' + name\n")]);
    project.write("b.py", &two);
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let told = sci_app::audit::guard::guard(&app, "HEAD", true, false).unwrap();
    assert_eq!(told["stop"].as_array().unwrap().len(), 1, "{told}");
}

/// Two short functions inside a third one are not copies because it is equal to itself.
#[cfg(feature = "all-languages")]
#[test]
fn two_functions_of_one_object_are_not_a_copy() {
    let files = "import { mkdirSync, rmSync, writeFileSync } from 'node:fs';\n\nexport function disk(log: (s: string) => void) {\n  return {\n    write: (p: string, text: string) => {\n      writeFileSync(p, text, { encoding: 'utf8' });\n    },\n    mkdirp: (p: string) => {\n      mkdirSync(p, { recursive: true });\n    },\n    rmrf: (p: string) => {\n      rmSync(p, { recursive: true, force: true });\n    },\n    say: (s: string) => {\n      log(`${s} at ${Date.now()}`);\n    },\n  };\n}\n";
    let project = Project::new("one-object", &[("a.ts", "export const one = 1;\n")]);
    project.write("src/disk.ts", files);
    let checked = project.run(Tool::Check, json!({}));
    assert_eq!(checked["alerts"], json!([]), "{checked}");
}

/// What half of its readers found useful is only told to who asks for more than the list,
/// and a copy of a few statements not even then.
#[test]
fn a_copy_of_few_lines_is_in_the_wide_list_alone() {
    let told = |name: &str, copy: &str| {
        // Two files that hold the same and no more would be twins.
        let one = format!("{copy}\n\ndef names(rows):\n    return sorted({{row['name'] for row in rows}})\n");
        let other = format!("{copy}\n\ndef load(path):\n    with open(path) as file:\n        return file.read().split(';')\n");
        let project = Project::new(name, &[("a/prices.py", &one), ("a/invoice.py", &other)]);
        let list = |asked| project.run(Tool::Audit, asked)["problems"].as_array().unwrap().clone();
        [list(json!({})), list(json!({"wide": true})), list(json!({"all": true}))]
    };
    let work = PRICES.replace("    total = 0\n", "    total = 0\n    if rate < 0:\n        rate = 0\n");
    let [now, wide, all] = told("wide", &work);
    assert!(now.is_empty() && wide.len() == 1, "{now:?} {wide:?} of {all:?}");
    assert!(wide[0]["held"] == "few lines" && wide[0]["chance"].is_null(), "{wide:?}");
    let few = PRICES.replace("    if total > 100:\n        total -= 10\n", "");
    let [now, wide, all] = told("few", &few);
    assert!(now.is_empty() && wide.is_empty(), "{now:?} {wide:?}");
    assert!(all.iter().any(|p| p["held"] == "short"), "{all:?}");
}

/// One fact, not a list of functions, and never "nothing" while something large is unsure.
#[cfg(feature = "all-languages")]
#[test]
fn a_file_cut_in_parts_is_one_problem() {
    let ops = ["+", "-", "*", "/", "%", "&", "|", "^"];
    let step = |i: usize| format!("function step{i}(rows, limit) {{\n  const out = [];\n  let last = {i};\n  for (const row of rows) {{\n    if (row.kind === 'k{i}' && row.size > limit) {{\n      last = last {} row.size;\n      out.push({{ id: row.id, last, tag: 't{i}' }});\n    }}\n  }}\n  out.sort((a, b) => a.last - b.last);\n  return out.slice(0, limit + {i});\n}}\n", ops[i % 8]);
    let part = |from: usize| (from..from + 6).map(step).collect::<Vec<_>>().join("\n");
    let parts: Vec<String> = (0..4).map(|p| part(p * 6)).collect();
    let all = format!("(function () {{\n{}}})();\n", parts.join("\n"));
    let project = Project::new("cut", &[("all.js", &all), ("parts/p0.js", &parts[0]), ("parts/p1.js", &parts[1]), ("parts/p2.js", &parts[2]), ("parts/p3.js", &parts[3])]);
    let (told, stated) = (project.run(Tool::Audit, json!({"all": true})), project.run(Tool::Audit, json!({})));
    // Nothing calls these functions either: that is another problem.
    let of = |kind: &str| told["problems"].as_array().unwrap().iter().filter(|p| p["kind"] == kind).collect::<Vec<_>>();
    let first = of("twin")[0];
    assert_eq!(first["held"], "twin files", "{told}");
    assert_eq!(first["at"].as_array().map(Vec::len), Some(5), "{told}");
    assert!(first["why"].as_str().unwrap().starts_with("`all.js` exists again, cut in 4 files"), "{told}");
    // Readers did not find it worth a line, and nothing of it is stated in its place.
    assert!(stated["problems"].as_array().unwrap().iter().all(|p| p["kind"] == "unused"), "{stated}");
}

/// Of three copies, the widest difference is the one told, and what stays apart is not counted as won.
#[test]
fn the_widest_difference_of_a_family_is_told() {
    let copy = |name: &str, act: &str| format!("def {name}(shelf, edit, plain):\n    log(edit)\n    if not edit.ok:\n        return fail(text(edit.error), plain)\n    kept = shelf.load(edit.name)\n    if not kept.ok:\n        return fail(text(kept.error), plain)\n{act}    shelf.count += 1\n    show(kept.value, plain)\n    return 0\n");
    let acts = [("jars", "    shelf.grant()\n"), ("tins", "    if plain:\n        shelf.allow(1)\n"), ("sacks", "    shelf.enrol(edit)\n    for one in edit.rest:\n        tell(one)\n    alert = shelf.alert\n    alert.send(edit.name)\n")];
    let project = Project::new("widest", &[("a.py", &acts.map(|(n, a)| copy(n, a)).join("\n\n"))]);
    let told = project.run(Tool::Duplicates, json!({"all": true}));
    let family = told["families"].as_array().unwrap().iter().find(|f| f["places"].as_array().unwrap().len() == 3).unwrap_or_else(|| panic!("{told}"));
    let (why, third) = (family["why"].as_str().unwrap(), family["places"][2]["name"].as_str().unwrap());
    let two = ["jars", "tins"].contains(&third);
    // Or of all of them together, each line with the name of its function.
    assert!(two || why.starts_with("sacks (a.py:") && why.contains(". the first two: ") || why.starts_with("6 statements differ") && why.contains(" of sacks alone"), "{why}");
}

/// The same text that reads other constants of its own file is not told as identical.
#[test]
fn copies_that_read_other_values_are_not_identical() {
    let clean = |skip: &str, least: u32| format!("SKIP = {skip}\nLEAST = {least}\n\n\ndef clean(rows):\n    out = []\n    for row in rows:\n        name = row['name'].strip()\n        if name in SKIP:\n            continue\n        size = row.get('size', LEAST)\n        if size < LEAST:\n            size = LEAST\n        out.append({{'name': name, 'size': size}})\n    return out\n");
    let project = Project::new("values", &[("a.py", &clean("{'tmp'}", 0)), ("b.py", &clean("{'log', 'bak'}", 10))]);
    let told = project.run(Tool::Duplicates, json!({"all": true}));
    let family = &told["families"][0];
    assert!(family["kind"] != "exact" || family["not_all"] == true, "{told}");
    assert!(!told.to_string().contains('⟨'), "{told}");
}

/// Two texts alike that call two functions of one name do not do the same.
#[test]
fn a_helper_of_the_same_name_is_not_the_same_helper() {
    let look = "def look_up(name):\n    if not name:\n        raise ValueError('a name')\n    key = name.strip().lower()\n    if key in seen:\n        return seen[key]\n    if len(key) > 40:\n        key = key[:40]\n    found = _ask(key)\n    print('asked for', key)\n    return round(found, 2)\n";
    let file = |ask: &str| format!("from shop import db\n\n\ndef _ask(n):\n    return {ask}\n\n\n{look}");
    let project = |name: &str, other: &str| Project::new(name, &[("shop/stock.py", &file("db.count_items(n)")), ("shop/price.py", &file(other))]);
    let two = project("helpers", "db.last_price(n)");
    let told = two.run(Tool::Duplicates, json!({"all": true}));
    let family = &told["families"][0];
    assert!(family["why"].as_str().unwrap().contains("_ask of shop/price.py / _ask of shop/stock.py"), "{told}");
    assert_eq!(family["not_all"], true, "{told}");
    let listed = two.run(Tool::Duplicates, json!({"list": true})).to_string();
    assert!(listed.contains("nearly same | ") && listed.contains("differs: _ask of"), "{listed}");
    let audit = two.run(Tool::Audit, json!({"wide": true})).to_string();
    assert!(!audit.contains("same code") && !audit.contains("keep one and call it"), "{audit}");
    // The same helper on both sides: one function.
    let told = project("helper", "db.count_items(n)").run(Tool::Duplicates, json!({"all": true}));
    assert!(told["families"].as_array().unwrap().iter().all(|f| f["not_all"] != true), "{told}");
    // Before it is committed too.
    let one = Project::new("helper-new", &[("shop/stock.py", &file("db.count_items(n)"))]);
    one.write("shop/price.py", &file("db.last_price(n)"));
    let checked = one.run(Tool::Check, json!({}));
    assert!(checked["alerts"].as_array().unwrap().iter().all(|a| a["repeats"]["why"].as_str().is_some_and(|w| w.contains("_ask of"))), "{checked}");
}

/// `check` and `guard` give one verdict on the same code, and none says to call what cannot be called.
#[test]
fn check_and_guard_agree_on_an_exact_copy() {
    let sum = |name: &str| format!("static int {name}(const int *v, int n) {{\n    int s = 0;\n    for (int i = 0; i < n; i++) {{\n        s += v[i];\n    }}\n    if (s > 100) {{\n        s = 100;\n    }}\n    return s;\n}}\n");
    let few = |name: &str| format!("int {name}(int a) {{\n    int b = a * 2;\n    return b + 1;\n}}\n");
    let project = Project::new("verdict", &[("a.c", &format!("{}\nint use_a(const int *v) {{ return clamp_sum(v, 3); }}\n", sum("clamp_sum"))), ("few.c", &few("one"))]);
    let both = |project: &Project| {
        let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
        (project.run(Tool::Check, json!({}))["alerts"].clone(), sci_app::audit::guard::guard(&app, "HEAD", false, false).unwrap()["stop"].clone())
    };
    project.write("b.c", &sum("total_max"));
    let (alerts, stop) = both(&project);
    assert_eq!((alerts.as_array().unwrap().len(), stop.as_array().unwrap().len()), (1, 1), "{alerts} {stop}");
    assert!([&alerts, &stop].iter().all(|a| a.to_string().contains("clamp_sum is static in a.c")), "{alerts} {stop}");
    fs::remove_file(project.0.join("b.c")).unwrap();
    project.write("c.c", &few("two"));
    let (alerts, stop) = both(&project);
    assert_eq!((alerts.as_array().unwrap().len(), stop.as_array().unwrap().len()), (0, 0), "{alerts} {stop}");
}

/// Three copies, the third of which says more when it fails: that is the finding.
#[test]
fn what_sets_the_third_copy_apart_is_told() {
    let copy = |name: &str, said: &str| format!("def {name}(shelf, edit, plain):\n    log(edit)\n    if not edit.ok:\n        return fail(text(edit.error), plain)\n    kept = shelf.load(edit.name)\n    if not kept.ok:\n        return fail({said}text(kept.error), plain)\n    shelf.count += 1\n    show(kept.value, plain)\n    return 0\n");
    let all = [("jars", ""), ("tins", ""), ("sacks", "\"stored, but not read back: \" + ")].map(|(n, s)| copy(n, s)).join("\n\n");
    let project = Project::new("third", &[("a.py", &all)]);
    let told = project.run(Tool::Duplicates, json!({"all": true}));
    let family = told["families"].as_array().unwrap().iter().find(|f| f["places"].as_array().unwrap().len() == 3).unwrap_or_else(|| panic!("{told}"));
    let why = family["why"].as_str().unwrap();
    assert!(why.starts_with("sacks (a.py:25) and the first: they differ by nothing / \"stored, but not read back: \"; 1 statement differs (line 7 / line 31)"), "{why}");
    let audit = project.run(Tool::Audit, json!({"all": true})).to_string();
    // Or the two that are the same come first, and the third is named beside them.
    assert!(audit.contains("1 statement differs (line 7 / line 31)") || audit.contains("a.py:25-34 sacks"), "{audit}");
}

/// What a block given to a call holds is not the same because the call is.
#[test]
fn blocks_given_to_a_call_are_read() {
    // The head is the same in both, the end of the block is not.
    let kotlin = |name: &str, end: &str| format!("fun {name}(ui: Ui, label: String) {{\n    Box(\n        align = Center,\n        modifier = Modifier.size(56).semantics {{\n            description = label\n            onClick(label) {{ ui.tap(); true }}\n        }},\n    ) {{\n        when (ui.mode) {{\n            1 -> ui.down(ui.x, ui.y)\n            2 -> ui.move(ui.x, ui.y)\n            else -> ui.up(ui.x)\n        }}\n{end}    }}\n}}\n");
    let swift = |name: &str, end: &str| format!("func {name}(ui: Ui, label: String) {{\n    box(size: 56, tap: {{ ui.tap(label) }}) {{ area in\n        area.name = label\n        if ui.mode == 1 {{\n            area.down(ui.x, ui.y)\n        }} else {{\n            area.up(ui.x)\n        }}\n        area.count += 1\n        area.shift(ui.x)\n{end}    }}\n}}\n");
    let ruby = |name: &str, end: &str| format!("def {name}(ui, label)\n  box(size: 56, tap: -> {{ ui.tap(label) }}) do |area|\n    area.name = label\n    if ui.mode == 1\n      area.down(ui.x, ui.y)\n    else\n      area.up(ui.x)\n    end\n    area.count += 1\n    area.shift(ui.x)\n{end}  end\nend\n");
    let one_end: String = (0..12).map(|n| format!("        area.paint{n}(ui.color, ui.icon{n})\n")).collect();
    let other_end: String = (0..12).map(|n| format!("        ui.angle{n} = turn(ui.size)\n")).collect();
    // Where the common part ends.
    for (kind, copy, last) in [("kt", &kotlin as &dyn Fn(&str, &str) -> String, 13), ("swift", &swift, 11), ("rb", &ruby, 10)] {
        let (one, two) = (copy("bubble", &one_end), copy("listening", &other_end));
        let project = Project::new(&format!("blocks-{kind}"), &[(&format!("a.{kind}"), &one), (&format!("b.{kind}"), &two)]);
        let told = project.run(Tool::Duplicates, json!({"all": true}));
        let family = &told["families"][0];
        let why = family["why"].as_str().unwrap_or_else(|| panic!("{kind} {told}"));
        for copy in family["places"].as_array().unwrap() {
            assert!(copy["lines"][1].as_u64().unwrap() <= last, "{kind} {copy} {why}");
        }
        // Told when the call itself is in both.
        let calls = family["places"][0]["lines"][0].as_u64().unwrap() <= 2;
        assert!(!calls || why.contains("not counted"), "{kind} {why}");
    }
}

/// While another process reads the project for the first time, a search answers from what is kept
/// already and says so; it does not read the same files again.
#[test]
fn a_search_does_not_wait_for_the_first_reading() {
    let project = Project::new("first", &[("a/prices.py", PRICES), ("b.py", "import a\n")]);
    let open = || App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap().patient(std::time::Duration::from_secs(20));
    let (reader, asked) = (open(), open());
    let turn = reader.engine().turn(None);
    assert!(matches!(turn, sci_engine::Turn::Ours(_)));
    let start = std::time::Instant::now();
    let ask = || asked.run(Tool::Find, json!({"words": "total price of paid rows"})).map_err(|_| "failed").unwrap();
    let found = ask();
    assert!(start.elapsed().as_secs() < 5);
    assert_eq!((&found["found"], &found["searched"]["not_read_yet"]), (&json!([]), &json!(2)), "{found}");
    let state = reader.engine().refresh(|_, _| {}).unwrap();
    reader.engine().functions(&state);
    drop(turn);
    let found = ask();
    assert_eq!((&found["found"][0]["name"], &found["searched"]["not_read_yet"]), (&json!("total_price"), &Value::Null), "{found}");
}

#[test]
fn a_check_asked_twice_answers_for_the_files_as_they_are() {
    let project = Project::new("twice", &[("a/prices.py", &longer(PRICES)), ("greet.py", "def greet(name):\n    return 'hello ' + name\n")]);
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let ask = || app.run(Tool::Check, json!({})).map_err(|_| "failed").unwrap();
    project.write("a/invoice.py", &longer(&renamed()));
    let first = ask();
    assert_eq!((first["alerts"].as_array().unwrap().len(), &first), (1, &ask()));
    project.write("a/notes.txt", "nothing to read");
    assert_eq!(ask()["checked"], first["checked"]);
    project.write("a/invoice.py", "def hello():\n    return 1\n");
    assert_eq!(ask()["alerts"], json!([]));
    // The same files, and another commit to compare them with.
    project.git(&["add", "."]);
    project.git(&["-c", "user.name=a", "-c", "user.email=a@b", "commit", "-qm", "more"]);
    assert_eq!(ask()["checked"]["functions"], 0);
}

/// Too short to be told as a copy, and the one a reviewer would name.
#[test]
fn the_list_of_a_change_names_the_helper_that_was_there() {
    let there = "export function sortedPairKey(low: number, high: number) {\n    return (low + high) * (low + high + 1) / 2 + Math.max(low, high);\n}\n";
    let other = "export function area(w: number, h: number) {\n    return w * h;\n}\n\nexport function title(name: string) {\n    return name.trim().toUpperCase();\n}\n";
    let project = Project::new("closest", &[("src/hash.ts", there), ("src/shape.ts", other)]);
    project.write("src/bonds.ts", "export function pairKey(a: number, b: number) {\n    if (a < b) return (a + b) * (a + b + 1) / 2 + b;\n    else return (a + b) * (a + b + 1) / 2 + a;\n}\n");
    let found = project.run(Tool::Check, json!({"list": true}));
    let lines: Vec<&str> = found["list"].as_array().unwrap().iter().flat_map(|g| g["lines"].as_array().unwrap()).filter_map(Value::as_str).collect();
    assert!(lines.iter().any(|l| l.contains("src/bonds.ts:1-4 pairKey ; ./hash.ts:1-3 sortedPairKey")), "{found}");
}

/// Three lines inside a longer function, that a small one of the project does already.
#[test]
fn a_few_lines_are_told_with_the_function_that_does_them() {
    let there = "import re\n\n\ndef slugify(title):\n    lowered = title.strip().lower()\n    dashed = re.sub(r'[^a-z0-9]+', '-', lowered)\n    return dashed.strip('-')\n";
    let other = "from b.text import slugify\n\n\ndef label(tag):\n    return '#' + slugify(tag.name)\n\n\ndef area(w, h):\n    return w * h\n";
    let project = Project::new("few-lines", &[("b/text.py", there), ("b/tags.py", other)]);
    let new = "import re\n\n\ndef publish(post, store, clock):\n    if post.draft:\n        raise ValueError(post.id)\n    lowered = post.title.strip().lower()\n    dashed = re.sub(r'[^a-z0-9]+', '-', lowered)\n    slug = dashed.strip('-')\n    post.published = clock.now()\n    store.save(slug, post)\n    return post\n";
    let found = project.run(Tool::Find, json!({"code": new, "path": "b/posts.py"}));
    let first = &found["does"][0];
    assert_eq!((&first["path"], &first["name"], &first["of"]), (&json!("b/text.py"), &json!("slugify"), &json!([7, 9])), "{found}");
    project.write("b/posts.py", new);
    let found = project.run(Tool::Check, json!({"list": true})).to_string();
    // Said by whichever part of the list sees it first.
    assert!(found.contains("./text.py:4-7 slugify"), "{found}");
}

/// With `_` where the function puts `-`, a call would give something else.
#[test]
fn a_function_with_another_constant_does_not_do_the_lines() {
    let there = "export function slugify(title) {\n  const lowered = title.trim().toLowerCase();\n  return lowered.replace(/[^a-z0-9]+/g, '-');\n}\n";
    let other = "import { slugify } from './text.js';\n\nexport function label(tag) {\n  return '#' + slugify(tag.name);\n}\n\nexport function area(w, h) {\n  return w * h;\n}\n";
    let project = Project::new("few-lines-apart", &[("text.js", there), ("tags.js", other)]);
    let new = "export function publish(post, store, clock) {\n  if (post.draft) {\n    throw new Error(post.id);\n  }\n  const lowered = post.title.trim().toLowerCase();\n  const key = lowered.replace(/[^a-z0-9]+/g, '-');\n  post.published = clock.now();\n  store.save(key, post);\n  return post;\n}\n";
    let found = project.run(Tool::Find, json!({"code": new, "path": "posts.js"}));
    assert_eq!(found["does"][0]["name"], "slugify", "{found}");
    let found = project.run(Tool::Find, json!({"code": new.replace("'-'", "'_'"), "path": "posts.js"}));
    assert_eq!(found["does"], json!([]), "{found}");
}

/// What was there before is not its business, even in a file of the change.
#[test]
fn the_list_of_a_change_holds_what_its_lines_say_twice() {
    let old = "\n\ndef slug(title):\n    kept = [c for c in title.lower() if c.isalnum() or c == ' ']\n    words = ''.join(kept).split()\n    if not words:\n        return 'untitled'\n    return '-'.join(words)[:80]\n";
    let day = "def day(d):\n    return write(d, 'MMM d, yyyy')\n";
    let project = Project::new("of-change", &[("a/prices.py", PRICES), ("a/names.py", old), ("b/titles.py", old), ("c/day.py", day)]);
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let ask = || app.run(Tool::Check, json!({"list": true})).map_err(|_| "failed").unwrap();
    let nothing = ask();
    assert_eq!((&nothing["list"], &nothing["total"], &nothing["how"]), (&json!([]), &json!(0), &Value::Null));
    // One file git follows, one it does not follow yet.
    project.write("b/titles.py", &format!("{old}\n\n{}", renamed()));
    project.write("c/week.py", "def week(d):\n    return show('MMM d, yyyy', d)\n");
    let found = ask();
    assert_eq!(found["total"], 2, "{found}");
    let line = |n: usize| (found["list"][n]["path"].as_str().unwrap(), found["list"][n]["lines"][0].as_str().unwrap());
    // The first place is the one just written.
    assert_eq!(line(0).0, "b/titles.py", "{found}");
    assert!(line(0).1.contains("| b/titles.py:11-19 invoice_sum ; a/prices.py:1-9 total_price"), "{found}");
    assert_eq!(line(1).0, "c/week.py");
    assert!(line(1).1.contains("| c/week.py:") && line(1).1.contains(" ; ./day.py:"), "{found}");
    assert!(found["how"].as_str().unwrap().len() < 2_000);
    // The short answer is as it was.
    let check = app.run(Tool::Check, json!({})).map_err(|_| "failed").unwrap();
    assert_eq!((&check["list"], &check["checked"]["files"]), (&Value::Null, &json!(2)));
}

#[test]
fn a_file_that_no_longer_parses_is_told_by_check_and_guard() {
    let page = "import Radar from './radar';\n\nexport const page = Radar();\n";
    let project = Project::new("broken", &[("web/page.js", page), ("web/old.js", "import Radarfrom './radar';\n")]);
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let both = || {
        let check = app.run(Tool::Check, json!({})).map_err(|_| "failed").unwrap();
        [check["broken"].clone(), sci_app::audit::guard::guard(&app, "HEAD", false, false).unwrap()["broken"].clone()]
    };
    assert_eq!(both(), [Value::Null, Value::Null]);
    project.write("web/page.js", &page.replace("Radar from", "Radarfrom"));
    // Broken before, or new: nothing tells who is behind, the file or the grammar.
    project.write("web/old.js", "import Radarfrom './radar';\nimport b from './b';\n");
    project.write("web/new.js", "import Radarfrom './radar';\n");
    for told in both() {
        assert_eq!((told.as_array().unwrap().len(), &told[0]["path"], &told[0]["line"], &told[0]["text"]), (1, &json!("web/page.js"), &json!(1), &json!("import Radarfrom './radar';")), "{told}");
    }
}

#[test]
fn code_that_is_not_read_is_told_and_a_script_without_extension_is_read() {
    let script = |body: &str| format!("#!/usr/bin/env python3\n{}\n\n{body}", longer(PRICES));
    let files = [
        ("bin/ship", script("def lonely(rows):\n    return len(rows) + 1\n\nprint(total_price([], 1))\n")),
        ("tools/pack", script("print(total_price([], 2))\n")),
        ("app/main.dart", "void main() {}\n".into()),
        ("app/view.qml", "Item {}\n".into()),
        ("app/more.dart", "int one() => 1;\n".into()),
        ("LICENSE", "Do what you want.\n".into()),
    ];
    let project = Project::new("others", &files.iter().map(|(p, t)| (*p, t.as_str())).collect::<Vec<_>>());
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let answer = app.run(Tool::Duplicates, json!({})).map_err(|_| "failed").unwrap();
    assert_eq!(answer["searched"]["not_read"], "3 files in Dart, QML");
    assert_eq!(answer["families"][0]["places"][0]["path"], "bin/ship");
    let said = Command::new(env!("CARGO_BIN_EXE_sci")).args(["duplicates", "--repo"]).arg(&project.0).env("XDG_CACHE_HOME", project.0.join(".git")).output().unwrap();
    assert!(String::from_utf8(said.stdout).unwrap().ends_with("Not read as code: 3 files in Dart, QML.\n"));
    // A person runs a script: the file is never unused, what it holds may be.
    let report = sci_dead::analyze(&project.0, "").unwrap();
    assert_eq!(report.not_read.as_deref(), Some("3 files in Dart, QML"));
    assert_eq!(report.found.iter().map(|f| (f.path.as_str(), f.name.as_str())).collect::<Vec<_>>(), [("bin/ship", "lonely")]);
}

/// Files in a language sci does not read, under an end it does not know,
/// are counted when there are enough of them; data and pictures never are,
/// and one such file among many code files is not counted either.
#[test]
fn files_in_an_unknown_end_are_counted_when_there_are_enough() {
    let paco = "pub fn helper(x: i64) -> i64 { x + 1 }\n";
    let files = [
        ("main.py", "def helper(x):\n    return x + 1\n"),
        ("Main.hs", "module Main where\nhelper :: Int -> Int\nhelper x = x + 1\n"),
        ("script.sh", "#!/bin/sh\necho hello\n"),
        ("a.paco", paco),
        ("b.paco", paco),
        ("c.paco", paco),
        ("d.paco", paco),
        ("e.paco", paco),
        ("out.snap", "snapshot text\n"),
        ("pic.png", "\u{0}PNG\r\n"),
    ];
    let project = Project::new("paco", &files);
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let answer = app.run(Tool::Duplicates, json!({})).map_err(|_| "failed").unwrap();
    let said = answer["searched"]["not_read"].as_str().unwrap_or_default();
    assert!(said.contains(".paco") && said.contains("Haskell") && said.contains("Shell"), "{said}");
    assert!(!said.contains(".snap") && !said.contains(".png"), "{said}");
    let report = sci_dead::analyze(&project.0, "").unwrap();
    assert!(report.not_read.as_deref().is_some_and(|s| s.contains(".paco")), "{:?}", report.not_read);
    // The opposite: one file in an unknown end, among many files of code.
    let mut many: Vec<(String, String)> = (0..12).map(|i| (format!("m{i}.py"), format!("def f{i}(x):\n    return x + {i}\n"))).collect();
    many.push(("one.paco".into(), paco.into()));
    let refs: Vec<(&str, &str)> = many.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    let project = Project::new("onepaco", &refs);
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let answer = app.run(Tool::Duplicates, json!({})).map_err(|_| "failed").unwrap();
    assert!(answer["searched"]["not_read"].is_null(), "{answer}");
}

#[test]
fn a_file_too_large_or_written_wrong_is_told_with_what_is_not_read() {
    let large = format!("#!/usr/bin/env python3\n{}", "# more\n".repeat(250_000));
    let files = [
        ("app/prices.py", longer(PRICES)),
        ("bin/broken", "#!/usr/bin/env python3\ndef broken(:\n    return 1\n".to_owned()),
        ("bin/huge", large.clone()),
        ("notes", "x\n".repeat(900_000)),
        ("node_modules/a/huge.js", large),
        ("app/raw.py", "a\0b".to_owned()),
        ("app/film.ts", "a\0b".to_owned()),
        ("app/page.html", "<p>Hello</p>\n".to_owned()),
    ];
    let project = Project::new("holes", &files.iter().map(|(p, t)| (*p, t.as_str())).collect::<Vec<_>>());
    let expected = "too large: bin/huge; not text: app/raw.py; read in part, for a fault or a form that sci does not know: bin/broken";
    for args in [&["audit"][..], &["unused"], &["duplicates"], &["duplicates", "--list"], &["slow"], &["slow", "--list"]] {
        let said = Command::new(env!("CARGO_BIN_EXE_sci")).args(args).arg("--repo").arg(&project.0).env("XDG_CACHE_HOME", project.0.join(".git")).output().unwrap();
        let said = String::from_utf8(said.stdout).unwrap();
        assert!(said.contains(&format!("Not read as code: {expected}.\n")), "{args:?}: {said}");
    }
}

/// Once the corrections are written, the count of what has none is that of the next call.
#[test]
fn what_has_no_correction_is_counted_after_the_last_one_is_written() {
    let total = |name: &str, n: u32| format!("def {name}(rows, limit):\n    amount = 0\n    for row in rows:\n        if row.price > limit:\n            amount += row.price * row.count\n            audit(row, {n})\n    report(amount, {n})\n    log(amount)\n    return amount\n");
    let load = |name: &str| format!("class {name}:\n    def load(self, rows, limit):\n        amount = 0\n        for row in rows:\n            if row.size > limit:\n                amount += row.size * 3\n                keep(row)\n        done(amount)\n        log(amount)\n        return amount\n");
    let project = Project::new("fix-count", &[("__init__.py", ""), ("a.py", &total("total_a", 1)), ("b.py", &total("total_b", 1)), ("c.py", &load("Alpha")), ("d.py", &load("Beta"))]);
    let run = |apply| {
        let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
        sci_app::fix(&app, None, true, apply, None, &[]).unwrap()
    };
    let (written, after) = (run(true), run(false));
    let count = |of: &Value| of["refused"].as_array().unwrap().len();
    assert!(!written["fixes"].as_array().unwrap().is_empty(), "{written}");
    assert!(count(&after) > 0);
    assert_eq!(count(&written), count(&after), "{written} {after}");
}

/// A diff is there to be used as it is: none with a type that nobody said, and none that does less than what is said above it.
#[test]
fn a_diff_is_what_is_said_and_can_run() {
    let writer = |name: &str, path: &str, data: &str, extra: &str| format!("import json\nimport tempfile\nfrom pathlib import Path\n\n\ndef {name}({path}: Path, {data}: dict) -> None:\n    {path}.parent.mkdir(parents=True, exist_ok=True)\n    handle, tmp_path = tempfile.mkstemp(dir={path}.parent, prefix=f\".{{{path}.name}}.\", suffix=\".tmp\")\n    try:\n        with open(handle, \"w\", encoding=\"utf-8\") as f:\n            json.dump({data}, f, indent=2{extra})\n        Path(tmp_path).replace({path})\n    except BaseException:\n        try:\n            Path(tmp_path).unlink(missing_ok=True)\n        except OSError:\n            pass\n        raise\n");
    let project = Project::new("diffs", &[("shop/__init__.py", ""), ("shop/files.py", &writer("write_json", "filepath", "data", ""))]);
    project.write("shop/state.py", &writer("save_state", "target", "payload", ", sort_keys=True)\n            f.write(\"\\n\""));
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let asked = sci_app::fix(&app, None, true, false, None, &[]).unwrap();
    let question = asked["questions"].as_array().unwrap().iter().find(|q| !q["types"].as_array().unwrap().is_empty()).unwrap_or_else(|| panic!("{asked}"));
    assert!(question["diff"].is_null() && question["ask"].as_str().unwrap().contains(": <type>"), "{question}");
    assert!(!asked.to_string().contains("TYPE_"), "{asked}");
    let checked = project.run(Tool::Check, json!({}));
    let alert = &checked["alerts"][0];
    assert!(alert["repeats"]["name"] == "write_json" && alert["fix"].as_str().unwrap().contains(" write_json ") && alert["correction"].is_null(), "{checked}");
}

/// An explicit C# interface implementation gets the calls made through the
/// interface, unsure, and is found by its class name.
#[test]
fn callers_of_an_explicit_csharp_implementation_include_the_interface_calls() {
    let source = "using System;\nnamespace Demo;\npublic interface IGreeter { void Greet(string who); }\npublic class ImplicitGreeter : IGreeter {\n    public void Greet(string who) { Console.WriteLine(\"hi \" + who); }\n}\npublic class ExplicitGreeter : IGreeter {\n    void IGreeter.Greet(string who) { Console.WriteLine(\"exp \" + who); }\n}\npublic static class App {\n    public static void Run(IGreeter g) { g.Greet(\"world\"); }\n}\n";
    let project = Project::new("callers-csharp-explicit", &[("Greeter.cs", source)]);
    let found = project.run(Tool::Callers, json!({"name": "ExplicitGreeter.Greet"}));
    assert_eq!(found["total"], 1, "{found}");
    let entry = &found["found"][0];
    assert_eq!(entry["name"], json!("Demo.ExplicitGreeter.IGreeter.Greet"), "{found}");
    assert_eq!(entry["count"], 0, "{found}");
    let through = &entry["through"][0];
    assert_eq!(through["name"], json!("Demo.IGreeter.Greet"), "{found}");
    assert_eq!(through["count"], 1, "{found}");
    assert_eq!(through["callers"][0]["line"], 11, "{found}");
    assert!(through["callers"].as_array().unwrap().iter().all(|c| c["sure"] == false), "{found}");
    let iface = project.run(Tool::Callers, json!({"name": "IGreeter.Greet"}));
    assert_eq!(iface["total"], 2, "{iface}");
    assert_eq!(iface["found"][0]["count"], 1, "{iface}");
    let all = project.run(Tool::Callers, json!({"name": "Greet"}));
    assert_eq!(all["total"], 3, "{all}");
    let explicit = all["found"].as_array().unwrap().iter().find(|f| f["name"].as_str().unwrap_or("").contains("ExplicitGreeter")).expect("explicit told");
    assert_eq!(explicit["through"][0]["count"], 1, "{all}");
}

/// Several definitions of one name in branches of one build: a call is told,
/// unsure, of each of them.
#[test]
fn callers_reach_each_variant_of_a_name() {
    let c = "#include <stdio.h>\n#ifdef USE_FAST\nvoid platform_init(void) {\n    puts(\"fast 1\");\n    puts(\"fast 2\");\n    puts(\"fast 3\");\n}\n#else\nvoid platform_init(void) {\n    puts(\"slow 1\");\n    puts(\"slow 2\");\n    puts(\"slow 3\");\n}\n#endif\nint main(void) {\n    platform_init();\n    return 0;\n}\n";
    let swift = "#if DEBUG\nfunc modeName() -> String {\n    print(\"debug 1\")\n    print(\"debug 2\")\n    return \"debug\"\n}\n#else\nfunc modeName() -> String {\n    print(\"release 1\")\n    print(\"release 2\")\n    return \"release\"\n}\n#endif\nfunc showMode() {\n    print(modeName())\n}\n";
    let project = Project::new("callers-variants", &[("mode.c", c), ("mode.swift", swift)]);
    let found = project.run(Tool::Callers, json!({"name": "platform_init"}));
    assert_eq!(found["total"], 2, "{found}");
    let lines: Vec<Value> = found["found"].as_array().unwrap().iter().map(|f| f["line"].clone()).collect();
    assert_eq!(json!(lines), json!([3, 9]), "{found}");
    for entry in found["found"].as_array().unwrap() {
        assert_eq!(entry["variants"], 2, "{found}");
        assert_eq!(entry["count"], 1, "{found}");
        assert_eq!(entry["sure"], 0, "{found}");
        assert_eq!(entry["callers"][0]["sure"], false, "{found}");
    }
    let found = project.run(Tool::Callers, json!({"name": "modeName"}));
    assert_eq!(found["total"], 2, "{found}");
    let lines: Vec<Value> = found["found"].as_array().unwrap().iter().map(|f| f["line"].clone()).collect();
    assert_eq!(json!(lines), json!([2, 8]), "{found}");
    for entry in found["found"].as_array().unwrap() {
        assert_eq!(entry["variants"], 2, "{found}");
        assert_eq!(entry["count"], 1, "{found}");
        assert_eq!(entry["callers"][0]["line"], 15, "{found}");
        assert_eq!(entry["callers"][0]["in"], json!("showMode"), "{found}");
    }
}

/// The same in Rust `#[cfg]` branches and in Go files for other systems.
#[test]
fn callers_reach_each_variant_in_rust_and_go() {
    let rust = "#[cfg(feature = \"fast\")]\nfn platform_name() -> u32 {\n    1\n}\n#[cfg(not(feature = \"fast\"))]\nfn platform_name() -> u32 {\n    2\n}\nfn main() {\n    platform_name();\n}\n";
    let project = Project::new("callers-variants-rust", &[("main.rs", rust)]);
    let found = project.run(Tool::Callers, json!({"name": "platform_name"}));
    assert_eq!(found["total"], 2, "{found}");
    for entry in found["found"].as_array().unwrap() {
        assert_eq!(entry["variants"], 2, "{found}");
        assert_eq!(entry["count"], 1, "{found}");
        assert_eq!(entry["sure"], 0, "{found}");
    }
    let go = Project::new(
        "callers-variants-go",
        &[
            ("main.go", "package main\n\nfunc main() { platformInit() }\n"),
            ("a_linux.go", "package main\n\nfunc platformInit() {}\n"),
            ("a_windows.go", "package main\n\nfunc platformInit() {}\n"),
        ],
    );
    let found = go.run(Tool::Callers, json!({"name": "platformInit"}));
    assert_eq!(found["total"], 2, "{found}");
    for entry in found["found"].as_array().unwrap() {
        assert_eq!(entry["variants"], 2, "{found}");
        assert_eq!(entry["count"], 1, "{found}");
        assert_eq!(entry["sure"], 0, "{found}");
    }
}

/// A `#define` that pastes a name together is told as a naming of it.
#[test]
fn callers_tell_a_name_a_macro_may_put_together() {
    let project = Project::new(
        "callers-macro-paste",
        &[
            ("handlers.c", "#include <stdio.h>\nvoid handle_alpha(void) {\n    puts(\"a1\");\n    puts(\"a2\");\n    puts(\"a3\");\n    puts(\"a4\");\n}\n"),
            ("main.c", "#define CALL_FN(name) handle_##name()\nextern void handle_alpha(void);\nint main(void) {\n    CALL_FN(alpha);\n    return 0;\n}\n"),
        ],
    );
    let found = project.run(Tool::Callers, json!({"name": "handle_alpha"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["found"][0]["count"], 0, "{found}");
    let named = found["found"][0]["named"].as_array().expect("named places");
    assert_eq!(named.len(), 1, "{found}");
    assert_eq!(named[0]["path"], json!("main.c"), "{found}");
    assert_eq!(named[0]["line"], 1, "{found}");
    assert_eq!(named[0]["made"], true, "{found}");
    assert_eq!(named[0]["sure"], false, "{found}");
    assert!(named[0]["text"].as_str().unwrap().contains("handle_##name"), "{found}");
}

/// For a constant, where it is declared comes first, then where it is written.
#[test]
fn callers_of_a_constant_say_where_it_is_declared() {
    let source = "ONLY_CONST = {\"a\": 1}\n\nUSED_CONST = {\"b\": 2}\n\ndef f(x):\n    return USED_CONST[\"b\"] + x\n";
    let project = Project::new("callers-constant", &[("a.py", source)]);
    let found = project.run(Tool::Callers, json!({"name": "ONLY_CONST"}));
    assert_eq!(found["total"], 0, "{found}");
    assert_eq!(found["declared"], json!({"path": "a.py", "line": 1}), "{found}");
    assert_eq!(found["written_in"].as_array().unwrap().len(), 0, "{found}");
    assert!(found["no_definition"].is_null(), "{found}");
    let found = project.run(Tool::Callers, json!({"name": "USED_CONST"}));
    assert_eq!(found["declared"], json!({"path": "a.py", "line": 3}), "{found}");
    assert_eq!(found["written_in"], json!([{"path": "a.py", "line": 6}]), "{found}");
    let found = project.run(Tool::Callers, json!({"name": "NO_SUCH_CONST"}));
    assert!(found["declared"].is_null(), "{found}");
}
