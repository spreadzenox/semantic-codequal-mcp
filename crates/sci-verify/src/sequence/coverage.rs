//! Coverage ablation. A local region never discharges a whole function.
//! World analysis is intrinsic to lift replay even in the lift-only mode.
//! `+world` and `combined` certify a function by its `OPAQUE + VER`
//! outcome tree: every exit is modeled, opaque instructions stay ordered
//! opaque steps, and the tree replays from an independent re-lowering.
use super::outcome::{evaluate_outcomes, replay_outcome_tree};
use super::*;
use sci_norm::{is_pure_region, normalize, verify_witnesses};
use serde::Serialize;

#[derive(Default, Clone, Copy, Debug, Serialize)]
pub struct Coverage {
    pub all_outputs: bool,
    pub replayed: bool,
    pub closed: bool,
    pub local_regions: usize,
}

#[derive(Default, Debug, Serialize)]
pub struct CoverageReport {
    pub v2: Coverage,
    #[serde(rename = "+lift")]
    pub lift: Coverage,
    #[serde(rename = "+world")]
    pub world: Coverage,
    pub combined: Coverage,
    /// First abstention cause of the combined mode, if it does not certify.
    #[serde(skip)]
    pub blocker: Option<&'static str>,
    /// First abstention cause of the `+world` mode, if it does not certify.
    #[serde(skip)]
    pub world_blocker: Option<&'static str>,
    /// Shape of the combined outcome model, when one was built.
    #[serde(skip)]
    pub shape: Option<OutcomeShape>,
}

/// Size of an outcome model, for telemetry only.
#[derive(Default, Clone, Copy, Debug)]
pub struct OutcomeShape {
    pub paths: usize,
    pub steps: usize,
    pub loops: usize,
    pub lifted: usize,
    pub implicit_raises: usize,
}

impl Coverage {
    fn certifies(self) -> bool {
        self.all_outputs && self.replayed && self.closed
    }

    fn extend(self, extra: Self) -> Self {
        let mut result = if self.certifies() { self } else { extra };
        result.local_regions = self.local_regions + extra.local_regions;
        result
    }
}

fn baseline((m, id, s): SourceFunction<'_>) -> Coverage {
    let Ok(result) = normalize(m, id, s) else {
        return Coverage::default();
    };
    let certificate = result.certificates.last();
    Coverage {
        all_outputs: certificate.is_some(),
        replayed: certificate
            .is_some_and(|c| verify_witnesses(m, id, s, c).is_ok_and(|sig| sig == c.signature)),
        closed: result.proof_blockers.is_empty(),
        local_regions: 0,
    }
}

/// Pure blocks with a computation or binding outside the already lifted
/// blocks. Reported separately: a local region never discharges a function.
fn regions(f: &FunctionIr, w: &WorldState, skip: &BTreeSet<u32>) -> usize {
    f.blocks
        .iter()
        .filter(|b| {
            !skip.contains(&b.id)
                && is_pure_region(f, w, &[b.id])
                && b.insts.iter().any(|i| {
                    matches!(
                        i.opcode.as_str(),
                        "py.bind_local"
                            | "py.literal.list"
                            | "py.literal.tuple"
                            | "py.not_operator"
                            | "py.truth"
                            | "py.literal"
                    )
                })
        })
        .count()
}

fn replayed_lifts(side: &Side<'_>, w: &WorldState, laws: &LawSet) -> Vec<Lift> {
    side.lifts(laws)
        .into_iter()
        .filter(|l| side.replay(l, w, laws))
        .collect()
}

/// `OPAQUE + VER` outcome evaluation of the whole function. `with_loops`
/// selects the combined mode: replayed lifts and loop summaries.
fn outcome_mode(
    input: SourceFunction<'_>,
    f: &FunctionIr,
    w: &WorldState,
    lifts: Option<&[Lift]>,
    laws: &LawSet,
) -> (Coverage, Option<&'static str>, Option<OutcomeShape>) {
    let model = match evaluate_outcomes(f, w, lifts) {
        Ok(model) => model,
        Err(why) => return (Coverage::default(), Some(why.as_str()), None),
    };
    let shape = OutcomeShape {
        paths: model.tree.paths(),
        steps: model.steps.len(),
        loops: model.loops.len(),
        lifted: model.lifted,
        implicit_raises: model.implicit_raises.len(),
    };
    // Independent replay: re-lower the authenticated source, rebuild the
    // world and the lifts, re-evaluate and compare the canonical digest.
    let replayed = replay_outcome_tree(f, w, &model).is_ok()
        && checked(input).is_some_and(|m| {
            entry(&m, input.1).is_some_and(|g| {
                let world = analyze_world(g);
                let side = Side {
                    f: g,
                    module: Some(&m),
                };
                let again = lifts.map(|_| replayed_lifts(&side, &world, laws));
                world == *w
                    && evaluate_outcomes(g, &world, again.as_deref()).is_ok_and(|other| {
                        other.digest == model.digest
                            && other == model
                            && replay_outcome_tree(g, &world, &other).is_ok()
                    })
            })
        });
    let closed = f.assumptions.is_empty();
    let why = if !replayed {
        Some("replay")
    } else if !closed {
        Some("open-assumptions")
    } else {
        None
    };
    (
        Coverage {
            all_outputs: true,
            replayed,
            closed,
            local_regions: 0,
        },
        why,
        Some(shape),
    )
}

/// Run four independent certificate choices on the same validated snapshot.
/// Reuse common subproofs but never combine flags from different witnesses.
pub fn evaluate_function_coverage(input: SourceFunction<'_>, laws: &LawSet) -> CoverageReport {
    let fail = |why| CoverageReport {
        blocker: Some(why),
        world_blocker: Some(why),
        ..CoverageReport::default()
    };
    let Some(m) = checked(input) else {
        return fail("invalid-source-or-ir");
    };
    let Some(f) = entry(&m, input.1) else {
        return fail("entry-or-decorator");
    };
    if f.values.len() > 1024 || f.blocks.len() > 256 {
        return fail("budget");
    }
    let v2 = baseline(input);
    let side = Side {
        f,
        module: Some(&m),
    };
    let w = analyze_world(f);
    let mut blocks = BTreeSet::new();
    let mut lift = Coverage::default();
    let lifts = replayed_lifts(&side, &w, laws);
    for l in &lifts {
        blocks.extend(&l.blocks);
        lift.local_regions += 1;
        if covers(f, l, &w, laws) {
            lift.all_outputs = returned(f, l);
            lift.replayed = side.replay(l, &w, laws);
            lift.closed = equivalent_lifts(l, l, laws);
        }
    }
    let (mut world, world_blocker, _) = outcome_mode(input, f, &w, None, laws);
    world.local_regions = regions(f, &w, &BTreeSet::new());
    let (mut whole, combined_blocker, shape) = outcome_mode(input, f, &w, Some(&lifts), laws);
    whole.local_regions = regions(f, &w, &blocks);
    let combined = v2.extend(lift).extend(whole);
    CoverageReport {
        v2,
        lift: v2.extend(lift),
        world: v2.extend(world),
        combined,
        blocker: (!combined.certifies()).then(|| combined_blocker.unwrap_or("replay")),
        world_blocker: (!v2.extend(world).certifies()).then(|| world_blocker.unwrap_or("replay")),
        shape,
    }
}
