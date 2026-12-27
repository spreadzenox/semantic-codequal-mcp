//! Answers for every call of the Rust files of a project.
use super::hir::NO;
use super::infer::{Found, Infer, Reach};
use super::sigs::Checker;
use super::ty::Ty;
use super::world::Owner;
use crate::link::{parallel, Answer, Id, Project, Target, Why};
use crate::unit::Ex;

/// One body to read: function, or constant of this type.
enum Job {
    Fn(u32),
    Const(u32),
    /// Whatever stands outside of both.
    Loose,
}

pub fn resolve(p: &Project, out: &mut [Vec<Answer>]) {
    let units = &p.units;
    if !units.iter().any(|u| !u.library && u.rust.is_some()) {
        return;
    }
    let later = std::sync::OnceLock::new();
    let c = Checker::new(units, &later);
    let mut held: Vec<Vec<bool>> = units
        .iter()
        .map(|u| vec![false; u.rust.as_ref().map_or(0, |r| r.bodies.len())])
        .collect();
    let mut jobs = Vec::new();
    let mut take = |unit: u32, body: u32, job: Job| {
        if body != NO && !units[unit as usize].library && c.w.first[unit as usize] != NO {
            held[unit as usize][body as usize] = true;
            jobs.push((unit, body, job));
        }
    };
    for (f, def) in c.w.fns.iter().enumerate() {
        take(def.unit, def.hir.body, Job::Fn(f as u32));
    }
    for (k, def) in c.w.consts.iter().enumerate() {
        take(def.unit, def.body, Job::Const(k as u32));
    }
    for (u, list) in held.iter().enumerate() {
        if units[u].library || c.w.first[u] == NO {
            continue;
        }
        for (b, held) in list.iter().enumerate() {
            if !held {
                jobs.push((u as u32, b as u32, Job::Loose));
            }
        }
    }
    for (u, unit) in units.iter().enumerate() {
        if unit.rust.is_some() && !unit.library {
            out[u] = unit
                .calls
                .iter()
                .map(|_| Answer::from(Target::Unknown(Why::Expression)))
                .collect();
        }
    }
    // Neighbours together: they need the same names.
    let blocks: Vec<_> = jobs.chunks(16).collect();
    let numbers: Vec<u32> = (0..blocks.len() as u32).collect();
    let parts = parallel(
        &numbers,
        || (),
        |(), block| {
            let mut found = Vec::new();
            for job in blocks[block as usize] {
                one(&c, job, &mut found);
            }
            found
        },
    );
    for (u, site, answer) in parts.into_iter().flat_map(|p| p.1) {
        let slot = &mut out[u as usize][site as usize];
        // The first body that holds the call speaks for it.
        if matches!(slot.target, Target::Unknown(_)) {
            *slot = answer;
        }
    }
    for (u, unit) in units.iter().enumerate() {
        if unit.rust.is_none() || unit.library {
            continue;
        }
        for (site, answer) in unit.calls.iter().zip(&mut out[u]) {
            if let (Target::Unknown(_), Ex::Member(_, name)) = (&answer.target, &site.callee) {
                answer.likely = p.only_named(name);
            }
        }
    }
}

fn one(c: &Checker<'_>, job: &(u32, u32, Job), out: &mut Vec<(u32, u32, Answer)>) {
    let (unit, body, job) = job;
    let rust = c.w.units[*unit as usize]
        .rust
        .as_ref()
        .expect("a Rust unit");
    let body = &rust.bodies[*body as usize];
    let module = c.w.first[*unit as usize] + body.module;
    let mut infer = match job {
        Job::Fn(f) => {
            let mut i = Infer::new(c, *unit, body, c.in_fn(*f));
            i.function(*f);
            i
        }
        Job::Const(k) => {
            let def = &c.w.consts[*k as usize];
            let mut i = Infer::new(c, *unit, body, c.in_owner(def.owner, module));
            if let Owner::Trait(_) | Owner::Impl(_) = def.owner {
                let preds = match def.owner {
                    Owner::Impl(o) => c.head(o).params.preds.clone(),
                    _ => Vec::new(),
                };
                i.assume(&preds);
            }
            let ty = c.const_type(*k);
            i.constant(&ty);
            i
        }
        Job::Loose => {
            let mut i = Infer::new(c, *unit, body, c.in_owner(Owner::None, module));
            i.constant(&Ty::Unknown(Why::Expression));
            i
        }
    };
    let found = std::mem::take(&mut infer.found);
    for Found {
        site,
        reach,
        likely,
    } in found
    {
        let target = target(c, &infer.exact(&reach));
        out.push((
            *unit,
            site,
            Answer {
                observed: likely,
                ..Answer::from(target)
            },
        ));
    }
}

fn target(c: &Checker<'_>, reach: &Reach) -> Target {
    match reach {
        Reach::Fn(f, _) => {
            let def = &c.w.fns[*f as usize];
            match def.hir.decl {
                // Its name was given to the macro.
                NO if def.by != NO => target(c, &Reach::Macro(def.by)),
                item => Target::Function(Id {
                    unit: def.unit,
                    item,
                }),
            }
        }
        Reach::Make(d, v) => {
            let def = &c.w.datas[*d as usize];
            let v = &def.hir.variants[*v as usize];
            if def.hir.decl == NO && v.decl == NO {
                return target(c, &Reach::Macro(def.by));
            }
            Target::Class(Id {
                unit: def.unit,
                item: if v.decl == NO { def.hir.decl } else { v.decl },
            })
        }
        Reach::Closure(unit, item) => Target::Function(Id {
            unit: *unit,
            item: *item,
        }),
        Reach::Macro(m) => {
            let def = &c.w.macros[*m as usize];
            Target::Function(Id {
                unit: def.unit,
                item: def.decl,
            })
        }
        Reach::Outside(name) => Target::Library(name.clone()),
        Reach::Unknown(w) => Target::Unknown(*w),
    }
}
