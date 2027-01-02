//! What a project keeps for somebody else, and says so: pieces that its pages
//! quote, components that a generator copied in, a public name told to people.
use crate::{docs, text, Text};
use std::collections::HashSet;

/// Python packages that everybody knows, by the name that is imported.
const PUBLISHED: &[&str] = &[
    "numpy", "scipy", "pandas", "matplotlib", "sklearn", "skimage", "torch", "torchvision", "torchaudio", "tensorflow", "keras", "jax", "flax", "transformers", "diffusers", "accelerate", "safetensors", "onnx", "onnxruntime", "cv2", "PIL", "imageio", "librosa",
    "soundfile", "sounddevice", "pyaudio", "pydub", "gnuradio", "pmt", "osmosdr", "SoapySDR", "rtlsdr", "PyQt4", "PyQt5", "PyQt6", "PySide2", "PySide6", "wx", "kivy", "pygame", "pyglet", "OpenGL", "vtk", "bpy", "mathutils", "maya", "pymel",
    "requests", "urllib3", "httpx", "aiohttp", "httpcore", "websockets", "flask", "django", "fastapi", "starlette", "uvicorn", "gunicorn", "jinja2", "markupsafe", "werkzeug", "typer", "tqdm", "colorama", "pydantic", "yaml", "tomli",
    "ujson", "orjson", "simplejson", "msgpack", "lxml", "bs4", "html5lib", "selenium", "playwright", "scrapy", "sqlalchemy", "alembic", "psycopg", "psycopg2", "pymysql", "pymongo", "redis", "celery", "kombu", "boto3", "botocore", "grpc", "paramiko", "cryptography", "Crypto",
    "nacl", "jwt", "openai", "anthropic", "langchain", "litellm", "tiktoken", "pytest", "hypothesis", "setuptools", "pkg_resources", "smbus", "smbus2", "spidev", "RPi", "gpiozero", "pigpio", "busio", "digitalio", 
    "micropython", "neopixel", "pyvisa", "dbus", "zmq", "networkx", "sympy", "numba", "cupy", "dask", 
];

/// Folders and files of Python that stand in for a published package, where a
/// script finds it first: what it offers was chosen by that package.
pub fn stand_ins(texts: &[Text]) -> Vec<String> {
    let known: HashSet<&str> = texts.iter().map(|t| t.path.as_str()).collect();
    // The project may be that package.
    let own = |name: &str| texts.iter().any(|t| matches!(text::file_name(&t.path), "pyproject.toml" | "setup.py" | "setup.cfg") && t.text.lines().any(|l| l.trim_start().strip_prefix("name").is_some_and(|r| r.trim_start().strip_prefix('=').is_some_and(|r| r.trim_matches([' ', '"', '\'', ',']).replace('-', "_").eq_ignore_ascii_case(name)))));
    let mut out: Vec<String> = Vec::new();
    for path in known.iter().filter(|p| p.ends_with(".py")) {
        let parts: Vec<&str> = path.trim_end_matches(".py").split('/').collect();
        for (i, part) in parts.iter().enumerate().filter(|(_, p)| PUBLISHED.contains(p)) {
            let above = parts[..i].join("/");
            let inside = !above.is_empty() && known.contains(format!("{above}/__init__.py").as_str());
            let place = if i + 1 == parts.len() { (*path).to_owned() } else { format!("{}/", parts[..=i].join("/")) };
            if !inside && !out.contains(&place) && !own(part) {
                out.push(place);
            }
        }
    }
    out
}

/// `stubs/`, `shims/`: what is there answers for something else.
pub fn answers_for_others(path: &str) -> bool {
    text::folder(path).split('/').any(|d| matches!(d.to_ascii_lowercase().as_str(), "stubs" | "stub" | "shims" | "shim" | "polyfills" | "fakes" | "typings" | "substitutes" | "substitutions"))
}

/// Code that readers are to finish, or that is copied as it is: a function there waits for them.
pub fn to_finish(path: &str) -> bool {
    // `Hooks.example.php`: to be copied and filled in.
    let copied = text::file_name(path).rsplit('.').nth(1).is_some_and(|w| matches!(w, "example" | "sample" | "template")) && text::file_name(path).matches('.').count() > 1;
    copied || text::folder(path).split('/').any(|d| {
        let d = d.to_ascii_lowercase();
        let last = d.rsplit(['-', '_', '.']).next().unwrap_or("");
        matches!(last, "exercise" | "exercises" | "solution" | "solutions" | "starter" | "starters" | "boilerplate") || d == "template" && !path.ends_with(".go")
    })
}

