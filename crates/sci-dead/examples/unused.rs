//! `unused <folder>`: the answers and the time they took, without the application.
//! `unused <folder> <name>`: how what runs reaches this name.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = std::path::Path::new(&args[0]);
    if let Some(name) = args.get(1) {
        for line in sci_dead::why(root, name).expect("readable folder") {
            println!("{line}");
        }
        return;
    }
    let start = std::time::Instant::now();
    let report = sci_dead::analyze(root, "").expect("readable folder");
    eprintln!("{:.2} s", start.elapsed().as_secs_f64());
    for path in &report.theirs {
        eprintln!("not of this project: {path}");
    }
    println!("{}", serde_json::to_string(&report).expect("plain data"));
}
