//! Packs the standard libraries that are shipped with sci.
//!
//!     standard <stubs directory> <output of packs/standard.py> <out directory> [<calls.json> [<asked.txt> [language]...]]
//!
//! `calls.json`: `{language: {"module.name": packages that call it}}`, by `examples/uses.rs`.
//! `asked.txt`: `packs/standard/asked.txt`, how people ask for what a documentation says otherwise.
use sci_libs::api::{read, tidy, Entry, Shape, Source};
use sci_uast::Lang;
use std::collections::HashMap;
use std::path::Path;

fn files(dir: &Path, ends: &str) -> Vec<(String, String)> {
    let (mut out, mut stack) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(at) = stack.pop() {
        for path in std::fs::read_dir(at).into_iter().flatten().flatten().map(|e| e.path()) {
            if path.is_dir() {
                stack.push(path);
            } else if path.to_string_lossy().ends_with(ends) {
                let name = path.strip_prefix(dir).unwrap().to_string_lossy().into_owned();
                out.push((name, String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned()));
            }
        }
    }
    out.sort();
    out
}

fn of(lang: Lang, files: &[(String, String)], said: impl Fn(&str) -> Option<String>) -> Vec<Entry> {
    let sources: Vec<Source> = files.iter().map(|(path, text)| Source { path, text }).collect();
    let doors = files.iter().filter_map(|(path, _)| {
        let key = sci_libs::api::key(lang, path);
        said(&key).map(|s| (key, s))
    });
    let doors = doors.collect::<std::collections::BTreeMap<_, _>>().into_iter().collect();
    read(&Shape { lang, name: String::new(), doors }, &sources)
}

/// `std::path::Path::join`, `net/url.Parse`, `<string.h>.strtok`: parts between dots.
fn dotted(name: &str) -> String {
    let name = name.replace(".h>", ">").replace(".h.", ".");
    let parts = name.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '?' | '!'))).filter(|p| !p.is_empty() && *p != "std" && *p != "node");
    format!(".{}", parts.collect::<Vec<_>>().join("."))
}