/// `# These names stay importable for existing callers.`, above a run of them.
pub fn stays_importable(above: &[&str]) -> bool {
    let run = above.iter().rev().take(12).take_while(|l| !l.trim().is_empty() && !l.starts_with([' ', '\t']));
    run.filter(|l| l.starts_with(['#', '/', '*'])).any(|l| {
        let l = l.to_lowercase();
        ["importable", "existing caller", "existing user", "existing import", "old import", "older import", "backward compat", "backwards compat"].iter().any(|m| l.contains(m))
    })
}

/// Is a value of this enumeration of Python asked for by what it holds, or are all
/// gone through? `Channel(row["channel"])`, `for c in Channel`, a field of a model.
pub fn made_from_data(texts: &[Text], name: &str) -> bool {
    texts.iter().filter(|t| t.path.ends_with(".py") || t.path.ends_with(".pyi")).any(|t| {
        t.text.match_indices(name).any(|(at, _)| {
            let (before, after) = (&t.text[..at], &t.text[at + name.len()..]);
            if before.ends_with(text::is_word) || after.starts_with(text::is_word) || before.trim_end().ends_with("class") {
                return false;
            }
            after.starts_with(['(', '[']) || after.starts_with(".__members__") || before.ends_with(" in ") || before.ends_with(": ") || before.ends_with(['(', '[']) && after.starts_with([')', ']', ','])
        })
    })
}

/// Files from which a name chosen at run time is taken: `const mod = await
/// import('./steps.mjs'); mod[name]()`, in code or in a text that another program runs.
pub fn picked(texts: &[Text]) -> HashSet<String> {
    let mut out = HashSet::new();
    for t in texts.iter().filter(|t| t.text.contains("import(")) {
        for (at, _) in t.text.match_indices("import(") {
            let mut before = t.text[..at].trim_end().trim_end_matches("await").trim_end();
            before = before.strip_suffix('=').unwrap_or("").trim_end();
            let name = before.rsplit(|c: char| !text::is_word(c)).next().unwrap_or("");
            let asked = t.text[at + 7..].trim_start_matches(['\\', '\'', '"', '`']).split(['\'', '"', '`', '?', '\\', ')']).next().unwrap_or("");
            if name.is_empty() || !asked.starts_with('.') || !t.text[at..].contains(&format!("{name}[")) {
                continue;
            }
            let mut parts: Vec<&str> = text::folder(&t.path).split('/').filter(|p| !p.is_empty()).collect();
            for part in asked.split('/') {
                match part {
                    "." => {}
                    ".." => { parts.pop(); }
                    part => parts.push(part),
                }
            }
            out.insert(parts.join("/"));
        }
    }
    out
}

/// `dirs: ['./src/workflows']` in the settings of a tool: it opens what is there.
pub fn told_folders(texts: &[Text]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in texts.iter().filter(|t| text::file_name(&t.path).contains(".config.")) {
        for (at, key) in text::words(&t.text) {
            let after = t.text[at + key.len()..].trim_start_matches(['"', '\'', ' ']);
            let Some(value) = after.strip_prefix(':').map(str::trim_start).filter(|_| opens(key)) else { continue };
            // As far as the list goes, or the line.
            let mut depth = 0;
            let end = value.find(|c| {
                depth += match c { '[' | '(' => 1, ']' | ')' => -1, _ => 0 };
                depth <= 0 && matches!(c, ',' | '\n' | '}' | ']')
            });
            for said in value[..end.unwrap_or(value.len())].split(['\'', '"', '`']).skip(1).step_by(2) {
                let below = said.trim_start_matches("./").trim_end_matches(['*', '/']);
                if !below.is_empty() && !below.starts_with('.') && !matches!(below, "src" | "app" | "lib") {
                    let above = text::folder(&t.path);
                    out.push(if above.is_empty() { format!("{below}/") } else { format!("{above}/{below}/") });
                }
            }
        }
    }
    out
}

/// `dirs`, `eventsDir`: a folder to read, not one to write in or to start from.
fn opens(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    let end = ["dir", "dirs", "directory", "directories", "folder", "folders"].iter().filter_map(|e| lower.strip_suffix(e)).min_by_key(|r| r.len());
    end.is_some_and(|r| !["out", "root", "src", "source", "base", "dist", "build", "cache", "public", "static", "assets", "declaration", "test", "snapshot", "report", "reports", "coverage", "work", "current", "temp", "tmp", "env", "target", "output"].iter().any(|w| r.trim_end_matches('_') == *w))
}

