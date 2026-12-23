//! `sci index`: build or refresh the index of the working tree for the
//! person at the terminal, and say in one line what was done. `sci init`
//! runs the same step, so a repository answers from its first call.

use crate::AnyError;
use sci_core::Engine;
use serde_json::Value;
use std::ffi::OsString;

pub(crate) const USAGE: &str = "usage: sci [--repo-root <path>] index [--depth 0|1|2]";

/// Seconds between two progress lines while the code encoder reads the
/// repository: each round resumes from the vector cache.
const ROUND_MS: u64 = 60_000;

pub fn run(engine: &Engine, args: &[OsString]) -> Result<u8, AnyError> {
    let mut depth = None;
    let mut options = args.iter();
    while let Some(option) = options.next() {
        match option.to_str() {
            Some("--depth") if depth.is_none() => {
                depth = Some(match options.next().and_then(|value| value.to_str()) {
                    Some("0") => 0,
                    Some("1") => 1,
                    Some("2") => 2,
                    _ => return Err("--depth must be 0, 1 or 2".into()),
                });
            }
            _ => return Err(USAGE.into()),
        }
    }
    let complete = build(engine, depth.unwrap_or(1), &|line| {
        println!("sci index: {line}")
    })?;
    Ok(u8::from(!complete))
}

/// Index the working tree and, at depth 2, encode its functions. Returns
/// whether the index is complete at that depth; `say` receives each line
/// meant for the person.
pub fn build(engine: &Engine, depth: u8, say: &dyn Fn(&str)) -> Result<bool, AnyError> {
    // The index itself is the same at every depth: depth 1 computes on the
    // fly, depth 2 adds the vectors below.
    let answer = engine.index(Some(depth.min(1)), None)?.json;
    if answer["verdict"] != "PASS" {
        say(&format!("not finished: {}", reason(&answer)));
        return Ok(false);
    }
    let data = &answer["data"];
    let skipped = data["skipped_files"].as_array().map_or(0, Vec::len);
    say(&format!(
        "{} functions in {} files, in {}{}",
        count(&data["indexed_functions"]),
        count(&data["indexed_files"]),
        seconds(&answer["execution_time_ms"]),
        match skipped {
            0 => String::new(),
            1 => "; 1 file could not be read (sci get-analysis-coverage names it)".into(),
            n => format!("; {n} files could not be read (sci get-analysis-coverage names them)"),
        }
    ));
    if depth < 2 {
        return Ok(true);
    }
    let mut announced = false;
    loop {
        let answer = engine.index(Some(2), Some(ROUND_MS))?.json;
        let ml = &answer["data"]["ml"];
        let vectors = &ml["vectors"];
        if vectors.is_null() {
            say(&format!(
                "depth 2 is not available: {}",
                ml["depth"]["note"]
                    .as_str()
                    .or(ml["reason"].as_str())
                    .unwrap_or_else(|| reason(&answer))
            ));
            return Ok(false);
        }
        let (functions, indexed) = (count(&vectors["functions"]), count(&vectors["indexed"]));
        if vectors["complete"] == true {
            say(&format!(
                "depth 2: {indexed} of {functions} functions encoded"
            ));
            return Ok(true);
        }
        if !announced {
            say("depth 2: the code encoder reads every function once; this takes minutes and resumes where it stopped if interrupted");
            announced = true;
        }
        say(&format!(
            "depth 2: {indexed} of {functions} functions encoded"
        ));
        if count(&vectors["encoded_now"]) == 0 {
            say("depth 2: no function could be encoded in this round; run `sci index --depth 2` again");
            return Ok(false);
        }
    }
}

fn reason(answer: &Value) -> &str {
    answer["reason"]["message"]
        .as_str()
        .unwrap_or("no reason given")
}

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn seconds(milliseconds: &Value) -> String {
    format!("{:.1} s", milliseconds.as_f64().unwrap_or(0.0) / 1000.0)
}
