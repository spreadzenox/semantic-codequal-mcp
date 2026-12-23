//! Strict v3 catalog parsing, validation and three-state resolution.
use sci_cost::v3::{
    load_embedded, parse_cost_expr, Binding, Bound, CallFact, CatalogV3, Cause, Domain, Expr,
    Predicate, Version, VersionReq,
};
use std::collections::{BTreeMap, BTreeSet};

const HEADER: &str = r#"schema = 3
language = "python"
package = "cpython"
versions = ">=3.12.0,<3.13.0"
"#;

fn entry(id: &str, bind: &str, pre: &str, cpu: &str) -> String {
    format!(
        r#"
[[entry]]
id = "{id}"
symbol = "builtins.len"
receiver = "-"
bind = {{ {bind} }}
source = "https://github.com/python/cpython/blob/v3.12.0/Objects/listobject.c#L1"
preconditions = [{pre}]
kind = "upper"
result = "scalar"
retained = "0"
[entry.cost]
cpu_ops = "{cpu}"
peak_ram_bytes = "0"
alloc_volume_bytes = "0"
db_roundtrips = "0"
http_roundtrips = "0"
sql_rows_scanned = "0"
"#
    )
}

fn catalog(body: &str) -> Result<CatalogV3, sci_cost::v3::CatalogError> {
    let text = format!("{HEADER}{body}");
    CatalogV3::from_toml_files(&[("python312.toml", text.as_str())])
}

const BLUEPRINT: &str = r#"
[[entry]]
id = "list.len.cached"
symbol = "builtins.len"
receiver = "builtins.list"
bind = { n = "len(arg0)" }
source = "https://github.com/python/cpython/blob/v3.12.0/Objects/listobject.c#L1"
preconditions = ["target_exact", "exact_type(arg0,builtins.list)", "le(n,256)", "cached_small_int"]
kind = "upper"
result = "scalar"
retained = "0"
[entry.cost]
cpu_ops = "1"
peak_ram_bytes = "0"
alloc_volume_bytes = "0"
db_roundtrips = "0"
http_roundtrips = "0"
sql_rows_scanned = "0"
"#;

fn list_fact(n: Expr) -> CallFact {
    CallFact {
        symbol: "builtins.len".into(),
        receiver: Some("builtins.list".into()),
        versions: BTreeMap::from([("cpython".into(), Version(3, 12, 1))]),
        target_exact: true,
        slot_types: BTreeMap::from([("arg0".into(), "builtins.list".into())]),
        bindings: BTreeMap::from([("len(arg0)".into(), n)]),
        proven: BTreeSet::from(["cached_small_int".into()]),
        ..CallFact::default()
    }
}

#[test]
fn blueprint_example_resolves() {
    let cat = catalog(BLUEPRINT).unwrap();
    let (cost, retained) = cat.resolve(&list_fact(Expr::int(10))).unwrap().unwrap();
    assert_eq!(cost.cpu_ops, Bound::int(1));
    assert_eq!(cost.db_roundtrips, Bound::zero());
    assert_eq!(retained, Bound::zero());
    // le(n,256) refuted: the entry does not apply.
    assert_eq!(cat.resolve(&list_fact(Expr::int(300))).unwrap(), None);
    // Unknown size: conditional on the predicate.
    let (cost, _) = cat.resolve(&list_fact(Expr::size("k"))).unwrap().unwrap();
    assert_eq!(
        cost.cpu_ops,
        Bound::Conditional(Expr::int(1), vec!["le(n,256)".into()])
    );
    // Wrong exact type refutes; missing version conditions.
    let mut fact = list_fact(Expr::int(1));
    fact.slot_types
        .insert("arg0".into(), "builtins.tuple".into());
    assert_eq!(cat.resolve(&fact).unwrap(), None);
    let mut fact = list_fact(Expr::int(1));
    fact.versions.clear();
    let (cost, _) = cat.resolve(&fact).unwrap().unwrap();
    assert!(
        matches!(&cost.cpu_ops, Bound::Conditional(_, c) if c[0].starts_with("version(cpython"))
    );
    let mut fact = list_fact(Expr::int(1));
    fact.versions.insert("cpython".into(), Version(3, 13, 0));
    assert_eq!(cat.resolve(&fact).unwrap(), None);
    // Receiver mismatch or free call: nothing applies.
    let mut fact = list_fact(Expr::int(1));
    fact.receiver = None;
    assert_eq!(cat.resolve(&fact).unwrap(), None);
    // Refuted nullary predicate.
    let mut fact = list_fact(Expr::int(1));
    fact.proven.clear();
    fact.refuted.insert("cached_small_int".into());
    assert_eq!(cat.resolve(&fact).unwrap(), None);
    assert_eq!(cat.sha256().len(), 64);
}