/// Another comment of its file tells people to call it, or its own says who does.
pub fn recommended(source: &str, name: &str, (from, to): (usize, usize), head: &[&str]) -> bool {
    const HAND: [&str; 11] = ["developers", "开发者", "by hand", "manually", "from the console", "from a console", "in the console", "devtools", "repl", "for debugging", "debugging aid"];
    if head.iter().any(|l| { let l = l.to_lowercase(); l.trim_start().starts_with(['/', '#', '*']) && HAND.iter().any(|h| l.contains(h)) }) {
        return true;
    }
    let mut last = usize::MAX;
    !name.is_empty() && source.match_indices(name).any(|(at, _)| {
        let start = source[..at].rfind('\n').map_or(0, |n| n + 1);
        let end = source[at..].find('\n').map_or(source.len(), |n| at + n + 1);
        // The first of its line, outside of the declaration.
        if std::mem::replace(&mut last, start) == start || end > from && start < to {
            return false;
        }
        let (line, said) = (&source[start..end], at - start);
        let lead = &line[..said];
        let comment = ["//", "#", "/*"].iter().any(|m| lead.contains(m)) || lead.trim_start().starts_with('*');
        let lower = lead.to_lowercase();
        comment && text::words(line).any(|(_, w)| w == name) && (["使用", "调用"].iter().any(|w| lower.contains(w)) || text::words(&lower).collect::<Vec<_>>().iter().rev().take(3).any(|(_, w)| matches!(*w, "use" | "run" | "call" | "invoke" | "via")))
    })
}

/// Pieces of code that a tool copies into the documentation: how they start, how they end.
const QUOTED: [(&str, &[&str]); 4] = [("begin-snippet", &["end-snippet", "endsnippet", "#endregion"]), ("// [START ", &["[END "]), ("# [START ", &["[END "]), ("// tag::", &["end::"])];

/// Does a page quote this declaration, or a part of it?
pub fn quoted(source: &str, from: usize, to: usize) -> Option<&'static str> {
    let (before, own) = (source.get(..from)?, source.get(from..to)?);
    QUOTED.iter().find(|(start, ends)| own.contains(start) || before.rfind(start).is_some_and(|at| !ends.iter().any(|e| before[at..].contains(e)))).map(|(start, _)| start.trim_start_matches(['/', '#', ' ', '[']).trim_end_matches([':', ' ']))
}

/// Folders that a generator fills with components, as its `components.json` says.
pub fn kits(texts: &[Text]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for t in texts.iter().filter(|t| text::file_name(&t.path) == "components.json" && t.text.contains("\"aliases\"")) {
        let value: serde_json::Value = serde_json::from_str(&t.text).unwrap_or_default();
        let aliases = &value["aliases"];
        // `@/components/ui`, `$lib/components/ui`; without it, `ui` beside the others.
        let ui = aliases["ui"].as_str().map(str::to_owned).or_else(|| aliases["components"].as_str().map(|c| format!("{c}/ui")));
        if let Some(place) = ui.as_deref().and_then(|u| u.split_once('/')).map(|u| u.1).filter(|p| p.contains('/')) {
            out.push((text::folder(&t.path).to_owned(), place.to_owned()));
        }
    }
    out
}

/// Is this file a part of such a kit?
pub fn of_kit(kits: &[(String, String)], path: &str) -> bool {
    kits.iter().any(|(folder, place)| {
        let under = if folder.is_empty() { Some(path) } else { path.strip_prefix(folder.as_str()).and_then(|r| r.strip_prefix('/')) };
        under.is_some_and(|rest| format!("/{rest}").contains(&format!("/{place}/")))
    })
}

