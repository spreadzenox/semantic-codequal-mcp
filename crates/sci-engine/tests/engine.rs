use sci_engine::Engine;
use std::fs;

fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

#[test]
fn only_what_changed_is_read_again() {
    let dir = project(&[
        ("a.py", "def f(x):\n    return x + 1\n"),
        ("b.py", "import a\na.f(1)\n"),
    ]);
    let cache = tempfile::tempdir().unwrap();
    let open = || Engine::open(dir.path(), Some(cache.path())).unwrap();
    assert_eq!(open().refresh(|_, _| {}).unwrap().report.read, 2);
    assert_eq!(open().refresh(|_, _| {}).unwrap().report.read, 0);
    fs::write(dir.path().join("a.py"), "def g(x):\n    return x + 22\n").unwrap();
    let engine = open();
    let state = engine.refresh(|_, _| {}).unwrap();
    assert_eq!(state.report.read, 1);
    let names: Vec<_> = engine
        .functions(&state)
        .files
        .iter()
        .flat_map(|f| f.1.functions.iter().map(|f| f.name.clone()))
        .collect();
    assert_eq!(names, ["g"]);
}

#[test]
fn a_store_cut_in_the_middle_keeps_the_rest() {
    let files: Vec<(String, String)> = (0..20)
        .map(|i| {
            (
                format!("m{i}.py"),
                format!("def f{i}(x):\n    return x * {i}\n"),
            )
        })
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let dir = project(&files);
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    engine.refresh(|_, _| {}).unwrap();
    let path = cache.path().join("records.bin");
    let whole = fs::read(&path).unwrap();
    fs::write(&path, &whole[..whole.len() - 7]).unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    assert_eq!(state.report.read, 1);
    assert_eq!(engine.functions(&state).docs.len(), 20);
}

#[test]
fn an_unreadable_file_hides_nothing_else() {
    let dir = project(&[
        (
            "bad.py",
            "def broken(:\n  ((((\n\ndef fine(a, b):\n    return a + b\n",
        ),
        ("bin.py", "\0\0\0"),
        ("ok.py", "def ok(): return 1\n"),
    ]);
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    assert_eq!(state.files.len(), 2);
    assert!(functions
        .files
        .iter()
        .any(|(p, f)| p == "bad.py" && !f.unread.is_empty()));
    assert!(functions.files.iter().any(|(p, _)| p == "ok.py"));
}

const RANGES: &str = "def merge_ranges(ranges):
    \"\"\"Join ranges that touch.\"\"\"
    out = []
    for start, end in sorted(ranges):
        if out and start <= out[-1][1]:
            out[-1] = (out[-1][0], max(end, out[-1][1]))
        else:
            out.append((start, end))
    return out
";

const OTHER: &str = "def read_config(path):
    with open(path) as f:
        lines = [line.strip() for line in f if line.strip()]
    return dict(line.split('=', 1) for line in lines)


def slug(title):
    kept = [c.lower() if c.isalnum() else '-' for c in title]
    return ''.join(kept).strip('-')
";

const AGAIN: &str = "def collapse(items):
    result = []
    for lo, hi in sorted(items):
        if result and lo <= result[-1][1]:
            result[-1] = (result[-1][0], max(hi, result[-1][1]))
        else:
            result.append((lo, hi))
    return result
";

#[test]
fn a_draft_finds_what_is_already_there() {
    let dir = project(&[("lib/ranges.py", RANGES), ("lib/other.py", OTHER)]);
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let functions = engine.functions(&engine.refresh(|_, _| {}).unwrap());
    let found = engine.find(&functions, "new.py", AGAIN, 3);
    assert_eq!(found[0].name, "merge_ranges");
    assert!(matches!(
        found[0].compared.as_ref().unwrap().verdict,
        Some(sci_run::Verdict::Equal { .. })
    ));
    assert!(found[0].told > Some(0.0) && found[0].told < Some(1.0));
    let found = engine.find(&functions, "new.py", "merge overlapping ranges", 3);
    assert_eq!((found[0].name.as_str(), found[0].told, found[0].chance), ("merge_ranges", None, None));
    assert!(engine.find(&functions, "new.py", "", 3).is_empty());
}

