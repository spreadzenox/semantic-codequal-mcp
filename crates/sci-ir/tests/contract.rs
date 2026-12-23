use sci_ir::*;

fn anchor(start: u64, end: u64) -> Span {
    Span {
        file: 0,
        start,
        end,
    }
}

fn origin(site: u64, kind: OriginKind) -> UnknownOrigin {
    UnknownOrigin {
        id: symbol_id("test", &[&site.to_le_bytes()]),
        kind,
        reason: "test origin".into(),
        span: anchor(site, site),
        inst: None,
        operands: vec![],
        results: vec![],
        dependencies: vec![],
        effects: EffectMask::NONE,
        causes: vec![],
    }
}

fn atom(name: &str) -> TypeSet {
    TypeSet::closed([name])
}

fn range(low: &str, high: &str) -> ValueRange {
    ValueRange {
        repr: "decimal".into(),
        lower: Some(low.into()),
        upper: Some(high.into()),
        finite: true,
        may_nan: false,
        may_neg_inf: false,
        may_pos_inf: false,
        may_neg_zero: false,
    }
}

#[test]
fn joins_union_possibilities_and_intersect_guarantees() {
    let site = origin(3, OriginKind::Join);
    let known = Knowledge::Exact(atom("int"));
    assert_eq!(known.join(&known, site.clone()), known);
    assert_eq!(
        known.join(&Knowledge::Exact(atom("float")), site.clone()),
        Knowledge::Approx(TypeSet::closed(["float", "int"]))
    );
    let effects = EffectMask::certain(EffectMask::READ | EffectMask::IO)
        .join(&EffectMask::possible(EffectMask::READ | EffectMask::WRITE));
    assert_eq!(
        effects,
        EffectMask::possible(EffectMask::READ | EffectMask::WRITE | EffectMask::IO)
    );
    assert!(effects.is_valid());

    let left = Knowledge::Exact(range("-1000000000000000000001", "10.00001"));
    let right = Knowledge::Exact(range("-1e21", "1.000002e1"));
    assert_eq!(
        left.join(&right, site),
        Knowledge::Approx(range("-1000000000000000000001", "1.000002e1"))
    );
}

#[test]
fn joins_retain_assumptions_and_opaque_parent_identities() {
    let condition = Assumption {
        id: 1,
        kind: AssumptionKind::Bound,
        predicate: 1,
        span: anchor(0, 0),
    };
    let under_guard = Knowledge::Conditional(atom("int"), vec![condition.clone()]);
    let other = Knowledge::Conditional(atom("float"), vec![condition.clone()]);
    let site = origin(3, OriginKind::Join);
    assert_eq!(
        under_guard.join(&other, site.clone()),
        Knowledge::Conditional(TypeSet::closed(["float", "int"]), vec![condition])
    );
    assert_eq!(
        under_guard.join(&Knowledge::Exact(atom("int")), site.clone()),
        under_guard
    );

    let left = origin(1, OriginKind::DynamicCall);
    let right = origin(2, OriginKind::DynamicCall);
    assert_ne!(left.id, right.id);
    assert_ne!(
        symbol_id("test", &[b"a", b"bc"]),
        symbol_id("test", &[b"ab", b"c"])
    );
    let join =
        Knowledge::<TypeSet>::Unknown(left.clone()).join(&Knowledge::Unknown(right.clone()), site);
    let causes = &join.origin().unwrap().causes;
    assert_eq!(causes.len(), 2);
    assert!(causes.contains(&left.id) && causes.contains(&right.id));
}

fn cfg(id: Id, from: BlockId, to: Option<BlockId>, kind: FlowKind) -> CfgEdge {
    CfgEdge {
        id,
        from,
        to,
        kind,
        guard: None,
    }
}

fn inst(id: InstId, opcode: &str, args: Vec<ValueId>, results: Vec<ValueId>) -> Instruction {
    Instruction {
        id,
        opcode: opcode.into(),
        args,
        results,
        phi_inputs: vec![],
        effects: EffectMask::NONE,
        mutations: vec![],
        raises: Knowledge::Exact(TypeSet::closed(Vec::<String>::new())),
        allocation: None,
        span: anchor(u64::from(id), u64::from(id) + 1),
    }
}

fn diamond() -> ModuleIr {
    let opaque = origin(0, OriginKind::Widening);
    let mut phi = inst(2, "phi", vec![], vec![2]);
    phi.phi_inputs = vec![
        PhiInput {
            cfg_edge: 2,
            value: 0,
        },
        PhiInput {
            cfg_edge: 3,
            value: 1,
        },
    ];
    ModuleIr {
        schema_version: SCHEMA_VERSION,
        language: Language::Python,
        files: vec![SourceFile {
            id: 0,
            path: "test.py".into(),
            digest: "ab".repeat(32),
        }],
        functions: vec![FunctionIr {
            id: 0,
            span: anchor(0, 4),
            entry: 0,
            params: vec![],
            values: (0..3)
                .map(|id| Value {
                    id,
                    declared_types: None,
                    types: Knowledge::Exact(atom("int")),
                    range: Knowledge::Unknown(opaque.clone()),
                    expr: Knowledge::Exact(id),
                })
                .collect(),
            blocks: vec![
                Block {
                    id: 0,
                    insts: vec![],
                },
                Block {
                    id: 1,
                    insts: vec![inst(0, "source", vec![], vec![0])],
                },
                Block {
                    id: 2,
                    insts: vec![inst(1, "source", vec![], vec![1])],
                },
                Block {
                    id: 3,
                    insts: vec![phi, inst(3, "py.return", vec![2], vec![])],
                },
            ],
            cfg: vec![
                cfg(0, 0, Some(1), FlowKind::True),
                cfg(1, 0, Some(2), FlowKind::False),
                cfg(2, 1, Some(3), FlowKind::Normal),
                cfg(3, 2, Some(3), FlowKind::Normal),
                cfg(4, 3, None, FlowKind::Return),
            ],
            dfg: vec![
                DfgEdge {
                    value: 0,
                    user: 2,
                    operand: 0,
                    via: Some(2),
                },
                DfgEdge {
                    value: 1,
                    user: 2,
                    operand: 1,
                    via: Some(3),
                },
                DfgEdge {
                    value: 2,
                    user: 3,
                    operand: 0,
                    via: None,
                },
            ],
            pdg: (0..3)
                .map(|from| PdgEdge {
                    from,
                    to: if from == 2 { 3 } else { 2 },
                    kind: Dependence::Data,
                })
                .collect(),
            expressions: (0..3)
                .map(|id| SymbolicExpr {
                    id,
                    op: "value".into(),
                    args: vec![],
                    value: Some(id),
                    literal: None,
                    symbol: None,
                })
                .collect(),
            constraints: vec![],
            aliases: vec![],
            assumptions: vec![],
            unknowns: vec![opaque],
            calls: vec![],
            external_deps: vec![],
        }],
    }
}

