//! The command as people type it.
use std::process::Command;

fn sci(dir: &std::path::Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_sci")).args(args).current_dir(dir).env("XDG_CACHE_HOME", dir.join(".cache")).output().unwrap();
    (out.status.code().unwrap(), String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned())
}

/// "Nothing found" is an answer: a command that was not understood gives none.
#[test]
fn what_is_not_understood_is_refused_by_every_command() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.py"), "def slug(t):\n    return t.lower()\n").unwrap();
    for (args, why) in [
        (&["duplicates", "--al"][..], "unknown option --al"),
        (&["duplicates", "srk"], "no such file or folder: srk"),
        (&["duplicates", ".", "a.py"], "unexpected \"a.py\""),
        (&["duplicates", "--limit", "abc"], "--limit takes a number"),
        (&["duplicates", "--limit=1200"], "--limit takes a number from 1 to 200"),
        (&["fix", "--aply"], "unknown option --aply"),
        (&["fix", "srk"], "no such file or folder"),
        (&["slow", "srk"], "no such file or folder"),
        (&["clean", "--step", "red"], "--step takes write, reread, doubts or mend"),
        (&["clean", "--doubts", "a"], "--doubts goes with --step mend"),
        (&["clean"], "clean needs a git repository"),
        (&["slow", "-a"], "unknown option -a"),
        (&["check", "--bse", "HEAD"], "unknown option --bse"),
        (&["guard", "--bse", "HEAD"], "unknown option --bse"),
        (&["guard"], "not in a git repository"),
        (&["callers", "--pth", "a.py", "slug"], "unknown option --pth"),
        (&["find", "--cod", "a.py"], "unknown option --cod"),
        (&["index", "--fast"], "unknown option --fast"),
        (&["--quiet"], "unknown option --quiet"),
        (&["duplicate"], "unknown command"),
    ] {
        let (code, said) = sci(dir.path(), args);
        assert!(code == 2 && said.contains(why), "{args:?}: {code} {said}");
    }
    for args in [&["duplicates", "."][..], &["duplicates", "--limit=5"], &["fix", "a.py"], &["slow", "./"], &["callers", "slug", "--path=a.py"], &["find", "--", "--slug", "of a title"]] {
        let (code, said) = sci(dir.path(), args);
        assert_eq!(code, 0, "{args:?}: {said}");
    }
}

/// One line naming the closest together when nothing is an answer.
#[test]
fn a_search_for_what_is_not_there_is_short() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.go"), "package a\n\nfunc bezLocation(status int, home string) string {\n\tif status == 3 {\n\t\treturn home\n\t}\n\treturn \"\"\n}\n\nfunc oddTotal(rows []int) int {\n\tn := 0\n\tfor _, r := range rows {\n\t\tn += r % 2\n\t}\n\treturn n\n}\n").unwrap();
    let (code, said) = sci(dir.path(), &["find", "send", "an", "e-mail", "with", "an", "attachment"]);
    let lines: Vec<&str> = said.split("\nfrom libraries").next().unwrap().trim_end().lines().collect();
    assert!(code == 0 && lines[0].starts_with("Nothing here looks like this.") && lines.len() <= 2, "{said}");
}

/// Two stretches of one function that mostly differ are not two copies, even asked for all.
#[test]
fn two_stretches_of_one_function_are_not_two_copies() {
    let cfg = "#include <cctype>\n#include <string>\n\nstruct Config {\n    bool enabled;\n    unsigned port;\n    std::string host;\n    std::string token;\n};\n\nclass Service {\n    Config _config;\n    bool _dirty = false;\n    int _gen = 0;\npublic:\n    bool SetConfig(Config pConfig) {\n        if (pConfig.token.empty()) pConfig.token = _config.token;\n        if (pConfig.port == 0 || pConfig.host.length() > 64 || pConfig.token.length() > 64) return false;\n        for (char c : pConfig.host) if (!isalnum((unsigned char)c) && c != '.' && c != '-') return false;\n        for (char c : pConfig.token) if (c <= ' ' || c > '~') return false;\n        if (pConfig.enabled && (pConfig.host.empty() || pConfig.token.length() < 16)) return false;\n        _config = pConfig;\n        _dirty = true;\n        _gen++;\n        return true;\n    }\n};\n";
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/cfg.cpp"), cfg).unwrap();
    let (code, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert_eq!(code, 0, "{said}");
    assert!(!said.contains("cfg.cpp:17") && !said.contains("cfg.cpp:20"), "{said}");
    // The same function in two files is still two copies.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/cfg.cpp"), cfg).unwrap();
    std::fs::write(dir.path().join("src/other.cpp"), cfg.replace("class Service", "class Other")).unwrap();
    let (code, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("SetConfig") && said.contains("copies of"), "{said}");
}

/// A call at the top of a file prints its place only, without a blank name after it.
#[test]
fn a_call_at_the_top_of_a_file_prints_no_blank_name() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.js"), "function target(x) { return x + 1; }\ntarget(1);\n").unwrap();
    std::fs::write(dir.path().join("b.py"), "def slug(x):\n    return x + 1\n\n\ndef test_adds():\n    assert slug(1) == 2\n").unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (code, said) = sci(dir.path(), &["callers", "target"]);
    assert_eq!(code, 0, "{said}");
    assert!(said.lines().any(|l| l == "    a.js:2"), "{said}");
    assert!(said.lines().all(|l| !l.ends_with(' ')), "{said}");
    // A caller with a name still prints it: here, the test itself.
    let (code, said) = sci(dir.path(), &["callers", "slug"]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("b.py:6  test_adds"), "{said}");
}

/// `--apply` writes all of a run of corrections, or none: one file that
/// cannot be written puts back what was written and names the file.
#[test]
fn an_apply_that_cannot_write_writes_nothing() {
    let a1 = "def slug_one(text):\n    parts = text.lower().split()\n    joined = \"-\".join(parts)\n    return joined.strip()\n\n\ndef keep_a(x):\n    return x + 1\n";
    let a2 = a1.replace("slug_one", "slug_two").replace("keep_a(x)", "keep_b(y)").replace("x + 1", "y + 2");
    let clamp = "def clamp_one(value):\n    return max(0, min(255, value))\n\n\ndef clamp_two(value):\n    return max(0, min(255, value))\n";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a1.py"), a1).unwrap();
    std::fs::write(dir.path().join("a2.py"), &a2).unwrap();
    std::fs::write(dir.path().join("b1.py"), clamp).unwrap();
    std::fs::write(dir.path().join("b2.py"), clamp).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut mode = std::fs::metadata(dir.path().join("a2.py")).unwrap().permissions();
        mode.set_mode(0o444);
        std::fs::set_permissions(dir.path().join("a2.py"), mode).unwrap();
    }
    let before: Vec<String> = ["a1.py", "a2.py", "b1.py", "b2.py"].iter().map(|p| std::fs::read_to_string(dir.path().join(p)).unwrap()).collect();
    let (code, said) = sci(dir.path(), &["fix", "--all", "--apply"]);
    assert_ne!(code, 0, "{said}");
    assert!(said.contains("a2.py") && (said.contains("Permission denied") || said.contains("permission")), "{said}");
    let after: Vec<String> = ["a1.py", "a2.py", "b1.py", "b2.py"].iter().map(|p| std::fs::read_to_string(dir.path().join(p)).unwrap()).collect();
    assert_eq!(before, after, "{said}");
}

/// Corrections that touch the same places exclude each other in what is
/// shown: the first is the one `--apply` writes.
#[test]
fn corrections_that_touch_the_same_places_are_chosen_once() {
    let part = "  const rect = target.getBoundingClientRect();\n  const load = document.createElement('div');\n  load.className = 'sheet';\n  target.appendChild(load);\n  const position = { x: rect.left + page.scrollX, y: rect.top + page.scrollY };\n  const width = rect.width;\n  load.dataset.x = position.x;\n  console.log(width);\n";
    let taps = format!("export function fingerTaps(target, page) {{\n{part}  return position;\n}}\n\nexport function fingerHolds(target, page) {{\n{part}  return position;\n}}\n");
    let visit = format!("export function visitFromAMark(target, page, x, y) {{\n  const heading = page.title;\n  const slug = heading.toLowerCase();\n  console.log(slug);\n{part}  const shifted = {{ x: position.x + x, y: position.y + y }};\n  const text = JSON.stringify(shifted);\n  console.log(text);\n  page.update(text);\n  return shifted;\n}}\n");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("taps.mjs"), &taps).unwrap();
    std::fs::write(dir.path().join("visit.mjs"), &visit).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (_, preview) = sci(dir.path(), &["fix", "--all"]);
    assert!(preview.contains("same places, run sci fix again afterwards"), "{preview}");
    let shown: Vec<&str> = preview.lines().filter(|l| l.contains("does the work of")).collect();
    let (_, applied) = sci(dir.path(), &["fix", "--all", "--apply"]);
    let taps_after = std::fs::read_to_string(dir.path().join("taps.mjs")).unwrap();
    // What was shown is what was written: no second helper over the same lines.
    assert_eq!(taps_after.matches("return fingerTaps(target, page)").count(), 1, "{preview}\n{applied}\n{taps_after}");
    assert_eq!(std::fs::read_to_string(dir.path().join("visit.mjs")).unwrap(), visit, "{preview}\n{applied}");
    assert_eq!(shown.len() >= 1, true, "{preview}");
}

/// A helper whose name sci made up is not written by `--apply` without
/// `--name`, `--all` or not; a correction that adds no function still is.
#[test]
fn a_made_up_name_waits_with_all() {
    let taps = "export function fingerTaps(target, page) {\n  const rect = target.getBoundingClientRect();\n  const load = document.createElement('div');\n  load.className = 'sheet';\n  target.appendChild(load);\n  return { x: rect.left + page.scrollX, y: rect.top + page.scrollY };\n}\n\nexport function fingerHolds(target, page) {\n  const rect = target.getBoundingClientRect();\n  const load = document.createElement('div');\n  load.className = 'sheet';\n  target.appendChild(load);\n  return { x: rect.left + page.scrollX, y: rect.top + page.scrollY };\n}\n";
    let visit = "export function visitFromAMark(page, x, y) {\n  const load = document.createElement('div');\n  load.className = 'sheet';\n  page.appendChild(load);\n  return { x, y: y + 40 };\n}\n";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("taps.mjs"), taps).unwrap();
    std::fs::write(dir.path().join("visit.mjs"), visit).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (_, said) = sci(dir.path(), &["fix", "--all", "--apply"]);
    let taps_after = std::fs::read_to_string(dir.path().join("taps.mjs")).unwrap();
    assert!(!taps_after.contains("function load(page, number)"), "{said}\n{taps_after}");
    assert!(taps_after == taps || taps_after.contains("return fingerTaps(target, page)"), "{taps_after}");
}

/// A type the code does not say is said where it is not read.
#[test]
fn a_type_not_read_says_where() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("core")).unwrap();
    std::fs::create_dir(dir.path().join("cfg")).unwrap();
    std::fs::write(dir.path().join("go.mod"), "module example.com/demo\n\ngo 1.21\n").unwrap();
    std::fs::write(dir.path().join("core/levels.go"), "package core\n\ntype Level struct {\n\tName string\n}\n\ntype Levels map[string]Level\n\nfunc DefaultLevels() Levels {\n\treturn Levels{\"error\": {Name: \"error\"}}\n}\n").unwrap();
    std::fs::write(dir.path().join("cfg/cfg.go"), "package cfg\n\nimport (\n\t\"encoding/json\"\n\t\"fmt\"\n\t\"sort\"\n\n\t\"example.com/demo/core\"\n)\n\nfunc parseA(raw json.RawMessage) error {\n\tvar obj map[string]json.RawMessage\n\tif err := json.Unmarshal(raw, &obj); err != nil {\n\t\treturn err\n\t}\n\tdefaults := core.DefaultLevels()\n\tknown := make([]string, 0, len(defaults))\n\tfor code := range defaults {\n\t\tknown = append(known, code)\n\t}\n\tsort.Strings(known)\n\t_ = fmt.Sprint(known)\n\treturn nil\n}\n\nfunc parseB(raw json.RawMessage) error {\n\tvar obj map[string]json.RawMessage\n\tif err := json.Unmarshal(raw, &obj); err != nil {\n\t\treturn err\n\t}\n\tnames := make([]string, 0, len(obj))\n\tfor name := range obj {\n\t\tnames = append(names, name)\n\t}\n\tsort.Strings(names)\n\t_ = fmt.Sprint(names)\n\treturn nil\n}\n").unwrap();
    let (code, said) = sci(dir.path(), &["fix"]);
    assert!(said.contains("is not read") || said.contains("has two types"), "{code} {said}");
}

/// No library surely does "format tokens": none is named, and no link code shows.
#[test]
fn find_names_no_library_below_twenty() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.mjs"), "export function splitWords(value) {\n  return String(value).split(\",\").map((s) => s.trim()).filter(Boolean);\n}\n").unwrap();
    let (_, said) = sci(dir.path(), &["find", "format", "tokens"]);
    assert!(said.contains("sci is not sure of any of these.") && !said.contains("from libraries") && !said.contains("{@link"), "{said}");
    let (_, json) = sci(dir.path(), &["find", "format", "tokens", "--json"]);
    assert!(!json.contains("libraries") && !json.contains("{@linkcode replaceValue}"), "{json}");
    let (_, said) = sci(dir.path(), &["find", "replace", "text", "in", "a", "string"]);
    assert!(said.contains("String.replace") && said.contains("replaceValue") && !said.contains("{@link") && !said.contains("replaceAll"), "{said}");
}

