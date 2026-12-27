//! What the reader of two functions says of `{"a": {"path", "name", "code"}, "b": …, "x": [numbers…, trees]}`, one a line:
//!
//!     both < pairs.jsonl > said.jsonl
use sci_meaning::{both, length, Told};
use serde_json::Value;

fn main() {
    let start = std::time::Instant::now();
    let (mut pairs, mut read) = (0, 0);
    for line in std::io::stdin().lines() {
        let p: Value = serde_json::from_str(&line.expect("text")).expect("a pair");
        let side = |s: &str| Told { path: p[s]["path"].as_str().unwrap_or(""), name: p[s]["name"].as_str().unwrap_or(""), code: p[s]["code"].as_str().unwrap_or("") };
        let x: Vec<f32> = p["x"].as_array().expect("numbers").iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect();
        let (trees, numbers) = x.split_last().expect("numbers");
        let said = both(side("a"), side("b"), numbers, *trees);
        let long = length(side("a"), side("b"));
        println!("{}", serde_json::json!([p["i"], said, said.to_bits(), long]));
        pairs += 1;
        read += long;
    }
    eprintln!("{pairs} pairs, {read} pieces, {:.2} s", start.elapsed().as_secs_f32());
}
