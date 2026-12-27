//! Compare two functions given as `file:name`, the shortest way to try a pair.
//!
//!     probe a.py:f b.js:g
use sci_run::{compare, Budget};

fn main() {
    let sides: Vec<_> = std::env::args()
        .skip(1)
        .map(|place| {
            let (path, name) = place.rsplit_once(':').expect("file:name");
            let source = std::fs::read_to_string(path).expect("readable file");
            let tree = sci_langs::read(path, &source).expect("known language");
            let f = tree.functions().find(|id| tree.name(*id) == name).expect("function of that name");
            (tree, f)
        })
        .collect();
    let v = compare((&sides[0].0, sides[0].1), (&sides[1].0, sides[1].1), &Budget::default());
    println!("{v:#?}");
}
