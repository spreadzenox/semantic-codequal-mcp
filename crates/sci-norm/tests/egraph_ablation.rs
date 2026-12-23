#[path = "egraph_ablation_support/mod.rs"]
mod support;

use sci_norm::*;
use std::sync::Mutex;
use std::time::Instant;

static TEST_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Config {
    DagN3,
    EGraphN3,
    EGraphN3N4,
}

impl Config {
    fn label(self) -> &'static str {
        match self {
            Self::DagN3 => "dag-n3",
            Self::EGraphN3 => "egraph-n3",
            Self::EGraphN3N4 => "egraph-n3-n4",
        }
    }

    fn profile(self, budget: EGraphBudget) -> ProfileConfig {
        match self {
            Self::DagN3 => ProfileConfig {
                use_egraph: false,
                enable_n4: false,
                budget,
            },
            Self::EGraphN3 => ProfileConfig {
                use_egraph: true,
                enable_n4: false,
                budget,
            },
            Self::EGraphN3N4 => ProfileConfig {
                use_egraph: true,
                enable_n4: true,
                budget,
            },
        }
    }
}

struct ResultRow {
    proved: bool,
    witnesses: Vec<RewriteWitness>,
    assumptions: Vec<String>,
    telemetry: EGraphTelemetry,
}

fn baseline_row(fixture: &support::Fixture, profile: ProfileConfig) -> (ResultRow, bool) {
    let left = normalize_with_profile(&fixture.module, fixture.left_id, &fixture.source, profile)
        .expect("baseline normalize left");
    let right = normalize_with_profile(&fixture.module, fixture.right_id, &fixture.source, profile)
        .expect("baseline normalize right");
    let lhs = left
        .certificates
        .iter()
        .find(|cert| cert.signature.level == Level::N3);
    let rhs = right
        .certificates
        .iter()
        .find(|cert| cert.signature.level == Level::N3);
    let (proved, invalid, witnesses, assumptions) = match (lhs, rhs) {
        (Some(lhs), Some(rhs)) if lhs.signature == rhs.signature => {
            let verified = verify_equivalence(
                (&fixture.module, fixture.left_id, &fixture.source, lhs),
                (&fixture.module, fixture.right_id, &fixture.source, rhs),
            )
            .unwrap_or(false);
            let mut assumptions: Vec<String> = Vec::new();
            for witness in &lhs.witnesses {
                for assumption in &witness.assumptions {
                    if !assumptions.contains(assumption) {
                        assumptions.push(assumption.clone());
                    }
                }
            }
            (verified, !verified, lhs.witnesses.clone(), assumptions)
        }
        _ => (false, false, Vec::new(), Vec::new()),
    };
    (
        ResultRow {
            proved,
            witnesses,
            assumptions,
            telemetry: EGraphTelemetry {
                elapsed_us: 0,
                peak_bytes: 0,
                enodes_used: 0,
                iters: 0,
                witness_verified: proved,
            },
        },
        invalid,
    )
}

fn egraph_row(fixture: &support::Fixture, profile: ProfileConfig) -> (ResultRow, bool) {
    let left = normalize_with_profile(&fixture.module, fixture.left_id, &fixture.source, profile)
        .expect("egraph normalize left");
    let right = normalize_with_profile(&fixture.module, fixture.right_id, &fixture.source, profile)
        .expect("egraph normalize right");
    let lhs = left
        .certificates
        .iter()
        .find(|cert| cert.signature.level == Level::N3);
    let rhs = right
        .certificates
        .iter()
        .find(|cert| cert.signature.level == Level::N3);
    let (normalized_proved, invalid_normalized, witnesses, assumptions) = match (lhs, rhs) {
        (Some(lhs), Some(rhs)) if lhs.signature == rhs.signature => {
            let verified = verify_equivalence(
                (&fixture.module, fixture.left_id, &fixture.source, lhs),
                (&fixture.module, fixture.right_id, &fixture.source, rhs),
            )
            .unwrap_or(false);
            let mut assumptions: Vec<String> = Vec::new();
            for witness in &lhs.witnesses {
                for assumption in &witness.assumptions {
                    if !assumptions.contains(assumption) {
                        assumptions.push(assumption.clone());
                    }
                }
            }
            (verified, !verified, lhs.witnesses.clone(), assumptions)
        }
        _ => (false, false, Vec::new(), Vec::new()),
    };
    let checked = check_egraph_equivalence(
        (&fixture.module, fixture.left_id, &fixture.source),
        (&fixture.module, fixture.right_id, &fixture.source),
        profile,
    )
    .expect("check_egraph_equivalence");
    let check_proved = checked.verdict == EGraphVerdict::Proved;
    assert_eq!(
        normalized_proved, check_proved,
        "profile and check disagree on {} ({})",
        fixture.name, profile.enable_n4
    );
    let invalid = invalid_normalized
        || (check_proved && !checked.telemetry.witness_verified)
        || (check_proved
            && checked
                .witnesses
                .iter()
                .any(|witness| witness.rule_id.is_empty()));
    if check_proved {
        assert!(checked.telemetry.witness_verified);
        for witness in &checked.witnesses {
            if witness.rule_id.starts_with("n4.") {
                assert!(witness
                    .assumptions
                    .iter()
                    .any(|item| item == PURE_EXACT_INT));
            }
        }
    }
    let mut all_witnesses = witnesses;
    all_witnesses.extend(checked.witnesses.iter().cloned());
    let mut all_assumptions = assumptions;
    for assumption in checked.assumptions.iter() {
        if !all_assumptions.contains(assumption) {
            all_assumptions.push(assumption.clone());
        }
    }
    (
        ResultRow {
            proved: normalized_proved,
            witnesses: all_witnesses,
            assumptions: all_assumptions,
            telemetry: checked.telemetry,
        },
        invalid,
    )
}

