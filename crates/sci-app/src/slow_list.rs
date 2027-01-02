//! `sci slow --list`: every function that may be slow, one line each, for an
//! agent that opens the code and keeps what is worth a change. Alone, sci was
//! right about one place in four.
use crate::sorting::Sorting;
use crate::App;
use sci_engine::files;
use sci_slow::around;
use sci_slow::whole::list::{self, Entry};
use sci_slow::whole::link::Web;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

/// Entries told at once, and the letters they may take: under 18,000 tokens.
pub const MOST: usize = 300;
const LETTERS: usize = 53_000;
/// The longest list of what is seen in one function.
const LONG: usize = 240;

/// How to read the list, and what to do with it: the words that were given to the
/// agents whose choice was measured. The number of places does not follow the size:
/// a project of 5,000 lines had four, one of 90,000 nine or ten.
const HOW: Sorting = Sorting {
    read: "A tool read all the code and gives every function that may be slow, the surest first. It measured nothing and is",
    keep: "
One line = number, path:first-last name | what starts it > … > who calls it | all that is seen in it, the costliest first.
  timer, request, input, render, message, job, open, act (a click), once (a program or a command that starts); \"start not seen\" = nothing in the code shows who starts it; \"registered in f\" = f only registers it, the event runs it.
  \"each x: …\" = in a loop over x; \"x × y\" = a loop in a loop; (data) = looks long, (few) = looks short, nothing = not known; \"each turn\" = a loop on a condition.
  \"runs f\" = a function of the project that costs something; \"asks x.y\" = a client, a service or a store, maybe far away; \"3 callers\" = each asks again, nothing is kept; \"for the same\" = the same work again in one run; \"+n\" = n more things are not shown.
  A long function has several lines, one for each part. Scripts, CI jobs and pages are there too.

Keep a line when a careful maintainer who knows the project would accept to change it because somebody would feel or pay the difference: a person who waits, a machine that works all day, a bill. Today, or once the data grows as it normally does there. The best signs:
- it asks a base, a service or a disk once for each element, or one after another when nothing makes it wait;
- it reads a whole table, file, history or answer for a small part of it;
- it runs often (each second, each request, each key, each message) and does again what has not changed, on something that gets long;
- the work grows with the square of something that gets long;
- it does something for nothing: asked twice, asked although nobody uses it, never stopped.
Leave out: what is bounded and short, a few milliseconds that nobody waits for, what runs once at the start or by hand on little data, tests, what is already kept or grouped, a wait that is wanted, and simple code that would only get harder to read.
Ask two questions of each place: how often does it run, and how long does what it goes through get? If the code answers neither, look at who calls it.

How to work:",
    says: "Names, starts and causes",
    open: ("and its callers when they decide", " The cause you keep may be another than the one the line says."),
    several: "lead to the same change, keep the one where the change is made; keep both if they are two changes.",
    marks: [
        "somebody feels or pays it today, or will with the data the project is made for",
        "the work is really done for nothing, or grows with data that grows, and the change is small and safe: a careful maintainer would accept it in review, even if nobody has complained",
        "bounded and short, wanted, already kept, or not worth harder code",
    ],
    others: "\
Two people who each read all the code of projects of 5,000 to 90,000 lines wrote ten to fifteen such places, seven of them the same: a reader who ends with two or three has been too strict, and should go back to what is run again without change, read whole for a part, or asked one by one. A reader who ends with fifty has not opened the code.

Answer with one line for each line kept, A first, in the form:
<number>: <A or B> | <path:line of the cause> | <what is slow, when, and what grows, in twenty words at most> | <what to change, in twelve words at most> | <the time before and after if you measured it, else: not measured>
Never write a time that you did not measure: a guess is \"not measured\".
then one line with the numbers of those whose code you opened and that you left out:
refused: <number> <number> ...",
};

