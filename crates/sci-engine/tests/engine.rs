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

/// macOS refuses such a name, so no file there has one.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_name_that_is_not_text_is_said_not_read() {
    use std::os::unix::ffi::OsStrExt;
    let dir = project(&[("good.py", "def good():\n    return 1\n")]);
    let bad = std::ffi::OsStr::from_bytes(b"bad\xffname.py");
    fs::write(dir.path().join(bad), "def chunk(xs, n):\n    return xs[:n]\n").unwrap();
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    // The other file is read, the one whose name is not text stays unread.
    assert_eq!(state.files.len(), 1);
    assert!(functions.files.iter().any(|(p, f)| p == "good.py" && f.functions.iter().any(|f| f.name == "good")));
    let lossy = "bad\u{fffd}name.py";
    assert_eq!(state.skipped.get(&sci_engine::files::Skipped::Unreadable).cloned().unwrap_or_default(), [lossy]);
    assert!(state.unread().is_some_and(|said| said.contains(lossy)), "{:?}", state.unread());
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

#[test]
fn a_function_is_found_once_at_its_line() {
    // A whole function and a callback of it anchor at the same line: one answer, the higher figure.
    let bytes = "export function concat(parts: Uint8Array[]): Uint8Array<ArrayBuffer> {\n  const total = parts.reduce((sum, part) => sum + part.byteLength, 0);\n  const out = new Uint8Array(total);\n  let offset = 0;\n  for (const part of parts) {\n    out.set(part, offset);\n    offset += part.byteLength;\n  }\n  return out;\n}\n";
    let draft = "export function mergeAudio(chunks: Float32Array[]): Float32Array {\n  const total = chunks.reduce((sum, part) => sum + part.length, 0);\n  const out = new Float32Array(total);\n  let offset = 0;\n  for (const part of chunks) {\n    out.set(part, offset);\n    offset += part.length;\n  }\n  return out;\n}\n";
    let dir = project(&[("bytes.ts", bytes)]);
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let functions = engine.functions(&engine.refresh(|_, _| {}).unwrap());
    let found = engine.find(&functions, "new.ts", draft, 12);
    let at_line: Vec<_> = found.iter().filter(|c| c.path == "bytes.ts" && c.line == 1).collect();
    assert_eq!(at_line.len(), 1);
    assert_eq!(at_line[0].name, "concat");
    assert!(at_line[0].told > Some(0.3), "{:?}", at_line[0].told);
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
            let found = if hook { engine.before_writing(&functions, &new, draft, 12).remove(0).candidates } else { engine.find(&functions, &new, draft, 12) };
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

/// The same, as the one commit of a repository.
fn committed(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = project(files);
    for args in [&["init", "-q"][..], &["add", "."], &["commit", "-qm", "one"]] {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    dir
}

/// What `check` says that `name` of `path` repeats, once `files` are written, and what is said before the
/// first of them is.
fn repeated(dir: &tempfile::TempDir, files: &[(&str, &str)], name: &str) -> [Vec<String>; 2] {
    let names = |written: &[sci_engine::reuse::Written]| -> Vec<String> {
        let one = written.iter().filter(|w| w.path == files[0].0 && w.name == name);
        one.flat_map(|w| w.candidates.iter().filter(|c| c.likely() >= Some(0.4)).map(|c| c.name.clone())).collect()
    };
    let engine = Engine::open(dir.path(), None).unwrap();
    let functions = engine.functions(&engine.refresh(|_, _| {}).unwrap());
    let before = names(&engine.before_writing(&functions, files[0].0, files[0].1, 3));
    for (path, text) in files {
        fs::write(dir.path().join(path), text).unwrap();
    }
    let state = engine.refresh(|_, _| {}).unwrap();
    let checked = engine.check(&state, &engine.functions(&state), "HEAD", 3).unwrap();
    assert!(checked.written.iter().any(|w| w.name == name), "{name} is not among what changed");
    [names(&checked.written), before]
}

/// Taken for a new file, everything in it would be told as just written, one time in a hundred.
#[test]
fn a_file_that_git_does_not_give_is_not_taken_for_new() {
    let dir = committed(&[("lib/ranges.py", RANGES)]);
    let at = |path: &str| sci_engine::files::at(dir.path(), "HEAD", path).map_err(drop);
    assert_eq!((at("lib/ranges.py"), at("lib/none.py")), (Ok(Some(RANGES.into())), Ok(None)));
    let id = std::process::Command::new("git").arg("-C").arg(dir.path()).args(["rev-parse", "HEAD:lib/ranges.py"]).output().unwrap();
    let id = String::from_utf8(id.stdout).unwrap();
    fs::remove_file(dir.path().join(".git/objects").join(&id[..2]).join(id[2..].trim())).unwrap();
    assert_eq!(at("lib/ranges.py"), Err(()));
}

/// A writer waits for what is there word for word, whatever its names for its own, and for nothing else.
#[test]
fn before_a_write_only_the_same_code_is_looked_for() {
    let dir = project(&[("lib/ranges.py", RANGES), ("lib/other.py", "def shout(text):\n    return text.upper() + '!'\n")]);
    let engine = Engine::open(dir.path(), Some(&dir.path().join("index"))).unwrap();
    let functions = engine.functions(&engine.refresh(|_, _| {}).unwrap());
    let near = AGAIN.replace("= []", "= [0, 1, 2]").replace("sorted(", "reversed(first(");
    let both = format!("{AGAIN}\n\n{}", near.replace("collapse", "unlike") + "\n\ndef more(a, b):\n    while a < b and b % 7:\n        a *= 2\n        b -= a ^ 3\n    return a - b\n");
    let same = engine.same_before_writing(&functions, "lib/spans.py", &both, 2);
    let told = |w: &sci_engine::reuse::Written| (w.name.clone(), w.candidates.first().map(|c| (c.name.clone(), c.same_code(), c.told)));
    let all = engine.before_writing(&functions, "lib/spans.py", &both, 2);
    assert!(same.len() < all.len(), "{:?}", same.iter().map(told).collect::<Vec<_>>());
    assert_eq!(told(&same[0]), told(&all[0]));
    assert_eq!(told(&same[0]).1.map(|c| (c.0, c.1)), Some(("merge_ranges".to_owned(), true)));
    // Its own old text is no copy.
    assert!(engine.same_before_writing(&functions, "lib/ranges.py", &RANGES.replace("= []", "= list()"), 2).is_empty());
}

#[test]
fn an_edit_of_both_is_not_told_that_they_were_alike() {
    let both = [("lib/ranges.py", RANGES), ("lib/spans.py", AGAIN)];
    let told = [vec!["merge_ranges".to_owned()], vec!["merge_ranges".to_owned()]];
    let edit = |text: &str| text.replace("= []", "= list()");
    // One of the two is forgotten.
    assert_eq!(repeated(&committed(&both), &[("lib/spans.py", &edit(AGAIN))], "collapse"), told);
    // The same edit in both: before the first is written nobody knows of the second.
    let ranges = edit(RANGES);
    assert_eq!(repeated(&committed(&both), &[("lib/spans.py", &edit(AGAIN)), ("lib/ranges.py", &ranges)], "collapse"), [vec![], told[1].clone()]);
    // The edit makes the copy.
    let other = "def collapse(items):\n    return len(items)\n";
    assert_eq!(repeated(&committed(&[("lib/ranges.py", RANGES), ("lib/spans.py", other)]), &[("lib/spans.py", AGAIN)], "collapse"), told);
    // A new file; one more function of a name that was there; an old text that cannot be read.
    assert_eq!(repeated(&committed(&[("lib/ranges.py", RANGES)]), &[("lib/spans.py", AGAIN)], "collapse"), told);
    let first = format!("class Lengths:\n    {}", other.replace("\n    ", "\n        "));
    let second = format!("{first}\n\n{AGAIN}");
    assert_eq!(repeated(&committed(&[("lib/ranges.py", RANGES), ("lib/spans.py", &first)]), &[("lib/spans.py", &second)], "collapse"), told);
    assert_eq!(repeated(&committed(&[("lib/ranges.py", RANGES), ("lib/spans.py", "")]), &[("lib/spans.py", AGAIN)], "collapse"), told);
}

/// The words of a function are not less rare for its being in its file: asked before it is written, after,
/// from its file or as a snippet, and by `check`, the chance is one.
#[test]
fn a_chance_is_the_same_before_and_after_a_function_is_written() {
    let dir = committed(&[("lib/ranges.py", RANGES), ("lib/other.py", OTHER), ("lib/new.py", "")]);
    let engine = Engine::open(dir.path(), None).unwrap();
    let find = |path: &str| {
        let functions = engine.functions(&engine.refresh(|_, _| {}).unwrap());
        let found = engine.find(&functions, path, AGAIN, 3);
        let one = found.iter().find(|c| c.name == "merge_ranges").unwrap();
        [one.told.unwrap(), one.chance.unwrap(), one.again.unwrap()]
    };
    let (before, snippet) = (find("lib/new.py"), find("draft.py"));
    // The reader is given the path as well, which a snippet does not have.
    assert!((before[0] - snippet[0]).abs() < 0.02 && before[1..] == snippet[1..], "{before:?} {snippet:?}");
    fs::write(dir.path().join("lib/new.py"), AGAIN).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let checked = engine.check(&state, &engine.functions(&state), "HEAD", 3).unwrap();
    let one = checked.written.iter().find(|w| w.path == "lib/new.py").unwrap().candidates.iter().find(|c| c.name == "merge_ranges").unwrap();
    let checked = [one.told.unwrap(), one.chance.unwrap(), one.again.unwrap()];
    for (how, before, after) in [("from its file", before, find("lib/new.py")), ("as a snippet", snippet, find("draft.py")), ("by check", before, checked)] {
        assert!(before.iter().zip(after).all(|(a, b)| (a - b).abs() < 1e-3), "{how}: {before:?} {after:?}");
    }
}

#[test]
fn a_change_is_checked_against_the_rest() {
    let dir = committed(&[("lib/ranges.py", RANGES), ("lib/other.py", OTHER)]);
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
    let swift = "let shown = users.map { user in\n    let name = user.name\n    return name + user.title\n}\nlet total = { (a: Int) -> Int in\n    let b = a + 1\n    return b * 2\n}\n";
    let (dir, cache) = (project(&[("A.swift", swift)]), tempfile::tempdir().unwrap());
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let functions = engine.functions(&engine.refresh(|_, _| {}).unwrap());
    let names: Vec<_> = functions.files[0].1.functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["total"]);
    let ruby = "class C\n  def index\n    render json: { merch_packets: packets.map { |p| serialize(p) } }\n  end\n  def handlers\n    { save: ->(x) { keep(x) } }\n  end\nend\n";
    let (dir, cache) = (project(&[("a.rb", ruby)]), tempfile::tempdir().unwrap());
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let functions = engine.functions(&engine.refresh(|_, _| {}).unwrap());
    let names: Vec<_> = functions.files[0].1.functions.iter().map(|f| f.name.as_str()).collect();
    // The key names the lambda that is its value, not a block in a call it makes.
    assert_eq!(names, ["index", "handlers", "save"]);
}

#[cfg(feature = "all-languages")]
#[test]
fn a_name_that_only_holds_a_function_is_said_apart() {
    // A callback handed to a call is named by what holds the call, and that
    // name is not a function to call. A name bound to the function itself,
    // or through a wrapper that gives it back, is its own.
    let named = |path: &str, source: &str| {
        let text = sci_engine::pair::Text::read(path, source.to_owned()).unwrap();
        text.tree.functions().map(|f| (text.name(f), text.inside(f))).collect::<Vec<_>>()
    };
    let ts = "export const schema = z.object({ id: z.string() }).refine((data) => { return data.id !== \"\"; });\nexport const direct = (data) => { return data.id !== \"\"; };\nexport const Card = memo((props) => { return props.id; });\nexport const again = useCallback((data) => { return data.id !== \"\"; }, []);\nexport function plain(data) { return data.id !== \"\"; }\nconst holder = register((data) => { return data.id !== \"\"; });\n";
    assert_eq!(
        named("a.ts", ts),
        vec![
            ("schema".to_owned(), Some("schema".to_owned())),
            ("direct".to_owned(), None),
            ("Card".to_owned(), None),
            ("again".to_owned(), None),
            ("plain".to_owned(), None),
            ("holder".to_owned(), Some("holder".to_owned())),
        ],
        "{:?}",
        named("a.ts", ts)
    );
    let py = "def decorator(fn):\n    return fn\n\n\nx = decorator(lambda v: v + 1)\ny = lambda v: v + 2\n";
    assert_eq!(named("a.py", py), vec![("decorator".to_owned(), None), ("x".to_owned(), Some("x".to_owned())), ("y".to_owned(), None)]);
    let rs = "fn run(values: Vec<i32>) -> i32 {\n    let doubled = values.iter().map(|v| v + 1);\n    let inc = |v: i32| v + 1;\n    inc(0) + doubled.count() as i32\n}\n";
    let names = named("a.rs", rs);
    assert!(names.iter().any(|(n, h)| n == "run" && h.as_deref() == Some("run")), "{names:?}");
    assert!(names.iter().any(|(n, h)| n == "inc" && h.is_none()), "{names:?}");
}

#[cfg(feature = "all-languages")]
#[test]
fn a_lambda_in_a_local_is_the_function_that_holds_it() {
    let source = "fn run(only_arg: Option<String>) -> Vec<String> {\n    let only: Option<Vec<String>> =\n        only_arg.map(|s| s.split(',').map(|x| x.trim().to_string()).collect());\n    only.unwrap_or_default()\n}\nfn go() -> i32 {\n    let inc = |x: i32| x + 1;\n    inc(2)\n}\n";
    let dir = project(&[("main.rs", source)]);
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let functions = engine.functions(&engine.refresh(|_, _| {}).unwrap());
    let names: Vec<_> = functions.files[0].1.functions.iter().map(|f| (f.name.clone(), f.name_line)).collect();
    // The fragment stands under `run`, at the line of its declaration, not at its own.
    assert_eq!(names.iter().filter(|(n, l)| n == "run" && *l == 1).count(), 2, "{names:?}");
    assert!(!names.iter().any(|(n, l)| n == "run" && *l == 3), "{names:?}");
    assert!(!names.iter().any(|(n, _)| n == "only"), "{names:?}");
    // A lambda called by the name it is kept in keeps that name, at its own line.
    assert!(names.iter().any(|(n, l)| n == "inc" && *l == 7), "{names:?}");
    // The same through a call with a callback, under `new Promise`: the
    // callback fragment is named at the declaration of `fetchText`.
    let js = "function fetchText(url) {\n  return new Promise((resolve, reject) => {\n    const request = http.get(url, (res) => { resolve(res); });\n    request.once('error', reject);\n  });\n}\n";
    let (dir, cache) = (project(&[("dev.mjs", js)]), tempfile::tempdir().unwrap());
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let functions = engine.functions(&engine.refresh(|_, _| {}).unwrap());
    let names: Vec<_> = functions.files[0].1.functions.iter().map(|f| (f.name.clone(), f.name_line)).collect();
    assert_eq!(names.iter().filter(|(n, l)| n == "fetchText" && *l == 1).count(), 2, "{names:?}");
    assert!(!names.iter().any(|(n, l)| n == "fetchText" && *l == 3), "{names:?}");
}

#[test]
fn a_file_that_only_its_text_tells_is_read() {
    let dir = project(&[("a.inc", "<?php\nfunction f($x) { return $x + 1; }\n"), ("b.inc", "f: 1\n")]);
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    assert_eq!(engine.functions(&state).docs.len(), 1);
}

/// The files read, those of a build or of others, and what is said of the other languages.
fn read_and_left(dir: &std::path::Path) -> (Vec<String>, Vec<String>, Option<String>) {
    use sci_engine::files::Skipped::Vendored;
    let cache = tempfile::tempdir().unwrap();
    let state = Engine::open(dir, Some(cache.path())).unwrap().refresh(|_, _| {}).unwrap();
    let left = state.skipped.get(&Vendored).cloned().unwrap_or_default();
    (state.files.iter().map(|f| f.path.clone()).collect(), left, state.unread())
}

const SCRIPT: &str = "def load(path):\n    return open(path).read()\n";

#[test]
fn a_script_without_an_extension_is_read_and_other_languages_are_counted() {
    let python = format!("#!/usr/bin/env -S uv run --script\n{SCRIPT}");
    let node = "#!/usr/bin/env node\nfunction load(path) {\n  return open(path);\n}\n";
    let files = [
        ("tools/fetch", python.as_str()), ("tools/serve", node), ("tools/deploy", "#!/bin/bash\nset -e\n"), ("LICENSE", "Permission is granted\n"), ("tools/notes", SCRIPT),
        ("lib/main.dart", "void main() {}\n"), ("lib/page.dart", "class Page {}\n"), ("View.qml", "Item {}\n"), ("vendor/x.dart", "void x() {}\n"), ("a.py", SCRIPT),
    ];
    let dir = project(&files);
    let expected = (vec!["a.py".to_owned(), "tools/fetch".into(), "tools/serve".into()], Some("4 files in Dart, QML, Shell".to_owned()));
    let (read, _, other) = read_and_left(dir.path());
    assert_eq!((read, other), expected);
    // The same as git lists them; a file that becomes a script is read.
    assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(dir.path()).status().unwrap().success());
    let (read, _, other) = read_and_left(dir.path());
    assert_eq!((read, other), expected);
    fs::write(dir.path().join("tools/notes"), &python).unwrap();
    assert_eq!(read_and_left(dir.path()).0, ["a.py", "tools/fetch", "tools/notes", "tools/serve"]);
    let clean = project(&[("a.py", SCRIPT), ("LICENSE", "text")]);
    assert_eq!(read_and_left(clean.path()).2, None);
}

