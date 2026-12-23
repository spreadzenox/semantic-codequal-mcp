use sci_core::{
    cost_v3::{analyze_python, schema, Definition, Inputs},
    Tool,
};
use sci_cost::v3::{kinds, load_embedded, Bound, Expr};
use sci_sql::{Access, Dialect, Op, Plan, Schema};

fn seek(plan: &Plan) -> bool {
    matches!(plan.op, Op::Read(_, Access::Seek { prefix: 1.., .. })) || plan.inputs.iter().any(seek)
}

#[test]
fn orm_models_resolve_the_same_physical_key() {
    for definition in [
        (Definition::SqlAlchemy,"class User(Base):\n    __tablename__='users'\n    id=Column('uid',Integer,primary_key=True)"),
        (Definition::TypeOrm,"@Entity('users') export class User { @PrimaryGeneratedColumn({name:'uid'}) id!: number; }"),
        (Definition::Prisma,"model User {\n id Int @id @map(\"uid\")\n @@map(\"users\")\n}"),
    ] {
        let model=schema(&[definition]).unwrap();
        let plans=sci_sql::analyze("SELECT uid FROM users WHERE uid=4",Dialect::SQLite,&model).unwrap();
        assert!(plans.iter().any(seek),"{model:?}");
    }
}

#[test]
fn scan_and_seek_use_ddl_and_retain_scan_alternative() {
    let mut model = schema(&[(
        Definition::Ddl(Dialect::SQLite),
        "CREATE TABLE users(uid INTEGER PRIMARY KEY, score INTEGER)",
    )])
    .unwrap();
    model.0.values_mut().next().unwrap().rows = Bound::Upper(Expr::size("n"));
    for (column, indexed) in [("uid", true), ("score", false)] {
        let sql = format!("SELECT uid FROM users WHERE {column}=2");
        let (plans, findings) =
            sci_sql::classify_query(&sql, Dialect::SQLite, &model, true).unwrap();
        assert_eq!(plans.iter().any(seek), indexed);
        assert_eq!(
            findings
                .iter()
                .any(|f| f.kind == sci_sql::SqlFindingKind::FullScanRequired),
            !indexed
        );
        let source = format!("def read():\n    return session.execute(text('{sql}'))\n");
        let report = analyze_python("a.py", &source, &model, Dialect::SQLite).unwrap();
        let cost = &report.totals[&("a.py".into(), 1)];
        assert_eq!(cost.db_roundtrips, Bound::int(1));
        assert!(cost
            .sql_rows_scanned
            .expr()
            .unwrap()
            .symbols()
            .contains("n"));
    }
}

#[test]
fn dynamic_sql_never_inherits_a_literal_plan() {
    let source =
        "def read(key):\n    return db.execute('SELECT uid FROM users WHERE uid=' + key)\n";
    let module = sci_frontend_py::lower_python("a.py", source);
    let inputs = Inputs::python(&module, source, &Schema::default(), Dialect::SQLite);
    assert!(inputs.external.0.is_empty());
    assert!(
        inputs.analyze(&module, load_embedded().unwrap()).totals[&("a.py".into(), 1)]
            .sql_rows_scanned
            .is_unknown()
    );
}

#[test]
fn transitive_db_and_http_preserve_each_hop() {
    for (kind, call) in [
        (kinds::N_PLUS_ONE_DB, "db.execute('SELECT 1 WHERE ?',(x,))"),
        (kinds::N_PLUS_ONE_HTTP, "http.get(x)"),
    ] {
        for depth in [1, 2, 5, 20, 100] {
            let mut source = format!("def step0(x):\n    return {call}\n");
            for i in 1..depth {
                source.push_str(&format!("def step{i}(x):\n    return step{}(x)\n", i - 1));
            }
            source.push_str(&format!(
                "def run(xs):\n    for x in xs:\n        step{}(x)\n",
                depth - 1
            ));
            let report =
                analyze_python("chain.py", &source, &Schema::default(), Dialect::SQLite).unwrap();
            assert!(
                report
                    .findings
                    .iter()
                    .any(|f| f.kind == kind && f.path.len() == depth + 1),
                "{kind} {depth} {:?}",
                report.findings
            );
        }
    }
}