/// Beside a surely close function too, only libraries at 20 % or more are listed.
#[test]
fn a_sure_answer_lists_no_library_below_twenty_percent() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("checksums.py"),
        "import zlib\nimport binascii\n\n\ndef demo_crc32(payload):\n    return zlib.crc32(payload) & 0xFFFFFFFF\n\n\ndef demo_crc32_le(payload):\n    return binascii.crc32(payload) & 0xFFFFFFFF\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("tools.py"), "import zlib\n\n\ndef register(password):\n    return zlib.crc32(password.encode()) & 0xFFFFFFFF\n").unwrap();
    let (_, said) = sci(dir.path(), &["find", "crc32", "checksum"]);
    assert!(said.contains("demo_crc32") && said.contains("from libraries:") && said.contains("zlib.crc32"), "{said}");
    assert!(!said.contains("Binascii.crc32"), "{said}");
    let (_, json) = sci(dir.path(), &["find", "crc32", "checksum", "--json"]);
    assert!(json.contains("zlib.crc32") && !json.contains("Binascii.crc32"), "{json}");
}

/// A name only in files of others: where it is written, and what was not searched.
#[test]
fn a_name_in_files_of_others_is_located_in_text() {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    };
    write("src/vendors/sony/pad.c", "typedef struct { void (*process_report)(int); } drv_t;\nstatic void pad_process_report(int x) { (void)x; }\nconst drv_t pad_driver = { .process_report = pad_process_report };\n");
    write("src/generic/mouse.c", "typedef struct { void (*process_report)(int); } drv_t;\nstatic void mouse_process_report(int x) { (void)x; }\nconst drv_t mouse_driver = { .process_report = mouse_process_report };\n");
    assert!(Command::new("git").args(["init", "-q"]).current_dir(dir.path()).status().unwrap().success());
    assert!(Command::new("git").args(["add", "-A"]).current_dir(dir.path()).status().unwrap().success());
    assert!(Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]).current_dir(dir.path()).status().unwrap().success());
    let (_, said) = sci(dir.path(), &["callers", "pad_process_report"]);
    assert!(said.contains("no definition of `pad_process_report` was read; its name is written in: src/vendors/sony/pad.c:2, src/vendors/sony/pad.c:3"), "{said}");
    assert!(said.contains("`src/vendors` is taken for other people's code: not read"), "{said}");
    let (_, said) = sci(dir.path(), &["find", "pad", "process", "report"]);
    assert!(said.contains("Not searched: 1 file of other people's code (src/vendors)"), "{said}");
}

/// A component file of the name asked for: it comes first, then where it is
/// imported and used; one that nothing imports says so, with no verdict.
#[test]
fn callers_of_a_component_file_begin_with_the_component() {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    };
    write("src/components/AlphaPanel.vue", "<script setup lang=\"ts\">\nconst items = ['one']\n</script>\n<template><div>{{ items[0] }}</div></template>\n");
    write("src/App.vue", "<script setup lang=\"ts\">\nimport AlphaPanel from './components/AlphaPanel.vue'\n</script>\n<template>\n  <AlphaPanel />\n</template>\n");
    write("src/Lonely.vue", "<script setup>\nconst x = 1\n</script>\n<template><p>hi</p></template>\n");
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.email=a@b", "-c", "user.name=t", "commit", "-qm", "one"]);
    let (_, said) = sci(dir.path(), &["callers", "AlphaPanel"]);
    assert!(said.starts_with("component in src/components/AlphaPanel.vue"), "{said}");
    assert!(said.contains("src/App.vue:2") && said.contains("src/App.vue:5"), "{said}");
    assert!(!said.contains("no definition of `AlphaPanel`"), "{said}");
    let (_, said) = sci(dir.path(), &["callers", "Lonely"]);
    assert!(said.contains("component in src/Lonely.vue") && said.contains("nothing imports it"), "{said}");
    assert!(!said.contains("of that name"), "{said}");
}

/// A name defined in a file too large to be read: where its text has it, soon.
#[test]
fn a_name_in_a_file_too_large_is_located_in_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut large = String::from("public func liftEntry(_ buf: Int) -> Int { buf }\n");
    while large.len() < 1_600_000 {
        large.push_str(&format!("public func other{}(_ buf: Int) -> Int {{ buf }}\n", large.len()));
    }
    std::fs::write(dir.path().join("Kit.swift"), large).unwrap();
    std::fs::write(dir.path().join("App.swift"), "struct App { func run() -> Int { liftEntry(3) } }\n").unwrap();
    let (_, said) = sci(dir.path(), &["callers", "liftEntry"]);
    assert!(said.contains("no definition of `liftEntry` was read; its name is written in: ") && said.contains("Kit.swift:1") && said.contains("App.swift:1"), "{said}");
}

/// Three copies: what each has apart from the first is counted together.
#[test]
fn duplicates_counts_what_each_copy_has_apart() {
    let dir = tempfile::tempdir().unwrap();
    let scales = "function controlGroup(s) { return s && s.group; }\nfunction rodGrp(state, id) { return state && state[id]; }\nfunction fullScale(s) {\n  var g = s ? controlGroup(s) : null, n = g && g.max_steps;\n  if (typeof n === 'number' && isFinite(n) && n > 0) return n;\n  var k = RD && RD.pwr2 && RD.pwr2.kinetics && RD.pwr2.kinetics.RODS;\n  if (k && typeof k.max_steps === 'number' && k.max_steps > 0) return k.max_steps;\n  var c = RD && RD.PWR_CONFIG && RD.PWR_CONFIG.rods;\n  if (c && typeof c.max_steps === 'number' && c.max_steps > 0) return c.max_steps;\n  return 627;\n}\nfunction bankFullScale(g) {\n  var n = g && g.max_steps;\n  if (typeof n === 'number' && isFinite(n) && n > 0) return n;\n  var k = RD && RD.pwr2 && RD.pwr2.kinetics && RD.pwr2.kinetics.RODS;\n  if (k && typeof k.max_steps === 'number' && k.max_steps > 0) return k.max_steps;\n  var c = RD && RD.PWR_CONFIG && RD.PWR_CONFIG.rods;\n  if (c && typeof c.max_steps === 'number' && c.max_steps > 0) return c.max_steps;\n  return 627;\n}\nfunction bankScale(s, groupId) {\n  var g = rodGrp(s && s.control_state, groupId), n = g && g.max_steps;\n  if (typeof n === 'number' && isFinite(n) && n > 0) return n;\n  var k = RD && RD.pwr2 && RD.pwr2.kinetics && RD.pwr2.kinetics.RODS;\n  if (k && typeof k.max_steps === 'number' && k.max_steps > 0) return k.max_steps;\n  var c = RD && RD.PWR_CONFIG && RD.PWR_CONFIG.rods;\n  if (c && typeof c.max_steps === 'number' && c.max_steps > 0) return c.max_steps;\n  return 912;\n}\n";
    std::fs::write(dir.path().join("scales.js"), scales).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (_, said) = sci(dir.path(), &["duplicates"]);
    assert!(said.contains("2 statements differ") && said.contains("627 / 912"), "{said}");
}

/// What is seldom worth it, said without `--all`, is what `--all` shows more.
#[test]
fn duplicates_counts_add_up_with_all() {
    let dir = tempfile::tempdir().unwrap();
    let frame = "struct A {\n    let offsetY: Int\n    func frame(start: Int, end: Int) -> Int {\n        if let cached = cache(start: start, end: end) { return cached }\n        let raw = compute(start: start, end: end)\n        return max(0, raw - offsetY)\n    }\n}\n";
    std::fs::write(dir.path().join("a.swift"), format!("{frame}func cache(start: Int, end: Int) -> Int? {{ nil }}\nfunc compute(start: Int, end: Int) -> Int {{ end - start }}\n")).unwrap();
    std::fs::write(dir.path().join("b.swift"), frame.replace("struct A", "struct B")).unwrap();
    std::fs::write(dir.path().join("c.swift"), "func helperA(_ x: Int) -> Int {\n    let a = x + 1\n    let b = a * 2\n    return b\n}\nfunc helperB(_ x: Int) -> Int {\n    let a = x + 1\n    let b = a * 2\n    return b\n}\n").unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (_, shown) = sci(dir.path(), &["duplicates"]);
    let (_, all) = sci(dir.path(), &["duplicates", "--all"]);
    // One shown, one more with `--all`: two in all, at the same figure.
    assert!(shown.contains("1 place to merge, 1 shown") && shown.contains("Seldom worth it, shown by `--all`: 1.") && shown.contains("49 %") && shown.contains("frame"), "{shown}");
    assert!(all.contains("2 places to merge, 2 shown") && all.contains("49 %") && all.contains("helperA"), "{all}");
}

/// Nothing written, nothing chained: the one correction waits for a name, so
/// no more is possible since these are written.
#[test]
fn fix_apply_with_nothing_written_says_nothing_chained() {
    let dir = tempfile::tempdir().unwrap();
    let shared = "export const MASK = \"***\";\nexport function isTokenLike(part) {\n  return part.length >= 8 && /[A-Za-z]/u.test(part) && /\\d/u.test(part);\n}\nexport function identifierOk(value) {\n  const trimmed = value.trim();\n  return /^[A-Za-z0-9][A-Za-z0-9._:/-]{0,63}$/u.test(trimmed) && !trimmed.split(/[-._:/]+/u).some(isTokenLike)\n    ? trimmed\n    : MASK;\n}\n";
    let copy = |name: &str, fallback: &str| format!("import {{ isTokenLike, MASK }} from \"./shared.mjs\";\nexport function {name}(value) {{\n  if (typeof value !== \"string\" || !value.trim()) return \"{fallback}\";\n  const trimmed = value.trim();\n  return /^[A-Za-z0-9][A-Za-z0-9._:/ -]{{0,63}}$/u.test(trimmed) && !trimmed.split(/[-._:/ ]+/u).some(isTokenLike)\n    ? trimmed\n    : MASK;\n}}\n");
    std::fs::write(dir.path().join("shared.mjs"), shared).unwrap();
    std::fs::write(dir.path().join("a.mjs"), copy("safeA", "unset-a")).unwrap();
    std::fs::write(dir.path().join("b.mjs"), copy("safeB", "unset-b")).unwrap();
    std::fs::write(dir.path().join("c.mjs"), copy("safeC", "unset-c")).unwrap();
    std::fs::write(dir.path().join("main.mjs"), "import { safeA } from \"./a.mjs\";\nimport { safeB } from \"./b.mjs\";\nconsole.log(safeA(\"x\"), safeB(\"y\"));\n").unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (_, said) = sci(dir.path(), &["fix", "--all", "--apply"]);
    assert!(!said.contains("since these are written") && said.contains("0 corrections written"), "{said}");
    let (_, said) = sci(dir.path(), &["fix", "--all", "--apply", "--json"]);
    let answer: serde_json::Value = serde_json::from_str(&said).unwrap();
    assert!(answer["next"].is_null() && answer["fixes"].as_array().is_some_and(|f| f.is_empty()), "{said}");
}

/// One unit in both footers, parts in neither count: what is shown by
/// default plus what `--all` adds is the total of `--all`.
#[test]
fn duplicates_counts_add_up_when_parts_are_shown() {
    let dir = tempfile::tempdir().unwrap();
    let mailers = "<?php\ndeclare( strict_types = 1 );\nclass CodeMailer {\n\tpublic function sendCode( string $email, string $code ): void {\n\t\t$status = $this->deliver( $email, 'code:' . $code );\n\t\tif ( $status !== 'ok' ) {\n\t\t\t$this->logWarning( 'Sending a login code failed' );\n\t\t}\n\t}\n\tprivate function deliver( string $to, string $body ): string { return 'ok'; }\n\tprivate function logWarning( string $m ): void {}\n}\nclass InvitationMailer {\n\tpublic function sendInvitation( string $email, string $url ): bool {\n\t\t$status = $this->deliver( $email, 'invite:' . $url );\n\t\tif ( $status !== 'ok' ) {\n\t\t\t$this->logWarning( 'Sending an invitation failed' );\n\t\t}\n\t\treturn false;\n\t}\n\tprivate function deliver( string $to, string $body ): string { return 'ok'; }\n\tprivate function logWarning( string $m ): void {}\n}\n";
    std::fs::write(dir.path().join("Mailers.php"), mailers).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (_, shown) = sci(dir.path(), &["duplicates", "--json"]);
    let (_, all) = sci(dir.path(), &["duplicates", "--all", "--json"]);
    let shown: serde_json::Value = serde_json::from_str(&shown).unwrap();
    let all: serde_json::Value = serde_json::from_str(&all).unwrap();
    assert_eq!(shown["total"].as_u64().unwrap() + shown["left_out"].as_u64().unwrap(), all["total"].as_u64().unwrap(), "{shown} {all}");
    assert_eq!(all["left_out"], 0, "{all}");
}

/// `insert_char` and `backspace` look alike: they are not said to do the same job.
#[test]
fn duplicates_says_look_alike_under_half() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("edit.c"), "#include <stddef.h>\n#include <string.h>\n\ntypedef struct { char buf[64]; size_t pos; size_t len; } ed_t;\nvoid refresh(ed_t *ed);\n\nstatic void insert_char(ed_t *ed, char c) {\n    if (ed->len + 1 >= 64) return;\n    memmove(&ed->buf[ed->pos + 1], &ed->buf[ed->pos], ed->len - ed->pos);\n    ed->buf[ed->pos++] = c;\n    ed->len++;\n    ed->buf[ed->len] = '\\0';\n    refresh(ed);\n}\n\nstatic void backspace(ed_t *ed) {\n    if (ed->pos == 0) return;\n    memmove(&ed->buf[ed->pos - 1], &ed->buf[ed->pos], ed->len - ed->pos);\n    ed->pos--;\n    ed->len--;\n    ed->buf[ed->len] = '\\0';\n    refresh(ed);\n}\n").unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert!(said.contains("look alike") && !said.contains("the same job, written differently"), "{said}");
}

