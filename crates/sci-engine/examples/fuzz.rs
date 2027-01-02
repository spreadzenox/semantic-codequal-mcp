//! Real files, damaged on purpose, through everything that reads a file.
//!
//!     fuzz <dir> [seconds] [cases of each file] [first seed]
//!
//! Each worker process says which case it starts; one that crashes, hangs or
//! takes too much memory is named by its parent, which goes on after it. The
//! same seed gives the same text: `fuzz one <file> <seed>` replays a case and
//! `fuzz show <file> <seed>` prints it. `fuzz made` runs the made-up monsters.
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A case slower than this is a finding, whatever its size.
const SLOW: Duration = Duration::from_secs(12);

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n.max(1)
    }
}

const PIECES: &[&str] = &[
    "(", ")", "[", "]", "{", "}", "<", ">", "\"", "'", "`", "\"\"\"", "/*", "*/", "//", "#", "\\", "\n", "\r", "\r\n",
    "\u{feff}", "\0", "é", "日本", "😀", "\u{2028}", "a\u{301}", "\u{fffd}", ";", ":", "::", ",", ".", "..", "...", "->",
    "=>", "=", "==", "?", "?.", "!", "@", "$", "${", "#{", "%w[", "<<EOS\n", "<?php", "?>", "<<<'X'\n", "&", "*", "|",
    "0x", "1e", "1_", "r#\"", "b'", "f\"{", "u8\"", "#if X\n", "#else\n", "#endif\n", "#define A(x) x\n", "\\\n",
    " class ", " def ", " fn ", " func ", " function ", " if ", " else ", " for ", " end\n", " do ", " return ",
    " async ", " await ", " yield ", " lambda ", " match ", " switch ", " case ", " namespace ", " template<", " struct ",
    " enum ", " impl ", " trait ", " interface ", " where ", " type ", " import ", " from ", " new ", " operator ", " this ",
    " self ", " super ", " static ", " var ", " let ", " const ", " public ", " global ", " macro_rules! a ", " goto ",
];
const WRAPS: &[(&str, &str)] = &[
    ("(", ")"), ("[", "]"), ("{", "}"), ("f(", ")"), ("a.b(", ")"), ("<", ">"), ("\"", "\""), ("${", "}"), ("if (x) {", "}"),
    ("() => ", ""), ("- ", ""), ("!", ""), ("not ", ""), ("*", ""), ("&", ""), ("A<", ">"), ("<a>", "</a>"), ("x ? y : ", ""),
    ("lambda: ", ""), ("function(){", "}"), ("begin ", " end"), ("/*", "*/"), ("|", "|"), ("new A(", ")"), ("await ", ""),
];