#[test]
fn copies_between_scripts_without_an_extension_are_found() {
    let body = "def rows(items, low):\n    out = []\n    for item in items:\n        if item.price > low and item.stock:\n            out.append((item.name.strip(), round(item.price, 2)))\n    out.sort(key=lambda r: r[1])\n    return out\n";
    let script = format!("#!/usr/bin/env python3\n{body}");
    let dir = project(&[("bin/one", &script), ("bin/two", &script)]);
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let found = engine.copies(&state, &engine.functions(&state), true);
    let places: Vec<Vec<&str>> = found.iter().map(|f| f.places.iter().map(|p| p.path.as_str()).collect()).collect();
    assert!(places.contains(&vec!["bin/one", "bin/two"]), "{places:?}");
}

/// Two pages with one script are whole files alike only when their words
/// outside the script are alike too: a title that differs is not told as
/// the same code.
#[test]
fn pages_whose_text_differs_are_not_told_as_the_same_code() {
    let page = |title: &str, body: &str| format!("<!doctype html>\n<html>\n<head>\n<title>{title}</title>\n</head>\n<body>\n<p>{body}</p>\n<script>\ndocument.addEventListener('DOMContentLoaded', () => {{\n    const el = document.getElementById('x')\n    const note = document.getElementById('note')\n    const fmt = new Intl.DateTimeFormat('en', {{ dateStyle: 'medium' }})\n    el.textContent = 'ready'\n    note.textContent = fmt.format(Date.now())\n    document.title = note.textContent\n    console.log(el.textContent)\n    console.log(note.textContent)\n}})\n</script>\n</body>\n</html>\n");
    let rest_of = |files: &[(&str, &str)]| {
        let dir = project(files);
        let cache = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let mut found = engine.copies(&state, &engine.functions(&state), true);
        engine.prove(&mut found);
        found.iter().find(|f| f.level == sci_dup::Level::File && f.places.len() == 2).map(|f| f.why.as_ref().is_some_and(|d| d.rest))
    };
    assert_eq!(rest_of(&[("a.html", &page("Alpha", "first")), ("b.html", &page("Beta", "second"))]), Some(true));
    assert_eq!(rest_of(&[("a.html", &page("Alpha", "first")), ("b.html", &page("Alpha", "first"))]), Some(false));
}