/// Opposite names are not told, unless the code is the same.
#[test]
fn duplicates_does_not_tell_opposite_names_unless_the_code_is_the_same() {
    let body = |name: &str, constant: i32| format!("static int {name}(int x) {{\n    int a = x + 1;\n    int b = a * 2;\n    int c = b - 3;\n    if (c > 10) c += 5;\n    if (c < 0) c = 0;\n    return c + {constant};\n}}\n");
    for (second, told) in [(222, false), (111, true)] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("codec.c"), format!("{}{}", body("encode", 111), body("decode", second))).unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
        let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
        let families = said.split("The same constants").next().unwrap_or(&said);
        assert_eq!(families.contains("encode") && families.contains("decode") && families.contains("identical"), told, "{said}");
    }
}

/// A list of one element has no comma; a Python tuple of one keeps it.
#[test]
fn a_list_of_one_has_no_comma_but_a_python_tuple_keeps_it() {
    let init = |dir: &std::path::Path| {
        let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir).status().unwrap().success());
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    };
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/Scan.kt"), r##"package demo

private fun indexOfTop(text: String, ch: Char): Int {
    var parens = 0
    var i = 0
    while (i < text.length) {
        val c = text[i]
        when {
            c == '\'' || c == '"' -> {
                i += 1
                continue
            }
            c == ch && parens == 0 -> return i
            c == '(' -> parens++
            c == ')' -> parens--
        }
        i++
    }
    return -1
}

private fun splitTop(text: String, sep: Char): List<String> {
    val out = mutableListOf<String>()
    var start = 0
    var parens = 0
    var i = 0
    while (i < text.length) {
        val c = text[i]
        when {
            c == '\'' || c == '"' -> {
                i += 1
                continue
            }
            c == sep && parens == 0 -> {
                out += text.substring(start, i)
                start = i + 1
            }
            c == '(' -> parens++
            c == ')' -> parens--
        }
        i++
    }
    out += text.substring(start)
    return out
}
"##).unwrap();
    init(dir.path());
    let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert!(said.contains("returns [\"\\\"\"]") && !said.contains("[\"\\\"\",]"), "{said}");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.py"), "def first(items):\n    total = 0\n    for it in items:\n        total += it * 2\n    if total > 100:\n        total -= 5\n    out = (total,)\n    total += 1\n    return out, total\n\ndef second(items):\n    total = 0\n    for it in items:\n        total += it * 2\n    if total > 100:\n        total -= 5\n    out = total\n    total += 1\n    return out, total\n").unwrap();
    init(dir.path());
    let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert!(said.contains(",)") && (said.contains("returns (") || said.contains("(total,)")), "{said}");
}

/// Pieces inside a statement that differs are all counted, and a condition
/// only one side tests is named first.
#[test]
fn duplicates_counts_the_pieces_of_a_statement_that_differs() {
    let init = |dir: &std::path::Path| {
        let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir).status().unwrap().success());
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    };
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("seed.py"), "def create_story(admin_id):\n    existing = find_one(slug=\"story\")\n    if existing:\n        return existing\n    story = make({\n        \"name\": \"Story\", \"slug\": \"story\", \"singular\": \"Story\", \"plural\": \"Stories\",\n        \"description\": \"blog posts\", \"icon\": \"book\", \"menu_position\": 5,\n        \"hierarchical\": False, \"comments\": False, \"revisions\": True,\n        \"is_system\": True, \"supports\": [\"thumbnail\", \"excerpt\"],\n        \"rest_base\": \"stories\", \"capability\": \"story\",\n    })\n    return save(story)\n\ndef create_event(admin_id):\n    existing = find_one(slug=\"event\")\n    if existing:\n        return existing\n    event = make({\n        \"name\": \"Event\", \"slug\": \"event\", \"singular\": \"Event\", \"plural\": \"Events\",\n        \"description\": \"blog comments\", \"icon\": \"calendar\", \"menu_position\": 6,\n        \"hierarchical\": False, \"comments\": True, \"revisions\": True,\n        \"is_system\": False, \"supports\": [\"thumbnail\", \"comments\", \"tags\"],\n        \"rest_base\": \"events\", \"capability\": \"event\",\n    })\n    return save(event)\n").unwrap();
    init(dir.path());
    let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert!(said.contains("\"story\" / \"event\"") && said.contains("more in these statements") && !said.contains("they differ by \"story\" / \"event\";"), "{said}");
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src/main/java/probe")).unwrap();
    std::fs::write(dir.path().join("src/main/java/probe/A.java"), "package probe;\nclass AuditService {\n  public String list(Pageable pageable, String from, String to) {\n    if (pageable == null || pageable.getSort().stream().anyMatch(o -> !FIELDS.contains(o.getProperty()))\n            || (from != null && to != null && from.compareTo(to) > 0)) {\n      throw new RuntimeException(\"Invalid audit pagination, sort, or date range\");\n    }\n    Sort sort = pageable.getSort().isSorted() ? pageable.getSort() : Sort.by(\"occurredAt\");\n    if (sort.getOrderFor(\"id\") == null) sort = sort.and(Sort.by(\"id\"));\n    Pageable safe = PageRequest.of(pageable.getPageNumber(), Math.min(100, pageable.getPageSize()), sort);\n    return safe.toString();\n  }\n  static final java.util.List<String> FIELDS = java.util.List.of(\"occurredAt\");\n}\nclass LoanService {\n  public String normalize(Pageable pageable) {\n    if (pageable.getSort().stream().anyMatch(o -> !FIELDS.contains(o.getProperty()))) {\n      throw new RuntimeException(\"Unsupported loan sort field\");\n    }\n    Sort sort = pageable.getSort().isSorted() ? pageable.getSort() : Sort.by(\"borrowedAt\");\n    if (sort.getOrderFor(\"id\") == null) sort = sort.and(Sort.by(\"id\"));\n    Pageable safe = PageRequest.of(pageable.getPageNumber(), Math.min(100, pageable.getPageSize()), sort);\n    return safe.toString();\n  }\n  static final java.util.List<String> FIELDS = java.util.List.of(\"borrowedAt\");\n}\ninterface Pageable { Sort getSort(); int getPageNumber(); int getPageSize(); }\ninterface Sort { boolean isSorted(); Object getOrderFor(String s); Sort and(Sort o); static Sort by(String s) { return null; } }\nclass PageRequest { static Pageable of(int a, int b, Sort s) { return null; } }\n").unwrap();
    init(dir.path());
    let (_, said) = sci(dir.path(), &["duplicates"]);
    assert!(said.contains("also tests `pageable == null`"), "{said}");
}

/// A part names the entry that holds it, not the one just above it.
#[test]
fn a_part_names_the_entry_that_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let code = "class Alpha:\n    def helper(self, x):\n        total = 0\n        for item in x:\n            total += item * 2 + 1\n        return total\n\n    def main(self, rows):\n        kept = [r for r in rows if r > 0]\n        return self.helper(kept) + len(kept)\n\n\nclass Beta:\n    def helper(self, x):\n        total = 0\n        for item in x:\n            total += item * 2 + 1\n        return total\n\n    def main(self, rows):\n        kept = [r for r in rows if r > 0]\n        return self.helper(kept) + len(kept)\n";
    std::fs::write(dir.path().join("s.py"), code).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert!(!said.contains("part of the one above") && said.matches("part of s.py:1").count() == 2, "{said}");
}

/// Parts of a copy: the places to merge and what they save count each one once.
#[test]
fn duplicates_says_how_many_of_the_shown_are_parts() {
    let dir = tempfile::tempdir().unwrap();
    let mailers = "<?php\ndeclare( strict_types = 1 );\nclass CodeMailer {\n\tpublic function sendCode( string $email, string $code ): void {\n\t\t$status = $this->deliver( $email, 'code:' . $code );\n\t\tif ( $status !== 'ok' ) {\n\t\t\t$this->logWarning( 'Sending a login code failed' );\n\t\t}\n\t}\n\tprivate function deliver( string $to, string $body ): string { return 'ok'; }\n\tprivate function logWarning( string $m ): void {}\n}\nclass InvitationMailer {\n\tpublic function sendInvitation( string $email, string $url ): bool {\n\t\t$status = $this->deliver( $email, 'invite:' . $url );\n\t\tif ( $status !== 'ok' ) {\n\t\t\t$this->logWarning( 'Sending an invitation failed' );\n\t\t\treturn false;\n\t\t}\n\t\treturn true;\n\t}\n\tprivate function deliver( string $to, string $body ): string { return 'ok'; }\n\tprivate function logWarning( string $m ): void {}\n}\nclass Caller {\n\tpublic function __construct( private CodeMailer $c, private InvitationMailer $i ) {}\n\tpublic function run( string $e ): void {\n\t\t$this->c->sendCode( $e, '123456' );\n\t\t$ok = $this->i->sendInvitation( $e, 'https://example.login' );\n\t\tif ( !$ok ) { throw new RuntimeException( 'invite failed' ); }\n\t}\n}\n";
    std::fs::write(dir.path().join("Mailers.php"), mailers).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert!(said.contains("1 place to merge; 2 shown, 1 of them parts of another; about 4 statements to remove."), "{said}");
}

/// The first 200 at the limit that is the most: asking for 200 again shows no more.
#[test]
fn duplicates_at_the_limit_says_how_to_see_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..210 {
        let body = format!("    total = x + {i}\n    total = total * 2 + 1\n    if total > 10:\n        total -= 3\n    total = total + len(str(total))\n    return total\n");
        std::fs::write(dir.path().join(format!("f{i}.py")), format!("def first_{i}(x):\n{body}\ndef second_{i}(x):\n{body}")).unwrap();
    }
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (_, said) = sci(dir.path(), &["duplicates", "--all", "--limit", "200"]);
    assert!(said.contains("205 places to merge, 200 shown") && said.contains("The first 200 are shown; `sci duplicates <folder>` shows the rest by folder.") && !said.contains("--limit 200 shows more"), "{said}");
}

/// A part of a whole file: the file is held by no name, so its name is not said.
#[test]
fn a_part_of_a_file_prints_the_place_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut code = String::from("package p\n\n");
    for (name, base) in [("first", 0), ("second", 50)] {
        code.push_str(&format!("func {name}(rows []int) int {{\n\ttotal := 0\n"));
        for i in 0..12 {
            code.push_str(&format!("\ttotal += rows[{}] * {} + {}\n", i % 5, i + 2, base + i));
            code.push_str(&format!("\tif total > {} {{ total -= {} }}\n", 100 + i * 7, i + 3));
        }
        code.push_str("\treturn total\n}\n\n");
    }
    std::fs::write(dir.path().join("a.go"), &code).unwrap();
    std::fs::write(dir.path().join("b.go"), &code).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
    let parts: Vec<&str> = said.lines().filter(|l| l.contains("part of a.go:")).collect();
    assert!(!parts.is_empty() && parts.iter().all(|l| !l.contains("  a.go") && !l.contains("(no name)")), "{said}");
    let whole: Vec<&str> = said.lines().filter(|l| (l.contains("a.go:1") || l.contains("b.go:1")) && !l.contains("part of")).collect();
    assert!(whole.iter().any(|l| l.trim() == "a.go:1") && whole.iter().any(|l| l.trim() == "b.go:1") && whole.iter().all(|l| !l.contains("(no name)")), "{said}");
}

/// Twelve of twenty entries written again: a part of the table, told the same by both commands.
#[test]
fn a_strict_part_of_a_table_is_not_the_same_table() {
    let dir = tempfile::tempdir().unwrap();
    let codes: Vec<String> = (0..20).map(|i| format!("code_{i:02}")).collect();
    let list = |name: &str, entries: &[String]| format!("{name} = [\n{}\n]\n", entries.iter().map(|c| format!("    '{c}',")).collect::<Vec<_>>().join("\n"));
    std::fs::write(dir.path().join("a.py"), list("ALL", &codes)).unwrap();
    std::fs::write(dir.path().join("b.py"), list("refused_before_dispatch", &codes[..12])).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let said_sentence = "12 of the 20 entries of `ALL` are written again in `refused_before_dispatch`";
    let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert!(said.contains(&format!("differs: {said_sentence}")) && !said.contains("keep `ALL`"), "{said}");
    let (_, said) = sci(dir.path(), &["audit", "--all"]);
    assert!(said.contains(said_sentence) && !said.contains("The same table in 2 places") && !said.contains("use it below") && !said.contains("import it elsewhere"), "{said}");
}