/// One of `text`'s many damaged forms; `other` lends its pieces.
pub fn damage(text: &str, other: &str, rng: &mut Rng) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for _ in 0..1 + rng.below(4) {
        let n = bytes.len();
        let at = rng.below(n + 1);
        let len = match rng.below(3) {
            0 => rng.below(8),
            1 => rng.below(200),
            _ => rng.below(n / 2 + 1),
        };
        let end = (at + len).min(n);
        match rng.below(16) {
            0 => bytes.truncate(at),
            1 => drop(bytes.drain(at..end)),
            2 => {
                let piece = bytes[at..end].to_vec();
                let to = rng.below(n + 1);
                bytes.splice(to..to, piece);
            }
            3 | 4 => {
                let from = rng.below(other.len() + 1);
                let to = (from + len).min(other.len());
                bytes.splice(at..end.min(at + rng.below(100)), other.as_bytes()[from..to].iter().copied());
            }
            5 => (0..1 + rng.below(20)).for_each(|_| {
                if n > 0 {
                    let i = rng.below(n);
                    bytes[i] ^= 1 << rng.below(8);
                }
            }),
            6..=9 => (0..1 + rng.below(12)).for_each(|_| {
                let i = rng.below(bytes.len() + 1);
                bytes.splice(i..i, PIECES[rng.below(PIECES.len())].bytes());
            }),
            10 | 11 => {
                let (open, close) = WRAPS[rng.below(WRAPS.len())];
                let deep = [3, 60, 700, 5000][rng.below(4)];
                bytes.splice(end..end, close.repeat(deep).into_bytes());
                bytes.splice(at..at, open.repeat(deep).into_bytes());
            }
            12 => {
                // One line, many times.
                let start = bytes[..at].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
                let stop = bytes[at..].iter().position(|b| *b == b'\n').map_or(n, |i| at + i + 1);
                let line = bytes[start..stop].repeat(10 + rng.below(400));
                bytes.splice(start..start, line);
            }
            13 => bytes[at..end].iter_mut().filter(|b| **b == b'\n').for_each(|b| *b = b' '),
            14 => {
                bytes = String::from_utf8_lossy(&bytes).replace('\n', ["\r\n", "\r"][rng.below(2)]).into_bytes();
            }
            _ => {
                // Letters of another script in place of plain ones.
                let from = b"etaoinsr"[rng.below(8)];
                let to = ["é", "ß", "İ", "日", "😀"][rng.below(5)];
                let some = String::from_utf8_lossy(&bytes[at..end]).replace(char::from(from), to);
                bytes.splice(at..end, some.into_bytes());
            }
        }
        bytes.truncate(1_500_000);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Read `text` the way the index does, and hold what comes out to its word.
pub fn read(path: &str, text: &str) -> Option<sci_engine::record::Record> {
    let tree = sci_langs::read(path, text)?;
    if let Err(faults) = tree.check() {
        panic!("contract: {} (node {})", faults[0].reason, faults[0].node);
    }
    for n in &tree.nodes {
        assert!(text.get(n.start as usize..n.end as usize).is_some(), "a node cuts a character: {n:?}");
    }
    for (a, b) in &tree.unread {
        assert!(text.get(*a as usize..*b as usize).is_some(), "an unread zone cuts a character");
    }
    let record = sci_engine::record::compute(path, text, "")?;
    let again = sci_dup::Record::decode(&record.copies).expect("copies decode");
    drop(again);
    Some(record)
}

/// Everything one case goes through. `units` waits for enough files to link.
fn case(path: &str, text: &str, units: &mut Vec<sci_resolve::unit::Unit>) {
    let Some(record) = read(path, text) else { return };
    let bytes = postcard::to_stdvec(&record.unit).expect("plain data");
    let back: sci_resolve::unit::Unit = postcard::from_bytes(&bytes).expect("a unit comes back");
    assert_eq!(back.calls.len(), record.unit.calls.len());
    units.push(record.unit);
    if units.len() >= 12 {
        link(std::mem::take(units));
    }
}

pub fn link(mut units: Vec<sci_resolve::unit::Unit>) {
    let paths: Vec<String> = units.iter().map(|u| u.path.to_string()).collect();
    let paths = paths.iter().map(String::as_str).collect();
    for unit in &mut units {
        unit.module = (sci_resolve::rules::of(unit.lang).module_of)(&unit.path, &paths).into();
    }
    let mut project = sci_resolve::Project::new(units);
    for answers in project.resolve() {
        for answer in answers {
            project.name(&answer.target);
        }
    }
}

/// Texts nobody writes and generators do: `(name, text)`, `smaller` times.
pub fn monsters(extension: &str, smaller: usize) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let head = if extension == "php" { "<?php\n" } else { "" };
    let mut add = |name: &str, text: String| out.push((format!("{name}.{extension}"), format!("{head}{text}")));
    for (open, close) in WRAPS {
        add(&format!("deep {open}"), format!("x = {}y{};\n", open.repeat(50_000 / smaller), close.repeat(50_000 / smaller)));
        add(&format!("open {open}"), format!("x = {}", open.repeat(100_000 / smaller)));
    }
    for (name, one, last) in [
        ("sum", "a + ", "a"), ("text sum", "\"a\" + ", "\"a\""), ("and", "a && b || ", "a"), ("chain", "a.b(c).", "d"),
        ("calls", "f()(", ""), ("list", "1, ", "1"), ("strings", "\"abc\", ", "\"\""), ("index", "a[0]", ""),
        ("generic", "A<B, ", "C"), ("arrows", "a => ", "a"), ("dots", "a.", "a"), ("scopes", "a::", "a"), ("assign", "a = ", "1"),
        ("spaces", "                    ", "a"), ("commas", ",", ""), ("quotes", "\"", ""), ("letters", "abcdefgh", ""), ("pipes", "a | ", "a"),
        ("casts", "(int) ", "a"), ("digits", "1234567890", ""), ("escapes", "\\\\", ""), ("nots", "!", "a"), ("ats", "@a ", "b"),
    ] {
        add(name, format!("x = {}{last};\n", one.repeat(60_000 / smaller)));
        add(&format!("{name} in a list"), format!("x = [{}{last}];\n", one.repeat(60_000 / smaller)));
    }
    let lines = |line: &str, n: usize| line.repeat(n / smaller);
    let body = |text: String| match extension {
        "py" => format!("def f(x, s):\n{}\n", text.lines().map(|l| format!("    {l}\n")).collect::<String>()),
        "rb" => format!("def f(x, s)\n{text}\nend\n"),
        "go" => format!("package a\nfunc f(x int, s int) {{\n{text}\n}}\n"),
        "rs" => format!("fn f(x: i32, s: i32) {{\n{text}\n}}\n"),
        "c" | "cpp" => format!("int f(int x, int s) {{\n{text}\n}}\n"),
        "cs" | "java" => format!("class A {{ int f(int x, int s) {{\n{text}\n}} }}\n"),
        "kt" => format!("fun f(x: Int, s: Int) {{\n{text}\n}}\n"),
        "swift" => format!("func f(x: Int, s: Int) {{\n{text}\n}}\n"),
        "php" => format!("function f($x, $s) {{\n{}\n}}\n", text.replace('x', "$x").replace('s', "$s")),
        _ => format!("function f(x, s) {{\n{text}\n}}\n"),
    };
    for (name, line, n) in [
        ("again", "x = x.next;\n", 20_000), ("twice", "x = f(x, x);\n", 5_000), ("grow", "x = [x, x];\n", 5_000),
        ("replace", "s = s.replace(x, s);\n", 20_000), ("methods", "s.push(x);\n", 60_000),
        ("cross", "x = s;\ns = x;\n", 20_000), ("deep names", "x = x.x.x.x.x.x.x.x.x;\n", 10_000),
    ] {
        add(name, body(lines(line, n)));
    }
    let ladder = match extension {
        "py" => format!("def f(x):\n    if x == 0:\n        x = x.a\n{}", lines("    elif x == 1:\n        x = x.b\n", 10_000)),
        "rb" => format!("def f(x)\nif x == 0\n x = x.a\n{}end\nend\n", lines("elsif x == 1\n x = x.b\n", 10_000)),
        "go" => body(format!("if x == 0 {{ x = x.a }}{}", lines(" else if x == 1 { x = x.b }", 10_000))),
        "rs" => body(format!("if x == 0 {{ x = x.a; }}{}", lines(" else if x == 1 { x = x.b; }", 10_000))),
        _ => body(format!("if (x == 0) {{ x = x.a; }}{}", lines(" else if (x == 1) { x = x.b; }", 10_000))),
    };
    add("ladder", ladder);
    add("functions", (0..20_000 / smaller).map(|i| body(format!("x = g{i}(x);")).replace(" f(", &format!(" f{i}("))).collect());
    add("nothing", String::new());
    add("noise", { let mut r = Rng::new(9); (0..400_000 / smaller).map(|_| char::from(32 + r.below(95) as u8)).collect() });
    add("one line", { let mut r = Rng::new(5); (0..200_000 / smaller).map(|_| PIECES[r.below(PIECES.len())].replace('\n', " ")).collect() });
    out
}

