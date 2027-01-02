//! One problem told once: what stands inside a copied folder, a family inside
//! another, a rule inside copied code, all that two files share.
use super::twins::Twins;
use super::{Item, Kind, Place};
use std::collections::{BTreeSet, HashMap};

/// Things told with another one; the rest is counted.
const ALSO: usize = 4;

type Of = (usize, Item);

pub struct Grouped {
    pub told: Vec<Of>,
    /// Left out: less likely to be worth it.
    pub less_sure: usize,
    /// Of these, the one with the most to win, its chance counted.
    pub held: Option<Of>,
}

/// `least`: the chance from which each source is believed. What is under it is
/// counted, or with `all` comes after the rest.
pub fn group(mut items: Vec<Of>, twins: &Twins, least: impl Fn(usize) -> f32, all: bool) -> Grouped {
    items.retain_mut(|(_, i)| outside(i, twins));
    let sure = |(n, i): &Of| i.chance >= least(*n);
    let (mut told, mut rest): (Vec<Of>, Vec<Of>) = items.into_iter().partition(sure);
    let less_sure = rest.len();
    // Among those that are sure, the most to win first: on 400 groups judged by
    // two readers, no mix of chance and size did better (bench/v5/audit/ORDER.md).
    let by_lines = |v: &mut Vec<Of>| v.sort_by(|(_, a), (_, b)| b.held.is_empty().cmp(&a.held.is_empty()).then_with(|| b.lines.cmp(&a.lines)).then_with(|| b.chance.total_cmp(&a.chance)).then_with(|| a.places.cmp(&b.places)));
    by_lines(&mut told);
    // Size says nothing of what is not sure: a whole file looks like another.
    let hope = |i: &Item| i.chance * i.most() as f32;
    rest.sort_by(|(_, a), (_, b)| hope(b).total_cmp(&hope(a)).then_with(|| a.places.cmp(&b.places)));
    if !all {
        let mut told = once(told);
        by_lines(&mut told);
        // What is told already is not held back, nor what is alike in its work only: it has no lines to win.
        let new = |i: &Item| !told.iter().any(|(_, k)| i.places.iter().filter(|p| k.places.iter().any(|q| q.holds(p) || p.holds(q))).count() > 1);
        let held = rest.into_iter().find(|(_, i)| i.gain.is_none() && new(i));
        return Grouped { told, less_sure, held };
    }
    told.extend(rest);
    let (told, rest): (Vec<Of>, Vec<Of>) = apart(told).into_iter().partition(sure);
    let mut told = together(told);
    by_lines(&mut told);
    told.extend(together(rest));
    Grouped { told, less_sure, held: None }
}

/// Each problem once, in the order given.
pub fn once(items: Vec<Of>) -> Vec<Of> {
    together(apart(items))
}

/// Counts once the places that stand in twin files. False when nothing else is
/// left to say.
fn outside(item: &mut Item, twins: &Twins) -> bool {
    if !matches!(item.kind, Kind::Copy | Kind::Rule) {
        return true;
    }
    let before = item.places.len();
    // Of two copies, the one nearest the root is most often the source.
    let (mut kept, mut seen) = (Vec::<(_, Place)>::new(), HashMap::new());
    for p in std::mem::take(&mut item.places) {
        // The second place of one function stands for the second of its twin.
        let nth = seen.entry((p.path.clone(), p.name.clone())).and_modify(|n| *n += 1).or_insert(0);
        let key = (twins.one(&p.path), p.name.clone(), *nth);
        match kept.iter_mut().find(|k| k.0 == key) {
            Some((_, k)) if p.path.len() < k.path.len() => *k = p,
            Some(_) => {}
            None => kept.push((key, p)),
        }
    }
    item.places = kept.into_iter().map(|k| k.1).collect();
    let left = item.places.len();
    if left == before {
        return true;
    }
    item.lines = item.lines * left.saturating_sub(1) as u32 / (before - 1) as u32;
    // Many constants of one file, each found again in its twin, are no copies.
    if item.kind == Kind::Rule && 2 * left <= before {
        return false;
    }
    left > 1
}