/// Both sides of what differs, in the words of `duplicates`: `audit` does not
/// stop at the first side, nor say it otherwise.
#[test]
fn audit_tells_both_sides_of_what_differs() {
    let mut shared = String::new();
    for i in 0..10 {
        shared += &format!("\"k{i}\": {i},\n");
    }
    let json_shared = (0..10).map(|i| format!("\"k{i}\": {i}")).collect::<Vec<_>>().join(", ");
    let project = |dir: &tempfile::TempDir, extra_code: &str, extra_json: &str| {
        std::fs::write(dir.path().join("config.py"), format!("TABLE = {{\n{shared}{extra_code}}}\n")).unwrap();
        let middle = if extra_json.is_empty() { json_shared.clone() } else { format!("{json_shared}, {extra_json}") };
        std::fs::write(dir.path().join("settings.json"), format!("{{\"table\": {{{middle}}}}}\n")).unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    };
    let dir = tempfile::tempdir().unwrap();
    project(&dir, "    \"only_in_code\": 99,\n    \"also_only_in_code\": 98\n", "\"only_in_json\": 97");
    let (_, said) = sci(dir.path(), &["audit", "--all"]);
    assert!(said.contains("differs: only in config.py:1: `also_only_in_code`, `only_in_code`"), "{said}");
    assert!(said.contains("differs: only in settings.json:1: `only_in_json`"), "{said}");
    assert!(!said.contains("; already apart:"), "{said}");
    let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert!(said.contains("differs: only in config.py:1: `also_only_in_code`, `only_in_code`") && said.contains("differs: only in settings.json:1: `only_in_json`"), "{said}");
    // The same table in both: nothing differs, and nothing says so.
    let dir = tempfile::tempdir().unwrap();
    project(&dir, "", "");
    let (_, said) = sci(dir.path(), &["audit", "--all"]);
    assert!(!said.contains("differs:"), "{said}");
}

/// A correction that nothing has judged yet is not left behind.
#[test]
fn an_interrupted_correction_is_taken_back() {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("shop");
    std::fs::create_dir(&at).unwrap();
    let price = "def total_price(rows, rate):\n    total = 0\n    for row in rows:\n        if row['paid']:\n            continue\n        total += row['price'] * row['count']\n    if total > 100:\n        total -= 10\n    return round(total * rate, 2)\n";
    let (a, b) = (price.to_owned(), price.replace("total_price", "invoice_sum"));
    std::fs::write(at.join("__init__.py"), "").unwrap();
    std::fs::write(at.join("a.py"), &a).unwrap();
    std::fs::write(at.join("b.py"), &b).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).current_dir(&at).output().unwrap().status.success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "one"]);
    let read = || ["a.py", "b.py"].map(|f| std::fs::read_to_string(at.join(f)).unwrap());
    let before = [a, b];
    // Passes before any correction, then waits.
    let check = "if test -e ../once; then touch ../judging; sleep 20; else touch ../once; fi";
    for signal in ["-INT", "-TERM", "-KILL"] {
        let (once, judging) = (dir.path().join("once"), dir.path().join("judging"));
        let _ = (std::fs::remove_file(once), std::fs::remove_file(&judging));
        let mut run = Command::new(env!("CARGO_BIN_EXE_sci"));
        let mut run = run.args(["fix", "--all", "--apply", "--check", check]).current_dir(&at).env("XDG_CACHE_HOME", at.join(".cache")).spawn().unwrap();
        let start = Instant::now();
        while !judging.exists() {
            assert!(start.elapsed() < Duration::from_secs(60), "never judged");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_ne!(read(), before, "{signal}: nothing on trial");
        assert!(Command::new("kill").args([signal, &run.id().to_string()]).status().unwrap().success());
        let code = run.wait().unwrap().code();
        if signal != "-KILL" {
            assert_eq!((read(), code), (before.clone(), Some(if signal == "-INT" { 130 } else { 143 })), "{signal}");
            continue;
        }
        assert_ne!(read(), before);
        for command in ["fix", "check", "duplicates"] {
            let (_, said) = sci(&at, &[command]);
            assert!(["a.py, b.py", "a.py", "b.py"].iter().any(|files| said.contains(&format!("was stopped before its change in {files} was judged"))), "{command}: {said}");
        }
        let (_, said) = sci(&at, &["fix", "--apply", "--check", "false"]);
        assert!(said.contains("put back as before it") && read() == before, "{said}");
        assert!(!sci(&at, &["check"]).1.contains("stopped"));
    }
}

/// `sci <tool> --input <file|->` for every tool: `audit` is a command and a tool, and with `--input` it is the tool.
#[test]
fn every_tool_takes_its_input_from_a_file() {
    use std::io::Write;
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    std::fs::write(dir.path().join("util.py"), "def chunk_list(items, size):\n    out = []\n    for i in range(0, len(items), size):\n        out.append(items[i:i + size])\n    return out\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    for (tool, input) in [
        ("find_existing_implementation", "{\"words\": \"split a list into chunks\"}"),
        ("check_diff", "{}"),
        ("find_duplicates", "{}"),
        ("find_callers", "{\"name\": \"chunk_list\"}"),
        ("audit", "{}"),
        ("find_slow_code", "{}"),
    ] {
        std::fs::write(dir.path().join("input.json"), input).unwrap();
        let (code, said) = sci(dir.path(), &[tool, "--input", "input.json"]);
        assert_eq!(code, 0, "{tool}: {said}");
        assert!(serde_json::from_str::<serde_json::Value>(said.trim()).is_ok(), "{tool}: {said}");
    }
    let mut run = Command::new(env!("CARGO_BIN_EXE_sci"))
        .args(["audit", "--input", "-"])
        .current_dir(dir.path())
        .env("XDG_CACHE_HOME", dir.path().join(".cache"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    run.stdin.take().unwrap().write_all(b"{}\n").unwrap();
    let out = run.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && serde_json::from_str::<serde_json::Value>(&said).is_ok_and(|v| v["problems"].is_array()), "{said}");
}

/// A function written again and too short to stop anybody is named all the same.
#[test]
fn check_names_the_small_ones() {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    let few = |name: &str| format!("export function {name}(rows) {{\n  const kept = rows.filter((r) => r.paid);\n  return kept.map((r) => r.price).sort();\n}}\n");
    std::fs::write(dir.path().join("a.js"), few("paid")).unwrap();
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    std::fs::write(dir.path().join("b.js"), few("settled")).unwrap();
    let (_, said) = sci(dir.path(), &["check"]);
    assert!(said.contains("b.js:1  settled  repeats  a.js:1  paid"), "{said}");
    assert!(said.contains("0 to look at, 1 small and 0 more"), "{said}");
    assert!(said.ends_with("sci check --list\n"), "{said}");
    let (code, said) = sci(dir.path(), &["check", "--list"]);
    assert!(code == 0 && said.contains("# b.js\nsame | b.js:1-4 settled ; a.js:1-4 paid"), "{code} {said}");
    assert!(said.contains("A = ") && said.ends_with("That is all that touches these changes: 1.\n"), "{said}");
}

/// A name moved out of a file and still used there is told by `check` first, and stops it.
#[test]
fn check_reports_a_name_nothing_declares_any_more() {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    let put = |path: &str, text: &str| {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    };
    put("src/session/cli.rs", "pub fn page() -> u8 { 1 }\nfn show() -> u8 { page() }\n");
    put("src/memory/format.rs", "pub fn other() -> u8 { 2 }\n");
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    put("src/session/cli.rs", "fn show() -> u8 { page() }\n");
    put("src/memory/format.rs", "pub fn other() -> u8 { 2 }\npub fn page() -> u8 { 1 }\n");
    let (code, said) = sci(dir.path(), &["check"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.starts_with("1 name is used and nothing declares it any more:"), "{said}");
    assert!(said.contains("page  declared until now at src/session/cli.rs:1; now in src/memory/format.rs:2  still used at src/session/cli.rs:1"), "{said}");
    let (code, said) = sci(dir.path(), &["check", "--json"]);
    let answer: serde_json::Value = serde_json::from_str(&said).unwrap();
    assert_eq!(code, 1, "{said}");
    assert_eq!(answer["names"], serde_json::json!([{"path": "src/session/cli.rs", "line": 1, "name": "page", "was": "declared here; now in src/memory/format.rs:2", "declared_file": "src/session/cli.rs", "declared_line": 1}]), "{said}");
    let (code, said) = sci(dir.path(), &["guard"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("1 name is used and nothing declares it any more:") && said.contains("page  declared until now at src/session/cli.rs:1"), "{said}");
    put("src/session/cli.rs", "use crate::memory::format::page;\nfn show() -> u8 { page() }\n");
    let (code, said) = sci(dir.path(), &["check"]);
    assert_eq!(code, 0, "{said}");
    assert!(!said.contains("nothing declares it any more"), "{said}");
}

/// A file deleted in a commit is a changed file at `--base`, for `check` and for `guard` both.
#[test]
fn check_and_guard_report_a_file_deleted_in_a_commit() {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    std::fs::write(dir.path().join("package.json"), "{\"name\":\"f\",\"type\":\"module\"}\n").unwrap();
    std::fs::write(dir.path().join("util.js"), "export function greet(name) {\n  return \"hi \" + name;\n}\n").unwrap();
    std::fs::write(dir.path().join("app.js"), "import { greet } from \"./util.js\";\nconsole.log(greet(\"world\"));\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base"]);
    std::fs::remove_file(dir.path().join("util.js")).unwrap();
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "delete util"]);
    let (code, said) = sci(dir.path(), &["check", "--base", "HEAD~1"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("greet  declared until now at util.js:1  still used at app.js:1"), "{said}");
    assert!(said.contains("in 1 file:") && !said.contains("in 0 files"), "{said}");
    let (code, said) = sci(dir.path(), &["guard", "--base", "HEAD~1"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("greet  declared until now at util.js:1  still used at app.js:1") && said.contains("Nothing else to say of 1 changed file."), "{said}");
}

/// A file moved in a commit tells who was not updated, and not who was.
#[test]
fn check_reports_a_file_moved_in_a_commit_only_to_who_was_not_updated() {
    for updated in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
        std::fs::write(dir.path().join("package.json"), "{\"name\":\"f\",\"type\":\"module\"}\n").unwrap();
        std::fs::write(dir.path().join("util.js"), "export function greet(name) {\n  return \"hi \" + name;\n}\n").unwrap();
        std::fs::write(dir.path().join("app.js"), "import { greet } from \"./util.js\";\nconsole.log(greet(\"world\"));\n").unwrap();
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base"]);
        git(&["mv", "util.js", "lib.js"]);
        if updated {
            std::fs::write(dir.path().join("app.js"), "import { greet } from \"./lib.js\";\nconsole.log(greet(\"world\"));\n").unwrap();
        }
        git(&["add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "move util"]);
        let (code, said) = sci(dir.path(), &["check", "--base", "HEAD~1"]);
        if updated {
            assert_eq!(code, 0, "{said}");
            assert!(!said.contains("nothing declares it any more"), "{said}");
        } else {
            assert_eq!(code, 1, "{said}");
            assert!(said.contains("greet  declared until now at util.js:1; now in lib.js:1  still used at app.js:1"), "{said}");
            assert!(!said.contains("in 0 files"), "{said}");
        }
    }
}

/// The index counts the lines `wc -l` counts, plus one for a last line without
/// its newline, and says 1 file and 1 function as they are.
#[test]
fn index_counts_lines_as_wc_does() {
    for text in ["def add(a, b):\n    return a + b\n", "def add(a, b):\n    return a + b"] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.py"), text).unwrap();
        let (code, said) = sci(dir.path(), &["index"]);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("1 file, 2 lines, 1 function;"), "{said}");
    }
}

/// A name lost in a file this session wrote is said when it is about to stop, once.
#[test]
fn a_name_lost_in_a_turn_is_said_once_at_its_end() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let put = |path: &str, text: &str| std::fs::write(dir.path().join(path), text).unwrap();
    put("app.py", "def page():\n    return 1\n\n\ndef show():\n    return page()\n");
    put("helpers.py", "def other():\n    return 2\n");
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    assert_eq!(sci(dir.path(), &["index"]).0, 0);
    let hook = |call: serde_json::Value| {
        let mut hook = Command::new(env!("CARGO_BIN_EXE_sci"));
        hook.arg("hook").current_dir(dir.path()).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
        let mut hook = hook.spawn().unwrap();
        hook.stdin.take().unwrap().write_all(call.to_string().as_bytes()).unwrap();
        String::from_utf8(hook.wait_with_output().unwrap().stdout).unwrap()
    };
    let write = |session: &str, path: &str, text: &str| {
        let said = hook(serde_json::json!({"hook_event_name": "PreToolUse", "session_id": session, "tool_name": "Write", "tool_input": {"file_path": dir.path().join(path), "content": text}}));
        put(path, text);
        said
    };
    let stop = |session: &str| hook(serde_json::json!({"hook_event_name": "Stop", "session_id": session, "stop_hook_active": false}));
    assert_eq!(write("lost", "app.py", "def show():\n    return page()\n"), "", "before it is written");
    put("helpers.py", "def other():\n    return 2\n\n\ndef page():\n    return 1\n");
    let said = stop("lost");
    assert!(said.contains("\"decision\":\"block\"") && said.contains("page  declared until now at app.py:1; now in helpers.py:5  still used at app.py:2"), "{said}");
    assert_eq!(stop("lost"), "", "said once");
    assert_eq!(write("fixed", "app.py", "from helpers import page\n\n\ndef show():\n    return page()\n"), "", "before it is written");
    assert_eq!(stop("fixed"), "", "imported again");
}

