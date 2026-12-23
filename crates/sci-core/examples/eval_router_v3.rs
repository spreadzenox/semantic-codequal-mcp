use sci_core::verify_route::route;
use serde::Deserialize;
use std::{
    io::{self, BufRead},
    time::Instant,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    left: String,
    right: String,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    std::hint::black_box(route("x+1", "1+x", true));
    for line in io::stdin().lock().lines() {
        let p: Pair = serde_json::from_str(&line?)?;
        let start = Instant::now();
        let label = route(&p.left, &p.right, true);
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.;
        println!(
            "{}",
            serde_json::json!({ "label":label,"elapsed_ms":elapsed_ms })
        );
    }
    Ok(())
}