fn timed_pair(fixture: &support::Fixture, config: Config) -> u64 {
    let profile = config.profile(EGraphBudget::default());
    let start = Instant::now();
    match config {
        Config::DagN3 => {
            let _ = baseline_row(fixture, profile);
        }
        Config::EGraphN3 | Config::EGraphN3N4 => {
            let _ = check_egraph_equivalence(
                (&fixture.module, fixture.left_id, &fixture.source),
                (&fixture.module, fixture.right_id, &fixture.source),
                profile,
            )
            .expect("timed check");
        }
    }
    u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX)
}

fn percentile(sorted: &[u64], percentile: usize) -> u64 {
    assert!(!sorted.is_empty());
    let rank = (sorted.len() * percentile).div_ceil(100);
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)]
}

struct Summary {
    admissible_equiv: usize,
    adversarial: usize,
    proved_equiv: usize,
    false_proofs: usize,
    invalid_witnesses: usize,
    max_peak_bytes: u64,
    max_enodes: usize,
    max_iters: usize,
    median_us: u64,
    p95_us: u64,
    max_us: u64,
}

impl Summary {
    fn prove_rate(&self) -> f64 {
        if self.admissible_equiv == 0 {
            0.0
        } else {
            100.0 * self.proved_equiv as f64 / self.admissible_equiv as f64
        }
    }
}