#[test]
fn canonical_json_keeps_ordered_operands_and_uses_reference_objects() {
    let module = diamond();
    assert_eq!(validate(&module), Ok(()));
    let canonical = module.to_canonical_json().unwrap();
    let mut reordered = module;
    reordered.functions[0].blocks.reverse();
    reordered.functions[0].values.reverse();
    reordered.functions[0].cfg.reverse();
    reordered.functions[0].dfg.reverse();
    reordered.functions[0].pdg.reverse();
    assert_eq!(canonical, to_canonical_json(&reordered).unwrap());
    let json: serde_json::Value = serde_json::from_str(&canonical).unwrap();
    let function = &json["functions"][0];
    let fact = &function["values"][0]["range"];
    assert_eq!(fact["kind"], "unknown");
    assert_eq!(fact["origin"], function["unknowns"][0]["id"]);
    assert_eq!(fact.as_object().unwrap().len(), 2);
    assert!(function["values"][0]["declared_types"].is_null());
    assert_eq!(
        function["blocks"][3]["insts"][0]["phi_inputs"][0]["cfg_edge"],
        2
    );
}

#[test]
fn validator_rejects_non_dominating_phi_operands_and_effects() {
    let mut module = diamond();
    let function = &mut module.functions[0];
    function.blocks[3].insts[0].phi_inputs[0].value = 1;
    function.dfg[0].value = 1;
    function.blocks[3].insts[1].effects = EffectMask {
        must: EffectMask::WRITE,
        may: EffectMask::READ,
    };
    let errors = validate(&module).unwrap_err();
    assert!(errors
        .iter()
        .any(|error| error.message.contains("unavailable on its edge")));
    assert!(errors
        .iter()
        .any(|error| error.message.contains("invalid effects")));
}

#[test]
fn validator_checks_references_dominance_and_symbol_collisions() {
    let mut module = diamond();
    let function = &mut module.functions[0];
    function.blocks[3].insts[1].args[0] = 0;
    function.dfg[2].value = 0;
    function.expressions[0].args.push(0);
    function.unknowns.push(function.unknowns[0].clone());
    let errors = validate(&module).unwrap_err();
    assert!(errors
        .iter()
        .any(|error| error.message.contains("non-dominating value")));
    assert!(errors
        .iter()
        .any(|error| error.message.contains("expressions must form a DAG")));
    assert!(errors
        .iter()
        .any(|error| error.message.contains("colliding symbol")));
}

#[test]
fn metrics_count_fragments_and_backward_slices() {
    let module = diamond();
    let metrics = ResolutionMetrics::for_module(&module);
    assert_eq!(metrics.types.exact, 3);
    assert_eq!(metrics.ranges.unknown, 3);
    assert_eq!(metrics.dispatch.coverage(), None);
    assert_eq!(metrics.types.usable_rate(), Some(1.0));
    let function = &module.functions[0];
    let fragment = ResolutionMetrics::for_fragment(function, &anchor(1, 2));
    assert_eq!(fragment.types.applicable, 1);
    assert_eq!(fragment.source_bytes, 1);
    assert_eq!(ResolutionMetrics::for_observables(function).types.exact, 3);
    assert!(serde_json::to_value(&metrics).unwrap()["dispatch"]["coverage"].is_null());
}

#[test]
fn validator_checks_boolean_guards_and_their_ssa_uses() {
    let mut module = diamond();
    let function = &mut module.functions[0];
    function.expressions.push(SymbolicExpr {
        id: 3,
        op: "py.truth".into(),
        args: vec![0],
        value: None,
        literal: None,
        symbol: None,
    });
    function.expressions.push(SymbolicExpr {
        id: 4,
        op: "not".into(),
        args: vec![0],
        value: None,
        literal: None,
        symbol: None,
    });
    function.constraints.extend([
        Constraint {
            id: 0,
            predicate: 3,
        },
        Constraint {
            id: 1,
            predicate: 4,
        },
    ]);
    function.cfg[0].guard = Some(0);
    let errors = validate(&module).unwrap_err();
    assert!(errors
        .iter()
        .any(|error| error.message.contains("invalid guard on CFG edge 0")));
    assert!(errors.iter().any(|error| error
        .message
        .contains("constraint 1 requires a boolean predicate")));
}