/// What the outside testers wrote again, as small helpers of other names, and what was there.
/// `{}` is what the draft returns.
const MISSED: [(&str, &str, &str, &str); 3] = [
    ("lib/encoding.py", "want_bytes", WANT_BYTES, "def to_bytes(value):\n    if isinstance(value, str):\n        return value.encode('utf-8')\n    return {}\n"),
    ("lib/tabs.ts", "expandTabs", EXPAND_TABS, TABS_TO_SPACES),
    ("lib/link.ts", "findClosingBracket", FIND_CLOSING, MATCH_BRACKET),
];
const WANT_BYTES: &str = "def want_bytes(s, encoding='utf-8', errors='strict'):
    if isinstance(s, str):
        s = s.encode(encoding, errors)

    return s
";
const EXPAND_TABS: &str = r#"export function expandTabs(line: string, indent = 0) {
  let col = indent;
  let expanded = '';
  for (const char of line) {
    if (char === '\t') {
      const added = 4 - (col % 4);
      expanded += ' '.repeat(added);
      col += added;
    } else {
      expanded += char;
      col++;
    }
  }

  return expanded;
}
"#;
const FIND_CLOSING: &str = r#"export function findClosingBracket(str: string, b: string) {
  // an opening bracket on its own is still unbalanced, so both have to be absent
  if (str.indexOf(b[0]) === -1 && str.indexOf(b[1]) === -1) {
    return -1;
  }

  let level = 0;
  for (let i = 0; i < str.length; i++) {
    if (str[i] === '\\') {
      i++;
    } else if (str[i] === b[0]) {
      level++;
    } else if (str[i] === b[1]) {
      level--;
      if (level < 0) {
        return i;
      }
    }
  }
  if (level > 0) {
    return -2;
  }

  return -1;
}
"#;
const TABS_TO_SPACES: &str = r#"export function tabsToSpaces(input: string, start = 0): string {
  let column = start;
  let out = '';
  for (let i = 0; i < input.length; i++) {
    const ch = input[i];
    if (ch === '\t') {
      const width = 4 - (column % 4);
      out += ' '.repeat(width);
      column += width;
    } else {
      out += ch;
      column++;
    }
  }
  return out;
}
"#;
const MATCH_BRACKET: &str = r#"export function matchBracketIndex(text: string, pair: string): number {
  if (!text.includes(pair[0]) && !text.includes(pair[1])) {
    return -1;
  }
  let depth = 0;
  let i = 0;
  while (i < text.length) {
    const c = text[i];
    if (c === '\\') {
      i += 2;
      continue;
    }
    if (c === pair[0]) {
      depth++;
    } else if (c === pair[1]) {
      depth--;
      if (depth < 0) return i;
    }
    i++;
  }
  return depth > 0 ? -2 : -1;
}
"#;

