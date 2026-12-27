//! What is said of the standard libraries: `names <packed>...` prints one line
//! of JSON per function, `[pack, name, whether it is described]`.
fn main() {
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).expect("a file of crates/sci-libs/std");
        for e in sci_libs::unpack(&bytes).expect("entries") {
            println!("{}", serde_json::json!([path, sci_libs::api::full(&e), !e.about.trim().is_empty()]));
        }
    }
}
