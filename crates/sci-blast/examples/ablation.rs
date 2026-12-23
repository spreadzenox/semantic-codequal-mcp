use sci_blast::{BlastIndex, Config, ProfileV2};
use std::collections::BTreeMap;
use std::time::Instant;

#[derive(serde::Deserialize)]
struct Case {
    name: String,
    source: String,
    gold: Option<[[u64; 2]; 2]>,
}

fn iou(a: &sci_ir::Span, [lo, hi]: [u64; 2]) -> f64 {
    a.end.min(hi).saturating_sub(a.start.max(lo)) as f64 / (a.end.max(hi) - a.start.min(lo)) as f64
}

fn main() {
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("../../../fixtures/blast_v2/cases.json")).unwrap();
    let modules: Vec<_> = cases
        .iter()
        .map(|c| sci_frontend_py::lower_python("cases.py", &c.source))
        .collect();
    let off = ProfileV2::default();
    let all = ProfileV2 {
        randstrobes: true,
        open: true,
        closed: true,
        adaptive: true,
        statements: true,
        generalize: true,
    };
    let profiles = [
        ("v2", off),
        (
            "strobe",
            ProfileV2 {
                randstrobes: true,
                ..off
            },
        ),
        ("open", ProfileV2 { open: true, ..off }),
        (
            "closed",
            ProfileV2 {
                closed: true,
                ..off
            },
        ),
        (
            "union",
            ProfileV2 {
                randstrobes: true,
                open: true,
                closed: true,
                ..off
            },
        ),
        (
            "band",
            ProfileV2 {
                adaptive: true,
                ..off
            },
        ),
        (
            "ast",
            ProfileV2 {
                statements: true,
                ..off
            },
        ),
        (
            "n3",
            ProfileV2 {
                generalize: true,
                ..off
            },
        ),
        ("all", all),
    ];
    #[derive(Default)]
    struct Metrics {
        times: Vec<u128>,
        tp: usize,
        fp: usize,
        exact: usize,
        helpers: usize,
    }
    let positives = cases.iter().filter(|c| c.gold.is_some()).count();
    let mut metrics: Vec<Metrics> = profiles.iter().map(|_| Metrics::default()).collect();
    // Rotate the order to share temporal variation in VPS load.
    for rep in 0..21 {
        for (case_id, (case, module)) in cases.iter().zip(&modules).enumerate() {
            for offset in 0..profiles.len() {
                let id = (case_id + rep + offset) % profiles.len();
                let (name, v2) = profiles[id];
                let m = &mut metrics[id];
                let start = Instant::now();
                let result = BlastIndex::with_sources(
                    module,
                    Config {
                        v2: Some(v2),
                        ..Config::default()
                    },
                    BTreeMap::from([(0, case.source.as_str())]),
                )
                .unwrap()
                .search();
                if rep != 0 {
                    m.times.push(start.elapsed().as_micros());
                    continue;
                }
                assert!(result.stats.cells <= 2_000_000);
                let top = result.candidates.iter().find(|c| {
                    c.left.function == c.right.function
                        && c.left.function != 0
                        && c.left.span.end <= c.right.span.start
                        && c.significance.reportable()
                });
                if let Some(c) = top {
                    m.helpers += usize::from(c.factorization.preview.is_some());
                    if let Some([a, b]) = case.gold {
                        m.tp += 1;
                        m.exact +=
                            usize::from(iou(&c.left.span, a).min(iou(&c.right.span, b)) >= 0.70);
                    } else {
                        eprintln!("{name} FP {}", case.name);
                        m.fp += 1
                    }
                    for s in [&c.left.span, &c.right.span] {
                        assert!(
                            case.source.get(s.start as usize..s.end as usize).is_some(),
                            "{}",
                            case.name
                        );
                    }
                }
            }
        }
    }
    for (
        (name, _),
        Metrics {
            mut times,
            tp,
            fp,
            exact,
            helpers,
        },
    ) in profiles.into_iter().zip(metrics)
    {
        times.sort();
        println!("{name} tp {tp}/{positives} fp {fp} exact {exact} helper {helpers} R {:.3} P {:.3} F1 {:.3} us {} {}",tp as f64/positives as f64,tp as f64/(tp+fp) as f64,2.*exact as f64/(tp+fp+positives) as f64,times[times.len()/2-1],times[times.len()*95/100-1]);
    }
}