/// Leaves out what has most of its places in something larger, told before it.
fn apart(items: Vec<Of>) -> Vec<Of> {
    let mut out: Vec<Of> = Vec::new();
    // Copies first: they hold the others.
    let (copies, others): (Vec<Of>, Vec<Of>) = items.into_iter().partition(|(_, i)| matches!(i.kind, Kind::Copy | Kind::Twin));
    for (n, item) in copies.into_iter().chain(others) {
        let held = |k: &Item| item.places.iter().filter(|p| k.places.iter().any(|q| q.holds(p))).count();
        let least = match item.kind {
            Kind::Copy | Kind::Twin | Kind::Rule => (item.places.len() / 2 + 1).max(2),
            Kind::Unused => 1,
        };
        // Twins hold nothing more: what they share was taken out before.
        let holds = |k: &Item| !matches!(item.kind, Kind::Twin | Kind::Unused) && (k.kind == Kind::Copy || k.kind == item.kind);
        match out.iter_mut().find(|(_, k)| holds(k) && held(k) >= least) {
            None => out.push((n, item)),
            Some((_, k)) => match item.kind {
                Kind::Copy | Kind::Twin | Kind::Unused => {}
                Kind::Rule if k.kind == Kind::Copy => {}
                Kind::Rule => k.also.push(format!("{} {}", item.places[0].said(), item.why)),
            },
        }
    }
    out
}