#[test]
fn rejects_invalid_catalogs() {
    let cases = [
        (
            "float",
            entry("a", r#"n = "len(arg0)""#, r#""target_exact""#, "1.5"),
        ),
        (
            "free symbol",
            entry("a", r#"n = "len(arg0)""#, r#""target_exact""#, "m"),
        ),
        (
            "empty max",
            entry("a", r#"n = "len(arg0)""#, r#""target_exact""#, "max()"),
        ),
        (
            "unjustified division",
            entry(
                "a",
                r#"n = "len(arg0)", c = "kw(size)""#,
                r#""target_exact""#,
                "n / c",
            ),
        ),
        (
            "division by sum",
            entry(
                "a",
                r#"n = "len(arg0)", c = "kw(size)""#,
                r#""gt(c,0)""#,
                "n / (c + 1)",
            ),
        ),
        (
            "unknown not alone",
            entry(
                "a",
                r#"n = "len(arg0)""#,
                r#""target_exact""#,
                "unknown + 1",
            ),
        ),
        (
            "bad binding",
            entry("a", r#"n = "len(x)""#, r#""target_exact""#, "n"),
        ),
        (
            "bad binding name",
            entry("a", r#"n = "size(arg0)""#, r#""target_exact""#, "n"),
        ),
        (
            "reserved variable",
            entry("a", r#"max = "len(arg0)""#, r#""target_exact""#, "1"),
        ),
        (
            "bad predicate",
            entry("a", r#"n = "len(arg0)""#, r#""fast""#, "n"),
        ),
        (
            "predicate on unbound var",
            entry("a", r#"n = "len(arg0)""#, r#""le(m,3)""#, "n"),
        ),
        (
            "bad flag",
            entry("a", r#"n = "len(arg0)""#, r#""flag(x,maybe)""#, "n"),
        ),
        (
            "empty preconditions",
            entry("a", r#"n = "len(arg0)""#, "", "n"),
        ),
        (
            "log of possibly zero size",
            entry("a", r#"n = "len(arg0)""#, r#""target_exact""#, "log2(n)"),
        ),
        (
            "exponent not integer",
            entry("a", r#"n = "len(arg0)""#, r#""target_exact""#, "n^x"),
        ),
        (
            "malformed number",
            entry("a", r#"n = "len(arg0)""#, r#""target_exact""#, "2n"),
        ),
        (
            "trailing",
            entry("a", r#"n = "len(arg0)""#, r#""target_exact""#, "n n"),
        ),
        (
            "duplicate id",
            entry("a", "", r#""target_exact""#, "1") + &entry("a", "", r#""target_exact""#, "1"),
        ),
        (
            "plain http",
            entry("a", "", r#""target_exact""#, "1").replace("https://", "http://"),
        ),
        (
            "empty source",
            entry("a", "", r#""target_exact""#, "1").replace(
                "https://github.com/python/cpython/blob/v3.12.0/Objects/listobject.c#L1",
                "",
            ),
        ),
        (
            "unknown field",
            entry("a", "", r#""target_exact""#, "1") + "extra = 1\n",
        ),
        (
            "missing unit",
            entry("a", "", r#""target_exact""#, "1").replace("sql_rows_scanned = \"0\"\n", ""),
        ),
    ];
    for (name, body) in cases {
        assert!(catalog(&body).is_err(), "{name} should be rejected");
    }
    // Bad version ranges and schema.
    let bad_versions = HEADER.replace(">=3.12.0,<3.13.0", ">=3.12");
    assert!(CatalogV3::from_toml_files(&[("x.toml", bad_versions.as_str())]).is_err());
    let bad_schema = HEADER.replace("schema = 3", "schema = 2");
    assert!(CatalogV3::from_toml_files(&[("x.toml", bad_schema.as_str())]).is_err());
    // Duplicate IDs across files.
    let one = format!("{HEADER}{}", entry("dup", "", r#""target_exact""#, "1"));
    assert!(
        CatalogV3::from_toml_files(&[("a.toml", one.as_str()), ("b.toml", one.as_str())]).is_err()
    );
}

#[test]
fn accepts_full_grammar() {
    let body = entry(
        "grammar",
        r#"r = "rows(arg0)", c = "kw(chunksize)", w = "width(arg1)""#,
        r#""target_exact", "gt(c,0)", "flag(copy,false)", "no_retry""#,
        "2*r*w + max(r, c, 3) * log2(max(2, r)) + r / c + c^-1*r + (r + 1)^2 - 1",
    );
    let cat = catalog(&body).unwrap();
    let fact = CallFact {
        symbol: "builtins.len".into(),
        versions: BTreeMap::from([("cpython".into(), Version(3, 12, 0))]),
        target_exact: true,
        bindings: BTreeMap::from([
            ("rows(arg0)".into(), Expr::size("R")),
            ("kw(chunksize)".into(), Expr::int(4)),
            ("width(arg1)".into(), Expr::int(8)),
        ]),
        flags: BTreeMap::from([("copy".into(), false)]),
        proven: BTreeSet::from(["no_retry".into()]),
        ..CallFact::default()
    };
    let (cost, _) = cat.resolve(&fact).unwrap().unwrap();
    let text = cost.cpu_ops.expr().unwrap().to_string();
    assert!(
        text.contains("R^2") && text.contains("log2(max(2, R))"),
        "{text}"
    );
    // Flag mismatch refutes the entry.
    let mut other = fact.clone();
    other.flags.insert("copy".into(), true);
    assert_eq!(cat.resolve(&other).unwrap(), None);
    // A missing binding leaves only the affected units unknown.
    let mut partial = fact.clone();
    partial.bindings.remove("width(arg1)");
    let (cost, _) = cat.resolve(&partial).unwrap().unwrap();
    assert_eq!(
        cost.cpu_ops,
        Bound::Unknown(Cause::Unresolved("width(arg1)".into()))
    );
    assert_eq!(cost.db_roundtrips, Bound::zero());
}

#[test]
fn conflicts_alternatives_and_estimates() {
    let two = entry("small", r#"n = "len(arg0)""#, r#""le(n,256)""#, "1")
        + &entry("large", r#"n = "len(arg0)""#, r#""gt(n,256)""#, "n");
    let cat = catalog(&two).unwrap();
    let fact = |n: Expr| CallFact {
        symbol: "builtins.len".into(),
        versions: BTreeMap::from([("cpython".into(), Version(3, 12, 0))]),
        bindings: BTreeMap::from([("len(arg0)".into(), n)]),
        ..CallFact::default()
    };
    let (small, _) = cat.resolve(&fact(Expr::int(3))).unwrap().unwrap();
    assert_eq!(small.cpu_ops, Bound::int(1));
    let (large, _) = cat.resolve(&fact(Expr::int(1000))).unwrap().unwrap();
    assert_eq!(large.cpu_ops, Bound::int(1000));
    // Unknown size: both conditional, combined by maximum under one_of.
    let (either, _) = cat.resolve(&fact(Expr::size("k"))).unwrap().unwrap();
    match &either.cpu_ops {
        Bound::Conditional(e, conds) => {
            assert_eq!(e.to_string(), "max(1, k)");
            assert!(conds.iter().any(|c| c == "one_of(small,large)"));
        }
        other => panic!("{other:?}"),
    }
    // Two fully applicable rules conflict.
    let dup =
        entry("x1", "", r#""target_exact""#, "1") + &entry("x2", "", r#""target_exact""#, "2");
    let cat = catalog(&dup).unwrap();
    let mut f = fact(Expr::int(1));
    f.target_exact = true;
    assert!(cat.resolve(&f).is_err());
    // No rule: unknown.
    f.symbol = "builtins.sorted".into();
    assert_eq!(cat.resolve(&f).unwrap(), None);
    // Estimates are never certified upper bounds; `unknown` units stay unknown.
    let est = entry("e", "", r#""target_exact""#, "unknown")
        .replace("kind = \"upper\"", "kind = \"estimate\"");
    let cat = catalog(&est).unwrap();
    let (cost, _) = cat.resolve(&f_with(&f)).unwrap().unwrap();
    assert_eq!(cost.cpu_ops, Bound::Unknown(Cause::Unsupported));
    assert_eq!(
        cost.db_roundtrips,
        Bound::Conditional(Expr::zero(), vec!["estimate:e".into()])
    );
}

fn f_with(f: &CallFact) -> CallFact {
    CallFact {
        symbol: "builtins.len".into(),
        ..f.clone()
    }
}

#[test]
fn versions_bindings_predicates() {
    let req = VersionReq::parse(">=3.12.0, <3.13.0").unwrap();
    assert!(req.matches(&Version(3, 12, 0)));
    assert!(req.matches(&Version(3, 12, 99)));
    assert!(!req.matches(&Version(3, 13, 0)));
    assert!(!req.matches(&Version(3, 11, 9)));
    assert!(VersionReq::parse("=1.2.3")
        .unwrap()
        .matches(&Version(1, 2, 3)));
    assert!(VersionReq::parse(">1.2.3,<=2.0.0")
        .unwrap()
        .matches(&Version(2, 0, 0)));
    for bad in ["3.12.0", ">=3.12", ">=a.b.c", ">=1.2.3.4", ">=1.2.-3", ""] {
        assert!(VersionReq::parse(bad).is_err(), "{bad}");
    }
    assert_eq!(Binding::parse("len(arg2)").unwrap(), Binding::Len(2));
    assert_eq!(
        Binding::parse("kw(chunksize)").unwrap().to_string(),
        "kw(chunksize)"
    );
    for ok in [
        "rows(arg0)",
        "cols(arg1)",
        "width(arg0)",
        "result_rows",
        "payload_bytes",
        "trip_count",
    ] {
        assert_eq!(Binding::parse(ok).unwrap().to_string(), ok);
    }
    for bad in ["len(arg)", "len(argx)", "kw(1a)", "len(arg0,arg1)", "size"] {
        assert!(Binding::parse(bad).is_err(), "{bad}");
    }
    let vars = BTreeSet::from(["n".to_string()]);
    assert!(matches!(
        Predicate::parse("exact_type(receiver,pandas.DataFrame)", &vars).unwrap(),
        Predicate::ExactType { .. }
    ));
    assert!(Predicate::parse("le(n,-1)", &vars).is_ok());
    assert!(Predicate::parse("le(n,1.5)", &vars).is_err());
    assert!(Predicate::parse("exact_type(arg0,not a type)", &vars).is_err());
    let d = Domain::default();
    assert_eq!(parse_cost_expr("unknown", &vars, &d).unwrap(), None);
    assert_eq!(
        parse_cost_expr("n^2 + 2*n + 1", &vars, &d)
            .unwrap()
            .unwrap()
            .to_string(),
        "1 + 2*n + n^2"
    );
    assert!(parse_cost_expr("", &vars, &d).is_err());
    assert!(parse_cost_expr("n +", &vars, &d).is_err());
    assert!(parse_cost_expr("-n", &vars, &d).is_err());
}

#[test]
fn embedded_placeholders_still_load() {
    let cat = load_embedded().unwrap();
    assert_eq!(cat.files.len(), 13);
    let rebuilt = CatalogV3::from_toml_files(&[]).unwrap();
    assert!(rebuilt.files.is_empty());
}
