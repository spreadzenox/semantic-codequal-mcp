//! What an agent is told where no correction is sure: the places, what differs,
//! and one sentence. Told more, where to put it above all, an agent did worse
//! than alone: 6 of its 10 corrections accepted by a reviewer, against 10.
use crate::project::{words, Project};
use crate::view::slice;
use sci_engine::copies::Family;
use sci_engine::pair::Text;
use sci_uast::{cut, Kind, Role, NONE};
use serde::Serialize;
use std::rc::Rc;

/// Differences quoted.
const QUOTED: usize = 4;
const LONG: usize = 80;

pub const ASK: &str = "Write once what these places repeat; each must do exactly what it did.";
/// It says what the code should give, whatever the code gives.
pub const TEST: &str = "The test keeps its own copy: it must not call what it checks.";

#[derive(Debug, Serialize)]
pub struct Brief {
    /// All of them: one left out is a duplicate that stays.
    pub places: Vec<String>,
    /// Lines of the first place that another one has otherwise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub differs: Vec<String>,
    pub ask: String,
}

impl Project<'_> {
    pub fn brief(&self, family: &Family) -> Option<Brief> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.written(family))).ok().flatten()
    }

    fn written(&self, family: &Family) -> Option<Brief> {
        let code: Vec<String> = family.places.iter().map(|p| {
            let text: Rc<_> = self.text(&p.path);
            let lines = text.as_ref().as_ref()?.source.lines().skip((p.lines.0 as usize).saturating_sub(1)).take((p.lines.1 - p.lines.0) as usize + 1);
            Some(lines.collect::<Vec<_>>().join("\n"))
        }).collect::<Option<_>>()?;
        let tests = family.places.iter().filter(|p| sci_dup::is_test(&p.path)).count();
        let ask = if tests > 0 && tests < family.places.len() { format!("{ASK} {TEST}") } else { ASK.into() };
        let places = family.places.iter().map(|p| format!("{}:{}-{} {}", p.path, p.lines.0, p.lines.1, p.name).trim_end().to_owned()).collect();
        let mut said = self.values(family, &code);
        said.extend(differs(&code));
        Some(Brief { places, differs: said, ask })
    }

    /// `RETRIES = 3` in one file and `RETRIES = 9` in the other: the lines of the places are the same, what they do is not.
    fn values(&self, family: &Family, code: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        let first = self.text(&family.places[0].path);
        let Some(first) = first.as_ref() else { return out };
        let mut known: Vec<&str> = Vec::new();
        for name in words(&code[0]) {
            if known.contains(&name) {
                continue;
            }
            known.push(name);
            let Some(here) = value(first, name) else { continue };
            for (i, place) in family.places.iter().enumerate().skip(1).filter(|(i, p)| p.path != first.path && words(&code[*i]).any(|w| w == name)) {
                let text = self.text(&place.path);
                let Some(there) = text.as_ref().as_ref().and_then(|t| value(t, name)).filter(|v| *v != here) else { continue };
                if out.len() == QUOTED {
                    return out;
                }
                out.push(format!("1: `{here}` {}: `{there}`", i + 1));
            }
        }
        out
    }
}

/// The line that gives this name its value, outside of any function, when only one does.
fn value(text: &Text, name: &str) -> Option<String> {
    let tree = &text.tree;
    let mut all = (0..tree.nodes.len() as u32).filter(|id| {
        let n = tree.node(*id);
        matches!(n.kind, Kind::Let | Kind::Assign)
            && tree.with_role(*id, Role::Target).any(|t| tree.name(t) == name)
            && std::iter::successors(text.parents.get(*id as usize), |up| text.parents.get(**up as usize)).take_while(|up| **up != NONE).all(|up| tree.node(*up).kind != Kind::Function)
    });
    let one = all.next().filter(|_| all.next().is_none())?;
    Some(cut(&slice(text, one).split_whitespace().collect::<Vec<_>>().join(" "), LONG))
}

fn differs(code: &[String]) -> Vec<String> {
    let shown = |s: &str| cut(s.trim(), LONG);
    let mut out: Vec<String> = Vec::new();
    for (i, other) in code.iter().enumerate().skip(1) {
        let (a, b): (Vec<&str>, Vec<&str>) = (code[0].lines().map(str::trim).collect(), other.lines().map(str::trim).collect());
        for op in similar::capture_diff_slices(similar::Algorithm::Myers, &a, &b) {
            let (from, to) = (op.old_range(), op.new_range());
            if op.tag() == similar::DiffTag::Equal || a[from.clone()].iter().chain(&b[to.clone()]).all(|l| words(l).next().is_none()) {
                continue;
            }
            for k in 0..from.len().max(to.len()) {
                let of = |l: &[&str], at: usize| l.get(at).map_or("nothing".to_owned(), |l| format!("`{}`", shown(l)));
                let said = format!("1: {} {}: {}", of(&a[from.clone()], k), i + 1, of(&b[to.clone()], k));
                if out.len() == QUOTED {
                    out.push("and more".into());
                    return out;
                }
                out.push(said);
            }
        }
    }
    out
}
