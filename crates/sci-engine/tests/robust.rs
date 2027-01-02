//! What must not happen: a file, an index or a disk that makes the engine fall,
//! wait or lie. The long campaigns are `examples/fuzz.rs` and `bench/v4/robust.py`.
#[allow(dead_code)]
#[path = "../examples/fuzz.rs"]
mod fuzz;

use sci_engine::files::Skipped;
use sci_engine::{Engine, State};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

fn engine(root: &Path, cache: &Path) -> (Engine, State) {
    let engine = Engine::open(root, Some(cache)).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    (engine, state)
}

/// Everything a question is answered from.
fn known((engine, state): &(Engine, State)) -> String {
    let functions = engine.functions(state);
    let docs = 0..functions.docs.len() as sci_find::Doc;
    let words = sci_find::terms::of_words("merge two ranges of numbers");
    let asked = sci_engine::Question { terms: &words, text: "merge two ranges", is_code: false, for_tests: false };
    let near = engine.near(&functions, &asked, 30, |_| true);
    let names: Vec<_> = docs.map(|d| functions.get(d).2.name.clone()).collect();
    let calls: Vec<_> = engine.units(state).iter().map(|u| (u.path.clone(), u.calls.len())).collect();
    let mut families = engine.copies(state, &functions, true);
    engine.prove(&mut families);
    let families: Vec<_> = families.iter().map(|f| (f.chance, &f.why, &f.verdict, f.places.iter().map(|p| (p.path.clone(), p.lines)).collect::<Vec<_>>())).collect();
    format!("{names:?} {near:?} {calls:?} {families:?}")
}

fn sample(files: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..files {
        let text = format!(
            "def merge_{i}(ranges, gap):\n    out = []\n    for a, b in sorted(ranges):\n        \
             if out and a <= out[-1][1] + gap:\n            out[-1][1] = max(b, out[-1][1]) * {}\n        \
             else:\n            out.append([a, b])\n    return out\n\n\ndef use_{i}(x):\n    return merge_{i}(x, {i})\n",
            i % 7
        );
        fs::write(dir.path().join(format!("m{i}.py")), text).unwrap();
    }
    dir
}

/// Threads as small as those that read the index.
fn small(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(2 << 20).spawn(f).unwrap().join().unwrap();
}

#[test]
fn damaged_sources_of_every_language_are_read() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sci-langs/conformance");
    let mut texts: Vec<(String, String)> = fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e != "json" && e != "md"))
        .map(|p| (p.to_string_lossy().into_owned(), fs::read_to_string(p).unwrap()))
        .collect();
    texts.push(("a.py".into(), include_str!("../../../bench/v4/robust.py").into()));
    texts.sort();
    assert!(texts.len() >= 10, "{}", texts.len());
    small(move || {
        for (path, text) in &texts {
            let mut units = Vec::new();
            for seed in 0..6 {
                let text = fuzz::damage(text, text, &mut fuzz::Rng::new(seed));
                units.extend(fuzz::read(path, &text).map(|r| r.unit));
            }
            fuzz::link(units);
        }
    });
}

#[test]
fn monsters_end() {
    let read = |extension| {
        let run = move || {
            for (name, text) in fuzz::monsters(extension, 200) {
                fuzz::read(&name, &text).inspect(|r| fuzz::link(vec![r.unit.clone()]));
            }
        };
        std::thread::Builder::new().stack_size(2 << 20).spawn(run).unwrap()
    };
    for thread in fuzz::EXTENSIONS.map(read) {
        thread.join().unwrap();
    }
    small(|| {
        // Calls that count for none, where an item is waited for.
        fuzz::read("a.rs", "cfg_select! { unix => { f(g()); } }\nfn a() { cfg_select!({ b(c()) }) }\n");
        // The grammar of TSX never comes back from these sixteen bytes.
        let record = fuzz::read("a.tsx", "<e<E/z>{[:o]:}\u{ac}");
        assert!(record.is_none_or(|r| !r.unread.is_empty()));
    });
}

