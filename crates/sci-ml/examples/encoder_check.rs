//! Check the on-device encoder against a `sci-embeddings/1` store and time it.
//!
//! `encoder_check <encoder-dir> <texts.json> [store.jsonl|--head]`: `texts.json` is a JSON
//! list of source texts; `--head` times the head view instead of the exact vectors. Prints one JSON line: token and vector counts, wall time, throughput
//! and, with a store, the cosine of every recomputed vector against the stored one.
use sci_ml::{EmbeddingStore, Encoder};
use std::path::Path;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, texts, rest @ ..] = args.as_slice() else {
        return Err("usage: encoder_check <encoder-dir> <texts.json> [store.jsonl|--head]".into());
    };
    let texts: Vec<String> = serde_json::from_slice(&std::fs::read(texts)?)?;
    let begin = Instant::now();
    let encoder = Encoder::load(Path::new(dir))?;
    let load = begin.elapsed().as_secs_f64();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let head = rest.first().is_some_and(|arg| arg == "--head");
    let tokens: usize = refs
        .iter()
        .map(|text| {
            encoder.pieces(text).map_or(0, |p| {
                let all: usize = p.iter().map(Vec::len).sum();
                if head {
                    all.min(sci_ml::head_tokens() + 2)
                } else {
                    all
                }
            })
        })
        .sum();
    let begin = Instant::now();
    let vectors = encoder.encode(&refs, head, &|| true);
    let seconds = begin.elapsed().as_secs_f64();
    let mut cosines = Vec::new();
    if let Some(path) = rest.first().filter(|_| !head) {
        let store = EmbeddingStore::load(Path::new(path))?;
        if store.encoder_sha256 != encoder.encoder_sha256() {
            return Err("the store was produced by another encoder".into());
        }
        for (text, windows) in refs.iter().zip(&vectors) {
            let (Some(encoded), stored) = (windows, store.windows(text)) else {
                continue;
            };
            let windows = &encoded.windows;
            if windows.len() != stored.len() {
                cosines.push(f64::NAN);
                continue;
            }
            for (got, want) in windows.iter().zip(stored) {
                let dot: f64 = got
                    .iter()
                    .zip(want)
                    .map(|(a, b)| f64::from(*a) * f64::from(*b))
                    .sum();
                let norm = |v: &[f32]| v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
                cosines.push(dot / (norm(got) * norm(want)));
            }
        }
    }
    cosines.sort_by(|a, b| a.total_cmp(b));
    println!(
        "{}",
        serde_json::json!({
            "texts": refs.len(),
            "encoded": vectors.iter().flatten().count(),
            "windows": vectors.iter().flatten().map(|e| e.windows.len()).sum::<usize>(),
            "tokens": tokens,
            "load_seconds": load,
            "seconds": seconds,
            "tokens_per_second": tokens as f64 / seconds,
            "threads": sci_ml::encoder::encoder_threads(),
            "compared": cosines.len(),
            "mismatched_windows": cosines.iter().filter(|c| c.is_nan()).count(),
            "min_cosine": cosines.first(),
            "median_cosine": cosines.get(cosines.len() / 2),
        })
    );
    Ok(())
}