/// `base`: a database whose tables say how many rows they hold; no value is read.
pub fn slow_list(app: &App, under: Option<&str>, base: Option<&Path>, skip: usize, limit: usize) -> io::Result<Value> {
    let sizes = base.map(crate::ran::sizes).transpose()?.unwrap_or_default();
    let state = app.engine().refresh(|_, _| {})?;
    let scope = match (app.scope(&state, under), under) {
        // A folder of scripts alone holds no code that the other commands read.
        (Err(why), Some(written)) => app.named(written).ok().filter(|p| !files::others(app.engine().root(), |f| files::below(f, p) && around::reads(f)).is_empty()).ok_or(why),
        (scope, _) => scope,
    }
    .map_err(io::Error::other)?;
    let found = found(app, &state, &sizes, &scope);
    let (start, end) = (skip.min(found.len()), (skip + limit.clamp(1, MOST)).min(found.len()));
    let shown = &found[start..end];
    let mut long = LONG;
    let mut lines: Vec<String> = Vec::new();
    while long > 40 {
        lines = shown.iter().enumerate().map(|(n, e)| format!("{} {}", start + n + 1, line(e, long))).collect();
        if lines.iter().map(|l| l.chars().count()).sum::<usize>() <= LETTERS {
            break;
        }
        long -= 20;
    }
    let mut out = json!({"how": HOW.text(), "list": lines, "total": found.len()});
    if let Some(other) = crate::slow::not_read(&state) {
        out["not_read"] = other.into();
    }
    if end < found.len() && end > start {
        out["next"] = end.into();
    }
    if let Some(note) = app.narrowed(&scope, under) {
        out["note"] = note.into();
    }
    Ok(out)
}

/// All of them with what orders them, for whoever measures the order.
pub fn entries(app: &App) -> io::Result<Vec<Entry>> {
    let state = app.engine().refresh(|_, _| {})?;
    Ok(found(app, &state, &BTreeMap::new(), ""))
}

/// How many lines the list holds, from a web already read.
pub fn count(app: &App, web: &Web, under: &str) -> usize {
    all(app, web, &BTreeMap::new(), under).len()
}

fn found(app: &App, state: &sci_engine::State, sizes: &BTreeMap<String, u64>, under: &str) -> Vec<Entry> {
    all(app, &crate::slow::web(app, state), sizes, under)
}

fn all(app: &App, web: &Web, sizes: &BTreeMap<String, u64>, under: &str) -> Vec<Entry> {
    let root = app.engine().root();
    let inside = |p: &str| files::below(p, under) && !sci_slow::size::elsewhere(p);
    let mut all = list::list(web, sizes, &inside);
    let mut more = files::others(root, |p| inside(p) && (around::reads(p) || sci_langs::unsure(p)));
    // Hidden from a project without git, and never from its machines.
    more.extend(std::fs::read_dir(root.join(".github/workflows")).into_iter().flatten().flatten().filter_map(|e| Some(format!(".github/workflows/{}", e.file_name().to_str()?))).filter(|p| inside(p) && around::reads(p)));
    more.sort();
    more.dedup();
    for path in more {
        if let Ok(text) = files::text(&root.join(&path)) {
            // A script without an extension: read as what its first line says.
            let told = sci_langs::script::told(&path, &text);
            if around::reads(&told) {
                all.extend(around::read(&told, &text).into_iter().map(|e| Entry { path: path.clone(), ..e }));
            }
        }
    }
    list::order(&mut all);
    all
}

fn line(e: &Entry, long: usize) -> String {
    let (from, to) = e.lines;
    let at = if from == to { from.to_string() } else { format!("{from}-{to}") };
    let name = e.name.rsplit('.').next().filter(|n| !n.is_empty()).map_or(String::new(), |n| format!(" {n}"));
    let mut why = String::new();
    for (n, w) in e.why.iter().enumerate() {
        if n > 0 && why.chars().count() + w.chars().count() > long {
            why += &format!("; +{}", e.why.len() - n);
            break;
        }
        why += if n > 0 { "; " } else { "" };
        why += w;
    }
    format!("{}:{at}{name} | {} | {why}", e.path, e.start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_where_when_and_what() {
        let e = Entry { path: "a.py".into(), lines: (3, 9), name: "Shop.total".into(), start: "timer 2 s > tick".into(), why: vec!["reads a file open".into(), "loop rows".into(), "sorts rows".into()], weight: 1.0, ..Entry::default() };
        assert_eq!(line(&e, 200), "a.py:3-9 total | timer 2 s > tick | reads a file open; loop rows; sorts rows");
        assert_eq!(line(&e, 30), "a.py:3-9 total | timer 2 s > tick | reads a file open; loop rows; +1");
    }
}
