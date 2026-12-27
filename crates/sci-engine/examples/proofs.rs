//! Is a proof ever wrong? On the families of repositories, from one chance in
//! four (half of them are not told unless asked for):
//!
//!     proofs <families a repository> <mutants a proof> <repository>...
//!
//! - every pair said Equal, or the same code, is compared again with wrong copies of its second
//!   side, one operator, constant or branch changed, one statement or argument less: none may stay Equal;
//! - so is every pair said Mergeable: with that change it may be Mergeable by
//!   a value more, never Equal;
//! - places of two different families must not be Equal.
//!
//! What stays Equal is printed, to be read: some changes change nothing.
use sci_dup::{Level, Rank};
use sci_engine::copies::{Family, Place};
use sci_engine::pair::Text;
use sci_engine::{block, parallel, Engine};
use sci_run::{compare, Budget, Verdict};
use sci_uast::{NodeId, Tree};
use std::collections::BTreeMap;
use std::path::Path;

#[path = "../../sci-run/examples/shared/mutants.rs"]
mod mutants;
use mutants::mutants;

type Side = (Tree, NodeId);

fn sides(root: &Path, block_: bool, a: &Place, b: &Place) -> Option<[Side; 2]> {
    let (x, y) = (Text::open(root, &a.path)?, Text::open(root, &b.path)?);
    if block_ {
        return block::both((&x, a), (&y, b));
    }
    let (f, g) = (x.at_line(a.lines.0)?, y.at_line(b.lines.0)?);
    Some([(x.tree, f), (y.tree, g)])
}

fn verdict([a, b]: [&Side; 2]) -> Verdict {
    compare((&a.0, a.1), (&b.0, b.1), &Budget { options: sci_engine::copies::OPTIONS, values: true, ..Budget::default() })
}

fn word(v: &Verdict) -> &'static str {
    match v {
        Verdict::Same => "Same",
        Verdict::Equal { .. } => "Equal",
        Verdict::Different { .. } => "Different",
        Verdict::Mergeable { parameters, .. } if parameters.iter().any(|p| p.option) => "Mergeable by an option",
        Verdict::Mergeable { .. } => "Mergeable",
        Verdict::Hollow { .. } => "Hollow",
        Verdict::Unsupported { .. } => "Unsupported",
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (most, each): (usize, usize) = (args[0].parse().expect("a number"), args[1].parse().expect("a number"));
    let mut table: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for repo in &args[2..] {
        let root = Path::new(repo);
        let cache = tempfile::tempdir().expect("a directory");
        let engine = Engine::open(root, Some(cache.path())).expect("a repository");
        let state = engine.refresh(|_, _| {}).expect("read");
        let functions = engine.functions(&state);
        let mut found: Vec<Family> = engine.copies(&state, &functions);
        found.retain(|f| f.within.is_none() && f.rank != Rank::Foreign && f.chance >= 0.25 && f.level != Level::File);
        found.truncate(most);
        let numbers: Vec<usize> = (0..found.len()).collect();
        let rows = parallel(&numbers, |i| {
            let f = &found[*i];
            let block_ = f.level == Level::Region;
            let at = |p: &Place| format!("{repo}/{}:{}-{}", p.path, p.lines.0, p.lines.1);
            let mut out: Vec<(&str, &str)> = Vec::new();
            if let Some([a, b]) = sides(root, block_, &f.places[0], &f.places[1]) {
                let v = verdict([&a, &b]);
                out.push(("told", word(&v)));
                if matches!(v, Verdict::Equal { .. } | Verdict::Same | Verdict::Mergeable { .. }) {
                    let all = mutants(&b.0, b.1);
                    let step = all.len().div_ceil(each).max(1);
                    let of = match v {
                        Verdict::Same => "wrong copy of the same code",
                        Verdict::Equal { .. } => "wrong copy of an Equal",
                        _ => "wrong copy of a Mergeable",
                    };
                    for (what, tree) in all.into_iter().step_by(step) {
                        let w = verdict([&a, &(tree, b.1)]);
                        out.push((of, word(&w)));
                        if matches!(w, Verdict::Equal { .. } | Verdict::Same) {
                            println!("ALIVE\t{what}\t{}\t{}\t{w:?}", at(&f.places[0]), at(&f.places[1]));
                        }
                    }
                }
            } else {
                out.push(("told", "None"));
            }
            let other = found[i + 1..].iter().find(|g| (g.level == Level::Region) == block_ && g.places[0].path != f.places[0].path);
            if let Some(g) = other {
                if let Some([a, b]) = sides(root, block_, &f.places[0], &g.places[0]) {
                    let w = verdict([&a, &b]);
                    out.push(("two families", word(&w)));
                    if matches!(w, Verdict::Equal { .. } | Verdict::Same | Verdict::Mergeable { .. }) {
                        println!("CROSS\t{}\t{}\t{}\t{w:?}", word(&w), at(&f.places[0]), at(&g.places[0]));
                    }
                }
            }
            out
        });
        rows.into_iter().flatten().for_each(|r| *table.entry(r).or_default() += 1);
    }
    for ((of, said), n) in table {
        println!("TOTAL\t{of}\t{said}\t{n}");
    }
}
