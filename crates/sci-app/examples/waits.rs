//! Where the time of an answer goes, in milliseconds: one JSON of steps.
//!
//!     waits <repository> <path of a file> <words>...
use sci_app::App;
use sci_engine::helpers::Ask;
use std::path::Path;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words = args[2..].join(" ");
    let mut last = Instant::now();
    let mut out = serde_json::Map::new();
    let mut step = |name: &str| {
        out.insert(name.into(), ((last.elapsed().as_secs_f64() * 1e4).round() / 10.0).into());
        last = Instant::now();
    };
    let app = App::open(Path::new(&args[0]), None).expect("a project");
    step("open");
    let _ = sci_engine::files::list(app.engine().root(), &app.engine().own().join("names.bin"));
    step("list");
    let state = app.engine().refresh(|_, _| {}).expect("read");
    step("refresh");
    let functions = app.engine().functions(&state);
    step("functions");
    let ready = app.ready(|_, _| {}).expect("read");
    step("ready again");
    let text = std::fs::read_to_string(app.engine().root().join(&args[1])).expect("text");
    let other = Path::new(&args[1]).with_file_name(format!("again_{}", Path::new(&args[1]).file_name().unwrap().to_string_lossy()));
    let written = app.engine().before_writing(&functions, &other.to_string_lossy(), &text, 2);
    step("before a write");
    let same = app.engine().same_before_writing(&functions, &other.to_string_lossy(), &text, 2);
    step("the same before a write");
    let few = app.engine().before_writing(&functions, &args[1], &(text.clone() + "\n"), 2);
    step("before an edit");
    app.engine().suggest(&functions, &Ask { request: &words, path: "", side: None }, 6, |_| true);
    step("suggest");
    app.engine().find(&functions, "", &words, 5);
    step("find by words");
    app.in_libraries(&ready, &Ask { request: &words, path: "", side: None }, "", 0.2, 3, Duration::ZERO);
    step("libraries, none waited for");
    app.in_libraries(&ready, &Ask { request: &words, path: "", side: None }, "", 0.2, 3, Duration::MAX);
    step("libraries");
    out.insert("functions held".into(), functions.docs.len().into());
    out.insert("files".into(), state.files.len().into());
    out.insert("written".into(), (written.len() + few.len() + same.len()).into());
    println!("{}", serde_json::Value::Object(out));
}