#[test]
fn a_large_file_is_given_in_pieces() {
    // Two bytes a letter: with one more in front, a piece ends inside a letter.
    for front in ["", "#"] {
        let text: String = (0..1_000).map(|i| format!("def f{i}(é):\n    return é + \"{}\"\n", "é".repeat(300))).collect();
        let record = fuzz::read("a.py", &format!("{front}\n{text}")).unwrap();
        assert_eq!((record.functions.len(), record.unread.len()), (1_000, 0));
    }
    // Old line ends: for each comment, the scanner of PHP reads all that follows.
    small(|| {
        let text = format!("<?php\r{}", "// File generated from our specification\r".repeat(36_000));
        let start = sci_uast::fuel::now();
        let tree = sci_langs::read("a.php", &text);
        let took = sci_uast::fuel::now() - start;
        assert!(tree.is_none_or(|t| !t.unread.is_empty()));
        assert!(took.as_secs() < 8, "{took:?}");
    });
}

#[test]
fn a_damaged_index_gives_the_same_answers() {
    let (dir, cache) = (sample(30), tempfile::tempdir().unwrap());
    let truth = known(&engine(dir.path(), cache.path()));
    let mut all = Vec::new();
    let mut stack = vec![cache.path().to_owned()];
    while let Some(at) = stack.pop() {
        match fs::read_dir(&at) {
            Ok(inside) => stack.extend(inside.map(|e| e.unwrap().path())),
            Err(_) if at.extension().is_some_and(|e| e == "bin") => all.push(at),
            Err(_) => {}
        }
    }
    assert_eq!(all.len(), 9, "records, files, index, copies, proofs, theirs, what is laid side by side, close and apart: {all:?}");
    for path in &all {
        for i in 0..12 {
            let mut bytes = fs::read(path).unwrap();
            let at = (bytes.len() * i / 12 + i).min(bytes.len() - 1);
            match i % 3 {
                0 => bytes[at] ^= 1 << (i % 8),
                1 => bytes.truncate(at),
                _ => bytes[at..].iter_mut().take(700).for_each(|b| *b = 0),
            }
            fs::write(path, bytes).unwrap();
            let after = known(&engine(dir.path(), cache.path()));
            assert!(after == truth, "{} damaged at {at} ({i})", path.display());
        }
    }
}

#[test]
fn a_list_after_a_change_is_that_of_a_first_reading() {
    let (dir, cache) = (sample(30), tempfile::tempdir().unwrap());
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sci-langs/conformance");
    for file in fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_file()) {
        for twin in ["a", "b"] {
            fs::create_dir_all(dir.path().join(twin)).unwrap();
            fs::copy(&file, dir.path().join(twin).join(file.file_name().unwrap())).unwrap();
        }
    }
    let list = |cache: &Path| {
        let (engine, state) = engine(dir.path(), cache);
        serde_json::to_string(&engine.list(&state, &engine.functions(&state))).unwrap()
    };
    let first = list(cache.path());
    assert!(first.len() > 1_000);
    assert_eq!(list(cache.path()), first, "nothing changed");
    // A function that goes, one that changes, one that comes, a file that goes, one that comes.
    let source = |n: u32| fs::read_to_string(dir.path().join(format!("m{n}.py"))).unwrap();
    let changes: [(&str, Option<String>); 5] = [
        ("m3.py", Some(source(3).split("\n\n\n").next().unwrap().to_owned())),
        ("m7.py", Some(source(7).replace("max(b,", "min(b,"))),
        ("m9.py", Some(source(9) + "\n\ndef more(xs):\n    kept = {}\n    for x in xs:\n        kept.setdefault(x.name, []).append(x)\n    return kept\n")),
        ("m0.py", None),
        ("m31.py", Some(source(9).replace("_9", "_31"))),
    ];
    for (file, text) in changes {
        let path = dir.path().join(file);
        text.map_or_else(|| fs::remove_file(&path), |text| fs::write(&path, text)).unwrap();
        // A date so close to now is not believed.
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(list(cache.path()) == list(tempfile::tempdir().unwrap().path()), "{file}");
        assert!(list(cache.path()) == list(tempfile::tempdir().unwrap().path()), "{file} again");
    }
}

#[test]
fn an_index_of_another_version_is_not_believed() {
    let (dir, cache) = (sample(5), tempfile::tempdir().unwrap());
    let before = known(&engine(dir.path(), cache.path()));
    let mut homes = fs::read_dir(cache.path()).unwrap().flatten().map(|e| e.path().join("files.bin"));
    let list = homes.find(|p| p.exists()).unwrap();
    let ours = fs::read(&list).unwrap();
    let mut other = ours[..ours.len() - 32].to_vec();
    // The version comes first, its lowest bits before the others.
    other[0] -= 1;
    other.extend(*blake3::hash(&other).as_bytes());
    fs::write(&list, &other).unwrap();
    assert_eq!(known(&engine(dir.path(), cache.path())), before);
    // Not the whole of it: the date of a file just written is not kept.
    assert_eq!(fs::read(&list).unwrap()[..4], ours[..4], "the list is made again");
}

