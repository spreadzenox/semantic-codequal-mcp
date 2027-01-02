//! Functions that compare the same fields with the same constants.
use crate::facts::Rule;
use crate::project::{apart, chance, rare, Found, Project, Spot, What};
use crate::weight;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A constant that more functions compare belongs to the language of the
/// project, not to one of its rules.
const CROWD: usize = 24;

struct One<'a> {
    file: usize,
    rule: &'a Rule,
}

struct Pair {
    a: usize,
    b: usize,
    evidence: f32,
    constants: Vec<String>,
    names: Vec<String>,
    limits: usize,
    share: f32,
}

pub fn find(project: &Project) -> Vec<Found> {
    let mut all: Vec<One> = Vec::new();
    for (file, f) in project.own() {
        all.extend(f.facts.rules.iter().map(|rule| One { file, rule }));
    }
    let mut constants = BTreeMap::<&str, Vec<usize>>::new();
    let mut names = HashMap::<&str, usize>::new();
    for (n, one) in all.iter().enumerate() {
        one.rule.constants.iter().for_each(|c| constants.entry(c).or_default().push(n));
        one.rule.names.iter().for_each(|c| *names.entry(c).or_default() += 1);
    }
    let mut common = BTreeMap::<(usize, usize), usize>::new();
    for list in constants.iter().filter(|(c, l)| l.len() <= CROWD && weight::text(c) > 0.3).map(|c| c.1) {
        for (i, a) in list.iter().enumerate() {
            list[i + 1..].iter().for_each(|b| *common.entry((*a, *b)).or_default() += 1);
        }
    }
    let near = |count: usize, together: usize| rare(count.saturating_sub(2), 5.0, together);
    let weigh = |c: &str| weight::text(c) * near(constants[c].len(), 2);
    let total = |r: &Rule| r.constants.iter().map(|c| weigh(c)).sum::<f32>();
    let mut pairs: Vec<Pair> = Vec::new();
    for ((a, b), _) in common.into_iter().filter(|(_, n)| *n > 1) {
        let (x, y) = (all[a].rule, all[b].rule);
        // One that asks the other does not repeat it.
        if x.calls.contains(&y.name) || y.calls.contains(&x.name) || x.name == y.name && all[a].file == all[b].file && x.lines == y.lines {
            continue;
        }
        let same = |x: &[String], y: &[String]| x.iter().filter(|c| y.binary_search(c).is_ok()).cloned().collect::<Vec<_>>();
        let (both, fields) = (same(&x.constants, &y.constants), same(&x.names, &y.names));
        let shared: f32 = both.iter().map(|c| weigh(c)).sum();
        let evidence: f32 = both.iter().map(|c| weight::text(c) * near(constants[c.as_str()].len(), both.len())).sum();
        let named: f32 = fields.iter().map(|n| weight::name(n) * near(names[n.as_str()], fields.len())).sum();
        let share = shared / total(x).min(total(y)).max(0.01);
        // One inside the other: a function and the one it is written in.
        let within = all[a].file == all[b].file && x.lines.0 <= y.lines.1 && y.lines.0 <= x.lines.1;
        // Two functions that treat every kind of one thing share its kinds, not
        // a rule; a rule also has its limits.
        let limits = both.iter().filter(|c| c.parse::<f64>().is_ok()).count();
        if within || both.len() < 3 || fields.is_empty() || share < 0.6 {
            continue;
        }
        // A long function compares many things, some of them by chance.
        let long = (700.0 / x.size.max(y.size) as f32).clamp(0.4, 1.0);
        let kinds = if limits == 0 || limits < 2 && both.len() > 6 { 0.4 } else { 1.0 };
        pairs.push(Pair { a, b, evidence: (evidence + 0.5 * named) * share * long * kinds, constants: both, names: fields, limits, share });
    }
    pairs.sort_by(|x, y| y.evidence.total_cmp(&x.evidence).then_with(|| (x.a, x.b).cmp(&(y.a, y.b))));
    let mut taken = BTreeSet::new();
    let mut out = Vec::new();
    for pair in &pairs {
        if taken.contains(&pair.a) || taken.contains(&pair.b) {
            continue;
        }
        let mut members = vec![pair.a, pair.b];
        for other in &pairs {
            let new = if other.a == pair.a { other.b } else if other.b == pair.a { other.a } else { continue };
            if !members.contains(&new) && !taken.contains(&new) && pair.constants.iter().filter(|c| other.constants.contains(c)).count() * 5 >= pair.constants.len() * 4 && other.evidence * 2.0 >= pair.evidence {
                members.push(new);
            }
        }
        taken.extend(members.iter().copied());
        let spots: Vec<Spot> = members.iter().map(|m| Spot { file: all[*m].file, lines: all[*m].rule.lines, name: all[*m].rule.name.clone(), shared: true, local: false }).collect();
        let mut sure = chance(pair.evidence, 1.8);
        if apart(&spots) == 1 {
            sure *= 0.8;
        }
        let mut shares = pair.constants.clone();
        shares.sort_by(|a, b| weigh(b).total_cmp(&weigh(a)).then_with(|| a.cmp(b)));
        let mut drift = Vec::new();
        for m in &members {
            let more: Vec<String> = all[*m].rule.constants.iter().filter(|c| !pair.constants.contains(c) && weight::text(c) > 0.3).take(6).map(|c| format!("`{}`", crate::plain::short(c, 40))).collect();
            if !more.is_empty() {
                drift.push(format!("only `{}` compares with {}", all[*m].rule.name, more.join(", ")));
            }
        }
        let fields = pair.names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
        shares.push(format!("on {fields}"));
        out.push(Found { what: What::Rule, spots, shares, drift, chance: sure, done_by: None, apart: false, topic: String::new(), joined: 1, least: 1.0, way: 0, variants: false, proof: [pair.evidence, pair.limits as f32, pair.constants.len() as f32, pair.share] });
    }
    out
}
