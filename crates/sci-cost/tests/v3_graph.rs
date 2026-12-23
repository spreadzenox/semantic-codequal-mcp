//! Interprocedural v3 propagation and N-hop I/O findings on lowered Python.
use sci_cost::v3::{
    analyze_v3, function_target, kinds, tags, Bound, CatalogV3, Cause, Cost6, Domain, Expr,
    ExternalCosts, Facts, Finding, NoExternalCosts, ReportV3, SiteKey,
};
use sci_frontend_py::lower_python;
use sci_ir::{FunctionIr, ModuleIr};
use std::collections::BTreeMap;

fn empty_catalog() -> CatalogV3 {
    CatalogV3::from_toml_files(&[]).unwrap()
}

fn lower(path: &str, source: &str) -> ModuleIr {
    let module = lower_python(path, source);
    sci_ir::validate(&module).unwrap_or_else(|e| panic!("invalid IR: {e:#?}"));
    module
}

fn literal(f: &FunctionIr, v: u32) -> Option<String> {
    let e = f.values.get(v as usize)?.expr.value()?;
    f.expressions.get(*e as usize)?.literal.clone()
}

/// Call sites `<recv>.<method>(...)` lowered as getattr + call_opaque.
fn method_sites(module: &ModuleIr, method: &str) -> Vec<SiteKey> {
    let path = module.files[0].path.clone();
    let mut out = Vec::new();
    for f in &module.functions {
        let defs: BTreeMap<u32, &sci_ir::Instruction> = f
            .blocks
            .iter()
            .flat_map(|b| &b.insts)
            .flat_map(|i| i.results.iter().map(move |r| (*r, i)))
            .collect();
        for inst in f.blocks.iter().flat_map(|b| &b.insts) {
            if inst.opcode != "py.call_opaque" {
                continue;
            }
            let Some(callee) = inst.args.first().and_then(|a| defs.get(a)) else {
                continue;
            };
            if callee.opcode == "py.getattr_opaque"
                && callee.args.get(1).and_then(|n| literal(f, *n)).as_deref() == Some(method)
            {
                out.push(SiteKey {
                    module: path.clone(),
                    function: f.id,
                    inst: inst.id,
                });
            }
        }
    }
    out
}

fn tag_all(facts: &mut Facts, sites: &[SiteKey], tag_list: &[&str]) {
    for s in sites {
        facts
            .sources
            .entry(s.clone())
            .or_default()
            .extend(tag_list.iter().map(|t| t.to_string()));
    }
}

fn of_kind<'a>(report: &'a ReportV3, kind: &str) -> Vec<&'a Finding> {
    report.findings.iter().filter(|f| f.kind == kind).collect()
}

fn has_evidence(f: &Finding, prefix: &str) -> bool {
    f.evidence.iter().any(|e| e.starts_with(prefix))
}

/// `load` reads a list from the DB, loops over it and reaches a per-item query
/// through `hops` call edges.
fn chain_source(hops: usize) -> String {
    let mut src = String::new();
    src.push_str(&format!(
        "def f{hops}(db, k):\n    return db.execute(\"SELECT * FROM t WHERE id = ?\", k)\n\n"
    ));
    for i in (1..hops).rev() {
        src.push_str(&format!(
            "def f{i}(db, k):\n    return f{}(db, k)\n\n",
            i + 1
        ));
    }
    src.push_str(
        "def load(db):\n    items = db.execute(\"SELECT id FROM items\").fetchall()\n    for x in items:\n        f1(db, x.id)\n",
    );
    src
}

struct SiteCosts(BTreeMap<SiteKey, Cost6>);

impl ExternalCosts for SiteCosts {
    fn lookup(&self, site: &SiteKey) -> Option<Cost6> {
        self.0.get(site).cloned()
    }
}

fn analyze_chain(hops: usize) -> ReportV3 {
    let module = lower("chain.py", &chain_source(hops));
    let mut facts = Facts::default();
    tag_all(&mut facts, &method_sites(&module, "execute"), &[tags::DB]);
    // `fetchall()` consumes an already received response: no round trip of its own.
    let fetchall = SiteCosts(
        method_sites(&module, "fetchall")
            .into_iter()
            .map(|s| (s, Cost6::zero()))
            .collect(),
    );
    analyze_v3(&[module], &facts, &empty_catalog(), &fetchall)
}

