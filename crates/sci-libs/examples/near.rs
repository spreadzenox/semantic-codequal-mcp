//! What the small network makes of questions, to be compared with the one that was taught:
//!     near <directory of pack_near.py> < lines of "language<tab>question" > 256 numbers a line
use sci_uast::Lang;
use std::io::BufRead;

fn main() {
    let dir = std::env::args().nth(1).expect("a directory");
    sci_libs::near::read_from(std::path::Path::new(&dir)).unwrap();
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let (lang, text) = line.split_once('\t').unwrap();
        let lang = *Lang::ALL.iter().find(|l| l.word() == lang).unwrap();
        println!("{}", serde_json::json!(sci_libs::near::asked(text, lang)));
    }
}