/// A comment preprocessor: only one of the two is ever compiled.
#[test]
fn versions_that_a_build_chooses_are_no_copies() {
    let body = "        int left = width / 2 - 100;\n        int top = height / 4 + 48;\n        for (Button button : buttons) {\n            button.setX(left);\n            button.setY(top);\n            top += button.getHeight() + 4;\n        }\n        context.fill(left, top, left + 200, top + 1, 0xFF00FF00);\n        context.drawText(font, title, width / 2, 15, 0xFFFFFF);\n        return top;\n";
    let class = |parts: &str| format!("package a;\n\nimport java.util.List;\n\npublic class Page {{\n    List<Button> buttons;\n    int width;\n    int height;\n\n{parts}}}\n");
    let old = format!("    // @..1.20.1\n    public int place(Context context, Font font) {{\n{body}    }}\n    // @end\n");
    let new = format!("    // @1.20.2..\n    public int place(Context context, Font font) {{\n        context.begin();\n{body}    }}\n    // @end\n");
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(dir.path()).args(["-c", "user.name=a", "-c", "user.email=a@example.org"]).args(args).output().unwrap().status.success());
    std::fs::write(dir.path().join("Page.java"), class(&old)).unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "one"]);
    let say = |args: &[&str]| sci(dir.path(), args).1;
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    write("Page.java", &class(&(new.clone() + &old)));
    let list = say(&["duplicates", "--list"]);
    let line = list.lines().find(|l| l.contains("Page.java:")).unwrap_or_else(|| panic!("{list}"));
    assert!(line.contains(", alternatives of one build | ") && !line.contains('*'), "{line}");
    assert!(say(&["duplicates", "--all"]).contains(", alternatives of one build\n"));
    for command in ["check", "duplicates", "audit", "guard", "fix"] {
        assert!(!say(&[command]).contains("Page.java:"), "{command}: {}", say(&[command]));
    }
    assert!(!say(&["clean", "--lines"]).contains("Page.java:"), "{}", say(&["clean", "--lines"]));
    // The same code under another name is a copy.
    write("Page.java", &class(&(new.replace("place(", "put(") + &old)));
    assert!(say(&["check"]).contains("Page.java:") && say(&["duplicates"]).contains("Page.java:"), "{}", say(&["check"]));
}

/// At the start of a session the project is read behind it: nobody waits, nothing is said.
#[test]
fn a_session_begins_with_the_reading_of_the_project() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.py"), "def slug(t):\n    return t.lower()\n").unwrap();
    assert!(Command::new("git").args(["init", "-q"]).current_dir(dir.path()).status().unwrap().success());
    let hook = |call: String| {
        let mut hook = Command::new(env!("CARGO_BIN_EXE_sci"));
        hook.arg("hook").current_dir(dir.path()).env("XDG_CACHE_HOME", cache.path()).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
        let mut hook = hook.spawn().unwrap();
        hook.stdin.take().unwrap().write_all(call.as_bytes()).unwrap();
        hook.wait_with_output().unwrap().stdout
    };
    assert!(hook(serde_json::json!({"hook_event_name": "SessionStart", "session_id": "a", "cwd": dir.path()}).to_string()).is_empty());
    let kept = || {
        let homes = std::fs::read_dir(dir.path().join(".git/sci-v4/all")).into_iter().flatten().flatten();
        homes.map(|d| d.path().join("index.bin")).any(|f| f.exists())
    };
    let start = std::time::Instant::now();
    while !kept() {
        assert!(start.elapsed().as_secs() < 60, "never read");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// What a session leaves written twice is said when it is about to stop: once, and nothing of what was there before it.
#[test]
fn what_a_turn_leaves_twice_is_said_once_at_its_end() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let find = |name: &str, table: &str| format!("export function {name}(id) {{\n  const row = db.{table}.find(id);\n  if (row === null) {{\n    throw new Missing('gone');\n  }}\n  return row;\n}}\n");
    let put = |path: &str, text: &str| std::fs::write(dir.path().join(path), text).unwrap();
    put("jobs.js", &find("jobOf", "jobs"));
    put("old.js", &find("oldJobOf", "jobs"));
    assert!(Command::new("git").args(["init", "-q"]).current_dir(dir.path()).status().unwrap().success());
    assert_eq!(sci(dir.path(), &["index"]).0, 0);
    let hook = |call: serde_json::Value| {
        let mut hook = Command::new(env!("CARGO_BIN_EXE_sci"));
        hook.arg("hook").current_dir(dir.path()).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
        let mut hook = hook.spawn().unwrap();
        hook.stdin.take().unwrap().write_all(call.to_string().as_bytes()).unwrap();
        String::from_utf8(hook.wait_with_output().unwrap().stdout).unwrap()
    };
    let stop = |session: &str, active: bool| hook(serde_json::json!({"hook_event_name": "Stop", "session_id": session, "stop_hook_active": active}));
    let write = |session: &str, path: &str, text: &str| {
        let said = hook(serde_json::json!({"hook_event_name": "PreToolUse", "session_id": session, "tool_name": "Write", "tool_input": {"file_path": dir.path().join(path), "content": text}}));
        put(path, text);
        said
    };
    assert_eq!(stop("one", false), "", "nothing was written");
    // Both were there: a change beside them is no reason to speak of them.
    write("one", "old.js", &format!("{}\nexport const LIMIT = 3;\n", find("oldJobOf", "jobs")));
    assert_eq!(stop("one", false), "");
    assert_eq!(write("two", "api.js", &find("findJob", "jobs")), "", "too short to be refused");
    assert_eq!((stop("one", false), stop("two", true)), (String::new(), String::new()));
    let said = stop("two", false);
    assert!(said.contains("\"decision\":\"block\"") && said.contains("`findJob` api.js:1"), "{said}");
    assert_eq!(stop("two", false), "", "said once");
    // Refused, sent again as it is: said once more when the turn ends, never twice.
    let long = |name: &str| find(name, "rows").replace("  return row;", "  row.seen = now();\n  row.count += 1;\n  log(row.name, row.count);\n  return row;");
    put("rows.js", &long("rowById"));
    assert!(write("four", "copy.js", &long("fetchRow")).contains("deny"), "a copy is refused");
    assert_eq!(write("four", "copy.js", &long("fetchRow")), "", "once");
    let said = stop("four", false);
    assert!(said.contains("`fetchRow` copy.js:1") && said.contains("`rowById` rows.js:1"), "{said}");
    assert_eq!((stop("four", false), stop("four", true)), (String::new(), String::new()));
    // Nearly the same: the lines that one side alone has are said, with their side.
    let pages = |name: &str, field: &str, then: &str| format!("export function {name}(source, limit) {{\n  const pages = [];\n  let next = source.first;\n  while (next !== null && pages.length < limit) {{\n    const page = source.load(next);\n    if (page.failed) {{\n      report(page.failed);\n{then}      break;\n    }}\n    pages.push(page.rows.filter((row) => !row.{field}));\n    next = page.after;\n  }}\n  source.close();\n  return pages.flat();\n}}\n");
    put("pages.js", &pages("readPages", "hidden", ""));
    write("five", "cards.js", &pages("readCards", "gone", "      retry(next);\n"));
    let said = stop("five", false);
    let lines = "only in `readCards` (-), only in `readPages` (+):\\n```diff\\n- retry(next);\\n- pages.push(page.rows.filter((row) => !row.gone));\\n+ pages.push(page.rows.filter((row) => !row.hidden));\\n```";
    assert!(said.contains(lines) && said.contains("never dropped") && said.contains("leave both"), "{said}");
    std::fs::create_dir(dir.path().join("migrations")).unwrap();
    write("three", "migrations/m2.js", &find("rowOf", "jobs"));
    write("three", "Jobs.mjs", &format!("// jobs-policy.ts\n{}", find("cardOf", "cards")));
    write("three", "jobs-policy.ts", &find("cardOf", "cards"));
    assert_eq!(stop("three", false), "", "a migration, and what a bundler made");
}

/// Readers called half of what the search of small helpers would have said by itself wrong: it answers who asks, and nobody else.
#[test]
fn a_helper_of_a_few_lines_is_named_to_who_asks_only() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let put = |path: &str, text: &str| std::fs::write(dir.path().join(path), text).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    put("text.py", "import re\n\n\ndef slugify(title):\n    lowered = title.strip().lower()\n    dashed = re.sub(r'[^a-z0-9]+', '-', lowered)\n    return dashed.strip('-')\n");
    put("tags.py", "from text import slugify\n\n\ndef label(tag):\n    return '#' + slugify(tag.name)\n\n\ndef area(w, h):\n    return w * h\n");
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    assert_eq!(sci(dir.path(), &["index"]).0, 0);
    let new = "import re\n\n\ndef publish(post, store, clock):\n    if post.draft:\n        raise ValueError(post.id)\n    lowered = post.title.strip().lower()\n    dashed = re.sub(r'[^a-z0-9]+', '-', lowered)\n    slug = dashed.strip('-')\n    post.published = clock.now()\n    store.save(slug, post)\n    return post\n";
    let hook = |call: serde_json::Value| {
        let mut hook = Command::new(env!("CARGO_BIN_EXE_sci"));
        hook.arg("hook").current_dir(dir.path()).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
        let mut hook = hook.spawn().unwrap();
        hook.stdin.take().unwrap().write_all(call.to_string().as_bytes()).unwrap();
        String::from_utf8(hook.wait_with_output().unwrap().stdout).unwrap()
    };
    let write = serde_json::json!({"hook_event_name": "PreToolUse", "session_id": "one", "tool_name": "Write", "tool_input": {"file_path": dir.path().join("posts.py"), "content": new}});
    assert_eq!(hook(write), "", "before it is written");
    put("posts.py", new);
    assert_eq!(hook(serde_json::json!({"hook_event_name": "Stop", "session_id": "one", "stop_hook_active": false})), "", "at the end of the turn");
    let (code, said) = sci(dir.path(), &["check"]);
    assert!(code == 0 && !said.contains("slugify") && !said.contains("may do"), "{said}");
    let (_, said) = sci(dir.path(), &["check", "--list"]);
    // By whichever part of the list sees it first.
    assert!(said.contains(" publish ; text.py:4-7 slugify"), "{said}");
    let mut find = Command::new(env!("CARGO_BIN_EXE_sci"));
    let mut find = find.args(["find", "--code", "-", "--path", "posts.py"]).current_dir(dir.path()).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    find.stdin.take().unwrap().write_all(new.as_bytes()).unwrap();
    let said = String::from_utf8(find.wait_with_output().unwrap().stdout).unwrap();
    assert!(said.contains("may do these lines of the draft:") && said.contains("slugify"), "{said}");
}

/// A draft read from a file of the project is no answer to itself, wherever it
/// was meant to go; the same code given apart is answered by that file.
#[test]
fn a_draft_read_from_a_file_is_no_answer_to_itself() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let body = |name: &str| format!("def {name}(tags):\n    cleaned = []\n    for tag in tags:\n        cleaned.append(tag.strip().lower())\n    out = []\n    for item in cleaned:\n        if not out:\n            out.append([item, item])\n        elif item == out[-1][0]:\n            out[-1][1] = item\n        else:\n            out.append([item, item])\n    return out\n");
    std::fs::write(dir.path().join("lib.py"), body("normalize_tags")).unwrap();
    std::fs::write(dir.path().join("draft.py"), body("classify_tags")).unwrap();
    for args in [&["find", "--code", "draft.py"][..], &["find", "--code", "draft.py", "--path", "newmod.py"], &["find", "--code", "./draft.py", "--path", "newmod.py"]] {
        let (code, said) = sci(dir.path(), args);
        assert!(code == 0 && said.contains("normalize_tags") && said.contains("lib.py:1") && !said.contains("classify_tags") && !said.contains("draft.py:"), "{args:?}: {said}");
    }
    let mut find = Command::new(env!("CARGO_BIN_EXE_sci"));
    let mut find = find.args(["find", "--code", "-", "--path", "newmod.py"]).current_dir(dir.path()).env("XDG_CACHE_HOME", dir.path().join(".cache")).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    find.stdin.take().unwrap().write_all(body("classify_tags").as_bytes()).unwrap();
    let said = String::from_utf8(find.wait_with_output().unwrap().stdout).unwrap();
    assert!(said.contains("classify_tags") && said.contains("draft.py:1"), "{said}");
}

/// Typed from a folder that holds many projects, a command reads the one it is given and no other.
#[test]
fn a_folder_of_another_project_is_read_as_that_project() {
    let dir = tempfile::tempdir().unwrap();
    let (here, there) = (dir.path().join("here"), dir.path().join("there"));
    let twice = "def total(rows):\n    out = 0\n    for row in rows:\n        if row.ok:\n            out += row.price * row.count\n        else:\n            out -= row.fee\n    return out\n";
    for (at, name) in [(&here, "mine"), (&there, "theirs")] {
        std::fs::create_dir_all(at.join(".git")).unwrap();
        std::fs::create_dir_all(at.join("src")).unwrap();
        std::fs::write(at.join(format!("{name}.py")), twice).unwrap();
        std::fs::write(at.join(format!("src/{name}_too.py")), twice.replace("total", "amount")).unwrap();
        std::fs::write(at.join(format!("src/{name}_three.py")), twice.replace("total", "sum_of")).unwrap();
    }
    let there = there.to_str().unwrap();
    for (from, given) in [(&here, there), (&here, "../there"), (&here, "../there/src"), (&dir.path().to_path_buf(), "there")] {
        let (code, said) = sci(from, &["duplicates", given, "--all"]);
        assert!(code == 0 && said.contains("src/theirs_too.py") && !said.contains("mine"), "{given}: {said}");
    }
    let (_, said) = sci(&here, &["duplicates", "src", "--all"]);
    assert!(said.contains("src/mine_too.py") && !said.contains("theirs"), "{said}");
}