#[test]
fn a_folder_called_bin_is_left_out_beside_what_builds_there() {
    let at = |files: &[&str]| {
        let dir = project(&files.iter().map(|f| (*f, if f.ends_with(".py") { SCRIPT } else { "" })).collect::<Vec<_>>());
        let (read, left, _) = read_and_left(dir.path());
        (read, left)
    };
    let read = |files: &[&str]| at(files).0;
    assert_eq!(read(&["bin/run.py", "obj/a.py"]), ["bin/run.py", "obj/a.py"]);
    assert_eq!(read(&["App/App.csproj", "App/bin/Debug/a.py", "App/obj/b.py", "bin/run.py"]), ["bin/run.py"]);
    assert_eq!(read(&["core/.classpath", "core/bin/a.py", "core/src/a.py"]), ["core/src/a.py"]);
    // Gradle under Eclipse writes in two folders of `bin`; the scripts beside them are the project's.
    assert_eq!(read(&["build.gradle", "bin/main/a.py", "bin/test/a.py", "bin/release.py"]), ["bin/release.py"]);
    assert_eq!(read(&["bin/main/a.py"]), ["bin/main/a.py"]);
    assert!(read(&["target/a.py", "vendor/bin/a.py", "node_modules/x/bin/a.py"]).is_empty());
}

