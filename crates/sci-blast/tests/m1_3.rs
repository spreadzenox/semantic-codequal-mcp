use sci_blast::*;
use sci_frontend_py::lower_python;
use sci_ir::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

fn cases(category: &str) -> Vec<(String, String)> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/m1_3");
    let mut cases: Vec<_> = std::fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|file| file.extension().is_some_and(|ext| ext == "py"))
        .filter_map(|path| {
            let source = std::fs::read_to_string(&path).unwrap();
            let annotation = source.lines().next().unwrap();
            annotation
                .starts_with(&format!("# {category} | "))
                .then(|| {
                    (
                        path.file_name().unwrap().to_string_lossy().into_owned(),
                        source,
                    )
                })
        })
        .collect();
    cases.sort_unstable();
    assert!(!cases.is_empty(), "{category}");
    cases
}

fn lower(name: &str, source: &str) -> ModuleIr {
    let module = lower_python(name, source);
    module.validate().unwrap();
    module
}

fn search(module: &ModuleIr, source: &str, config: Config) -> SearchResult {
    BlastIndex::with_sources(module, config, BTreeMap::from([(0, source)]))
        .unwrap()
        .search()
}

fn between(start: &str, end: &str, f: &FunctionIr, source: &str) -> Span {
    let offset = f.span.start as usize;
    let text = &source[offset..f.span.end as usize];
    let begin = text.find(start).unwrap() + offset;
    let end = text.rfind(end).unwrap() + offset;
    Span {
        file: f.span.file,
        start: begin as u64,
        end: end as u64,
    }
}

fn true_functions(module: &ModuleIr) -> (&FunctionIr, &FunctionIr) {
    (&module.functions[1], &module.functions[2])
}