/// Agents and people start it from their home: what is there is not a project, and is not to be read.
#[test]
fn a_home_folder_is_read_by_no_command() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let (home, cache) = (top.join("people/ann"), top.join("cache"));
    let shop = home.join("shop");
    std::fs::create_dir_all(&shop).unwrap();
    let slug = "def slug(t):\n    return t.lower()\n";
    std::fs::write(home.join("private.py"), slug).unwrap();
    std::fs::write(shop.join("a.py"), slug).unwrap();
    let run = |at: &std::path::Path, args: &[&str], input: &str| {
        let mut sci = Command::new(env!("CARGO_BIN_EXE_sci"));
        sci.args(args).current_dir(at).env("HOME", &home).env("XDG_CACHE_HOME", &cache);
        let mut sci = sci.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        // One that answers at once has closed it.
        let _ = sci.stdin.take().unwrap().write_all(input.as_bytes());
        let out = sci.wait_with_output().unwrap();
        (out.status.code().unwrap(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
    };
    let why = format!("sci: {} is your home folder, not a project: nothing was read. Name the project with --repo <folder>, or add --anyway to read all of it\n", home.display());
    let mut commands: Vec<Vec<&str>> = ["index", "check", "check --list", "guard", "audit", "duplicates", "duplicates --list", "clean", "clean --step doubts", "fix", "fix --apply", "unused", "unused --apply", "slow", "slow --list", "slow --run true", "init claude", "callers slug", "find a slug", "audit ."].iter().map(|c| c.split(' ').collect()).collect();
    commands.extend(sci_app::Tool::ALL.map(|t| vec![t.name()]));
    for args in &commands {
        assert_eq!(run(&home, args, "{}"), (2, String::new(), why.clone()), "{args:?}");
    }
    let at = |folder: &std::path::Path| folder.to_str().unwrap().to_owned();
    assert_eq!(run(&shop, &["--repo", &at(&home), "index"], "").2, why, "named, it is the same");
    assert!(run(&top.join("people"), &["index"], "").2.contains("the folder that holds your home folder"));
    assert!(run(&shop, &["--repo", "/", "index"], "").2.starts_with("sci: / is the whole disk"));
    // A client that sees its hook fail would stop the work.
    for call in [serde_json::json!({"hook_event_name": "SessionStart", "session_id": "a", "cwd": home}), serde_json::json!({"hook_event_name": "PreToolUse", "session_id": "a", "cwd": home, "tool_name": "Write", "tool_input": {"file_path": home.join("b.py"), "content": slug}})] {
        assert_eq!(run(&home, &["hook"], &call.to_string()), (0, String::new(), why.clone()));
    }
    assert!(!cache.exists() && !home.join(".mcp.json").exists(), "something was written");
    // What it holds is read when it is meant, and all of it for who insists.
    let found = |at: &std::path::Path, args: &[&str]| {
        let (code, said, wrong) = run(at, args, "");
        assert_eq!(code, 0, "{args:?}: {said}{wrong}");
        serde_json::from_str::<serde_json::Value>(&said).unwrap()["searched"]["files"].clone()
    };
    assert_eq!(found(&shop, &["duplicates", "--json"]), 1);
    assert_eq!(found(&home, &["duplicates", "shop", "--json"]), 1);
    assert_eq!(found(&top, &["--repo", &at(&home), "--anyway", "duplicates", "--json"]), 2);
    // A home kept in git is a project like another.
    assert!(Command::new("git").args(["init", "-q"]).current_dir(&home).status().unwrap().success());
    assert_eq!(found(&home, &["duplicates", "--json"]), 2);
}

/// The four steps, each told from the state that the one before leaves; none of them changes a file.
#[test]
fn an_agent_is_told_how_to_clean() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let git = |args: &[&str]| assert!(Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.org"]).args(args).current_dir(dir.path()).output().unwrap().status.success());
    let tidy = |more: &str| format!("def tidy(rows, limit):\n    out = []\n    for row in rows:\n        name = row['name'].strip().lower()\n        if len(name) > limit or not name:\n            continue\n        out.append((name, row['size'] * 2))\n    out.sort(key=lambda r: r[1])\n    return out[:limit]\n{more}");
    std::fs::write(at("a.py"), tidy("\n\nprint(tidy([], 3))\n")).unwrap();
    std::fs::write(at("b.py"), format!("import sys\n\n\ndef greet(who):\n    return 'hello ' + who\n\n\n{}", tidy("\n\nif sys.argv[1:]:\n    print(greet(sys.argv[1]), tidy([], 4))\n"))).unwrap();
    std::fs::write(at(".gitignore"), ".cache\ndoubts\n").unwrap();
    std::fs::write(at("index.txt"), "# Generated by symbols.py. Do not edit.\ntidy\n").unwrap();
    std::fs::write(at("symbols.py"), "print('# Generated by symbols.py. Do not edit.')\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "first"]);
    let (code, said) = sci(dir.path(), &["clean"]);
    assert!(code == 0 && said.starts_with("You lead this work.") && said.contains("run `sci clean --step reread` and do"), "{said}");
    assert!(said.contains("\n1. 2 copies of 9 lines, 64 %\n   a.py:1-9 tidy\n   b.py:8-16 tidy\n"), "{said}");
    assert!(said.contains("Generated here, by their own headers:\n- index.txt: `symbols.py`\n\n# Step 1"), "{said}");
    let (_, shorter) = sci(dir.path(), &["clean", "--lines"]);
    assert!(shorter.contains("run `sci clean --step reread --lines` and do") && shorter.contains("\n1 | ") && shorter.contains(" | a.py:1-"), "{shorter}");
    let (code, said) = sci(dir.path(), &["clean", "--step", "reread"]);
    assert!(code == 2 && said.contains("nothing has changed since the last commit"), "{said}");
    std::fs::write(at("b.py"), "from a import tidy\n\n\nprint(tidy([], 4))\n").unwrap();
    let (code, said) = sci(dir.path(), &["clean"]);
    assert!(code == 2 && said.contains("b.py is changed and not committed"), "{said}");
    assert!(sci(dir.path(), &["clean", "--step", "reread"]).1.starts_with("Another developer has just changed this repository to write once"));
    let (_, doubts) = sci(dir.path(), &["clean", "--step", "doubts"]);
    assert!(doubts.contains("{\"shared\": \"<file>: ") && !doubts.contains("{what}") && !doubts.contains("{removals}"), "{doubts}");
    std::fs::write(at("doubts"), "{\"shared\": \"a.py: tidy\", \"places\": [\"b.py: tidy\"], \"chance\": 40, \"doubt\": \"a.py prints when it is imported\"}\n").unwrap();
    let (code, said) = sci(dir.path(), &["clean", "--step", "mend", "--doubts", "doubts"]);
    assert!(code == 0 && said.contains("- a.py: tidy (used by b.py: tidy): a.py prints when it is imported\n"), "{said}");
}

/// Copies of unlike lengths are told as a range, and a copy under a decorator the
/// other has not is still told as a copy, with what sets it apart.
#[test]
fn clean_tells_the_range_of_lengths_and_the_decorator() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let git = |args: &[&str]| assert!(Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.org"]).args(args).current_dir(dir.path()).output().unwrap().status.success());
    std::fs::write(at("a.py"), "def process_a(text, mode):\n    cleaned = text.strip().lower()\n    replaced = cleaned.replace(\"_\", \" \")\n    collapsed = \" \".join(replaced.split())\n    trimmed = collapsed.strip(\" .\")\n    if mode == \"upper\":\n        return trimmed.upper()\n    return trimmed\n\n\ndef process_b(text, mode):\n    cleaned = text.strip().lower()\n    replaced = cleaned.replace(\"_\", \" \")\n    collapsed = \" \".join(replaced.split())\n    trimmed = collapsed.strip(\" .\")\n    if mode == \"upper\":\n        return trimmed.upper()\n    if mode == \"title\":\n        return trimmed.title()\n    return trimmed + \"!!\"\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "first"]);
    let (_, said) = sci(dir.path(), &["clean"]);
    assert!(said.contains("1. 2 copies of 8 to 10 lines,"), "{said}");

    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let git = |args: &[&str]| assert!(Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.org"]).args(args).current_dir(dir.path()).output().unwrap().status.success());
    let tidy = |name: &str, mark: &str| format!("{mark}def {name}(rows, limit):\n    out = []\n    for row in rows:\n        name = row['name'].strip().lower()\n        if len(name) > limit or not name:\n            continue\n        out.append((name, row['size'] * 2))\n    out.sort(key=lambda r: r[1])\n    return out[:limit]\n");
    std::fs::write(at("helpers.py"), "def shout(fn):\n    def inner(*args):\n        return fn(*args)\n    return inner\n").unwrap();
    std::fs::write(at("a.py"), format!("from helpers import shout\n\n{}", tidy("tidy", ""))).unwrap();
    std::fs::write(at("b.py"), format!("from helpers import shout\n\n{}", tidy("tidy", "@shout\n"))).unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "first"]);
    let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert!(said.contains("one runs under `@shout`"), "{said}");
    let (_, said) = sci(dir.path(), &["clean"]);
    assert!(said.contains("one runs under `@shout`"), "{said}");
    // Both under the same decorator: nothing sets them apart there.
    std::fs::write(at("a.py"), format!("from helpers import shout\n\n{}", tidy("tidy", "@shout\n"))).unwrap();
    let (_, said) = sci(dir.path(), &["duplicates", "--all"]);
    assert!(!said.contains("one runs under `@shout`"), "{said}");
}

/// What the user has not committed is refused; what git does not know, and what `sci init` wrote, is told and left alone.
#[test]
fn clean_leaves_what_was_there_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let git = |args: &[&str]| assert!(Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.org"]).args(args).current_dir(dir.path()).output().unwrap().status.success());
    let tidy = "def tidy(rows, limit):\n    out = []\n    for row in rows:\n        name = row['name'].strip().lower()\n        if len(name) > limit or not name:\n            continue\n        out.append((name, row['size'] * 2))\n    out.sort(key=lambda r: r[1])\n    return out[:limit]\n";
    let load = "def load(path, seen):\n    rows = {}\n    for line in open(path):\n        key, _, value = line.partition('=')\n        if key in seen or not value:\n            seen.add(key)\n            continue\n        rows[key.strip()] = value.strip()\n    return rows\n";
    std::fs::write(at("a.py"), format!("{tidy}\n\n{load}")).unwrap();
    std::fs::write(at("b.py"), tidy).unwrap();
    std::fs::write(at("CLAUDE.md"), "# Rules\n").unwrap();
    std::fs::write(at(".gitignore"), ".cache\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "first"]);
    assert_eq!(sci(dir.path(), &["init", "claude"]).0, 0);
    std::fs::write(at("wip.py"), load).unwrap();
    let (code, said) = sci(dir.path(), &["clean"]);
    assert!(code == 0 && said.contains("There before this work, in no commit and no part of it: `.claude/settings.json`, `.mcp.json`, `wip.py`, `CLAUDE.md`. Leave these as they are"), "{said}");
    assert!(said.contains("a.py:1-9 tidy\n   b.py:1-9 tidy") && !said.contains("wip.py:") && said.contains("Not in this list: 1 with a copy in a file that is in no commit."), "{said}");
    assert!(!sci(dir.path(), &["clean", "--lines"]).1.contains("wip.py:"));
    let (code, said) = sci(dir.path(), &["clean", "--step", "reread"]);
    assert!(code == 2 && said.contains("nothing has changed since the last commit"), "{said}");
    std::fs::write(at("b.py"), "from a import tidy\n").unwrap();
    for step in ["reread", "doubts"] {
        let (code, said) = sci(dir.path(), &["clean", "--step", step]);
        assert!(code == 0 && said.contains(". There before this work, in no commit") && said.contains("`wip.py`, `CLAUDE.md`. Leave"), "{said}");
    }
    git(&["checkout", "-q", "b.py"]);
    std::fs::write(at("CLAUDE.md"), std::fs::read_to_string(at("CLAUDE.md")).unwrap() + "One more.\n").unwrap();
    let (code, said) = sci(dir.path(), &["clean"]);
    assert!(code == 2 && said.contains("CLAUDE.md is changed and not committed") && !said.contains("--step reread"), "{said}");
}

/// A test that checks production code with its own copy is not work for
/// `clean`, as `fix` already refuses it; with two other copies the family
/// stays, without the test place.
#[test]
fn clean_leaves_a_test_copy_of_the_code_it_checks() {
    let tidy = "def tidy(rows, limit):\n    out = []\n    for row in rows:\n        name = row['name'].strip().lower()\n        if len(name) > limit or not name:\n            continue\n        out.append((name, row['size'] * 2))\n    out.sort(key=lambda r: r[1])\n    return out[:limit]\n";
    let project = |files: &[(&str, &str)]| {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        let git = |args: &[&str]| assert!(Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.org"]).args(args).current_dir(dir.path()).output().unwrap().status.success());
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "first"]);
        dir
    };
    let dir = project(&[("a.py", tidy), ("test_a.py", tidy), (".gitignore", ".cache\n")]);
    let (code, said) = sci(dir.path(), &["clean"]);
    assert!(code == 0 && !said.contains("test_a.py:") && !said.contains("copies of 9 lines"), "{said}");
    let (_, shorter) = sci(dir.path(), &["clean", "--lines"]);
    assert!(!shorter.contains("test_a.py:"), "{shorter}");

    let dir = project(&[("a.py", tidy), ("b.py", tidy), ("test_a.py", tidy), (".gitignore", ".cache\n")]);
    let (code, said) = sci(dir.path(), &["clean"]);
    assert!(code == 0 && said.contains("2 copies of 9 lines") && said.contains("a.py:1-9 tidy") && said.contains("b.py:1-9 tidy"), "{said}");
    assert!(!said.contains("test_a.py:1-9"), "{said}");
}

/// `--json` gives one JSON answer, whether the files are written or only announced.
#[test]
fn init_answers_in_json() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("CLAUDE.md"), "# Rules\n").unwrap();
    let ask = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_sci")).args(args).current_dir(dir.path()).env("XDG_CACHE_HOME", dir.path().join(".cache")).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap_or_else(|why| panic!("{why}: {}", String::from_utf8_lossy(&out.stdout)))
    };
    let files = |a: &str, b: &str| serde_json::json!([{"path": ".mcp.json", "change": a}, {"path": ".claude/settings.json", "change": a}, {"path": "CLAUDE.md", "change": b}]);
    let said = ask(&["init", "claude", "--dry-run", "--json"]);
    assert!(said["dry_run"] == true && said["files"] == files("created", "updated") && said["note"].is_null(), "{said}");
    assert!(!dir.path().join(".mcp.json").exists());
    let said = ask(&["init", "claude", "--json"]);
    assert!(said["dry_run"] == false && said["files"] == files("created", "updated") && dir.path().join(".mcp.json").exists(), "{said}");
    assert_eq!(ask(&["init", "claude", "--dry-run", "--json"])["files"], files("unchanged", "unchanged"));
    assert!(ask(&["init", "codex", "--dry-run", "--json"])["note"].as_str().unwrap().contains("trust it"));
}

