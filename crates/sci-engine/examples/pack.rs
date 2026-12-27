//! The declarations of libraries, packed for the binary.
//!
//!     pack <directory of declarations> <out dir> [pack]...
use sci_engine::library::{Pack, NAMES};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let all = NAMES.map(str::to_owned);
    for name in if args.len() > 2 { &args[2..] } else { &all } {
        let pack = Pack::build(Path::new(&args[0]), name).expect("a pack of `LAYOUTS`");
        let bytes = pack.bytes();
        std::fs::write(Path::new(&args[1]).join(format!("{name}.pack")), &bytes).unwrap();
        println!("{name}: {} groups, {} KB", pack.about().0, bytes.len() / 1000);
    }
}
