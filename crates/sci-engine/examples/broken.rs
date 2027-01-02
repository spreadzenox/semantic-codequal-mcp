//! How often a file that parsed and no longer does is told, on the history of a project, where every version was
//! kept: each time is a false alarm. Then on the same files less one space, bracket or quote.
//!
//! `broken <project> <folder> < pairs`: `path old new` a line, the last two as git names them.
use sci_engine::broken::{broken, Broken};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};

/// Files bitten of each language and project, and how many times each.
const BITTEN: usize = 60;
const BITES: [(&str, &[u8]); 3] = [("space", b" "), ("bracket", b"()[]{}"), ("quote", b"\"'`")];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut git = Command::new("git").args(["-C", &args[0], "cat-file", "--batch"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("git");
    let (mut ask, mut answer) = (git.stdin.take().expect("in"), BufReader::new(git.stdout.take().expect("out")));
    let mut blob = |id: &str| -> Option<String> {
        writeln!(ask, "{id}").ok()?;
        let mut head = String::new();
        answer.read_line(&mut head).ok()?;
        let size: usize = head.split_whitespace().nth(2)?.parse().ok()?;
        let mut bytes = vec![0; size + 1];
        answer.read_exact(&mut bytes).ok()?;
        bytes.pop();
        (size < 1 << 20 && !bytes.contains(&0)).then(|| String::from_utf8_lossy(&bytes).into_owned())
    };
    // Of each language: pairs read, of them with a clean file before, told.
    let mut seen: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    let mut bites: BTreeMap<(String, &str), [usize; 5]> = BTreeMap::new();
    let mut state = 20_261_228u64;
    let mut any = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    let mut files = BTreeMap::<String, usize>::new();
    for line in std::io::stdin().lines().map_while(Result::ok) {
        let [path, old, new] = line.split('\t').collect::<Vec<_>>()[..] else { continue };
        let (Some(before), Some(after)) = (blob(old), blob(new)) else { continue };
        let Some(lang) = sci_langs::lang_of(path, &after).map(|l| format!("{l:?}{}", if sci_langs::is_page(path) { "Page" } else { "" })) else { continue };
        // Broken from nothing wrong: the same question answers whether a text is clean.
        let clean = |text: &str| broken(path, SOUND.iter().find(|s| s.0 == lang).map_or("", |s| s.1), text).is_none();
        let count = seen.entry(lang.clone()).or_default();
        count[0] += 1;
        count[1] += usize::from(clean(&before));
        if let Some(b) = broken(path, &before, &after) {
            count[2] += 1;
            println!("false\t{lang}\t{}\t{path}\t{old}\t{new}\t{}\t{}", args[0], b.line.unwrap_or(0), b.text);
        }
        let done = files.entry(lang.clone()).or_default();
        if *done >= BITTEN || !clean(&after) || sci_langs::is_page(path) {
            continue;
        }
        *done += 1;
        let name = |kind: &str, told: bool| format!("{lang}-{kind}-{old:.12}-{}.{}", usize::from(told), path.rsplit('.').next().unwrap_or(""));
        let keep = |name: String, text: &str| std::fs::write(std::path::Path::new(&args[1]).join(name), text);
        let _ = keep(name("whole", false), &after);
        for (kind, marks) in BITES {
            let places: Vec<usize> = after.bytes().enumerate().filter(|(_, b)| marks.contains(b)).map(|(i, _)| i).collect();
            if places.is_empty() {
                continue;
            }
            let at = places[any(places.len())];
            let bitten = format!("{}{}", &after[..at], &after[at + 1..]);
            let told = broken(path, &after, &bitten);
            tally(&mut bites, (lang.clone(), kind), told.as_ref(), line_of(&after, at));
            // For the tools of the language to say whether it is broken.
            let _ = keep(name(kind, told.is_some()), &bitten);
        }
        // The same fault among the lines that a real change wrote.
        let old: std::collections::HashSet<&str> = before.lines().collect();
        let lines: Vec<&str> = after.lines().collect();
        let places: Vec<usize> = after.bytes().enumerate().filter(|(i, b)| BITES[1].1.contains(b) && lines.get(line_of(&after, *i) as usize - 1).is_some_and(|l| !old.contains(l))).map(|(i, _)| i).collect();
        if !places.is_empty() && clean(&before) {
            let at = places[any(places.len())];
            let told = broken(path, &before, &format!("{}{}", &after[..at], &after[at + 1..]));
            tally(&mut bites, (lang.clone(), "within"), told.as_ref(), line_of(&after, at));
        }
    }
    for (lang, n) in seen {
        println!("pairs\t{lang}\t{}\t{}\t{}\t{}", args[0], n[0], n[1], n[2]);
    }
    for ((lang, kind), n) in bites {
        println!("bites\t{lang}\t{}\t{kind}\t{}\t{}\t{}\t{}\t{}", args[0], n[0], n[1], n[2], n[3], n[4]);
    }
}

fn line_of(text: &str, at: usize) -> u32 {
    text.as_bytes()[..at].iter().filter(|b| **b == b'\n').count() as u32 + 1
}

/// Bites; told; at their line; within three lines; without a line.
fn tally<'a>(bites: &mut BTreeMap<(String, &'a str), [usize; 5]>, of: (String, &'a str), told: Option<&Broken>, line: u32) {
    let count = bites.entry(of).or_default();
    let said = told.and_then(|b| b.line);
    let seen = [true, told.is_some(), said == Some(line), said.is_some_and(|l| l.abs_diff(line) <= 3), told.is_some() && said.is_none()];
    count.iter_mut().zip(seen).for_each(|(n, yes)| *n += usize::from(yes));
}

/// A text of each language that parses.
const SOUND: [(&str, &str); 13] = [
    ("Python", "x = 1\n"), ("TypeScript", "let x = 1;\n"), ("JavaScript", "let x = 1;\n"), ("Go", "package a\n"), ("Rust", "fn a() {}\n"), ("C", "int a;\n"), ("Cpp", "class A {};\n"),
    ("CSharp", "class A {}\n"), ("Ruby", "x = 1\n"), ("Php", "<?php $x = 1;\n"), ("Java", "class A {}\n"), ("Kotlin", "class A\n"), ("Swift", "let x = 1\n"),
];