/// The page that tells people about a public name: a list of changes, a guide.
pub fn told<'a>(texts: &'a [Text], name: &str) -> Option<&'a str> {
    let page = |path: &str| {
        let file = text::file_name(path).to_ascii_lowercase();
        file.starts_with("changelog") || file.starts_with("release") || docs::guides(path)
    };
    let prose = |path: &str| [".md", ".markdown", ".rst", ".txt", ".mdx"].iter().any(|e| path.to_ascii_lowercase().ends_with(e));
    texts.iter().find(|t| prose(&t.path) && page(&t.path) && text::words(&t.text).any(|(_, w)| w == name)).map(|t| t.path.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_is_quoted_from_its_start_to_its_end() {
        let source = "// begin-snippet: a\nfn a() {}\n// end-snippet\nfn b() {}\nfn c() {\n// begin-snippet: c\n}\n";
        let at = |name: &str| source.find(name).unwrap();
        assert_eq!(quoted(source, at("fn a"), at("fn a") + 9), Some("begin-snippet"));
        assert!(quoted(source, at("fn b"), at("fn b") + 9).is_none());
        assert!(quoted(source, at("fn c"), source.len()).is_some());
    }

    #[test]
    fn a_stand_in_is_where_a_script_finds_it_first() {
        let text = |path: &str, text: &str| Text { path: path.into(), what: text::What::Code, text: text.into() };
        let mut texts = vec![text("board/modules/gnuradio/fft.py", ""), text("board/modules/pmt.py", ""), text("app/__init__.py", ""), text("app/redis.py", "")];
        let mut out = stand_ins(&texts);
        out.sort();
        assert_eq!(out, ["board/modules/gnuradio/", "board/modules/pmt.py"]);
        texts.push(text("pyproject.toml", "[project]\nname = \"pmt\"\n"));
        assert_eq!(stand_ins(&texts), ["board/modules/gnuradio/"]);
    }

    #[test]
    fn a_name_is_picked_at_run_time() {
        let run = Text { path: "tools/run.ts".into(), what: text::What::Code, text: "eval(`(async () => {\n  const mod = await import('./steps.mjs?v=' + n);\n  mod[${name}]();\n})()`);\nconst b = await import('../b.js'); b.go();\n".into() };
        assert_eq!(picked(&[run]).into_iter().collect::<Vec<_>>(), ["tools/steps.mjs"]);
    }

    #[test]
    fn what_a_comment_or_a_folder_keeps() {
        assert!(stays_importable(&["x = 1", "", "# These names stay importable", "# from here for existing callers.", "A = b.A"]));
        assert!(!stays_importable(&["# These stay importable", "A = b.A", "", "C = 1"]) && !stays_importable(&["# a table", "A = 1"]));
        assert!(to_finish("m/4.9-legacy-solution/app/s.py") && to_finish("m/template/auth/s.js") && to_finish("docs/Hooks.example.php") && !to_finish("src/example.php") && !to_finish("text/template/s.go") && !to_finish("solution.py") && !to_finish("web/templates/s.js"));
        let py = |text: &str| made_from_data(&[Text { path: "a.py".into(), what: text::What::Code, text: text.into() }], "Channel");
        assert!(py("c = Channel(row)") && py("class A:\n    c: Channel\n") && py("for c in Channel:") && !py("class Channel(Enum):\n    A = 1\nprint(Channel.A)\n"));
    }

    #[test]
    fn a_tool_is_told_a_folder() {
        let set = |text: &str| told_folders(&[Text { path: "jobs/trigger.config.js".into(), what: text::What::Code, text: text.into() }]);
        assert_eq!(set("export default { dirs: ['./src/workflows', ...(more ? ['./src/agents'] : [])], outDir: 'made', name: 'x' };"), ["jobs/src/workflows/", "jobs/src/agents/"]);
        assert_eq!(set("export default { eventsDir: 'bot/events', rootDir: 'code' }"), ["jobs/bot/events/"]);
        assert!(set("export default { dirs: ['src'], dir: join(a, b) }").is_empty());
    }

    #[test]
    fn a_comment_tells_people_to_call_it() {
        let source = "// No key yet: use makeKey to write one.\nconst KEY = '';\n\nfunction makeKey() {}\n\n// like makeOther\nfunction makeOther() {}\n";
        let at = |name: &str| { let from = source.find(&format!("function {name}")).unwrap(); (from, from + 20) };
        assert!(recommended(source, "makeKey", at("makeKey"), &[]));
        assert!(!recommended(source, "makeOther", at("makeOther"), &["// like makeOther"]));
    }

    #[test]
    fn a_kit_is_where_its_settings_say() {
        let kits = [("web".to_owned(), "components/ui".to_owned())];
        assert!(of_kit(&kits, "web/src/components/ui/card.tsx"));
        assert!(!of_kit(&kits, "web/src/components/card.tsx") && !of_kit(&kits, "app/src/components/ui/card.tsx"));
    }
}