#[test]
fn what_git_ignores_in_bin_is_not_read() {
    let dir = project(&[("bin/run.py", SCRIPT), ("bin/made.py", SCRIPT), (".gitignore", "bin/made.py\n")]);
    assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(dir.path()).status().unwrap().success());
    assert_eq!(read_and_left(dir.path()).0, ["bin/run.py"]);
}

#[test]
fn workflows_and_large_pages_are_in_the_list_of_lines() {
    let step = "      - name: Check who asks\n        run: |\n          role=$(gh api repos/$REPO/collaborators/$ACTOR/permission --jq .role_name)\n          test \"$role\" = admin || exit 1\n          echo \"checked $ACTOR\"\n";
    let flow = |name: &str| format!("name: {name}\njobs:\n  {name}:\n    steps:\n{step}");
    let part = "Item {\n  id: dots\n  SequentialAnimation on opacity { loops: Animation.Infinite }\n  NumberAnimation { from: 0.2; to: 1; duration: 420 }\n  PauseAnimation { duration: 180 }\n}\n";
    let filler: String = (0..20_000).map(|n| format!("Text{n} {{ x: {n} }}\n")).collect();
    let page = format!("{part}{filler}{part}");
    assert!(page.len() > 300_000);
    let dir = project(&[(".github/workflows/a.yml", &flow("build")), (".github/workflows/b.yml", &flow("release")), ("View.qml", &page), ("a.py", SCRIPT)]);
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let list = engine.list(&state, &engine.functions(&state));
    let places: Vec<Vec<&str>> = list.iter().filter_map(|e| if let sci_engine::list::Entry::Repeated(r) = e { Some(r.places.iter().map(|p| p.0.as_str()).collect()) } else { None }).collect();
    assert!(places.contains(&vec![".github/workflows/a.yml", ".github/workflows/b.yml"]), "{places:?}");
    assert!(places.contains(&vec!["View.qml", "View.qml"]), "{places:?}");
}