pub const EXTENSIONS: [&str; 16] = ["py", "ts", "tsx", "js", "go", "rs", "c", "cpp", "h", "cs", "java", "kt", "rb", "php", "jsx", "swift"];

fn files(at: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(at).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_symlink() || path.ends_with(".git") {
            continue;
        }
        if path.is_dir() {
            files(&path, out);
        } else if path.metadata().is_ok_and(|m| m.len() < 200_000)
            && sci_langs::lang_of(&path.to_string_lossy(), "").is_some()
        {
            out.push(path);
        }
    }
}

fn text_of(path: &Path) -> String {
    String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).into_owned()
}

/// The text of a case: `seed` alone decides.
fn made(paths: &[PathBuf], path: &Path, seed: u64) -> String {
    let mut rng = Rng::new(seed);
    let ext = path.extension();
    let same: Vec<&PathBuf> = paths.iter().filter(|p| p.extension() == ext).collect();
    let other = same.get(rng.below(same.len())).map_or(String::new(), |p| text_of(p));
    damage(&text_of(path), &other, &mut rng)
}

/// Run the cases asked for on standard input, one `index seed` a line.
fn work(root: &Path) {
    let mut paths = Vec::new();
    files(root, &mut paths);
    let mut units = Vec::new();
    for line in std::io::stdin().lines().map_while(Result::ok) {
        let (index, seed) = line.split_once(' ').expect("index seed");
        let (path, seed) = (&paths[index.parse::<usize>().unwrap()], seed.parse().unwrap());
        let text = made(&paths, path, seed);
        let start = Instant::now();
        case(&path.to_string_lossy(), &text, &mut units);
        println!("{} {}", start.elapsed().as_millis(), text.len());
    }
    if !units.is_empty() {
        link(units);
    }
}