/// The models say little of some of them; the function there does the same, and is told. A draft
/// that ends another way is not, and the hook does not wait to know.
#[test]
fn a_function_seen_to_do_the_same_is_told() {
    // Enough of a project for words to be worth something.
    let crowd = |ext: &str| {
        let words = ["user", "order", "page", "token", "color", "price", "image", "route", "event", "label"];
        let one = |i: usize| {
            let (a, b) = (words[i % 10], words[i / 10]);
            match ext {
                "py" => format!("def {a}_{b}(s, {b}):\n    if isinstance(s, str) and {b}:\n        return s.encode('{a}') + {b}.{a}\n    return {b}.{a}({i})\n\n\n"),
                _ => format!("export function {a}{b}(text: string, {b}: number) {{\n  let {a} = 0;\n  for (const c of text) {{ if (c === '{b}') {a} += {b}; }}\n  return {a} * {i};\n}}\n\n"),
            }
        };
        (0..100).map(one).collect::<String>()
    };
    let mut raised = Vec::new();
    for (path, name, there, draft) in MISSED {
        let ext = path.rsplit('.').next().unwrap();
        let (new, others) = (format!("new.{ext}"), format!("lib/crowd.{ext}"));
        let told = |draft: &str, hook: bool, written: bool| {
            let mut files = vec![(path, there.to_owned()), (&others, crowd(ext))];
            if written {
                files.push(("lib/written.x", draft.to_owned()));
            }
            let at = format!("lib/written.{ext}");
            let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (if *p == "lib/written.x" { &*at } else { *p }, &**t)).collect();
            let dir = project(&files);
            let engine = Engine::open(dir.path(), None).unwrap();
            let functions = engine.functions(&engine.refresh(|_, _| {}).unwrap());
            let found = if hook { engine.before_writing(&functions, &new, draft, "", 12).remove(0).candidates } else { engine.find(&functions, &new, draft, 12) };
            found.iter().find(|c| c.name == name).and_then(|c| c.told)
        };
        let same = draft.replace("{}", "value");
        assert!(told(&same, false, false) >= Some(0.45), "{name}");
        // Once the draft is in a file of the project, the models see a closer one and say less.
        assert!(told(&same, false, true) >= Some(0.45), "{name}");
        let models = told(&same, true, true);
        assert!(models.is_some() && models != Some(0.45));
        if models < Some(0.45) {
            raised.push(name);
        }
        if name == "want_bytes" {
            assert!(told(&draft.replace("{}", "[value]"), false, true) != Some(0.45));
        }
    }
    assert!(raised.contains(&"want_bytes"), "{raised:?}");
}

#[test]
fn a_change_is_checked_against_the_rest() {
    let dir = project(&[("lib/ranges.py", RANGES), ("lib/other.py", OTHER)]);
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "one"]);
    fs::write(dir.path().join("lib/other.py"), format!("{OTHER}\n\n{AGAIN}")).unwrap();
    // A file that cannot be read whole does not stop the rest.
    fs::write(dir.path().join("broken.py"), "def f(:\n    ((\n").unwrap();
    let engine = Engine::open(dir.path(), None).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let checked = engine.check(&state, &functions, "HEAD", 3).unwrap();
    let written: Vec<_> = checked.written.iter().filter(|w| w.path == "lib/other.py").collect();
    assert_eq!(written.len(), 1);
    assert!(written[0].new);
    assert_eq!(written[0].candidates[0].name, "merge_ranges");
    assert!(checked.unread.iter().any(|(path, _)| path == "broken.py"));
    assert!(engine.check(&state, &functions, "no-such-commit", 3).is_err());
}

#[cfg(feature = "all-languages")]
#[test]
fn functions_are_known_by_what_holds_them() {
    let source = "const load = async (path) => { const text = await read(path); return parse(text); };
export const api = { save: function (x) { store(x); return x; }, 'drop all': () => { clear(); } };
class A { run = () => { this.go(); return 1; }; }
const Card = memo((props) => { const [a, b] = use(props); return a + b; });
list.map((x) => { return x + 1; });
module.exports.close = function () { end(); };
";
    let dir = project(&[("a.js", source)]);
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let functions = engine.functions(&engine.refresh(|_, _| {}).unwrap());
    let names: Vec<_> = functions.files[0].1.functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["load", "save", "run", "Card", "close"]);
}

#[test]
fn a_file_that_only_its_text_tells_is_read() {
    let dir = project(&[("a.inc", "<?php\nfunction f($x) { return $x + 1; }\n"), ("b.inc", "f: 1\n")]);
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    assert_eq!(engine.functions(&state).docs.len(), 1);
}