/// Several things that the same files share have one cause and one cure, and so
/// have the copies that a function has in different places, or in itself.
fn together(items: Vec<Of>) -> Vec<Of> {
    let files = |i: &Item| i.places.iter().map(|p| p.path.clone()).collect::<BTreeSet<_>>();
    let mut out: Vec<(Of, BTreeSet<String>, usize)> = Vec::new();
    for (n, item) in items {
        let own = files(&item);
        let joins = |(k, f, _): &&mut (Of, BTreeSet<String>, usize)| {
            let (copy, rule) = (item.kind == Kind::Copy, item.kind == Kind::Rule);
            let files = own.len() > 1 && own == *f;
            let inside = |a: &Item, b: &Item| a.places.iter().all(|p| !p.name.is_empty() && b.places.iter().any(|q| p.path == q.path && p.name == q.name));
            let place = || inside(&item, &k.1) || item.places.iter().any(|p| k.1.places.iter().any(|q| q.holds(p)));
            k.1.kind == Kind::Copy && (files && (copy || rule) || copy && place()) || k.1.kind == Kind::Rule && rule && files
        };
        match out.iter_mut().find(joins) {
            Some(((_, k), _, more)) => {
                k.lines += item.lines;
                k.ids.extend(item.ids);
                *more += 1;
                if *more <= ALSO {
                    let at: Vec<String> = item.places.iter().take(2).map(Place::said).collect();
                    k.also.push(at.join(" and ") + ", alike");
                }
            }
            None => out.push(((n, item), own, 0)),
        }
    }
    out.into_iter().map(|((n, mut item), _, more)| {
        if more > ALSO {
            item.also.push(format!("and {} more", more - ALSO));
        }
        (n, item)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: Kind, lines: u32, places: &[(&str, u32, u32)]) -> Of {
        let places = places.iter().map(|(p, a, b)| Place { path: (*p).into(), lines: (*a, *b), name: "f".into() }).collect();
        (0, Item { kind, places, chance: 0.9, lines, why: "so".into(), gain: None, next: String::new(), also: Vec::new(), ids: vec![lines as usize], held: "", unread: false })
    }

    #[test]
    fn what_a_file_repeats_is_told_whatever_its_twin() {
        let twins = Twins::copied("p", "");
        let out = within(vec![item(Kind::Copy, 30, &[("a.py", 1, 10), ("a.py", 21, 30), ("p/a.py", 1, 10), ("p/a.py", 21, 30)])], &twins);
        assert_eq!((out.len(), out[0].lines, out[0].places.len(), out[0].places[0].path.as_str()), (1, 10, 2, "a.py"));
        assert!(within(vec![item(Kind::Rule, 10, &[("a.py", 1, 1), ("p/a.py", 1, 1)])], &twins).is_empty());
    }

    fn told(items: Vec<Of>) -> Vec<Item> {
        within(items, &Twins::default())
    }

    fn within(items: Vec<Of>, twins: &Twins) -> Vec<Item> {
        group(items, twins, |_| 0.7, false).told.into_iter().map(|(_, i)| i).collect()
    }

    #[test]
    fn a_copied_folder_is_said_once() {
        let out = within(vec![
            item(Kind::Copy, 10, &[("x/a.py", 1, 10), ("y/a.py", 1, 10)]),
            item(Kind::Copy, 20, &[("x/a.py", 20, 30), ("y/a.py", 20, 30), ("z.py", 1, 11)]),
        ], &Twins::copied("y", "x"));
        assert_eq!((out.len(), out[0].lines, out[0].places.len()), (1, 10, 2));
    }

    #[test]
    fn what_stands_in_a_copy_is_told_with_it() {
        let out = told(vec![
            item(Kind::Copy, 40, &[("a.py", 1, 40), ("b.py", 1, 40)]),
            item(Kind::Copy, 8, &[("a.py", 5, 12), ("b.py", 5, 12), ("a.py", 30, 38)]),
            item(Kind::Rule, 3, &[("a.py", 6, 6), ("b.py", 6, 6)]),
        ]);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].lines, out[0].also.len()), (40, 0));
    }

    #[test]
    fn what_two_files_share_is_one_problem() {
        let mut other = item(Kind::Copy, 9, &[("a.py", 80, 89), ("a.py", 90, 99)]);
        other.1.places.iter_mut().for_each(|p| p.name = "g".into());
        let out = told(vec![
            item(Kind::Copy, 20, &[("a.py", 1, 20), ("b.py", 1, 20)]),
            item(Kind::Copy, 10, &[("a.py", 40, 50), ("b.py", 60, 70)]),
            other,
            item(Kind::Copy, 6, &[("a.py", 3, 8), ("c.py", 1, 6)]),
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].lines, out[0].ids.len(), out[0].also[0].as_str()), (36, 3, "a.py:40-50 f and b.py:60-70 f, alike"));
    }

    #[test]
    fn what_one_function_repeats_is_told_once() {
        let long = vec![
            item(Kind::Copy, 40, &[("a.py", 1, 10), ("a.py", 21, 30), ("b.py", 1, 10)]),
            item(Kind::Copy, 20, &[("a.py", 41, 50), ("a.py", 61, 70)]),
            item(Kind::Copy, 10, &[("c.py", 1, 5), ("c.py", 11, 15)]),
        ];
        assert_eq!(told(long).iter().map(|i| i.lines).collect::<Vec<_>>(), [60, 10]);
    }

    #[test]
    fn what_is_not_sure_is_only_counted() {
        let mut one = item(Kind::Copy, 20, &[("a.py", 1, 20), ("b.py", 1, 20)]);
        one.1.chance = 0.5;
        let sure = item(Kind::Copy, 5, &[("c.py", 1, 5), ("d.py", 1, 5)]);
        let lines = |all| {
            let out = group(vec![one.clone(), sure.clone()], &Twins::default(), |_| 0.7, all);
            (out.told.iter().map(|(_, i)| i.lines).collect::<Vec<_>>(), out.less_sure)
        };
        assert_eq!((lines(false), lines(true)), ((vec![5], 1), (vec![5, 20], 1)));
        // Two short functions beside long ones are not hundreds of lines to win.
        let mixed = item(Kind::Copy, 795, &[("a.py", 1, 32), ("b.py", 1, 32), ("c.py", 1, 400), ("d.py", 1, 400)]).1;
        assert_eq!((mixed.most(), one.1.most()), (96, 20));
    }
}