fn main() {
    // On a stack as small as those of the threads that read the index.
    let run = std::thread::Builder::new().stack_size(2 << 20).spawn(command).unwrap().join();
    std::process::exit(i32::from(run.is_err()) * 101);
}

fn command() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize, or: u64| args.get(i).map_or(or, |a| a.parse().expect("a number"));
    match args.first().map(String::as_str) {
        Some("work") => work(Path::new(&args[1])),
        Some("one" | "show") => {
            // The file belongs to a tree given third: other files lend pieces.
            let mut paths = Vec::new();
            files(Path::new(&args[3]), &mut paths);
            let text = made(&paths, Path::new(&args[1]), arg(2, 0));
            if args[0] == "show" {
                print!("{text}");
            } else {
                let mut units = Vec::new();
                case(&args[1], &text, &mut units);
                link(units);
            }
        }
        Some("file") => {
            phases(&args[1], &text_of(Path::new(&args[1])));
        }
        Some("made") => made_up(args.get(1).map(String::as_str)),
        Some(root) => campaign(Path::new(root), arg(1, 60), arg(2, 1), arg(3, 1)),
        None => eprintln!("fuzz <dir> [seconds] [cases of each file] [first seed]"),
    }
}

/// One file, with what each step takes.
pub fn phases(path: &str, text: &str) {
    let mut start = Instant::now();
    let mut done = |what: &str| {
        print!("{what} {:.2} ", start.elapsed().as_secs_f64());
        std::io::stdout().flush().unwrap();
        start = Instant::now();
    };
    let tree = sci_langs::read(path, text).expect("a known language");
    done("tree");
    sci_dup::Record::of(&tree, text);
    done("copies");
    let unit = sci_resolve::read(&tree, text, path, "", false);
    done("unit");
    let parents = tree.parents();
    for f in tree.functions() {
        sci_find::terms::of(&tree, f, &sci_engine::record::name(&tree, &parents, f), text);
    }
    done("terms");
    link(vec![unit]);
    done("link");
    let peak = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak = peak.lines().find_map(|l| l.strip_prefix("VmHWM:")).map_or("", str::trim).to_owned();
    println!("peak {peak}");
}