fn check_chain(hops: usize) {
    let report = analyze_chain(hops);
    let n1 = of_kind(&report, kinds::N_PLUS_ONE_DB);
    assert_eq!(n1.len(), 1, "{hops} hops: {:#?}", report.findings);
    let finding = n1[0];
    assert_eq!(finding.path.len(), hops + 1, "{hops} hops path");
    assert!(has_evidence(finding, &format!("hops={hops}")));
    assert!(
        has_evidence(finding, "pattern=1+n"),
        "{:?}",
        finding.evidence
    );
    assert!(has_evidence(finding, "dependency=ssa"));
    // Path is a chain of distinct functions ending at the terminal query.
    let fns: std::collections::BTreeSet<_> = finding.path.iter().map(|s| s.function).collect();
    assert_eq!(fns.len(), hops + 1);
    assert!(of_kind(&report, kinds::REPEATED_INVARIANT_IO).is_empty());
    assert!(of_kind(&report, kinds::UNPAGINATED_LOOP_READ).is_empty());
    // The per-item query count reaches the loop function through every hop.
    let root = &finding.path[0];
    assert_eq!(report.sites[root].db_roundtrips, Bound::int(1));
    let load = &report.totals[&(root.module.clone(), root.function)];
    let db = load
        .db_roundtrips
        .expr()
        .expect("db count is known")
        .to_string();
    assert_eq!(db, format!("1 + chain.py#{}:len(items)", root.function));
    // Partial units survive: CPU is unknown (opaque calls), DB is exact.
    assert!(load.cpu_ops.is_unknown());
}

#[test]
fn n_plus_one_one_hop() {
    check_chain(1);
}
#[test]
fn n_plus_one_two_hops() {
    check_chain(2);
}
#[test]
fn n_plus_one_five_hops() {
    check_chain(5);
}
#[test]
fn n_plus_one_twenty_hops() {
    check_chain(20);
}
#[test]
fn n_plus_one_hundred_hops() {
    check_chain(100);
}

#[test]
fn analysis_is_deterministic_and_serializable() {
    let a = analyze_chain(5);
    let b = analyze_chain(5);
    assert_eq!(a, b);
    let json = serde_json::to_string(&a.findings).unwrap();
    assert_eq!(json, serde_json::to_string(&b.findings).unwrap());
    assert_eq!(a.catalog_sha256.len(), 64);
}

fn analyze_source(source: &str, configure: impl FnOnce(&ModuleIr, &mut Facts)) -> ReportV3 {
    let module = lower("m.py", source);
    let mut facts = Facts::default();
    tag_all(&mut facts, &method_sites(&module, "execute"), &[tags::DB]);
    configure(&module, &mut facts);
    analyze_v3(&[module], &facts, &empty_catalog(), &NoExternalCosts)
}

#[test]
fn list_from_parameter_is_plain_n() {
    let report = analyze_source(
        "def lookup(db, k):\n    return db.execute(\"q\", k)\n\ndef load(db, items):\n    for x in items:\n        lookup(db, x)\n",
        |_, _| {},
    );
    let n1 = of_kind(&report, kinds::N_PLUS_ONE_DB);
    assert_eq!(n1.len(), 1);
    assert!(has_evidence(n1[0], "pattern=n"));
    assert!(has_evidence(n1[0], "trip_count=len(items)"));
}

#[test]
fn invariant_call_in_loop_is_reported_separately() {
    let report = analyze_source(
        "def config(db):\n    return db.execute(\"SELECT * FROM cfg\")\n\ndef load(db, items):\n    for x in items:\n        config(db)\n",
        |_, _| {},
    );
    assert!(of_kind(&report, kinds::N_PLUS_ONE_DB).is_empty());
    let inv = of_kind(&report, kinds::REPEATED_INVARIANT_IO);
    assert_eq!(inv.len(), 1, "{:#?}", report.findings);
    assert_eq!(inv[0].path.len(), 2);
}

#[test]
fn guard_inside_loop_suppresses() {
    let report = analyze_source(
        "def lookup(db, k):\n    return db.execute(\"q\", k)\n\ndef load(db, items):\n    for x in items:\n        if x:\n            lookup(db, x)\n",
        |_, _| {},
    );
    assert!(report.findings.is_empty(), "{:#?}", report.findings);
}