/// Writes how each function is asked for; the names that no function has.
fn ask(entries: &mut [Entry], lang: Lang, asked: &str) -> Vec<String> {
    let short = match lang {
        Lang::Python => "py",
        Lang::TypeScript => "ts",
        Lang::Ruby => "rb",
        Lang::CSharp => "cs",
        Lang::Rust => "rs",
        l => l.word(),
    };
    let names: Vec<String> = entries.iter().map(|e| dotted(&if lang == Lang::C { format!("{}.{}", e.from, e.name) } else { sci_libs::api::full(e) })).collect();
    let mut unknown = Vec::new();
    for block in asked.split("\n\n") {
        let mut lines = block.lines().filter(|l| !l.starts_with('#'));
        let Some(need) = lines.next() else { continue };
        for (place, wanted) in lines.filter_map(|l| l.split_once(' ')).filter(|l| l.0 == short).flat_map(|l| l.1.split(", ")).enumerate() {
            let mut found = false;
            for (e, _) in entries.iter_mut().zip(&names).filter(|(_, n)| n.ends_with(&dotted(wanted))) {
                found = true;
                e.asked.push((place as u8, need.to_owned()));
            }
            if !found {
                unknown.push(wanted.to_owned());
            }
        }
    }
    unknown
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (stubs, extra, out) = (Path::new(&args[0]), Path::new(&args[1]), Path::new(&args[2]));
    let json = |name: &str| -> serde_json::Value { serde_json::from_str(&std::fs::read_to_string(extra.join(name)).unwrap()).unwrap() };
    let calls: HashMap<String, HashMap<String, u32>> = args.get(3).map_or_else(HashMap::new, |p| serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap());
    let asked = args.get(4).map_or_else(String::new, |p| std::fs::read_to_string(p).unwrap());
    let listed = |name: &str| -> Vec<Entry> {
        let get = |e: &serde_json::Value, k: &str| e[k].as_str().unwrap_or("").to_owned();
        json(name).as_array().unwrap().iter().map(|e| Entry { name: get(e, "name"), from: get(e, "from"), signature: get(e, "signature"), about: tidy(&get(e, "about")), ..Entry::default() }).collect()
    };
    for lang in [Lang::Python, Lang::TypeScript, Lang::Go, Lang::Rust, Lang::Ruby, Lang::Php, Lang::CSharp, Lang::Java, Lang::C, Lang::Swift] {
        if args.len() > 5 && !args[5..].iter().any(|a| a == lang.word()) {
            continue;
        }
        let mut entries = match lang {
            Lang::Python => {
                let private = |k: &str| k.split('/').any(|p| p.starts_with('_') || matches!(p, "lib2to3" | "tkinter" | "turtle" | "distutils" | "ensurepip" | "idlelib" | "pydoc_data" | "this" | "antigravity" | "ntpath" | "macpath"));
                let mut e = of(lang, &files(&stubs.join("python/stdlib"), ".pyi"), |k| (!private(k)).then(|| if matches!(k, "posixpath" | "genericpath") { "os.path".into() } else { k.replace('/', ".") }));
                // `list.append` is what is written, not `MutableSequence.append`.
                e.retain(|e| !(e.from == "typing" && e.name.contains('.')));
                let docs = json("python.json");
                let mut left: std::collections::BTreeMap<&str, &serde_json::Value> = docs.as_object().unwrap().iter().map(|(k, v)| (k.as_str(), v)).collect();
                // `split(sep=None)\n\nReturn …`: the first line of a function in C is its signature.
                let said = |doc: &serde_json::Value, own: &str| {
                    let doc = doc["about"].as_str().unwrap_or("");
                    tidy(doc.split_once("\n\n").filter(|x| x.0.starts_with(&format!("{own}("))).map_or(doc, |x| x.1))
                };
                for e in &mut e {
                    if let Some(doc) = left.remove(format!("{}.{}", e.from, e.name).as_str()) {
                        e.about = said(doc, e.last());
                    }
                }
                // What declarations say otherwise: `rmtree: _RmtreeType`, `shuffle = _inst.shuffle`.
                e.extend(left.into_iter().filter(|(_, doc)| doc["own"] == true).map(|(whole, doc)| {
                    let from = doc["from"].as_str().unwrap();
                    let name = whole[from.len() + 1..].to_owned();
                    let own = name.rsplit('.').next().unwrap();
                    Entry { from: from.into(), signature: format!("{own}{}", doc["signature"].as_str().unwrap()), about: said(doc, own), name: name.clone(), ..Entry::default() }
                }));
                e
            }
            Lang::TypeScript => {
                let mut lib: Vec<_> = files(&stubs.join("typescript/lib"), ".d.ts");
                lib.retain(|f| !f.0.contains("decorators") && !f.0.contains("asynciterable") && !f.0.contains("dom.iterable"));
                let mut e = of(lang, &lib, |k| Some(if k.contains("dom") { "dom".into() } else { "lib".into() }));
                e.extend(of(lang, &files(&stubs.join("typescript/node"), ".d.ts"), |k| Some(format!("node:{k}"))));
                for e in &mut e {
                    // `ObjectConstructor.keys` is written `Object.keys`.
                    e.name = e.name.replace("Constructor.", ".");
                    for mixin in ["NonElementParentNode.", "ParentNode.", "ChildNode."] {
                        e.name = e.name.replace(mixin, "Element.");
                    }
                    if let Some(name) = e.name.strip_prefix("global.").or_else(|| e.name.strip_prefix("globals.")).map(str::to_owned) {
                        (e.name, e.from) = (name, "lib".into());
                    } else if e.from.starts_with("node:globals") {
                        e.from = "lib".into();
                    }
                }
                let page = e.iter().filter(|e| e.name.starts_with("Element.querySelector")).map(|e| Entry { name: e.name.replace("Element", "document"), ..e.clone() });
                let page: Vec<Entry> = page.collect();
                e.extend(page);
                e
            }
            Lang::Go => of(lang, &files(&stubs.join("go"), ".go"), |k| (!k.split('/').any(|p| matches!(p, "internal" | "vendor" | "cmd" | "syscall" | "testdata"))).then(|| k.to_owned())),
            Lang::Rust => {
                let mut all = Vec::new();
                for c in ["std", "alloc", "core"] {
                    all.extend(files(&stubs.join("rust/std").join(c), ".rs").into_iter().map(|(p, t)| (format!("{c}/{p}"), t)));
                }
                let mut e = of(lang, &all, |k| {
                    let (_, rest) = k.split_once('/')?;
                    (!matches!(rest, "intrinsics" | "rt" | "panicking") && !rest.starts_with("prelude")).then(|| if rest == "lib" { "std".into() } else { format!("std::{}", rest.replace('/', "::")) })
                });
                // `pub use ::std::thread::functions::sleep;`, in the file of `std::thread`.
                let module = |path: &str| path.split_once('/').map_or("", |p| p.1).trim_end_matches(".rs").replace('/', "::").replace("lib", "");
                let known: std::collections::HashSet<String> = all.iter().map(|(p, _)| module(p)).collect();
                let mut shown = HashMap::new();
                for (path, text) in all.iter().filter(|f| !f.0.contains("prelude")) {
                    for used in text.lines().filter_map(|l| l.strip_prefix("pub use ::")?.strip_suffix(';')?.split_once("::")).map(|u| u.1) {
                        shown.insert(used.to_owned(), module(path));
                    }
                }
                e.retain_mut(|e| {
                    let whole = format!("{}::{}", e.from, e.name.replace('.', "::")).trim_start_matches("std::").to_owned();
                    if let Some(module) = shown.get(&whole) {
                        e.name = e.last().to_owned();
                        e.from = format!("std::{module}").trim_end_matches("::").into();
                        return true;
                    }
                    let (holder, own) = whole.rsplit_once("::").unwrap_or(("", &whole));
                    let (above, ty) = holder.rsplit_once("::").unwrap_or(("", holder));
                    let same = above.rsplit("::").next() == Some(ty);
                    // Said twelve times in the same words.
                    if matches!(ty, "i8" | "i16" | "u16" | "i128" | "u128" | "isize") {
                        return false;
                    }
                    if same || matches!(above, "num" | "f32" | "f64") {
                        // `str::str::trim`, `num::f64::sqrt`: of a value, not of a module.
                        (e.name, e.from) = (format!("{ty}.{own}"), "std".into());
                    } else if let Some(module) = shown.get(holder) {
                        (e.name, e.from) = (format!("{ty}.{own}"), format!("std::{module}").trim_end_matches("::").into());
                    } else {
                        // A module that has no page is not one to name.
                        return known.contains(holder) || known.contains(above) && ty.starts_with(char::is_uppercase) || above.starts_with("os::unix");
                    }
                    true
                });
                e
            }
            Lang::Php => of(lang, &files(&stubs.join("php"), ".php"), |_| Some("php".into())),
            Lang::Ruby => {
                let mut e = listed("ruby.json");
                for e in &mut e {
                    // Where they are written is not where they are called.
                    for (from, to) in [("RBS.Unnamed.Random_Formatter.", "SecureRandom."), ("CGI.Escape.", "CGI."), ("CGI.Util.", "CGI."), ("RBS.Unnamed.ENVClass.", "ENV."), ("RBS.Unnamed.ENV.", "ENV.")] {
                        if let Some(rest) = e.name.strip_prefix(from) {
                            e.name = format!("{to}{rest}");
                        }
                    }
                }
                e
            }
            Lang::Swift => {
                // One module at a time: a package shows a limited number of functions.
                let mut e: Vec<Entry> = files(&stubs.join("swift"), ".swift").iter().flat_map(|file| of(lang, std::slice::from_ref(file), |k| k.split('/').nth(1).map(str::to_owned))).collect();
                // Its sources say nothing of many: ours do, and the protocol that asks for a method.
                let ours = std::fs::read_to_string(extra.join("swift.txt")).unwrap_or_default();
                let mut ours: HashMap<&str, &str> = ours.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(": ")).collect();
                let bare = |e: &Entry| {
                    let words = e.signature.split_whitespace().filter(|w| !w.starts_with('@') && !matches!(*w, "public" | "mutating" | "override" | "final" | "nonisolated"));
                    (e.from.clone(), words.collect::<Vec<_>>().join(" "))
                };
                let said: HashMap<(String, String), String> = e.iter().rev().filter(|e| !e.about.is_empty() && e.signature.contains("func ")).map(|e| (bare(e), e.about.clone())).collect();
                for e in &mut e {
                    if let Some(text) = ours.remove(sci_libs::api::full(e).as_str()) {
                        e.about = text.to_owned();
                    } else if e.about.is_empty() {
                        e.about = said.get(&bare(e)).cloned().unwrap_or_default();
                    }
                }
                println!("  described for nobody: {:?}", ours.keys());
                // The frameworks declare thousands of functions: those that say what they do.
                e.retain(|e| !e.last().starts_with('_') && (!e.about.is_empty() || matches!(&*e.from, "Swift" | "Foundation")));
                e
            }
            Lang::CSharp => files(&extra.join("csharp"), ".xml").iter().flat_map(|(_, t)| sci_libs::xml_read(t, "")).collect(),
            Lang::Java => {
                // One file at a time: a package shows a limited number of functions.
                let open = |lang, files: &[(String, String)]| -> Vec<Entry> {
                    files.iter().flat_map(|(path, text)| read(&Shape { lang, name: String::new(), doors: vec![] }, &[Source { path, text }])).collect()
                };
                // What is ours first: it says what each class got later.
                let declared: HashMap<String, String> = open(lang, &files(&stubs.join("java/jdk"), ".java")).into_iter().map(|e| (sci_libs::api::full(&e), e.signature)).collect();
                let mut all = listed("java.json");
                for e in &mut all {
                    let (package, class) = e.from.trim_matches(['<', '>']).rsplit_once('.').unwrap();
                    (e.name, e.from) = (format!("{class}.{}", e.name), package.to_owned());
                    let whole = sci_libs::api::full(e);
                    // Asked of the class, written in what it extends.
                    let bases = [
                        ("java.lang.String.", "java.lang.CharSequence."),
                        ("java.lang.reflect.Field.", "java.lang.reflect.AccessibleObject."),
                        ("java.security.SecureRandom.", "java.util.Random."),
                        ("java.time.LocalDate.", "java.time.chrono.ChronoLocalDate."),
                        ("java.util.TreeMap.", "java.util.Map."),
                        ("java.util.ArrayList.", "java.util.List."),
                        ("java.util.", "java.util.Collection."),
                    ];
                    let above = bases.iter().find_map(|(own, base)| whole.strip_prefix(own).and_then(|_| declared.get(&format!("{base}{}", e.last()))));
                    e.signature = declared.get(&whole).or(above).cloned().unwrap_or_else(|| panic!("{} is not declared", e.name));
                }
                all.extend(open(lang, &files(&extra.join("java"), ".java")));
                // The function of a list says it for all the others.
                let place = |path: &str| ["_Collections", "/Collections", "/Maps", "Strings", ""].iter().position(|n| path.contains(n) && !path.contains("Arrays")).unwrap_or(9);
                let mut kotlin = files(&stubs.join("kotlin/kotlin-stdlib"), ".kt");
                kotlin.extend(files(&stubs.join("kotlin/kotlinx-coroutines-core"), ".kt"));
                kotlin.sort_by_key(|f| place(&f.0));
                // `_Collections.kt` is generated, not private.
                kotlin.iter_mut().for_each(|f| f.0 = f.0.replace("/_", "/"));
                all.extend(open(Lang::Kotlin, &kotlin));
                all.retain(|e| !e.about.is_empty() && !e.last().starts_with("component"));
                all
            }
            _ => [listed("c.json"), listed("cpp.json")].concat(),
        };
        if lang == Lang::C {
            let headers = files(&stubs.join("c/posix"), ".h");
            let known: HashMap<String, String> = of(lang, &headers, |k| Some(k.to_owned())).into_iter().map(|e| (e.name, e.signature)).collect();
            entries.iter_mut().filter(|e| e.from.ends_with(".h>")).for_each(|e| e.signature = known.get(&e.name).cloned().unwrap_or_default());
        }
        let count = calls.get(lang.word());
        entries.iter_mut().for_each(|e| {
            let whole = sci_libs::api::full(e);
            // A method is called on a value: its class is not written.
            let said = if e.name.contains('.') { format!("?.{}", e.last()) } else { whole.clone() };
            let n = count.map_or(0, |c| [&whole, &said, if lang == Lang::C { &e.name } else { &whole }].iter().filter_map(|k| c.get(*k)).max().copied().unwrap_or(0));
            // In sixteenths of a doubling, for a thousand packages.
            let all = count.and_then(|c| c.get("packages")).copied().unwrap_or(1).max(1);
            e.uses = if n == 0 { 0 } else { ((n as f32 / all as f32 * 1000.0).log2().max(0.0) * 16.0) as u8 + 1 };
        });
        entries.retain(|e| !e.name.contains(['<', '"', ' ']));
        entries.sort_by(|a, b| (&a.from, &a.name).cmp(&(&b.from, &b.name)));
        entries.dedup_by(|b, a| a.from == b.from && a.name == b.name);
        let list: String = entries.iter().map(|e| format!("{}\n", serde_json::json!({"lang": lang.word(), "name": sci_libs::api::full(e), "own": e.name, "from": e.from, "signature": e.signature, "about": e.about, "uses": e.uses}))).collect();
        std::fs::write(out.join(format!("{}.jsonl", lang.word())), list).unwrap();
        let unknown = ask(&mut entries, lang, &asked);
        let bytes = sci_libs::pack(&entries);
        std::fs::write(out.join(format!("{}.bin", lang.word())), &bytes).unwrap();
        let described = entries.iter().filter(|e| !e.about.is_empty()).count();
        println!("{}: {} functions, {} described, {} known callers, {} KB, {} KB searched", lang.word(), entries.len(), described, entries.iter().filter(|e| e.uses > 0).count(), bytes.len() / 1000, sci_libs::shelf::build(&entries).len() / 1000);
        println!("  asked for, not found: {unknown:?}");
        for e in entries.iter().step_by((entries.len() / 12).max(1)) {
            println!("   {} | {} | {} | {}", e.from, e.name, e.signature.chars().take(90).collect::<String>(), e.about.chars().take(90).collect::<String>());
        }
    }
}