/// The list of `sci clean` is followed one line after the other: each id is known, and what sci wrote a moment ago
/// does not stop it. What somebody else changed does.
#[test]
fn corrections_follow_each_other_in_one_file() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let git = |args: &[&str]| assert!(Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.org"]).args(args).current_dir(dir.path()).output().unwrap().status.success());
    let both = |slot: &str, row: &str| format!("import time\n\n\ndef take_{slot}(store, key, owner):\n    entry = store.get(key)\n    if entry is None:\n        store[key] = {{'owner': owner, 'at': time.time()}}\n        return True\n    if entry['owner'] == owner:\n        entry['at'] = time.time()\n        return True\n    return False\n\n\ndef clean_{row}(row):\n    out = {{}}\n    for name, value in row.items():\n        if value is None:\n            continue\n        if isinstance(value, str):\n            value = value.strip()\n        if value == '':\n            continue\n        out[name.lower()] = value\n    return out\n");
    std::fs::create_dir(at("pkg")).unwrap();
    std::fs::write(at("pkg/__init__.py"), "").unwrap();
    std::fs::write(at("pkg/a.py"), both("slot", "row")).unwrap();
    std::fs::write(at("pkg/b.py"), both("seat", "line")).unwrap();
    std::fs::write(at(".gitignore"), ".cache\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "first"]);
    let (_, said) = sci(dir.path(), &["clean", "pkg"]);
    let ids: Vec<&str> = said.lines().filter_map(|l| l.trim().strip_prefix("sci fix 'pkg' --name '")).filter_map(|l| l.split_once('=')).map(|l| l.0).collect();
    assert!(ids.len() == 2 && said.contains("Several `--name` go in one command"), "{said}");
    for (id, name) in ids.iter().zip(["claim", "tidied"]) {
        let (code, said) = sci(dir.path(), &["fix", "pkg", "--apply", "--name", &format!("{id}={name}")]);
        assert!(code == 0 && said.contains("# 1 correction written"), "{said}");
    }
    for name in ["pkg/a.py", "pkg/b.py"] {
        assert!(std::fs::read_to_string(at(name)).unwrap().lines().count() < 12, "{name}");
    }
    git(&["checkout", "-q", "."]);
    git(&["clean", "-fdq", "pkg"]);
    std::fs::write(at("pkg/a.py"), both("slot", "row") + "\n\nLAST = 1\n").unwrap();
    let (_, said) = sci(dir.path(), &["fix", "pkg", "--apply", "--name", &format!("{}=claim", ids[0])]);
    assert!(said.contains("pkg/a.py has changes that are not committed, and not all of them are from sci") && said.contains("# 0 corrections written"), "{said}");
}

/// Every family that `sci fix` counts is shown, with what stops it and the values that its lines do not show.
#[test]
fn what_is_not_corrected_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let file = |tries: u32, slot: &str, config: &str| format!("RETRIES = {tries}\nLOG = []\n\n\ndef {slot}(store, key, owner):\n    for turn in range(RETRIES):\n        entry = store.get(key)\n        if entry is None:\n            store[key] = owner\n            LOG.append((key, owner, turn))\n            return True\n        if entry == owner:\n            LOG.append((key, 'again', turn))\n            return True\n    return False\n\n\ndef {config}(path, fallback):\n    try:\n        with open(path) as f:\n            text = f.read()\n    except FileNotFoundError:\n        LOG.append(('missing', path))\n        return fallback\n    if not text.strip():\n        LOG.append(('empty', path))\n        return fallback\n    return text\n");
    std::fs::write(dir.path().join("a.py"), file(3, "take_slot", "read_config")).unwrap();
    std::fs::write(dir.path().join("b.py"), file(9, "take_seat", "read_profile")).unwrap();
    let (_, said) = sci(dir.path(), &["fix"]);
    let count: usize = said.lines().last().and_then(|l| l.split("; ").last()).and_then(|l| l.split(' ').next()).and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{said}"));
    assert!(count > 0 && said.contains(&format!("\n{count}. ")) && !said.contains(&format!("\n{}. ", count + 1)), "{said}");
    assert!(said.contains("take_slot") && said.contains("read_config"), "{said}");
    assert!(said.contains("   b.py would depend on a.py for a few lines: `sci fix --all` shows it"), "{said}");
}

/// An extraction that removes no lines is not proposed; one that removes some is.
#[test]
fn what_removes_no_lines_is_not_proposed() {
    let pair = |extra: &str| format!("class ThingsController\n  def ship\n    note = build_note.where(active: true)\n    note = note.joins(:thing)\n    note = note.joins(:other)\n    marked = note.where(\"id = ?\", 1)\n    total = marked.count\n    note(total, marked)\n{extra}    deliver(marked)\n  end\n\n  def destroy\n    note = build_note.where(active: true)\n    note = note.joins(:thing)\n    note = note.joins(:other)\n    marked = note.where(\"id = ?\", 2)\n    total = marked.count\n    note(total, marked)\n{extra}    raise(UnknownThing, marked)\n  end\nend\n");
    let shown = |source: &str| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.rb"), source).unwrap();
        let (code, said) = sci(dir.path(), &["fix", "--all", "--json"]);
        assert_eq!(code, 0, "{said}");
        serde_json::from_str::<serde_json::Value>(said.trim()).unwrap_or_else(|why| panic!("{why}: {said}"))
    };
    let no = shown(&pair(""));
    let refused = no["refused"].as_array().unwrap();
    assert!(no["fixes"].as_array().unwrap().is_empty() && no["questions"].as_array().unwrap().is_empty() && refused.iter().any(|r| r["why"].as_str().is_some_and(|w| w.contains("it would not remove lines"))), "{no}");
    let more = "    marked = marked.merge(note)\n    marked = marked.order(:id)\n    total += marked.size\n";
    let yes = shown(&pair(more));
    assert!(!yes["fixes"].as_array().unwrap().is_empty() || !yes["questions"].as_array().unwrap().is_empty(), "{yes}");
}

#[test]
fn repositories_side_by_side_are_said_and_read() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["shop", "stock"] {
        std::fs::create_dir_all(dir.path().join(name).join(".git")).unwrap();
        std::fs::write(dir.path().join(name).join("a.py"), "def slug(t):\n    return t.lower()\n").unwrap();
    }
    let (code, said) = sci(dir.path(), &["duplicates"]);
    assert!(code == 0 && said.contains("holds 2 repositories, read here as one project; for one of them: --repo "), "{said}");
    assert!(!sci(&dir.path().join("shop"), &["duplicates"]).1.contains("repositories"));
}

/// A method of Go says its type before its name: the same body for another type is the same code, as it is in Python.
/// What each takes from its own module is not.
#[test]
fn what_stands_around_a_copy_is_said_where_it_is_told() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let put = |path: &str, text: &str| {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    };
    let go = |of: &str, step: &str| format!("package p\n\ntype {of} struct{{ base int }}\n\nfunc (a *{of}) step(x int) int {{ return {step} }}\n\nfunc (a *{of}) Run(rows []int, limit int) int {{\n\ttotal := a.base\n\tfor _, r := range rows {{\n\t\tif r > limit {{\n\t\t\ttotal += a.step(r)\n\t\t\tkeep(total, r)\n\t\t}}\n\t}}\n\tlog(total)\n\treport(total, limit)\n\treturn total / 2\n}}\n");
    let python = |from: &str, name: &str| format!("from {from} import round_money\n\n\ndef {name}(rows, limit):\n    total = 0\n    for row in rows:\n        if row.price > limit:\n            total += round_money(row.price * row.count)\n            keep(total, row)\n    log(total)\n    report(total, limit)\n    return total\n");
    put("p/a.go", &go("A", "x * 2"));
    put("b.py", &python("legacy.money", "total_a"));
    put("c.py", &python("modern.money", "total_c"));
    put("e/one.ts", "import { ask } from '@/lib/ask';\nexport function one(rows, limit) {\n  let total = 0;\n  for (const row of rows) {\n    if (row.price > limit) total += ask(row.price * row.count);\n  }\n  log(total);\n  report(total, limit);\n  return total;\n}\n");
    put("e/two.ts", "import { ask } from './lib/ask';\nexport function one(rows, limit) {\n  let total = 0;\n  for (const row of rows) {\n    if (row.price > limit) total += ask(row.price * row.count);\n  }\n  log(total);\n  report(total, limit);\n  return total;\n}\n");
    assert!(Command::new("git").args(["init", "-q"]).current_dir(dir.path()).status().unwrap().success());
    let (_, listed) = sci(dir.path(), &["duplicates", "--list"]);
    let line = |of: &str| listed.lines().find(|l| l.contains(of)).unwrap_or_else(|| panic!("{of}: {listed}"));
    assert!(line("b.py:").contains("differs: round_money of legacy.money / round_money of modern.money"), "{listed}");
    assert!(line("e/one.ts:").contains(" same | ") && line("e/one.ts:").ends_with("| if `ask` is the same in both files"), "{listed}");
    let mut session = 0;
    let mut write = |path: &str, text: &str| {
        session += 1;
        let call = serde_json::json!({"hook_event_name": "PreToolUse", "session_id": session.to_string(), "tool_name": "Write", "tool_input": {"file_path": dir.path().join(path), "content": text}});
        let mut hook = Command::new(env!("CARGO_BIN_EXE_sci"));
        hook.arg("hook").current_dir(dir.path()).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
        let mut hook = hook.spawn().unwrap();
        hook.stdin.take().unwrap().write_all(call.to_string().as_bytes()).unwrap();
        String::from_utf8(hook.wait_with_output().unwrap().stdout).unwrap()
    };
    assert!(write("p/c.go", &go("C", "x * 2")).contains("instead of `C.Run`"));
    let other = write("p/c.go", &go("C", "x * x"));
    assert!(other.is_empty() || other.contains("A.step"), "{other}");
    let other = write("d.py", &python("third.money", "total_d"));
    assert!(other.is_empty() || other.contains("round_money of legacy.money / round_money of third.money"), "{other}");
}

/// A file told as not read whole is first shown to its own language: nothing that the project or the shell around it holds
/// runs then.
#[test]
fn asking_a_language_about_a_file_loads_nothing_of_the_project() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let (at, mark) = (dir.path(), dir.path().join("ran"));
    let m = mark.display();
    for name in ["ast.py", "py_compile.py", "sys.py", "sitecustomize.py", "usercustomize.py"] {
        std::fs::write(at.join(name), format!("open('{m}', 'w').write('x')\n")).unwrap();
    }
    std::fs::write(at.join("load.rb"), format!("File.write('{m}', 'x')\n")).unwrap();
    std::fs::write(at.join("Gemfile"), format!("File.write('{m}', 'x')\n")).unwrap();
    std::fs::write(at.join("load.js"), format!("require('fs').writeFileSync('{m}', 'x');\n")).unwrap();
    std::fs::write(at.join("load.php"), format!("<?php file_put_contents('{m}', 'x');\n")).unwrap();
    std::fs::write(at.join("php.ini"), format!("auto_prepend_file={}\n", at.join("load.php").display())).unwrap();
    for (path, before, after) in [
        ("a.py", "def a():\n    return 1\n".to_owned(), format!("open('{m}', 'w').write('x')\n\n\ndef a(:\n    return 1\n")),
        ("a.js", "function a() {\n  return 1;\n}\n".to_owned(), format!("require('fs').writeFileSync('{m}', 'x');\nfunction a( {{\n  return 1;\n}}\n")),
        ("a.rb", "def a\n  1\nend\n".to_owned(), format!("BEGIN {{ File.write('{m}', 'x') }}\ndef a(\n  1\nend\n")),
        ("a.php", "<?php\nfunction a() {\n  return 1;\n}\n".to_owned(), format!("<?php\nfile_put_contents('{m}', 'x');\nfunction a( {{\n  return 1;\n}}\n")),
    ] {
        std::fs::write(at.join(path), before).unwrap();
        let mut hook = Command::new(env!("CARGO_BIN_EXE_sci"));
        hook.arg("hook").current_dir(at).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).env("XDG_CACHE_HOME", at.join(".cache"));
        hook.env("PYTHONPATH", at).env("PYTHONSTARTUP", at.join("ast.py")).env("RUBYLIB", at).env("RUBYOPT", format!("-r{}", at.join("load.rb").display())).env("BUNDLE_GEMFILE", at.join("Gemfile"));
        hook.env("NODE_OPTIONS", format!("--require {}", at.join("load.js").display())).env("NODE_PATH", at).env("PHPRC", at).env("PHP_INI_SCAN_DIR", at);
        let mut child = hook.spawn().unwrap();
        let call = serde_json::json!({"session_id": path, "cwd": at, "tool_input": {"file_path": at.join(path), "content": after}});
        child.stdin.take().unwrap().write_all(call.to_string().as_bytes()).unwrap();
        let said = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
        assert!(!mark.exists(), "{path}: {said}");
        // A slow machine gives no answer in time, and then nothing is said.
        assert!(said.is_empty() || said.contains(&format!("{path} could be read whole before this write")) || said.contains("reading"), "{path}: {said}");
    }
}