#[test]
fn exact_and_alpha_clones() {
    for (category, expected) in [
        ("exact", CloneClass::N1Exact),
        ("alpha", CloneClass::N1AlphaRenamed),
    ] {
        for (name, source) in cases(category) {
            let module = lower(&name, &source);
            let result = search(&module, &source, Config::default());
            assert!(
                result.candidates.iter().any(|hit| {
                    hit.left.function == 1
                        && hit.right.function == 2
                        && hit.class == expected
                        && hit
                            .alignment
                            .as_ref()
                            .is_some_and(|alignment| alignment.score > 0)
                        && source
                            .get(hit.left.span.start as usize..hit.left.span.end as usize)
                            .is_some()
                        && source
                            .get(hit.right.span.start as usize..hit.right.span.end as usize)
                            .is_some()
                }),
                "{name}: {:?}",
                result
                    .candidates
                    .iter()
                    .map(|hit| (hit.left.function, hit.right.function, hit.class))
                    .collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn local_affine_traceback_includes_type_three_gaps() {
    for (name, source) in cases("gap") {
        let module = lower(&name, &source);
        let (a, b) = true_functions(&module);
        let result = compare_chunks(a, &a.span, b, &b.span).unwrap();
        let alignment = result.alignment.expect(&name);
        assert!(
            alignment.path.iter().any(|run| run.step != Step::Pair),
            "{name}: {alignment:?}"
        );
        assert_eq!(result.class, Some(CloneClass::N2N3Structural), "{name}");
        let indexed = BlastIndex::new(&module, Config::default())
            .unwrap()
            .search();
        assert!(
            indexed.candidates.iter().any(|hit| {
                hit.left.function == 1
                    && hit.right.function == 2
                    && hit.alignment.as_ref().is_some_and(|alignment| {
                        alignment.path.iter().any(|run| run.step != Step::Pair)
                    })
            }),
            "{name}: {:?}",
            indexed.stats
        );
    }
}

#[test]
fn wl_votes_find_reorders_with_sequence_channel_disabled() {
    for (name, source) in cases("wl") {
        let module = lower(&name, &source);
        let config = Config {
            masks: Vec::new(),
            ..Config::default()
        };
        let result = BlastIndex::new(&module, config).unwrap().search();
        assert!(
            result.candidates.iter().any(|hit| {
                hit.left.function == 1
                    && hit.right.function == 2
                    && hit.wl_pairs.windows(2).any(|pairs| pairs[0].1 > pairs[1].1)
                    && hit.class == CloneClass::N2N3Structural
            }),
            "{name}: {:?}",
            result.stats
        );
    }
}

#[test]
fn intra_search_orients_and_deduplicates_distinct_occurrences() {
    for (name, source) in cases("intra") {
        let module = lower(&name, &source);
        let result = search(&module, &source, Config::default());
        let mut spans = BTreeSet::new();
        let intra: Vec<_> = result
            .candidates
            .iter()
            .filter(|hit| hit.left.function == 1 && hit.right.function == 1)
            .collect();
        assert!(
            intra.iter().any(
                |hit| hit.left.span.end <= hit.right.span.start && hit.left.ordinals.len() >= 5
            ),
            "{name}: {:?}",
            result.stats
        );
        for hit in intra {
            assert!(hit.left.span.start < hit.right.span.start);
            assert!(spans.insert((
                hit.left.span.start,
                hit.left.span.end,
                hit.right.span.start,
                hit.right.span.end
            )));
            if let Some(alignment) = &hit.alignment {
                let (mut i, mut j) = (alignment.left.start, alignment.right.start);
                for run in &alignment.path {
                    for _ in 0..run.len {
                        assert!(i < j, "{name} {i} {j}");
                        if run.step != Step::RightOnly {
                            i += 1;
                        }
                        if run.step != Step::LeftOnly {
                            j += 1;
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn explicit_overlap_retains_alignment_and_diagnosis() {
    for (name, source) in cases("overlap") {
        let module = lower(&name, &source);
        let function = &module.functions[1];
        let left = between("a = 1", "\n    e = 5", function, &source);
        let right = between("b = 2", "\n    return", function, &source);
        let result = compare_chunks(function, &left, function, &right).unwrap();
        assert!(result.alignment.is_some());
        let factor = result.factorization.unwrap();
        assert!(!factor.eligible);
        assert!(factor.reasons.contains(&Ineligibility::Overlap));
        let indexed = BlastIndex::new(&module, Config::default())
            .unwrap()
            .search();
        assert!(
            indexed.candidates.iter().any(|hit| {
                hit.left.function == 1
                    && hit.right.function == 1
                    && hit.left.span.start < hit.right.span.start
                    && hit.right.span.start < hit.left.span.end
                    && hit.factorization.reasons.contains(&Ineligibility::Overlap)
            }),
            "{name}: {:?}",
            indexed.stats
        );
    }
}

#[test]
fn conflicting_effects_are_zero_even_for_identical_opcode_streams() {
    for (name, source) in cases("effect") {
        let mut module = lower(&name, &source);
        let literal = module.functions[2]
            .blocks
            .iter_mut()
            .flat_map(|block| &mut block.insts)
            .find(|inst| inst.opcode == "py.literal")
            .unwrap();
        let bit = if name.contains("write") {
            EffectMask::WRITE
        } else if name.contains("suspend") {
            EffectMask::SUSPEND
        } else {
            EffectMask::IO
        };
        literal.effects = EffectMask::certain(bit);
        module.validate().unwrap();
        let (a, b) = true_functions(&module);
        let result = compare_chunks(a, &a.span, b, &b.span).unwrap();
        assert!(result.alignment.is_some());
        let factor = result.factorization.unwrap();
        assert!(!factor.eligible);
        assert_eq!(factor.compat_effects, Some(0.0));
        assert!(factor.reasons.contains(&Ineligibility::IncompatibleEffects));
    }
}

#[test]
fn helper_preview_preserves_order_reuses_holes_and_returns_live_output() {
    for (name, source) in cases("helper") {
        let module = lower(&name, &source);
        let (a, b) = true_functions(&module);
        let a_span = between("a =", "\n    return", a, &source);
        let b_span = between("a =", "\n    return", b, &source);
        let comparison = compare_chunks(a, &a_span, b, &b_span).unwrap();
        let factor = comparison.factorization.unwrap();
        assert!(factor.eligible, "{name}: {factor:?}");
        assert_eq!(factor.factorizability_score, Some(1.0));
        assert_eq!(factor.left.exits[0].live_out.len(), 1);
        let preview = factor.preview.expect(&name);
        let count = if name.contains("reused") {
            1
        } else if name.contains("literal") {
            2
        } else {
            0
        };
        assert_eq!(preview.parameters.len(), count, "{name}");
        assert!(preview.output.is_some());
        if name.contains("reused") {
            assert_eq!(preview.body[0].operands, preview.body[1].operands);
        }
    }
}

#[test]
fn control_transfers_block_automatic_extraction() {
    for (name, source) in cases("control") {
        let module = lower(&name, &source);
        let f = &module.functions[1];
        let span = if name.contains("break") {
            between("a = 1", "\n    return", f, &source)
        } else if name.contains("continue") {
            Span {
                start: source.find("a = 1").unwrap() as u64,
                ..f.span.clone()
            }
        } else {
            f.span.clone()
        };
        let result = compare_chunks(f, &span, f, &span).unwrap();
        let reason = if name.contains("finally") {
            Ineligibility::Finally
        } else {
            Ineligibility::NonLocalExit
        };
        let factor = result.factorization.unwrap();
        assert!(!factor.eligible);
        assert!(factor.reasons.contains(&reason), "{name}: {factor:?}");
        if name.contains("break") || name.contains("continue") {
            let expected = if name.contains("break") {
                ExitKind::Break
            } else {
                ExitKind::Continue
            };
            assert!(
                factor.left.exits.iter().any(|exit| exit.kind == expected),
                "{name}"
            );
        }
    }
}

#[test]
fn frequent_boilerplate_has_no_structural_hit_between_functions() {
    for (name, source) in cases("boilerplate") {
        let module = lower(&name, &source);
        let result = BlastIndex::new(&module, Config::default())
            .unwrap()
            .search();
        assert!(result.stats.filtered_seeds >= 50);
        assert!(result
            .candidates
            .iter()
            .all(|hit| hit.left.function == 0 || hit.left.function == hit.right.function));
    }
}

#[test]
fn repeated_search_and_small_cell_budget_are_deterministic() {
    let (name, source) = cases("gap").pop().unwrap();
    let module = lower(&name, &source);
    let config = Config {
        cell_budget: 29,
        ..Config::default()
    };
    let a = search(&module, &source, config.clone());
    let b = search(&module, &source, config.clone());
    assert_eq!(a, b);
    assert_eq!(a.stats.cells, config.cell_budget);
    assert!(a.stats.truncated);
    let (left, right) = true_functions(&module);
    for cell_budget in [0, 1, 21, 100, 8_000] {
        let config = Config {
            cell_budget,
            ..Config::default()
        };
        let result =
            compare_chunks_with_config(left, &left.span, right, &right.span, &config).unwrap();
        assert_eq!(
            result,
            compare_chunks_with_config(left, &left.span, right, &right.span, &config).unwrap()
        );
        assert!(result.stats.cells <= cell_budget);
        assert_eq!(result.stats.truncated, cell_budget < 8_000);
    }
}

#[test]
fn instruction_order_ignores_instruction_ids() {
    let (name, source) = cases("control")
        .into_iter()
        .find(|(name, _)| name.contains("break"))
        .unwrap();
    let module = lower(&name, &source);
    let mut renumbered = module.clone();
    for function in &mut renumbered.functions {
        let map = |id| 100_000 - id;
        for inst in function
            .blocks
            .iter_mut()
            .flat_map(|block| &mut block.insts)
        {
            inst.id = map(inst.id);
        }
        function.blocks.reverse();
        for edge in &mut function.dfg {
            edge.user = map(edge.user);
        }
        for edge in &mut function.pdg {
            edge.from = map(edge.from);
            edge.to = map(edge.to);
        }
        for call in &mut function.calls {
            call.inst = map(call.inst);
        }
        for origin in &mut function.unknowns {
            origin.inst = origin.inst.map(map);
        }
        for value in &mut function.values {
            if let Knowledge::Unknown(origin) = &mut value.types {
                origin.inst = origin.inst.map(map);
            }
            if let Knowledge::Unknown(origin) = &mut value.range {
                origin.inst = origin.inst.map(map);
            }
            if let Knowledge::Unknown(origin) = &mut value.expr {
                origin.inst = origin.inst.map(map);
            }
        }
    }
    let a = BlastIndex::new(&module, Config::default()).unwrap();
    let b = BlastIndex::new(&renumbered, Config::default()).unwrap();
    assert!(a
        .streams()
        .nth(1)
        .unwrap()
        .operations
        .iter()
        .any(|op| op.depth > 0));
    for (left, right) in a.streams().zip(b.streams()) {
        assert_eq!(left.operations.len(), right.operations.len());
        for (left, right) in left.operations.iter().zip(&right.operations) {
            assert_eq!(left.inst, 100_000 - right.inst);
            assert_eq!(
                (&left.span, left.depth, left.wl2),
                (&right.span, right.depth, right.wl2)
            );
        }
    }
}

#[test]
fn high_degree_motif_is_reported_and_disabled() {
    let source = format!(
        "def f():\n    a = 1\n{}\n",
        (0..260)
            .map(|i| format!("    x{i} = a"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let module = lower("hub.py", &source);
    let index = BlastIndex::new(&module, Config::default()).unwrap();
    let stream = index.streams().nth(1).unwrap();
    assert_eq!(stream.wl_neighbor_overflow.len(), 1);
    let hub = stream
        .operations
        .iter()
        .find(|op| op.inst == stream.wl_neighbor_overflow[0])
        .unwrap();
    assert!(hub.wl1.is_none());
    assert!(hub.wl2.is_none());
    assert!(stream
        .operations
        .iter()
        .any(|op| op.opcode == "py.literal" && op.wl1.is_some() && op.wl2.is_none()));
    assert!(stream
        .operations
        .iter()
        .any(|op| op.opcode == "mem.state" && op.wl2.is_some()));
}

#[test]
fn arbitrary_request_cutting_utf8_instruction_reports_partial_coverage() {
    let (name, source) = cases("exact")
        .into_iter()
        .find(|(name, _)| name.contains("unicode"))
        .unwrap();
    let module = lower(&name, &source);
    let (a, b) = true_functions(&module);
    let offset = source.find("année").unwrap() as u64 + 4;
    let span = Span {
        start: offset,
        ..a.span.clone()
    };
    let result = compare_chunks(a, &span, b, &b.span).unwrap();
    assert_eq!(result.requested_left, span);
    assert!(result.partial_left);
    assert!(result.aligned_left.is_none_or(|location| {
        source
            .get(location.span.start as usize..location.span.end as usize)
            .is_some()
    }));
    assert!(result
        .factorization
        .unwrap()
        .reasons
        .contains(&Ineligibility::InvalidBoundary));
}

#[test]
fn unresolved_external_inputs_make_total_unavailable() {
    let module = lower("input.py", "def f(a):\n    first = a\n    return first\n\ndef g(a):\n    first = a\n    return first\n");
    let (a, b) = true_functions(&module);
    let result = compare_chunks(a, &a.span, b, &b.span).unwrap();
    let factor = result.factorization.unwrap();
    assert!(factor.compat_in.is_none());
    assert!(factor.factorizability_score.is_none());
    assert!(!factor.eligible);
}

#[test]
fn aliases_and_opaque_calls_are_explicit_blockers() {
    let source = "def f():\n    a = 1\n    b = a\n    opaque()\n    return b\n";
    let mut module = lower("opaque.py", source);
    let mut alias = module.functions[1].aliases.pop().unwrap();
    alias.fact = Knowledge::Exact(AliasKind::May);
    module.functions[1].aliases.push(alias);
    let f = &module.functions[1];
    let result = compare_chunks(f, &f.span, f, &f.span).unwrap();
    let factor = result.factorization.unwrap();
    assert!(factor.reasons.contains(&Ineligibility::MayAlias));
    assert!(factor.reasons.contains(&Ineligibility::OpaqueCall));
    assert!(factor.reasons.contains(&Ineligibility::ExternalMutation));
}

#[test]
fn code_blosum_rules_are_symmetric() {
    use OpcodeFamily::{Arithmetic, Load};
    for (a, b, score) in [
        (
            ("py.operator.+", Arithmetic),
            ("py.operator.+", Arithmetic),
            3,
        ),
        (
            ("py.operator.+", Arithmetic),
            ("py.operator.-", Arithmetic),
            1,
        ),
        (("py.operator.+", Arithmetic), ("py.load_global", Load), -3),
    ] {
        assert_eq!(substitution_v1(a, b), score);
        assert_eq!(substitution_v1(b, a), score);
    }
    assert_eq!((GAP_OPEN, GAP_EXTEND, X_DROP), (5, 1, 12));
}

#[test]
fn live_out_is_observed_per_cfg_edge() {
    for (name, source) in cases("edges") {
        let mut module = lower(&name, &source);
        let start = source.find("True").unwrap() as u64;
        let function = &mut module.functions[1];
        let mut moved = BTreeSet::new();
        let condition = Span {
            file: 0,
            start,
            end: start + 4,
        };
        for inst in function
            .blocks
            .iter_mut()
            .flat_map(|block| &mut block.insts)
        {
            if matches!(inst.opcode.as_str(), "py.truth" | "py.branch") {
                inst.span = condition.clone();
                moved.insert(inst.id);
            }
        }
        let relocate = |origin: &mut UnknownOrigin| {
            if origin.inst.is_some_and(|id| moved.contains(&id)) {
                origin.span = condition.clone();
            }
        };
        for origin in &mut function.unknowns {
            relocate(origin);
        }
        for value in &mut function.values {
            if let Knowledge::Unknown(origin) = &mut value.types {
                relocate(origin);
            }
            if let Knowledge::Unknown(origin) = &mut value.range {
                relocate(origin);
            }
            if let Knowledge::Unknown(origin) = &mut value.expr {
                relocate(origin);
            }
        }
        module.validate().unwrap();
        let f = &module.functions[1];
        let span = Span {
            file: 0,
            start: source.find("a = 1").unwrap() as u64,
            end: start + 4,
        };
        let report = compare_chunks(f, &span, f, &span)
            .unwrap()
            .factorization
            .unwrap();
        assert_eq!(report.left.exits.len(), 2);
        let true_edge = report
            .left
            .exits
            .iter()
            .find(|exit| exit.kind == ExitKind::True)
            .unwrap();
        let false_edge = report
            .left
            .exits
            .iter()
            .find(|exit| exit.kind == ExitKind::False)
            .unwrap();
        assert_ne!(true_edge.edge, false_edge.edge);
        assert!(true_edge.guard.is_some() && false_edge.guard.is_some());
        assert_ne!(true_edge.live_out, false_edge.live_out);
        assert!(report.left.liveness_complete);
        assert!(report.reasons.contains(&Ineligibility::MultipleExits));
    }
}

#[test]
fn seven_typed_literal_disagreements_exceed_helper_parameter_limit() {
    for (name, source) in cases("helper_limit") {
        let module = lower(&name, &source);
        let (a, b) = true_functions(&module);
        let left = between("a =", "\n    return", a, &source);
        let right = between("a =", "\n    return", b, &source);
        let factor = compare_chunks(a, &left, b, &right)
            .unwrap()
            .factorization
            .unwrap();
        assert!(factor.eligible, "{factor:?}");
        assert!(factor.preview.is_none());
    }
}

#[test]
fn different_live_outputs_block_extraction_with_a_known_score() {
    for (name, source) in cases("outputs") {
        let module = lower(&name, &source);
        let (a, b) = true_functions(&module);
        let left = between("first =", "\n    return", a, &source);
        let right = between("first =", "\n    return", b, &source);
        let report = compare_chunks(a, &left, b, &right).unwrap();
        assert!(report.alignment.is_some());
        let factor = report.factorization.unwrap();
        assert!(factor.reasons.contains(&Ineligibility::IncompatibleOutputs));
        assert_eq!(factor.compat_out, Some(0.0));
        assert_eq!(factor.factorizability_score, Some(0.75));
    }
}

#[test]
fn explicit_alignment_transposes_when_arguments_are_swapped() {
    let (name, source) = cases("gap").pop().unwrap();
    let module = lower(&name, &source);
    let (a, b) = true_functions(&module);
    let forward = compare_chunks(a, &a.span, b, &b.span).unwrap();
    let reverse = compare_chunks(b, &b.span, a, &a.span).unwrap();
    assert_eq!(forward.aligned_left, reverse.aligned_right);
    assert_eq!(forward.aligned_right, reverse.aligned_left);
    let forward = forward.alignment.unwrap();
    let reverse = reverse.alignment.unwrap();
    assert_eq!(forward.score, reverse.score);
    for (a, b) in forward.path.iter().zip(&reverse.path) {
        assert_eq!(a.len, b.len);
        assert_eq!(
            a.step,
            match b.step {
                Step::LeftOnly => Step::RightOnly,
                Step::RightOnly => Step::LeftOnly,
                Step::Pair => Step::Pair,
            }
        );
    }
}

#[test]
fn n3_substitutions_preserve_live_integer_output() {
    for (name, source) in cases("helper") {
        let module = lower(&name, &source);
        let (a, b) = true_functions(&module);
        let config = Config {
            v2: Some(ProfileV2 {
                generalize: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let result = compare_chunks_with_config(
            a,
            &between("a =", "\n    return", a, &source),
            b,
            &between("a =", "\n    return", b, &source),
            &config,
        )
        .unwrap();
        let preview = result.factorization.unwrap().preview.expect(&name);
        assert!(preview.output.is_some());
        if name.contains("reused") {
            assert_eq!(preview.output, Some(Term::Parameter(0)));
            assert!(matches!(&preview.parameters[0].left,Argument::Literal{text,..} if text=="3"));
            assert!(matches!(&preview.parameters[0].right,Argument::Literal{text,..} if text=="4"));
        }
    }
}

#[test]
fn v2_unicode_and_budget_are_deterministic() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/blast_v2/cases.json")).unwrap();
    let source = cases[0]["source"].as_str().unwrap().replace('\n', "\r\n");
    let module = lower("été.py", &source);
    let config = Config {
        v2: Some(ProfileV2 {
            randstrobes: true,
            open: true,
            closed: true,
            adaptive: true,
            statements: true,
            generalize: false,
        }),
        ..Default::default()
    };
    assert_ne!(config.versioned_key(), Config::default().versioned_key());
    let result = search(&module, &source, config.clone());
    assert_eq!(result, search(&module, &source, config));
    assert_eq!(result.version, 2);
    assert!(result.stats.cells <= DEFAULT_CELL_BUDGET);
    let hit = result
        .candidates
        .iter()
        .find(|c| {
            c.left.function != 0
                && c.left.function == c.right.function
                && c.significance.reportable()
        })
        .unwrap();
    for loc in [&hit.left, &hit.right] {
        let text = &source[loc.span.start as usize..loc.span.end as usize];
        assert!(!text.trim().is_empty());
        assert_eq!(text, text.trim());
    }
}