#[test]
fn several_processes_share_an_index_while_files_change() {
    let (dir, cache) = (sample(40), tempfile::tempdir().unwrap());
    let over = AtomicBool::new(false);
    std::thread::scope(|s| {
        // Each thread has a store of its own, like a process.
        let readers: Vec<_> = (0..4)
            .map(|_| {
                s.spawn(|| {
                    while !over.load(Ordering::Relaxed) {
                        let seen = engine(dir.path(), cache.path());
                        assert_eq!(seen.0.functions(&seen.1).docs.len(), 80);
                    }
                })
            })
            .collect();
        for i in 0..40 {
            let path = dir.path().join(format!("m{i}.py"));
            let text = fs::read_to_string(&path).unwrap().replace("gap", "space");
            let new = dir.path().join("new.tmp");
            fs::write(&new, text).unwrap();
            fs::rename(new, path).unwrap();
        }
        over.store(true, Ordering::Relaxed);
        readers.into_iter().for_each(|r| r.join().unwrap());
    });
    let fresh = tempfile::tempdir().unwrap();
    assert_eq!(known(&engine(dir.path(), cache.path())), known(&engine(dir.path(), fresh.path())));
}

#[test]
fn what_is_not_a_plain_text_is_named_and_waits_for_nothing() {
    let (dir, cache) = (sample(1), tempfile::tempdir().unwrap());
    let at = |name: &str| dir.path().join(name);
    assert!(std::process::Command::new("mkfifo").arg(at("pipe.py")).status().unwrap().success());
    std::os::unix::fs::symlink("loop.py", at("loop.py")).unwrap();
    std::os::unix::fs::symlink("/dev/zero", at("zero.py")).unwrap();
    std::os::unix::fs::symlink("..", at("up")).unwrap();
    fs::write(at("large.py"), "x = 1\n".repeat(300_000)).unwrap();
    fs::write(at("mark.py"), b"\xef\xbb\xbfdef marked(a):\r\n    return a + 1\r\n").unwrap();
    fs::write(at("latin.py"), b"def caf\xe9(a):\n    return a\n\ndef after(b):\n    return b\n").unwrap();
    fs::write(at("package.install"), "a.example => etc/a.yml\n").unwrap();
    let (engine, state) = engine(dir.path(), cache.path());
    assert_eq!(state.skipped[&Skipped::NotText], ["package.install"]);
    assert_eq!(state.skipped[&Skipped::NotAFile], ["loop.py", "pipe.py", "zero.py"]);
    assert_eq!(state.skipped[&Skipped::TooLarge], ["large.py"]);
    let functions = engine.functions(&state);
    let names: Vec<_> = (0..functions.docs.len()).map(|d| functions.get(d as u32).2.name.as_str()).collect();
    assert!(names.contains(&"marked") && names.contains(&"after"), "{names:?}");
    assert!(sci_engine::files::text(&at("latin.py")).unwrap().ends_with("return b\n"));
    fs::write(at("sound.py"), b"RIFF\0\0\xe9").unwrap();
    assert_eq!(sci_engine::files::text(&at("sound.py")), Err(Skipped::NotText));
}

/// A stray NUL in otherwise text is a space where it stands: the file is
/// read, its places unmoved. More of them, and it stays not text.
#[test]
fn a_stray_nul_in_text_is_a_space() {
    let (dir, cache) = (sample(2), tempfile::tempdir().unwrap());
    let at = |name: &str| dir.path().join(name);
    fs::write(at("nul.py"), b"def join_key_a(parts):\n    return ''.join(parts)\n\ndef join_key_b(parts):\n    return '\x00'.join(parts)\n").unwrap();
    let (engine, state) = engine(dir.path(), cache.path());
    let functions = engine.functions(&state);
    let names: Vec<_> = (0..functions.docs.len()).map(|d| functions.get(d as u32).2.name.clone()).collect();
    assert!(names.contains(&"join_key_a".to_owned()) && names.contains(&"join_key_b".to_owned()), "{names:?}");
    let text = sci_engine::files::text(&at("nul.py")).unwrap();
    assert!(text.contains("return ' '.join(parts)") && !text.contains('\0'), "{text:?}");
    assert!(!sci_engine::files::binary(b"abc\x00def") && sci_engine::files::binary(b"a\x00b\x00c"));
    fs::write(at("blob.py"), vec![0u8; 100]).unwrap();
    assert_eq!(sci_engine::files::text(&at("blob.py")), Err(Skipped::NotText));
}

