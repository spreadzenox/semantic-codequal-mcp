use sci_blast::*;
use sci_ir::{ModuleIr, Span};

fn functions() -> String {
    ["a", "b"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            let body = format!("    if True:\n        y = {}\n", i + 1).repeat(6);
            format!("def {name}():\n    y = 0\n{body}    return y\n")
        })
        .collect()
}

fn candidate(m: &ModuleIr, src: &str, spans: [Span; 2]) -> FactorizableCandidate {
    let [a, b] = [&m.functions[1], &m.functions[2]];
    let f = compare_chunks(a, &spans[0], b, &spans[1])
        .unwrap()
        .factorization
        .unwrap();
    let loc = |i: usize| {
        let function = [a, b][i];
        let span = spans[i].clone();
        let insts = ordered_instructions(function);
        let mut range = insts
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                v.span.start < v.span.end && v.opcode != "phi" && span.contains(&v.span)
            })
            .map(|(i, _)| i);
        let start = range.next().unwrap();
        Location {
            function: function.id,
            span: span.clone(),
            ordinals: start..range.next_back().unwrap() + 1,
            segments: vec![],
        }
    };
    let counts = spans
        .each_ref()
        .map(|s| count_logic_lines_and_branches(src, s));
    FactorizableCandidate {
        left: loc(0),
        right: loc(1),
        logic_lines: counts.map(|x| x.0),
        branches: counts.map(|x| x.1),
        boundaries: [f.left, f.right],
    }
}
fn whole(src: &str) -> (ModuleIr, FactorizableCandidate) {
    let m = sci_frontend_py::lower_python("src/core.py", src);
    let c = candidate(
        &m,
        src,
        [m.functions[1].span.clone(), m.functions[2].span.clone()],
    );
    (m, c)
}
#[test]
fn terminal() {
    let src = functions();
    let (m, c) = whole(&src);
    let h = synthesize_verified_helper(&m, [&src; 2], &c, &FactorizablePolicy::default()).unwrap();
    assert!(h.source.starts_with("def shared_1(constant_1"));
    assert!(h.calls[1].starts_with("return shared_1(2"));
    assert_ne!(h.witnesses[0], h.witnesses[1]);
}
#[test]
fn rejects_stale_claims() {
    let src = functions();
    let (m, c) = whole(&src);
    let p = FactorizablePolicy::default();
    let mut bad = c.clone();
    bad.boundaries[1].liveness_complete = false;
    assert!(synthesize_verified_helper(&m, [&src; 2], &bad, &p).is_none());
    assert!(synthesize_verified_helper(&m, [&src, ""], &c, &p).is_none());
    bad = c.clone();
    bad.right = bad.left.clone();
    assert!(synthesize_verified_helper(&m, [&src; 2], &bad, &p).is_none());
    let mut bad = m.clone();
    bad.files[0].path = "src/GENerated/f.py".into();
    assert!(synthesize_verified_helper(&bad, [&src; 2], &c, &p).is_none());
    let mut strict = p;
    strict.min_branches = 7;
    assert!(synthesize_verified_helper(&m, [&src; 2], &c, &strict).is_none());
}
#[test]
fn effects() {
    for effect in [
        "print(1)",
        "y = unknown",
        "raise ValueError()",
        "obj.x = 2",
        "y = []",
    ] {
        let src = functions().replace("y = 0", effect);
        let (m, c) = whole(&src);
        assert!(
            synthesize_verified_helper(&m, [&src; 2], &c, &FactorizablePolicy::default()).is_none(),
            "{effect}"
        );
    }
}
#[test]
fn counts() {
    let s="def f(x):\n    \"if for try except\"\n    import ast\n    a: int\n    # if\n    if x and x:\n        y = 'while'\n    elif x:\n        y = 1 if x else 0\n    return [v for v in x if v]\n";
    assert_eq!(
        count_logic_lines_and_branches(
            s,
            &Span {
                file: 0,
                start: 0,
                end: s.len() as u64
            }
        ),
        (5, 6)
    );
}
#[test]
fn tuple_fragment() {
    let src = functions()
        .replace("y = 2", "y = 1")
        .replace("    return y", "    z = 7\n    return y, z");
    let (m, _) = whole(&src);
    let spans = [1, 2].map(|i| {
        let mut s = m.functions[i].span.clone();
        let body = &src[s.start as usize..s.end as usize];
        s.end = s.start + body.find("\n    return").unwrap() as u64;
        s.start += body.find("y = 0").unwrap() as u64;
        s
    });
    let c = candidate(&m, &src, spans);
    let h = synthesize_verified_helper(&m, [&src; 2], &c, &FactorizablePolicy::default()).unwrap();
    assert_eq!(h.calls, ["y, z = shared_1()"; 2]);
    assert!(h.source.ends_with("return y, z\n"));
}

#[test]
fn branch_forms_and_ignored_trivia() {
    let s = r#"def f(xs):
    """if for except"""
    try:
        for x in xs:
            while x:
                x = (lambda v: v - 1)(x)
    except Exception:
        match xs:
            case []:
                return None
            case _:
                return 'if while and'
"#;
    assert_eq!(
        count_logic_lines_and_branches(
            s,
            &Span {
                file: 0,
                start: 0,
                end: s.len() as u64
            }
        ),
        (10, 8)
    );
}

#[test]
fn fragment_requires_literal_identity_and_orders_inputs() {
    for identical in [true, false] {
        let mut src = functions()
            .replace(
                "y = 0",
                "first = 1\n    second = 2\n    y = second\n    z = first",
            )
            .replace("return y", "return z");
        if identical {
            src = src.replace("y = 2", "y = 1");
        }
        src = src.replace("    return z", "    z = y\n    return z");
        let (m, _) = whole(&src);
        let spans = [1, 2].map(|i| {
            let mut s = m.functions[i].span.clone();
            let body = &src[s.start as usize..s.end as usize];
            s.end = s.start + body.find("\n    return").unwrap() as u64;
            s.start += body.find("y = second").unwrap() as u64;
            s
        });
        let c = candidate(&m, &src, spans);
        let h = synthesize_verified_helper(&m, [&src; 2], &c, &FactorizablePolicy::default());
        if identical {
            assert_eq!(h.unwrap().calls, ["z = shared_1(second, first)"; 2]);
        } else {
            assert!(h.is_none());
        }
    }
}
#[test]
fn fresh_names_and_alpha_renaming() {
    let src = format!("shared_1 = 1\n{}", functions());
    let (a, b) = src.split_once("def b()").unwrap();
    let src = format!("{a}def b(){}", b.replace('y', "total"));
    let (m, c) = whole(&src);
    let helper =
        synthesize_verified_helper(&m, [&src; 2], &c, &FactorizablePolicy::default()).unwrap();
    assert_eq!(helper.calls[1], "return shared_2(2)");
}