/// `sci audit | head`: who reads has closed the pipe.
#[test]
fn a_closed_pipe_is_an_end_and_no_fault() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Command::new("git").args(["init", "-q"]).current_dir(dir.path()).status().unwrap().success());
    let body = "(rows, rate):\n    out = []\n    for row in rows:\n        if row.price > 10 and row.open:\n            out.append(row.price * rate + row.fee)\n        else:\n            out.append(row.fee)\n    total = sum(out)\n    print(total, len(out))\n    return total / max(len(out), 1)\n";
    std::fs::write(dir.path().join("a.py"), format!("def mean_price{body}")).unwrap();
    std::fs::write(dir.path().join("b.py"), format!("def average{body}")).unwrap();
    for args in [&["--help"][..], &["audit", "--all"], &["duplicates", "--all"], &["duplicates", "--list"], &["unused", "--all"], &["slow", "--list"], &["audit", "--json"]] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let mut run = Command::new(env!("CARGO_BIN_EXE_sci"));
        run.args(args).current_dir(dir.path()).env("XDG_CACHE_HOME", dir.path().join(".cache")).stdout(writer).stderr(std::process::Stdio::piped());
        let out = run.spawn().unwrap().wait_with_output().unwrap();
        assert_eq!((out.status.code(), String::from_utf8_lossy(&out.stderr).contains("roken pipe")), (Some(0), false), "{args:?}");
    }
}

/// A folder with one commit, and a function written again since.
fn repeated() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let body = "(rows, rate):\n    out = []\n    for row in rows:\n        if row.price > 10 and row.open:\n            out.append(row.price * rate + row.fee)\n        else:\n            out.append(row.fee)\n    total = sum(out)\n    print(total, len(out))\n    return total / max(len(out), 1)\n";
    std::fs::write(dir.path().join("a.py"), format!("def mean_price{body}")).unwrap();
    for args in [&["init", "-q"][..], &["add", "."], &["-c", "user.name=a", "-c", "user.email=a@b.c", "commit", "-qm", "a"]] {
        assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    }
    std::fs::write(dir.path().join("b.py"), format!("def average{body}")).unwrap();
    dir
}

/// A script that stops on what is found stops as well when its reader took one line.
#[test]
fn a_closed_pipe_changes_nothing_of_the_code() {
    let dir = repeated();
    for args in [&["check"][..], &["check", "--json"], &["guard"], &["guard", "--json"]] {
        let run = |out: std::process::Stdio| {
            let mut run = Command::new(env!("CARGO_BIN_EXE_sci"));
            run.args(args).current_dir(dir.path()).env("XDG_CACHE_HOME", dir.path().join(".git/cache")).stdout(out).stderr(std::process::Stdio::piped());
            run.spawn().unwrap().wait_with_output().unwrap().status.code()
        };
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        assert_eq!([run(writer.into()), run(std::process::Stdio::null())], [Some(1), Some(1)], "{args:?}");
    }
}

#[test]
fn a_refusal_asked_in_json_is_json() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_sci")).args(["init", "vim", "--json"]).current_dir(dir.path()).output().unwrap();
    let said: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((out.status.code(), said["error"].as_str()), (Some(2), Some("unknown agent \"vim\"")));
}

/// An agent's shell leaves the input open, and nobody writes in it.
#[test]
fn mend_does_not_wait_for_what_nobody_gives() {
    let dir = repeated();
    let mend = || {
        let mut run = Command::new(env!("CARGO_BIN_EXE_sci"));
        run.args(["clean", "--step", "mend"]).current_dir(dir.path()).env("XDG_CACHE_HOME", dir.path().join(".git/cache"));
        run.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap()
    };
    let mut child = mend();
    let held = child.stdin.take();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.code() == Some(2) && String::from_utf8_lossy(&out.stderr).contains("--doubts <file>"), "{out:?}");
    drop(held);
    let mut child = mend();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), b"{\"shared\": \"a\", \"places\": [], \"chance\": 10, \"doubt\": \"why\"}\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!String::from_utf8_lossy(&out.stderr).contains("nothing came"), "{out:?}");
}

/// A language that does not answer in time: the files are counted, not passed over.
#[cfg(unix)]
#[test]
fn files_that_had_no_answer_are_counted() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, slow) = (repeated(), tempfile::tempdir().unwrap());
    let program = slow.path().join("python3");
    std::fs::write(&program, "#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path().join("a.py"), "def mean_price(rows:\n    return rows\n").unwrap();
    let path = std::env::join_paths(std::iter::once(slow.path().to_owned()).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap();
    for command in ["check", "guard"] {
        let out = Command::new(env!("CARGO_BIN_EXE_sci")).arg(command).current_dir(dir.path()).env("PATH", &path).env("XDG_CACHE_HOME", dir.path().join(".git/cache")).output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(said.contains("1 file that sci no longer reads whole") && !said.contains("no longer read whole: "), "{command}: {said}");
    }
}

/// The list and what is taken out give the same count, with what falls with others in both.
#[test]
fn the_list_and_the_change_count_alike() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("main.py"), "def _lonely(a):\n    b = _below(a)\n    b += 1\n    b += 2\n    return b\n\n\ndef _below(a):\n    b = a\n    b += 3\n    b += 4\n    return b\n\n\ndef _other(a):\n    b = a\n    b += 5\n    b += 6\n    return b\n\n\nprint(1)\n").unwrap();
    let list = sci(dir.path(), &["unused"]).1;
    assert!(list.contains("Nothing names it: 3 (1 falls with another), 15 lines\n"), "{list}");
    let patch = sci(dir.path(), &["unused", "--patch"]).1;
    assert!(patch.contains("# 3 removed (1 falls with another), 15 lines of their own, 21 lines less in all, 0 whole files; "), "{patch}");
}

/// A name in `module.exports` is told by its entry there, and the id told with
/// it takes that entry out; a name behind the word `export` keeps that word.
#[test]
fn an_entry_in_module_exports_is_told_by_its_entry() {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in [
        ("package.json", "{\"name\": \"demo-lib\", \"version\": \"1.0.0\", \"main\": \"src/index.js\"}\n"),
        ("src/index.js", "module.exports = { hello: () => \"hi\" };\n"),
        ("src/util.js", "function _internal() {\n  return 42;\n}\nfunction run() {\n  return _internal() + 1;\n}\nmodule.exports = {\n  _internal,\n  run,\n};\n"),
        ("src/app.js", "const { run } = require(\"./util\");\nconsole.log(run());\n"),
    ] {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(dir.path()).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
    let patch = sci(dir.path(), &["unused", "--patch"]).1;
    assert!(patch.contains("(only its entry in `module.exports`)"), "{patch}");
    assert!(!patch.contains("only the word `export`"), "{patch}");
    let id = patch.lines().find_map(|l| l.strip_prefix("#   ").and_then(|r| r.split_whitespace().next())).expect("an id in the patch").to_owned();
    let only = sci(dir.path(), &["unused", "--patch", "--only", &id]).1;
    assert!(only.contains("(only its entry in `module.exports`)"), "{only}");
    assert!(only.contains("-  _internal,"), "{only}");
    assert!(!only.contains("# kept, to remove by hand: src/util.js:1 _internal"), "{only}");
    let plain = sci(dir.path(), &["unused"]).1;
    assert!(plain.contains("only its entry in `module.exports` can go"), "{plain}");
    assert!(!plain.contains("only the word `export`"), "{plain}");
    // The word itself, where there is one.
    let word = tempfile::tempdir().unwrap();
    std::fs::write(word.path().join("b.js"), "export function used_here(a) {\n  const b = a + 1;\n  const c = b + 1;\n  return c;\n}\nexport const kept = used_here(1);\n").unwrap();
    std::fs::write(word.path().join("c.js"), "import { kept } from './b.js';\nconsole.log(kept);\n").unwrap();
    let patch = sci(word.path(), &["unused", "--patch"]).1;
    assert!(patch.contains("(only the word `export`)"), "{patch}");
}

/// Each package of a large project is not listed above five answers, and a rate is not said of one.
#[test]
fn packages_are_counted_and_listed_with_all() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["cart", "rows"] {
        let at = dir.path().join("packages").join(name);
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("package.json"), format!("{{\"name\":\"{name}\",\"version\":\"1.0.0\",\"exports\":\"./index.js\"}}")).unwrap();
        std::fs::write(at.join("index.js"), format!("export const {name} = 1;\nfunction lonely(b) {{\n  let a = b;\n  b = a;\n  a = b;\n  return a;\n}}\n")).unwrap();
    }
    let list = |args: &[&str]| sci(dir.path(), args).1;
    let (short, all) = (list(&["unused"]), list(&["unused", "--all"]));
    assert!(short.contains("2 packages are offered to other projects") && !short.contains("packages/cart/package.json") && !short.contains("Of 100"), "{short}");
    assert!(all.contains("packages/cart/package.json: ") && all.contains("packages/rows/package.json: "), "{all}");
}

/// An agent the hook does not know is said on the standard error, with
/// nothing on the standard output and the same end as a known one.
#[test]
fn an_unknown_agent_of_the_hook_is_said() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let hook = |name: &str| {
        let mut hook = Command::new(env!("CARGO_BIN_EXE_sci"));
        hook.arg("hook").arg(name).current_dir(dir.path()).env("XDG_CACHE_HOME", dir.path().join(".cache")).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let mut hook = hook.spawn().unwrap();
        // It may end before it has read: that is no failure.
        let _ = hook.stdin.take().unwrap().write_all(b"{\"x\":1}");
        hook.wait_with_output().unwrap()
    };
    let bogus = hook("bogus");
    assert_eq!(bogus.status.code(), Some(0), "{bogus:?}");
    assert!(bogus.stdout.is_empty(), "{bogus:?}");
    assert_eq!(
        String::from_utf8_lossy(&bogus.stderr),
        "sci: unknown agent \"bogus\" for the hook; known: claude, codex, cursor, opencode, antigravity, muse\n"
    );
    for known in ["claude", "codex", "cursor", "opencode", "antigravity", "muse"] {
        let said = hook(known);
        assert_eq!(said.status.code(), Some(0), "{known}: {said:?}");
        assert!(!String::from_utf8_lossy(&said.stderr).contains("unknown agent"), "{known}: {said:?}");
    }
}

/// "The same work twice, through these functions" was true 8 times in 40 when read: `slow` does not say it.
#[test]
fn work_done_again_through_functions_is_not_told() {
    let py = |call: &str| format!("import yaml\nfrom fastapi import FastAPI\napp = FastAPI()\nclass Store:\n    def __init__(self, path):\n        self.path = path\n    def load(self):\n        return yaml.safe_load(open(self.path).read())\n    def wrap(self):\n        return self.load()\n    def total(self, paths):\n        return [{call} for p in paths]\n@app.get('/x')\ndef page():\n    return Store('a').total(['a', 'b'])\n");
    for call in ["Store(p).wrap()", "self.wrap()"] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.py"), py(call)).unwrap();
        let (_, said) = sci(dir.path(), &["slow", "--all"]);
        assert!(!said.contains("each time with the same arguments"), "{call}: {said}");
    }
}

/// The whole program resolves `fn(e)` inside `run` to the closure given to it:
/// that closure still runs on its click only, not at each key typed.
#[test]
fn a_handler_through_a_wrapper_is_not_run_in_the_loop_that_makes_it() {
    let dir = tempfile::tempdir().unwrap();
    let app = "const $ = (id) => document.getElementById(id);\nconst el = (tag, attrs) => Object.assign(document.createElement(tag), attrs);\nconst run = (fn) => (e) => { Promise.resolve(fn(e)).catch(console.error); };\nlet state = { sessions: [] };\nfunction show(id) { const s = $('scroll'); if (s.scrollHeight - s.scrollTop < 80) s.scrollTop = s.scrollHeight; }\nfunction drawSessions() {\n  const nodes = [];\n  for (const s of state.sessions) {\n    nodes.push(el('button', { onclick: run(() => show(s.id)) }));\n  }\n  $('sessions').replaceChildren(...nodes);\n}\n$('query').addEventListener('input', drawSessions);\n";
    std::fs::write(dir.path().join("app.js"), app).unwrap();
    let (_, said) = sci(dir.path(), &["slow", "--all"]);
    assert!(!said.contains("finish its layout"), "{said}");
    std::fs::write(dir.path().join("app.js"), app.replace("onclick: run(() => show(s.id))", "title: show(s.id)")).unwrap();
    let (_, said) = sci(dir.path(), &["slow", "--all"]);
    assert!(said.contains("finish its layout"), "{said}");
}