#[test]
fn v3_is_optional_on_both_cost_tools() {
    for tool in [Tool::EstimateResourceCost, Tool::CompareResourceCost] {
        let input = tool.input_schema();
        assert_eq!(input["properties"]["cost_v3"]["type"], "boolean");
        assert!(!input["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|key| key == "cost_v3"));
        assert_eq!(
            tool.output_schema()["properties"]["data"]["properties"]["cost_v3"]["type"],
            "object"
        );
    }
}

#[cfg(feature = "ml")]
#[test]
fn v2_features_are_byte_stable_across_v3_analysis() {
    use sci_core::ml::features::{extract_features, Fragment};
    let source = "def f(xs):\n    return sum(xs)\ndef g(xs):\n    return sorted(xs)\n";
    let module = sci_frontend_py::lower_python("f.py", source);
    let features = || {
        let fragment = |i: usize| {
            let ir = &module.functions[i];
            Fragment {
                ir,
                source,
                span: &ir.span,
                projections: &[],
            }
        };
        let (a, b) = (fragment(1), fragment(2));
        let cmp = sci_blast::compare_chunks(a.ir, a.span, b.ir, b.span).unwrap();
        let report = sci_cost::analyze_module_with_source(&module, source);
        let row = extract_features(a, b, &cmp, &report);
        assert_eq!(row["abi"], 2);
        assert_eq!(row["pair"].as_array().unwrap().len(), 328);
        serde_json::to_vec(&row).unwrap()
    };
    let before = features();
    let inputs = Inputs::python(&module, source, &Schema::default(), Dialect::Generic);
    let report = inputs.analyze(&module, load_embedded().unwrap());
    assert_eq!(report.catalog_sha256.len(), 64);
    assert_eq!(before, features());
}

#[test]
fn buffered_result_consumption_is_one_request() {
    let source = "def read():\n    return db.execute('SELECT 1').fetchall()\n";
    let module = sci_frontend_py::lower_python("a.py", source);
    let inputs = Inputs::python(&module, source, &Schema::default(), Dialect::SQLite);
    let report = inputs.analyze(&module, load_embedded().unwrap());
    assert_eq!(
        report.totals[&("a.py".into(), 1)].db_roundtrips,
        Bound::int(1)
    );
}

#[test]
fn snapshot_opt_in_preserves_the_old_payload_and_invalidates_on_edits() {
    use serde_json::json;
    let repo = tempfile::tempdir().unwrap();
    assert!(std::process::Command::new("git")
        .current_dir(repo.path())
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    let path = repo.path().join("mod.py");
    std::fs::write(
        &path,
        "def read():\n    return db.execute('SELECT 1').fetchone()\n",
    )
    .unwrap();
    let engine = sci_core::Engine::new(repo.path()).unwrap();
    let target = json!({"function_id":"mod.py::read#0"});
    let estimate = |enabled: bool| {
        let mut args = json!({"repo":"app","target":target});
        if enabled {
            args["cost_v3"] = json!(true);
        }
        engine
            .execute(Tool::EstimateResourceCost, args)
            .unwrap()
            .json["data"]
            .clone()
    };
    let old = estimate(false);
    let mut both = estimate(true);
    let v3 = both.as_object_mut().unwrap().remove("cost_v3").unwrap();
    assert_eq!(old, both);
    assert_eq!(v3["total"]["db_roundtrips"]["upper"], "1");
    let pair = engine
        .execute(
            Tool::CompareResourceCost,
            json!({"repo":"app","left":target,"right":target,"cost_v3":true}),
        )
        .unwrap()
        .json;
    assert_eq!(pair["data"]["cost_v3"]["left"]["key"], v3["key"]);
    assert_eq!(
        pair["data"]["cost_v3"]["comparison"]["db_roundtrips"],
        "Unchanged"
    );
    std::fs::write(path, "def read():\n    return http.get('/users')\n").unwrap();
    let changed = estimate(true);
    assert_ne!(changed["cost_v3"]["key"], v3["key"]);
    assert_eq!(changed["cost_v3"]["total"]["http_roundtrips"]["upper"], "1");
}

#[test]
fn catalog_sizes_and_conditions_survive_lowering() {
    let source = "def total(values):\n    return sum(values)\n";
    let report = analyze_python("list.py", source, &Schema::default(), Dialect::Generic).unwrap();
    let cpu = &report.totals[&("list.py".into(), 1)].cpu_ops;
    assert!(cpu.expr().unwrap().symbols().contains("len(values)"));
    assert!(!cpu.conditions().is_empty());
}

#[test]
fn local_definition_overrides_a_driver_helper_name() {
    let source =
        "def execute_values(n):\n    return n+1\ndef run(n):\n    return execute_values(n)\n";
    let report = analyze_python("app.py", source, &Schema::default(), Dialect::Generic).unwrap();
    assert_eq!(
        report.totals[&("app.py".into(), 2)].db_roundtrips,
        Bound::zero()
    );
}