#[test]
fn egraph_ablation_keep_drop() {
    let _guard = TEST_LOCK.lock().expect("test lock");
    let fixtures = support::load_fixtures();
    assert!(
        fixtures.len() >= 30,
        "expected at least 30 fixtures, got {}",
        fixtures.len()
    );
    let adversarial_count = fixtures
        .iter()
        .filter(|fixture| !fixture.expected_equivalent)
        .count();
    assert!(
        adversarial_count >= 10,
        "expected at least 10 adversarial pairs, got {adversarial_count}"
    );
    let admissible_equiv: Vec<_> = fixtures
        .iter()
        .filter(|fixture| fixture.expected_equivalent && fixture.contract.is_some())
        .collect();
    assert!(admissible_equiv.len() >= 30);

    let mut summaries = Vec::new();
    for config in [Config::DagN3, Config::EGraphN3, Config::EGraphN3N4] {
        let profile = config.profile(EGraphBudget::default());
        let mut proved = 0usize;
        let mut false_proofs = 0usize;
        let mut invalid = 0usize;
        let mut max_peak = 0u64;
        let mut max_enodes = 0usize;
        let mut max_iters = 0usize;
        let mut proved_witnesses = 0usize;
        let mut n4_rule_uses = 0usize;
        for fixture in &fixtures {
            let (row, row_invalid) = match config {
                Config::DagN3 => baseline_row(fixture, profile),
                Config::EGraphN3 | Config::EGraphN3N4 => egraph_row(fixture, profile),
            };
            if row_invalid {
                invalid += 1;
            }
            if row.proved {
                assert!(row.telemetry.witness_verified || config == Config::DagN3);
                proved_witnesses += row.witnesses.len();
                for witness in &row.witnesses {
                    if witness.rule_id.starts_with("n4.") {
                        n4_rule_uses += 1;
                    }
                }
                if config == Config::EGraphN3 {
                    assert!(row
                        .witnesses
                        .iter()
                        .all(|witness| !witness.rule_id.starts_with("n4.")));
                    assert!(row.assumptions.is_empty());
                }
                if !fixture.expected_equivalent {
                    false_proofs += 1;
                }
                if fixture.expected_equivalent && fixture.contract.is_some() {
                    proved += 1;
                }
            }
            max_peak = max_peak.max(row.telemetry.peak_bytes);
            max_enodes = max_enodes.max(row.telemetry.enodes_used);
            max_iters = max_iters.max(row.telemetry.iters);
        }
        if config == Config::EGraphN3N4 {
            assert!(n4_rule_uses >= 8, "expected N4 rules to be exercised");
        }
        // Five warmups over every fixture, then twelve observations per fixture.
        for _ in 0..5 {
            for fixture in &fixtures {
                let _ = timed_pair(fixture, config);
            }
        }
        let mut observations = Vec::with_capacity(fixtures.len() * 12);
        for _ in 0..12 {
            for fixture in &fixtures {
                observations.push(timed_pair(fixture, config));
            }
        }
        observations.sort_unstable();
        assert!(observations.len() >= 100);
        let summary = Summary {
            admissible_equiv: admissible_equiv.len(),
            adversarial: adversarial_count,
            proved_equiv: proved,
            false_proofs,
            invalid_witnesses: invalid,
            max_peak_bytes: max_peak,
            max_enodes,
            max_iters,
            median_us: percentile(&observations, 50),
            p95_us: percentile(&observations, 95),
            max_us: *observations.last().expect("observations"),
        };
        println!(
            "ABLATION config={} admissible_equiv={} proved={} rate={:.3}% adversarial={} false_proofs={} invalid_witnesses={} proved_witnesses={} max_peak_bytes={} max_enodes={} max_iters={} observations={} median_us={} p95_us={} max_us={}",
            config.label(),
            summary.admissible_equiv,
            summary.proved_equiv,
            summary.prove_rate(),
            summary.adversarial,
            summary.false_proofs,
            summary.invalid_witnesses,
            proved_witnesses,
            summary.max_peak_bytes,
            summary.max_enodes,
            summary.max_iters,
            observations.len(),
            summary.median_us,
            summary.p95_us,
            summary.max_us,
        );
        assert_eq!(summary.false_proofs, 0, "{}", config.label());
        assert_eq!(summary.invalid_witnesses, 0, "{}", config.label());
        assert!(
            summary.max_peak_bytes <= 16 * 1024 * 1024,
            "{} memory {}",
            config.label(),
            summary.max_peak_bytes
        );
        assert!(
            summary.median_us <= 60_000,
            "{} median {} us",
            config.label(),
            summary.median_us
        );
        assert!(
            summary.p95_us <= 60_000,
            "{} p95 {} us",
            config.label(),
            summary.p95_us
        );
        summaries.push(summary);
    }
    let baseline = &summaries[0];
    let n3 = &summaries[1];
    let n3n4 = &summaries[2];
    let gain_n3 = n3.prove_rate() - baseline.prove_rate();
    let gain_n3n4 = n3n4.prove_rate() - baseline.prove_rate();
    println!(
        "ABLATION_KEEP_DROP dag_rate={:.3}% egraph_n3_rate={:.3}% egraph_n3n4_rate={:.3}% gain_n3_pp={:.3} gain_n3n4_pp={:.3} false_proofs={} invalid_witnesses={} max_peak_bytes={} max_median_us={} max_p95_us={}",
        baseline.prove_rate(),
        n3.prove_rate(),
        n3n4.prove_rate(),
        gain_n3,
        gain_n3n4,
        summaries.iter().map(|summary| summary.false_proofs).sum::<usize>(),
        summaries
            .iter()
            .map(|summary| summary.invalid_witnesses)
            .sum::<usize>(),
        summaries
            .iter()
            .map(|summary| summary.max_peak_bytes)
            .max()
            .unwrap_or(0),
        summaries
            .iter()
            .map(|summary| summary.median_us)
            .max()
            .unwrap_or(0),
        summaries
            .iter()
            .map(|summary| summary.p95_us)
            .max()
            .unwrap_or(0),
    );
    assert!(
        gain_n3 >= 5.0,
        "N3 gain {gain_n3} points below Keep threshold"
    );
    assert!(
        gain_n3n4 >= 5.0,
        "N3+N4 gain {gain_n3n4} points below Keep threshold"
    );
    assert!(n3n4.proved_equiv >= n3.proved_equiv);
}