/// `Err` says how it ended when not well.
fn watched(mut child: std::process::Child, most: Duration) -> Result<Duration, String> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            let mut said = String::new();
            let _ = std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut said);
            let said: Vec<&str> = said.lines().filter(|l| !l.is_empty()).take(3).collect();
            let mut heard = String::new();
            if let Some(mut out) = child.stdout.take() {
                let _ = std::io::Read::read_to_string(&mut out, &mut heard);
            }
            return if status.success() { Ok(start.elapsed()) } else { Err(format!("{status} after {heard}: {}", said.join(" / "))) };
        }
        if start.elapsed() > most {
            let _ = child.kill();
            let _ = child.wait();
            let mut said = String::new();
            if let Some(mut out) = child.stdout.take() {
                let _ = std::io::Read::read_to_string(&mut out, &mut said);
            }
            return Err(format!("hang after: {said}"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn limited(args: &[&str]) -> Command {
    let mut c = Command::new("sh");
    // 6 GB, most of it the stacks of the resolver, never touched.
    c.arg("-c").arg("ulimit -v 6000000; exec \"$0\" \"$@\"").arg(std::env::current_exe().unwrap()).args(args);
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

fn made_up(only: Option<&str>) {
    let dir = std::env::temp_dir().join(format!("monsters-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let todo: Vec<(String, String)> =
        EXTENSIONS.iter().filter(|e| only.is_none_or(|o| o == **e)).flat_map(|e| monsters(e, 1)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let bad = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((name, text)) = todo.get(i) else { return };
                let path = dir.join(format!("{i}.{}", name.rsplit('.').next().unwrap()));
                std::fs::write(&path, text).unwrap();
                let ended = watched(limited(&["file", &path.to_string_lossy()]).spawn().unwrap(), Duration::from_secs(30));
                let _ = std::fs::remove_file(&path);
                match ended {
                    Ok(took) if took < SLOW => continue,
                    Ok(took) => println!("SLOW {name}: {:.1} s for {} bytes", took.as_secs_f64(), text.len()),
                    Err(how) => println!("BAD {name}: {how}"),
                }
                bad.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            });
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
    println!("{} made-up files, {} findings", todo.len(), bad.into_inner());
}

fn campaign(root: &Path, seconds: u64, times: u64, first: u64) {
    let mut paths = Vec::new();
    files(root, &mut paths);
    let todo: Vec<(usize, u64)> =
        (0..times).flat_map(|t| (0..paths.len()).map(move |i| (i, first + t * 1_000_003 + i as u64))).collect();
    // Shuffled: a short run still sees every language.
    let mut order: Vec<usize> = (0..todo.len()).collect();
    let mut rng = Rng::new(first);
    (1..order.len()).rev().for_each(|i| order.swap(i, rng.below(i + 1)));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::atomic::AtomicUsize::new(0);
    let bad = std::sync::atomic::AtomicUsize::new(0);
    let start = Instant::now();
    let run = || {
        while start.elapsed().as_secs() < seconds && next.load(std::sync::atomic::Ordering::Relaxed) < todo.len() {
            let mut child = limited(&["work", &root.to_string_lossy()]).spawn().unwrap();
            let mut ask = child.stdin.take().unwrap();
            let (say, heard) = std::sync::mpsc::channel();
            let out = BufReader::new(child.stdout.take().unwrap());
            std::thread::spawn(move || out.lines().map_while(Result::ok).for_each(|l| drop(say.send(l))));
            // A fresh process now and then: memory kept by one case is not the fault of the next.
            let mut recent = Vec::new();
            for _ in 0..600 {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= todo.len() || start.elapsed().as_secs() >= seconds {
                    break;
                }
                let (file, seed) = todo[order[i]];
                recent.push((file, seed));
                let sent = writeln!(ask, "{file} {seed}").is_ok();
                let answer = if sent { heard.recv_timeout(Duration::from_secs(60)) } else { Err(std::sync::mpsc::RecvTimeoutError::Disconnected) };
                done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let how = match answer {
                    Ok(line) => {
                        let (ms, bytes) = line.split_once(' ').unwrap();
                        if ms.parse::<u128>().unwrap() < SLOW.as_millis() {
                            continue;
                        }
                        println!("SLOW {} {seed}: {ms} ms for {bytes} bytes", paths[file].display());
                        bad.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        continue;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        let _ = child.kill();
                        "hang".to_owned()
                    }
                    Err(_) => String::new(),
                };
                let mut said = String::new();
                let _ = std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut said);
                let said: Vec<&str> = said.lines().filter(|l| !l.is_empty()).take(3).collect();
                let status = child.wait().unwrap();
                println!("BAD {} {seed}: {how} {status}: {}", paths[file].display(), said.join(" / "));
                bad.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                break;
            }
            drop(ask);
            // The last files are linked once the input ends.
            match child.try_wait() {
                Ok(Some(_)) => {}
                _ => {
                    if child.stderr.is_some() {
                        if let Err(how) = watched(child, Duration::from_secs(120)) {
                            println!("BAD while linking the last files of {:?}: {how}", &recent[recent.len().saturating_sub(12)..]);
                            bad.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                }
            }
        }
    };
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) {
            s.spawn(run);
        }
    });
    println!("{} damaged files read, {} findings, {:.0} s", done.into_inner(), bad.into_inner(), start.elapsed().as_secs_f64());
}