/// A library copied with its licence is compared with nothing: only our own copies are told.
#[test]
fn copies_in_the_code_of_others_are_not_told() {
    let signed = format!("# Copyright (c) 2015 Denis Moreau\n{RANGES}");
    let dir = project(&[("LICENSE", "Copyright (c) 2026 Ann Lee\n"), ("mesh/LICENSE", "Copyright (c) 2015 Denis Moreau\n"), ("mesh/setup.py", "\n"), ("mesh/a.py", RANGES), ("mesh/b.py", RANGES), ("one.py", &signed), ("x.py", "a = 1\n"), ("y.py", "b = 1\n"), ("z.py", "c = 1\n"), ("v.py", "d = 1\n"), ("w.py", "e = 1\n")]);
    let engine = Engine::open(dir.path(), Some(&dir.path().join(".index"))).unwrap();
    let copies = || {
        let state = engine.refresh(|_, _| {}).unwrap();
        engine.copies(&state, &engine.functions(&state), false).into_iter().filter(|f| f.rank != sci_dup::Rank::Foreign).flat_map(|f| f.places.into_iter().map(|p| p.path)).collect::<std::collections::BTreeSet<_>>()
    };
    assert!(copies().is_empty(), "{:?}", copies());
    fs::write(dir.path().join("x.py"), RANGES).unwrap();
    fs::write(dir.path().join("y.py"), RANGES).unwrap();
    assert_eq!(copies().into_iter().collect::<Vec<_>>(), ["x.py", "y.py"]);
}