#[test]
fn budget_exhaustion_is_never_a_proof() {
    let _guard = TEST_LOCK.lock().expect("test lock");
    let fixtures = support::load_fixtures();
    let fixture = fixtures
        .iter()
        .find(|fixture| fixture.name == "01_comm_add")
        .expect("fixture");
    let tight_cases = [
        (
            "max_enodes",
            EGraphBudget {
                max_enodes: 1,
                ..EGraphBudget::default()
            },
        ),
        (
            "max_bytes",
            EGraphBudget {
                max_bytes: 64,
                ..EGraphBudget::default()
            },
        ),
        (
            "budget_ms",
            EGraphBudget {
                budget_ms: 0,
                ..EGraphBudget::default()
            },
        ),
        (
            "max_iters",
            EGraphBudget {
                max_iters: 0,
                ..EGraphBudget::default()
            },
        ),
    ];
    for (label, budget) in tight_cases {
        let equivalence = check_egraph_equivalence(
            (&fixture.module, fixture.left_id, &fixture.source),
            (&fixture.module, fixture.right_id, &fixture.source),
            ProfileConfig {
                use_egraph: true,
                enable_n4: true,
                budget,
            },
        )
        .expect("check with tight budget");
        assert_eq!(
            equivalence.verdict,
            EGraphVerdict::BudgetExhausted,
            "{label}: {:?}",
            equivalence.verdict
        );
        assert!(!equivalence.telemetry.witness_verified, "{label}");
        assert!(equivalence.witnesses.is_empty(), "{label}");
    }
}

#[test]
fn forged_egraph_certificates_are_rejected() {
    let _guard = TEST_LOCK.lock().expect("test lock");
    let fixtures = support::load_fixtures();
    let comm = fixtures
        .iter()
        .find(|fixture| fixture.name == "01_comm_add")
        .expect("comm fixture");
    let profile = Config::EGraphN3.profile(EGraphBudget::default());
    let result =
        normalize_with_profile(&comm.module, comm.right_id, &comm.source, profile).unwrap();
    let certificate = result
        .certificates
        .iter()
        .find(|cert| cert.signature.level == Level::N3)
        .expect("N3 certificate");
    assert!(!certificate.witnesses.is_empty());
    assert!(verify_witnesses(&comm.module, comm.right_id, &comm.source, certificate).is_ok());
    let mut bad_signature = certificate.clone();
    let mut record: serde_json::Value =
        serde_json::from_str(&certificate.signature.canonical).unwrap();
    record["term"] = serde_json::json!(["int", "0"]);
    bad_signature.signature.canonical = serde_json::to_string(&record).unwrap();
    assert!(verify_witnesses(&comm.module, comm.right_id, &comm.source, &bad_signature).is_err());
    let mut bad_witness = certificate.clone();
    bad_witness.witnesses[0].rule_id = "n3.egraph.mul-zero-right".into();
    assert!(verify_witnesses(&comm.module, comm.right_id, &comm.source, &bad_witness).is_err());
    let mut bad_profile = certificate.clone();
    bad_profile.signature.profile = EGRAPH_N4_PROFILE.into();
    assert!(verify_witnesses(&comm.module, comm.right_id, &comm.source, &bad_profile).is_err());

    let mul_two = fixtures
        .iter()
        .find(|fixture| fixture.name == "13_mul_two_right")
        .expect("mul two fixture");
    let n4_profile = Config::EGraphN3N4.profile(EGraphBudget::default());
    let result = normalize_with_profile(
        &mul_two.module,
        mul_two.left_id,
        &mul_two.source,
        n4_profile,
    )
    .unwrap();
    let n4_cert = result
        .certificates
        .iter()
        .find(|cert| cert.signature.level == Level::N3)
        .expect("N4 certificate");
    assert!(verify_witnesses(&mul_two.module, mul_two.left_id, &mul_two.source, n4_cert).is_ok());
    assert!(n4_cert
        .witnesses
        .iter()
        .any(|witness| witness.rule_id.starts_with("n4.")
            && witness
                .assumptions
                .iter()
                .any(|assumption| assumption == PURE_EXACT_INT)));
    let mut missing_assumption = n4_cert.clone();
    for witness in &mut missing_assumption.witnesses {
        witness.assumptions.clear();
    }
    assert!(verify_witnesses(
        &mul_two.module,
        mul_two.left_id,
        &mul_two.source,
        &missing_assumption
    )
    .is_err());
}