#[test]
fn guard_inside_callee_suppresses() {
    let report = analyze_source(
        "def lookup(db, k):\n    if k:\n        return db.execute(\"q\", k)\n    return None\n\ndef load(db, items):\n    for x in items:\n        lookup(db, x)\n",
        |_, _| {},
    );
    assert!(
        of_kind(&report, kinds::N_PLUS_ONE_DB).is_empty(),
        "{:#?}",
        report.findings
    );
}

#[test]
fn cache_or_batch_tag_suppresses() {
    for tag in [tags::CACHED, tags::BATCHED] {
        let report = analyze_source(
            "def lookup(db, k):\n    return db.execute(\"q\", k)\n\ndef load(db, items):\n    for x in items:\n        lookup(db, x)\n",
            |m, facts| tag_all(facts, &method_sites(m, "execute"), &[tag]),
        );
        assert!(report.findings.is_empty(), "{tag}: {:#?}", report.findings);
    }
}

#[test]
fn constant_trip_count_is_not_a_scaling_pattern() {
    let report = analyze_source(
        "def lookup(db, k):\n    return db.execute(\"q\", k)\n\ndef load(db):\n    for i in range(3):\n        lookup(db, i)\n",
        |_, _| {},
    );
    assert!(report.findings.is_empty(), "{:#?}", report.findings);
}

#[test]
fn http_chain() {
    let module = lower(
        "h.py",
        "def fetch(session, u):\n    return session.get(u)\n\ndef enrich(session, u):\n    return fetch(session, u)\n\ndef run(session, urls):\n    for u in urls:\n        enrich(session, u)\n",
    );
    let mut facts = Facts::default();
    tag_all(&mut facts, &method_sites(&module, "get"), &[tags::HTTP]);
    let report = analyze_v3(&[module], &facts, &empty_catalog(), &NoExternalCosts);
    let h = of_kind(&report, kinds::N_PLUS_ONE_HTTP);
    assert_eq!(h.len(), 1, "{:#?}", report.findings);
    assert_eq!(h[0].path.len(), 3);
    assert!(of_kind(&report, kinds::N_PLUS_ONE_DB).is_empty());
    let run = report.totals.values().find(|c| {
        c.http_roundtrips
            .expr()
            .is_some_and(|e| e.to_string() == "len(urls)")
    });
    assert!(run.is_some(), "{:#?}", report.totals);
}

#[test]
fn unpaginated_plural_read() {
    let src = "def children(db, k):\n    return db.execute(\"SELECT * FROM c WHERE p = ?\", k)\n\ndef load(db, items):\n    for x in items:\n        children(db, x)\n";
    let report = analyze_source(src, |m, facts| {
        tag_all(facts, &method_sites(m, "execute"), &[tags::PLURAL])
    });
    assert_eq!(of_kind(&report, kinds::UNPAGINATED_LOOP_READ).len(), 1);
    assert_eq!(of_kind(&report, kinds::N_PLUS_ONE_DB).len(), 1);
    for bound in [tags::LIMIT, tags::UNIQUE, tags::PAGINATED, tags::BOUNDED] {
        let report = analyze_source(src, |m, facts| {
            tag_all(facts, &method_sites(m, "execute"), &[tags::PLURAL, bound])
        });
        assert!(
            of_kind(&report, kinds::UNPAGINATED_LOOP_READ).is_empty(),
            "{bound}"
        );
    }
}

#[test]
fn distinct_calls_keep_distinct_costs_and_findings() {
    let report = analyze_source(
        "def a(db, k):\n    return db.execute(\"q1\", k)\n\ndef b(db, k):\n    return db.execute(\"q2\", k)\n\ndef load(db, items):\n    for x in items:\n        a(db, x)\n        b(db, x)\n",
        |_, _| {},
    );
    let n1 = of_kind(&report, kinds::N_PLUS_ONE_DB);
    assert_eq!(n1.len(), 2, "{:#?}", report.findings);
    assert_ne!(n1[0].path.last(), n1[1].path.last());
    let load = report
        .totals
        .values()
        .find(|c| {
            c.db_roundtrips
                .expr()
                .is_some_and(|e| e.to_string().contains("len(items)"))
        })
        .expect("load total");
    assert_eq!(
        load.db_roundtrips.expr().unwrap().to_string(),
        "2*len(items)"
    );
}

