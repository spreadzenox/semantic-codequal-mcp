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
    assert!(families[0]["chance"].as_f64().unwrap() > 0.5);
    let elsewhere = project.run(Tool::Duplicates, json!({"under": "c"}));
    assert_eq!(elsewhere["total"], 0);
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
    let project = Project::new("small", &[("a/prices.py", PRICES), ("greet.py", "def greet(name):\n    return 'hello ' + name\n")]);
    project.write("a/invoice.py", &renamed());
    let checked = project.run(Tool::Check, json!({}));
    assert_eq!(checked["alerts"][0]["repeats"]["name"], "total_price", "{checked}");
    // What was there stays; what was just written goes.
    let diff = checked["alerts"][0]["correction"]["diff"].as_str().unwrap();
    assert!(diff.contains("+++ b/a/invoice.py") && !diff.contains("b/a/prices.py"), "{diff}");

    let price = "export function price(cents: number, unit: string): string {\n  const sign = cents < 0 ? '-' : '';\n  const abs = Math.abs(cents);\n  const whole = Math.floor(abs / 100);\n  const rest = String(abs % 100).padStart(2, '0');\n  return `${sign}${whole}.${rest} ${unit}`;\n}\n";
    let project = Project::new("smaller", &[("src/money.ts", price)]);
    project.write("src/invoice.ts", &price.replace("cents", "value").replace("price", "amount").replace("rest", "part"));
    assert_eq!(project.run(Tool::Check, json!({}))["alerts"][0]["repeats"]["name"], "price");
    assert_eq!(project.run(Tool::Duplicates, json!({}))["total"], 1);
}

#[test]
fn a_draft_and_a_change_point_to_what_exists() {
    let other = "def greet(name):\n    return 'hello ' + name\n";
    // A word is rare or not among some others.
    let more: String = (0..40).map(|i| format!("def job_{i}(a, b):\n    if a > {i}:\n        return b.open_{i}(a)\n    return a.close_{i}\n\n\n")).collect();
    let project = Project::new("draft", &[("a/prices.py", PRICES), ("greet.py", other), ("jobs.py", &more)]);
    let found = project.run(Tool::Find, json!({"code": renamed(), "path": "new.py"}));
    assert_eq!(found["found"][0]["name"], "total_price");
    assert!(found["found"][0]["source"].as_str().unwrap().contains("row['price']"));

    assert_eq!(project.run(Tool::Check, json!({}))["alerts"], json!([]));
    project.write("b/invoice.py", &renamed());
    let checked = project.run(Tool::Check, json!({}));
    assert_eq!(checked["alerts"][0]["repeats"]["name"], "total_price", "{checked}");
    assert_eq!(checked["checked"], json!({"files": 1, "functions": 1}));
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
        sci_app::fix(&app, "shop", true, apply, None).unwrap()
    };
    let read = || ["price", "invoice"].map(|f| fs::read_to_string(project.0.join(format!("shop/{f}.py"))).unwrap());
    let before = read();
    let proposed = run(false);
    assert_eq!((proposed["fixes"].as_array().unwrap().len(), read()), (1, before.clone()), "{proposed}");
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

#[cfg(unix)]
#[test]
fn what_the_command_of_the_user_refuses_is_taken_back() {
    let copy = PRICES.replace("total_price", "invoice_sum").replace("rows", "lines");
    let project = Project::new("fix-check", &[("shop/__init__.py", ""), ("shop/price.py", PRICES), ("shop/invoice.py", &copy)]);
    let run = |check: &str| {
        let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
        sci_app::fix(&app, "", true, true, Some(check))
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
        sci_app::fix(&app, "", true, true, check).unwrap()
    };
    let read = || fs::read_to_string(project.0.join(path)).unwrap();
    let held = run(None);
    assert_eq!((held["fixes"].as_array().unwrap().len(), read()), (0, source.clone()), "{held}");
    assert!(held["held"][0]["diff"].as_str().unwrap().contains(&format!("--- a/{path}")), "{held}");
    assert!(held["held_why"].as_str().unwrap().contains(&format!("{} of {}", unsure.passed, unsure.covered)), "{held}");
    let told = project.run(Tool::Duplicates, json!({"correct": true, "all": true}));
    assert_eq!(told["families"][0]["correction"]["caution"], "not compiled: build after applying it", "{told}");
    assert_eq!(run(Some("true"))["fixes"].as_array().unwrap().len(), 1);
    assert_ne!(read(), source);
}

#[test]
fn the_same_job_in_other_words_is_found() {
    let sizes = "def decimal(size, precision=1, separator=' '):\n    \"\"\"Convert a filesize in to a string (powers of 1000, SI prefixes).\"\"\"\n    suffixes = ('kB', 'MB', 'GB', 'TB', 'PB')\n    if size == 1:\n        return '1 byte'\n    if size < 1000:\n        return f'{size:,} bytes'\n    for i, suffix in enumerate(suffixes, 2):\n        unit = 1000 ** i\n        if size < unit:\n            break\n    return f'{1000 * size / unit:,.{precision}f}{separator}{suffix}'\n";
    let project = Project::new("again", &[("lib/sizes.py", sizes), ("lib/prices.py", PRICES)]);
    let draft = "def human_size(n):\n    \"\"\"Size in bytes as text for people, 1 kB is 1000 bytes.\"\"\"\n    units = ['bytes', 'kB', 'MB', 'GB', 'TB', 'PB']\n    i = 0\n    while n >= 1000 and i < len(units) - 1:\n        n /= 1000\n        i += 1\n    return f'{n:.1f} {units[i]}'\n";
    let found = project.run(Tool::Find, json!({"code": draft, "path": "app/show.py"}));
    assert_eq!(found["found"][0]["name"], "decimal", "{found}");
    assert!(!found["advice"].as_str().unwrap().starts_with("Nothing"), "{found}");
    let new = "def send_invoice(customer, amount, smtp):\n    msg = EmailMessage()\n    msg['To'] = customer.email\n    msg.set_content(f'You owe {amount}')\n    smtp.send_message(msg)\n";
    let found = project.run(Tool::Find, json!({"code": new, "path": "app/show.py"}));
    assert!(found["advice"].as_str().unwrap().starts_with("Nothing"), "{found}");
}

#[test]
fn slow_work_is_told_to_who_asks() {
    let text = "def report(users, orders):\n    out = []\n    for user in users:\n        out.append((user, orders.count(user)))\n    return out\n\n\ndef known(names, seen):\n    old = list(seen)\n    return [n for n in names if n in old]\n";
    let project = Project::new("slow", &[("shop.py", text)]);
    let app = App::open(&project.0, Some(&project.0.join(".git/sci-test"))).unwrap();
    let silent = sci_app::slow(&app, "", false).unwrap();
    assert_eq!(silent["found"], json!([]));
    let asked = sci_app::slow(&app, "", true).unwrap();
    assert!(!asked["found"].as_array().unwrap().is_empty(), "{asked}");
    assert_eq!(asked["found"][0]["path"], "shop.py");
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
    let from_package = found["libraries"].as_array().unwrap().iter().find(|f| f["name"] == "boltlib.slugify").unwrap_or_else(|| panic!("{found}"));
    assert_eq!(from_package["package"], "boltlib 1.2", "{found}");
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
    assert!(chance("waits-both", &wait, &wait.replace("afetch", "aload")) >= 0.5);
}
