//! Pairs of functions to be read by a judge: for each repository, functions and
//! what the search finds closest, spread evenly over the score.
//!
//!     pairs <per repository> <dir of repositories>... > pairs.jsonl
use sci_engine::Engine;

fn escape(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 32 => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let wanted: usize = args[0].parse().unwrap();
    for dir in &args[1..] {
        let mut repos: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        repos.sort();
        for repo in repos {
            let cache = tempfile::tempdir().unwrap();
            let engine = Engine::open(&repo, Some(cache.path())).unwrap();
            let state = engine.refresh(|_, _| {}).unwrap();
            let f = engine.functions(&state);
            let get = |d: u32| {
                let (i, j) = f.docs[d as usize];
                let (path, file) = &f.files[i as usize];
                (path, file.lang, &file.functions[j as usize])
            };
            // Ten bands of similarity, filled in a fixed pseudo-random order.
            let mut bands: Vec<Vec<(u64, u32, u32, f32, usize)>> = vec![Vec::new(); 10];
            for d in 0..f.docs.len() as u32 {
                let (_, lang, function) = get(d);
                if function.statements < 3 || function.end_line - function.start_line < 3 {
                    continue;
                }
                let own = f.index.search(f.terms(d), 1, |x| x == d).first().map_or(1.0, |x| x.1);
                for (rank, (other, score)) in f.index.search(f.terms(d), 3, |x| x != d).into_iter().enumerate() {
                    let (_, other_lang, o) = get(other);
                    let overlap = f.docs[d as usize].0 == f.docs[other as usize].0 && o.start < function.end && function.start < o.end;
                    if overlap || o.statements < 2 || other_lang != lang || (rank > 0 && (d * 7 + rank as u32) % 3 != 0) {
                        continue;
                    }
                    let ratio = (score / own).min(0.999);
                    let order = blake3::hash(format!("{}:{d}:{other}", repo.display()).as_bytes());
                    let order = u64::from_le_bytes(order.as_bytes()[..8].try_into().unwrap());
                    bands[(ratio * 10.0) as usize].push((order, d, other, ratio, rank));
                }
            }
            let mut left = wanted;
            let mut seen = std::collections::HashSet::new();
            for (n, band) in bands.iter_mut().rev().enumerate() {
                band.sort_unstable_by_key(|b| b.0);
                let share = left.div_ceil(10 - n);
                // How many pairs of the repository each one stands for.
                let weight = band.len() as f64 / band.len().min(share).max(1) as f64;
                let mut taken = 0;
                for (_, a, b, ratio, rank) in band.iter() {
                    if taken == share {
                        break;
                    }
                    if !seen.insert((a.min(b), a.max(b))) {
                        continue;
                    }
                    let side = |d: u32| {
                        let (path, _, x) = get(d);
                        let source = String::from_utf8_lossy(&std::fs::read(repo.join(path)).unwrap()).into_owned();
                        let code: String = source.get(x.start as usize..x.end as usize).unwrap_or("").lines().take(120).collect::<Vec<_>>().join("\n");
                        format!("{{\"path\":{},\"name\":{},\"start_line\":{},\"end_line\":{},\"code\":{}}}", escape(path), escape(&x.name), x.start_line, x.end_line, escape(&code))
                    };
                    println!(
                        "{{\"repo\":{},\"lang\":\"{}\",\"ratio\":{ratio:.4},\"rank\":{rank},\"weight\":{weight:.3},\"a\":{},\"b\":{}}}",
                        escape(&repo.file_name().unwrap().to_string_lossy()),
                        get(*a).1.word(),
                        side(*a),
                        side(*b)
                    );
                    taken += 1;
                }
                left -= taken;
            }
        }
    }
}