#[test]
fn an_index_that_cannot_be_written_answers_all_the_same() {
    let (dir, cache) = (sample(5), tempfile::tempdir().unwrap());
    let truth = known(&engine(dir.path(), cache.path()));
    let file = dir.path().join("a file");
    fs::write(&file, "").unwrap();
    let seen = engine(dir.path(), &file.join("index"));
    assert!(seen.1.report.unsaved);
    assert_eq!(known(&seen), truth);
}

#[test]
fn a_question_in_a_hurry_is_answered_with_what_is_known() {
    let (dir, cache) = (sample(6), tempfile::tempdir().unwrap());
    // A file written less than a tick ago is always read again.
    std::thread::sleep(std::time::Duration::from_millis(30));
    engine(dir.path(), cache.path());
    fs::write(dir.path().join("m0.py"), "def other(a):\n    return a\n").unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh_until(Some(std::time::Instant::now()), |_, _| {}).unwrap();
    assert_eq!(state.late, ["m0.py"]);
    assert_eq!(engine.functions(&state).docs.len(), 12);
    let state = engine.refresh(|_, _| {}).unwrap();
    assert!(state.late.is_empty());
    assert_eq!(engine.functions(&state).docs.len(), 11);
}

#[test]
fn the_list_of_files_follows_every_change_without_asking_git() {
    let (dir, cache) = (sample(2), tempfile::tempdir().unwrap());
    let at = |name: &str| dir.path().join(name);
    let git = |args: &[&str]| {
        let git = std::process::Command::new("git").arg("-C").arg(dir.path()).args(args).status();
        assert!(git.unwrap().success());
    };
    git(&["init", "-q"]);
    fs::create_dir_all(at("empty/below")).unwrap();
    fs::create_dir_all(at("logs")).unwrap();
    fs::write(at("logs/one.log"), "").unwrap();
    fs::write(at(".gitignore"), "*.log\nhidden.py\n").unwrap();
    let text = "def f(a):\n    return a\n";
    let step = |name: &str, change: &dyn Fn(), expected: &[&str]| {
        change();
        // The second time nothing changed: the list comes from memory.
        for _ in 0..2 {
            // Longer than a tick of the clock of the file system.
            std::thread::sleep(std::time::Duration::from_millis(30));
            let state = engine(dir.path(), cache.path()).1;
            let mut found: Vec<_> = state.files.iter().map(|f| f.path.as_str()).collect();
            found.retain(|p| !p.starts_with('m'));
            assert_eq!(found, expected, "{name}");
        }
    };
    step("nothing", &|| {}, &[]);
    step("a file in an empty folder", &|| fs::write(at("empty/below/a.py"), text).unwrap(), &["empty/below/a.py"]);
    step("a file beside ignored ones", &|| fs::write(at("logs/b.py"), text).unwrap(), &["empty/below/a.py", "logs/b.py"]);
    step("an ignored file", &|| fs::write(at("hidden.py"), text).unwrap(), &["empty/below/a.py", "logs/b.py"]);
    step("tracked all the same", &|| git(&["add", "-f", "hidden.py"]), &["empty/below/a.py", "hidden.py", "logs/b.py"]);
    step("another rule", &|| fs::write(at("logs/.gitignore"), "b.py\n").unwrap(), &["empty/below/a.py", "hidden.py"]);
    let replace = || {
        fs::write(at("empty/below/new"), "def g(a):\n    return a\n").unwrap();
        fs::rename(at("empty/below/new"), at("empty/below/a.py")).unwrap();
    };
    step("a file put in place of another", &replace, &["empty/below/a.py", "hidden.py"]);
    step("a folder moved", &|| fs::rename(at("empty"), at("full")).unwrap(), &["full/below/a.py", "hidden.py"]);
    step("a file gone", &|| fs::remove_file(at("full/below/a.py")).unwrap(), &["hidden.py"]);
}