#[test]
fn caller_loop_does_not_duplicate_inner_pattern() {
    let report = analyze_source(
        "def lookup(db, k):\n    return db.execute(\"q\", k)\n\ndef load(db, items):\n    for x in items:\n        lookup(db, x)\n\ndef main(db, batches):\n    for b in batches:\n        load(db, b)\n",
        |_, _| {},
    );
    let n1 = of_kind(&report, kinds::N_PLUS_ONE_DB);
    assert_eq!(n1.len(), 1, "{:#?}", report.findings);
    assert_eq!(n1[0].path.len(), 2);
    // Nested loops multiply the count across the hop with size substitution.
    let main = report
        .totals
        .values()
        .find(|c| {
            c.db_roundtrips
                .expr()
                .is_some_and(|e| e.to_string().contains("batches"))
        })
        .expect("main total");
    let text = main.db_roundtrips.expr().unwrap().to_string();
    assert!(
        text.contains("len(batches)") && text.contains(":len(b)"),
        "{text}"
    );
}

#[test]
fn unbounded_recursion_is_unknown_and_bounded_recursion_scales() {
    let src = "def walk(db, k):\n    db.execute(\"q\", k)\n    return walk(db, k)\n";
    let report = analyze_source(src, |_, _| {});
    let walk = report
        .totals
        .iter()
        .find(|((_, id), _)| *id != 0)
        .map(|(_, c)| c)
        .unwrap();
    assert_eq!(walk.db_roundtrips, Bound::Unknown(Cause::Unsupported));
    let report = analyze_source(src, |m, facts| {
        let f = m.functions.iter().find(|f| f.id != 0).unwrap();
        let call = f
            .calls
            .iter()
            .find(|c| c.targets.value().is_some())
            .unwrap();
        facts.sizes.insert(
            SiteKey {
                module: "m.py".into(),
                function: f.id,
                inst: call.inst,
            },
            BTreeMap::from([("recursion_activations".to_string(), Expr::size("depth"))]),
        );
    });
    let walk = report
        .totals
        .iter()
        .find(|((_, id), _)| *id != 0)
        .map(|(_, c)| c)
        .unwrap();
    assert_eq!(walk.db_roundtrips.expr().unwrap().to_string(), "depth");
}

#[test]
fn cross_module_target_and_external_costs() {
    let lib = lower(
        "lib.py",
        "def lookup(db, k):\n    return db.execute(\"q\", k)\n",
    );
    let app = lower(
        "app.py",
        "from lib import lookup\n\ndef load(db, items):\n    for x in items:\n        lookup(db, x)\n",
    );
    let lookup_fn = lib.functions.iter().find(|f| f.id != 0).unwrap().id;
    let execute = method_sites(&lib, "execute");
    let call = app
        .functions
        .iter()
        .flat_map(|f| f.calls.iter().map(move |c| (f.id, c.inst)))
        .find(|(fid, _)| *fid != 0)
        .unwrap();
    let mut facts = Facts::default();
    facts.targets.insert(
        SiteKey {
            module: "app.py".into(),
            function: call.0,
            inst: call.1,
        },
        vec![function_target("lib.py", lookup_fn)],
    );
    let sql = SiteCosts(BTreeMap::from([(
        execute[0].clone(),
        Cost6 {
            db_roundtrips: Bound::int(1),
            sql_rows_scanned: Bound::int(1),
            ..Cost6::zero()
        },
    )]));
    let report = analyze_v3(&[lib, app], &facts, &empty_catalog(), &sql);
    let n1 = of_kind(&report, kinds::N_PLUS_ONE_DB);
    assert_eq!(n1.len(), 1, "{:#?}", report.findings);
    assert_eq!(n1[0].path[0].module, "app.py");
    assert_eq!(n1[0].path[1].module, "lib.py");
    assert_eq!(report.sites[&execute[0]].sql_rows_scanned, Bound::int(1));
    let load = &report.totals[&("app.py".to_string(), call.0)];
    assert_eq!(
        load.sql_rows_scanned.expr().unwrap().to_string(),
        "len(items)"
    );
}

const CURSOR_CATALOG: &str = r#"
schema = 3
language = "python"
package = "sqlite3"
versions = ">=3.12.0,<3.13.0"

[[entry]]
id = "sqlite3.cursor.execute.point"
symbol = "sqlite3.Cursor.execute"
receiver = "sqlite3.Cursor"
bind = { r = "result_rows" }
source = "https://docs.python.org/3.12/library/sqlite3.html#sqlite3.Cursor.execute"
preconditions = ["target_exact", "no_retry"]
kind = "upper"
result = "materialized"
retained = "0"
[entry.cost]
cpu_ops = "1 + r"
peak_ram_bytes = "64*r"
alloc_volume_bytes = "64*r"
db_roundtrips = "1"
http_roundtrips = "0"
sql_rows_scanned = "r"
"#;

#[test]
fn catalog_resolution_drives_costs_and_effects() {
    let catalog = CatalogV3::from_toml_files(&[("sqlite3.toml", CURSOR_CATALOG)]).unwrap();
    let module = lower(
        "c.py",
        "def lookup(cur, k):\n    return cur.execute(\"q\", k)\n\ndef load(cur, items):\n    for x in items:\n        lookup(cur, x)\n",
    );
    let execute = method_sites(&module, "execute");
    let mut facts = Facts::default();
    facts
        .targets
        .insert(execute[0].clone(), vec!["sqlite3.Cursor.execute".into()]);
    tag_all(
        &mut facts,
        &execute,
        &[
            "target_exact",
            "receiver=sqlite3.Cursor",
            "version=sqlite3@3.12.4",
            "proven:no_retry",
        ],
    );
    facts.sizes.insert(
        execute[0].clone(),
        BTreeMap::from([("result_rows".to_string(), Expr::int(1))]),
    );
    let report = analyze_v3(
        std::slice::from_ref(&module),
        &facts,
        &catalog,
        &NoExternalCosts,
    );
    assert_eq!(report.sites[&execute[0]].db_roundtrips, Bound::int(1));
    assert_eq!(report.sites[&execute[0]].cpu_ops, Bound::int(2));
    let n1 = of_kind(&report, kinds::N_PLUS_ONE_DB);
    assert_eq!(n1.len(), 1, "{:#?}", report.findings);
    // Materialized result kind marks a plural read.
    assert_eq!(of_kind(&report, kinds::UNPAGINATED_LOOP_READ).len(), 1);

    // Without a version the result is conditional; conditional bounds prove no effect.
    for s in &execute {
        facts
            .sources
            .get_mut(s)
            .unwrap()
            .retain(|t| !t.starts_with("version="));
    }
    let report = analyze_v3(&[module], &facts, &catalog, &NoExternalCosts);
    assert!(matches!(
        report.sites[&execute[0]].db_roundtrips,
        Bound::Conditional(_, ref c) if c.iter().any(|c| c.starts_with("version("))
    ));
    assert!(of_kind(&report, kinds::N_PLUS_ONE_DB).is_empty());
}

#[test]
fn trip_count_fact_and_domains() {
    let module = lower(
        "t.py",
        "def lookup(db, k):\n    return db.execute(\"q\", k)\n\ndef load(db, items):\n    for x in items:\n        lookup(db, x)\n",
    );
    let load = module
        .functions
        .iter()
        .find(|f| f.calls.iter().any(|c| c.targets.value().is_some()))
        .unwrap()
        .clone();
    let mut facts = Facts::default();
    tag_all(&mut facts, &method_sites(&module, "execute"), &[tags::DB]);
    // Any instruction of the loop header carries the trip count.
    let tree = sci_cost::build_loop_tree(&load);
    let header = tree.regions[0].header;
    let first = load.blocks.iter().find(|b| b.id == header).unwrap().insts[0].id;
    let key = SiteKey {
        module: "t.py".into(),
        function: load.id,
        inst: first,
    };
    facts.sizes.insert(
        key.clone(),
        BTreeMap::from([("trip_count".to_string(), Expr::size("rows"))]),
    );
    facts.domains.insert(key, Domain::with_positive(["rows"]));
    let report = analyze_v3(&[module], &facts, &empty_catalog(), &NoExternalCosts);
    let total = &report.totals[&("t.py".to_string(), load.id)];
    assert_eq!(total.db_roundtrips.expr().unwrap().to_string(), "rows");
    assert!(has_evidence(
        &of_kind(&report, kinds::N_PLUS_ONE_DB)[0].clone(),
        "trip_count=rows"
    ));
}

#[test]
fn v2_report_is_unchanged_by_v3() {
    let source = chain_source(3);
    let module = lower("chain.py", &source);
    let before = sci_cost::analyze_module_with_source(&module, &source);
    let _ = analyze_chain(3);
    let after = sci_cost::analyze_module_with_source(&module, &source);
    assert_eq!(before, after);
    assert_eq!(
        before.deterministic_fingerprint(),
        after.deterministic_fingerprint()
    );
}
