//! Blinded JSONL adapter for the closed CPython/SQLite profile. No code
//! execution, file inputs, family names or per-program calibration.
use sci_core::cost_v3::{schema, Definition, Inputs};
use sci_cost::v3::{
    expr, load_embedded, Bound, CatalogV3, Cost6, CostComparison6, Domain, Expr, Rat, SiteKey,
    Unit6,
};
use sci_frontend_py::{ParsedPython, PythonFrontend};
use sci_ir::FunctionIr;
use sci_sql::{analyze, Access, Dialect, Op, Plan, Schema};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::BufRead;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
struct Contract {
    entry: String,
    sizes: Vec<u64>,
    units: Vec<String>,
}
#[derive(Deserialize)]
struct Pair {
    id: String,
    contract: Contract,
    primary_unit: String,
    before_source: String,
    after_source: String,
    ddl: Option<String>,
    orm_schema: Option<String>,
    queries: Option<BTreeMap<String, String>>,
}

fn size() -> Bound {
    Bound::Upper(Expr::size("n"))
}
fn add(a: &Bound, b: &Bound) -> Bound {
    a.add(b, &Domain::default())
}
fn mul(a: &Bound, b: &Bound) -> Bound {
    a.mul(b, &Domain::default())
}

// In this profile one explicit loop visits a range or a row stream of
// length <= n. A step, slice or residue test thins the stream; a seen-set
// updated before the request caps the number of distinct residue keys.
struct Trips {
    stride: i128,
    copies: i128,
    cap: Option<i128>,
}
impl Trips {
    fn parse(iterator: &str, body: &str) -> Self {
        let iter = iterator.split_whitespace().collect::<String>();
        let guards = body.split_whitespace().collect::<String>();
        let mut trips = Self {
            stride: 1,
            copies: 1,
            cap: None,
        };
        if let Some(args) = iter
            .strip_prefix("range(")
            .and_then(|s| s.strip_suffix(')'))
        {
            trips.stride = args
                .split(',')
                .nth(2)
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
        } else if let Some((_, step)) = iter.split_once("[::") {
            trips.stride = step
                .split(']')
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
        } else if let Some((_, times)) = iter.split_once('*') {
            trips.copies = times.parse().unwrap_or(1);
        }
        if let Some((_, rem)) = guards.split_once('%') {
            let modulus = rem
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|s| s.parse::<i128>().ok());
            if let Some(k) = modulus.filter(|k| *k > 0) {
                if rem.contains("==0:") {
                    trips.stride = k;
                }
                if rem.contains("notin") && rem.contains(".add(") {
                    trips.cap = Some(k);
                }
            }
        }
        trips
    }

    fn count(&self, n: u64) -> Result<Rat> {
        let r = Rat::new(
            i128::from(n)
                .checked_mul(self.copies)
                .ok_or("trip count overflow")?,
            self.stride,
        )
        .and_then(Rat::ceil_int)
        .map_err(|e| format!("trip count: {e:?}"))?;
        Ok(Rat::from_int(self.cap.map_or(r, |c| c.min(r))))
    }
}

fn bind_io(inputs: &mut Inputs, f: &FunctionIr, trips: &Trips) {
    let site = |inst| SiteKey {
        module: "input.py".into(),
        function: f.id,
        inst,
    };
    for region in sci_cost::build_loop_tree(f).regions {
        if let Some(inst) = f
            .blocks
            .iter()
            .find(|b| b.id == region.header)
            .and_then(|b| b.insts.first())
        {
            let symbol = if trips.cap.is_some() {
                "distinct"
            } else {
                "iterations"
            };
            inputs
                .facts
                .sizes
                .entry(site(inst.id))
                .or_default()
                .insert("trip_count".into(), Expr::size(symbol));
        }
    }
    for call in &f.calls {
        let key = site(call.inst);
        if inputs.facts.sources.contains_key(&key)
            || call
                .targets
                .value()
                .is_some_and(|targets| targets.iter().any(|t| t.function.is_some()))
        {
            continue;
        }
        // In the supplied adapter, fetch, text, conversions, and local
        // collection operations make no additional driver requests.
        inputs.external.register_query(
            key,
            Cost6 {
                cpu_ops: Bound::int(1),
                ..Cost6::zero()
            },
        );
    }
}

// Use a separate single-relation projection to test index eligibility on
// the outer stream. A join plan may have pruned the corresponding access.
// A finite IN list is a disjunction of equality probes.
fn outer_seek(query: &str, schema: &Schema) -> Result<bool> {
    let (_, from) = query.split_once(" FROM ").ok_or("missing FROM")?;
    let (tables, filter) = from.split_once(" WHERE ").ok_or("missing WHERE")?;
    let outer = tables.split(" CROSS JOIN ").next().unwrap();
    let mut predicate = [" ORDER BY ", " GROUP BY ", " LIMIT "]
        .iter()
        .fold(filter, |s, sep| s.split_once(sep).map_or(s, |x| x.0))
        .to_string();
    if let Some((_, inner)) = tables.split_once(" CROSS JOIN ") {
        let alias = inner
            .split_whitespace()
            .next_back()
            .ok_or("missing alias")?;
        if let Some(idx) = predicate.find(&format!(" AND {alias}.")) {
            predicate.truncate(idx);
        }
    }
    if let Some((left, values)) = predicate.split_once(" IN (") {
        let (prefix, col) = left
            .rsplit_once(" AND ")
            .map_or(("", left), |(p, c)| (&left[..p.len() + 5], c));
        let arms = values
            .trim_end_matches(')')
            .split(',')
            .map(|v| format!("{col}={v}"))
            .collect::<Vec<_>>();
        predicate = format!("{prefix}({})", arms.join(" OR "));
    }
    fn seek(p: &Plan) -> bool {
        matches!(p.op, Op::Read(_, Access::Seek { prefix: 1.., .. })) || p.inputs.iter().any(seek)
    }
    Ok(analyze(
        &format!("SELECT * FROM {outer} WHERE {predicate}"),
        Dialect::SQLite,
        schema,
    )?
    .iter()
    .any(seek))
}

// CPython closed kernels. Charge by syntax inside the entry span, including
// nested generator code. prepare() is outside measurement. Loop bodies have
// at most n iterations, rows have four fields, and byte windows at most 32.
// A materialization can retain all its elements; a streaming frame is reused.
fn kernel(parsed: &ParsedPython, f: &FunctionIr) -> Cost6 {
    let n = size();
    let square = mul(&n, &n);
    let ir_len = f.blocks.iter().map(|b| b.insts.len()).sum::<usize>() as i128;
    let mut work = Bound::int(ir_len + 1);
    let mut volume = Bound::zero();
    let mut live = Bound::zero();
    let mut stack = vec![(parsed.tree().root_node(), Bound::int(1))];
    while let Some((node, count)) = stack.pop() {
        if node.end_byte() <= f.span.start as usize || node.start_byte() >= f.span.end as usize {
            continue;
        }
        let text = &parsed.source()[node.byte_range()];
        let kind = node.kind();
        let loop_node = matches!(
            kind,
            "for_statement"
                | "while_statement"
                | "generator_expression"
                | "list_comprehension"
                | "dictionary_comprehension"
                | "set_comprehension"
        );
        let repeats = if loop_node {
            mul(&count, &n)
        } else {
            count.clone()
        };
        work = add(&work, &repeats);
        let mut elements = None;
        match kind {
            "list_comprehension" | "dictionary_comprehension" | "set_comprehension" => {
                elements = Some(n.clone())
            }
            "call" => {
                let name = node
                    .child_by_field_name("function")
                    .map(|node| &parsed.source()[node.byte_range()])
                    .unwrap_or("");
                match name {
                    "sorted" | "list" | "set" | "dict" | "tuple" | "array" | "Counter"
                    | "bytes" => elements = Some(n.clone()),
                    // Native consumers can exhaust range without Python loop
                    // bytecode. Each uncached index boxes an integer.
                    "range" => volume = add(&volume, &mul(&count, &n)),
                    "reduce" => elements = Some(square.clone()),
                    "sum" if text.ends_with(",[])") => elements = Some(square.clone()),
                    "product" => elements = Some(square.clone()),
                    _ if name.ends_with(".pop") => work = add(&work, &mul(&count, &n)),
                    _ if name.ends_with(".split")
                        || name.ends_with(".copy")
                        || name.ends_with(".union")
                        || name.ends_with(".join") =>
                    {
                        elements = Some(n.clone())
                    }
                    _ => {}
                }
            }
            "slice"
                if node
                    .parent()
                    .and_then(|p| p.child_by_field_name("value"))
                    .is_some_and(|v| {
                        !matches!(&parsed.source()[v.byte_range()], "view")
                            && !parsed.source()[v.byte_range()].starts_with("memoryview(")
                    }) =>
            {
                elements = Some(n.clone())
            }
            "augmented_assignment" if text.contains("+= (") => elements = Some(n.clone()),
            "list_splat" | "dictionary_splat" => elements = Some(n.clone()),
            "binary_operator" if text.contains(" | ") || text.contains("+ array(") => {
                elements = Some(n.clone())
            }
            "comparison_operator" if text.contains(" in ") => {
                // Prepared CountedList probes charge each comparison.
                let rhs = text.split(" in ").last().unwrap_or("").trim();
                if parsed.source().lines().any(|line| {
                    line.trim_start()
                        .starts_with(&format!("{rhs} = CountedList("))
                }) {
                    work = add(&work, &mul(&count, &n));
                }
            }
            _ => {}
        }
        if let Some(len) = elements {
            let footprint = mul(&len, &count);
            volume = add(&volume, &footprint);
            live = add(&live, &footprint);
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            stack.push((child, repeats.clone()));
        }
    }
    // Per syntax step allow 64 monitored instructions and 512 requested
    // bytes for boxing, temporaries and frames. Reserve 4 KiB per copied
    // element for tables, tuple/row payloads and full realloc requests.
    let bytes = |x: &Bound| add(&Bound::int(65536), &mul(&Bound::int(4096), x));
    Cost6 {
        cpu_ops: mul(&Bound::int(64), &add(&work, &volume)),
        alloc_volume_bytes: add(&bytes(&volume), &mul(&Bound::int(512), &work)),
        peak_ram_bytes: bytes(&live),
        ..Cost6::zero()
    }
}

struct Model {
    cost: Cost6,
    trips: Trips,
    seek: Option<bool>,
    findings: Vec<Value>,
}

fn model(
    source: &str,
    entry: &str,
    schema: &Schema,
    query: Option<&String>,
    catalog: &CatalogV3,
    io: bool,
) -> Result<Model> {
    let parsed = PythonFrontend::new().parse("input.py", source);
    let module = parsed.lower();
    let root = parsed.tree().root_node();
    let mut cursor = root.walk();
    let function = root
        .named_children(&mut cursor)
        .find(|node| {
            node.kind() == "function_definition"
                && node
                    .child_by_field_name("name")
                    .is_some_and(|name| &source[name.byte_range()] == entry)
        })
        .ok_or("missing entry")?;
    let f = module
        .functions
        .iter()
        .find(|f| f.id != 0 && f.span.start == function.start_byte() as u64)
        .ok_or("missing IR")?;
    let body = function.child_by_field_name("body").ok_or("missing body")?;
    let mut cursor = body.walk();
    let trips = body
        .named_children(&mut cursor)
        .find(|n| n.kind() == "for_statement")
        .map_or_else(
            || Trips::parse("", ""),
            |loop_node| {
                let field = |key| {
                    loop_node
                        .child_by_field_name(key)
                        .map_or("", |v| &source[v.byte_range()])
                };
                Trips::parse(field("right"), field("body"))
            },
        );
    let mut inputs = Inputs::parsed(&module, &parsed, schema, Dialect::SQLite);
    if io {
        for func in &module.functions {
            bind_io(&mut inputs, func, &trips);
        }
    }
    let report = inputs.analyze(&module, catalog);
    let mut findings = report.findings.iter().map(|x| json!(x)).collect::<Vec<_>>();
    let mut cost = report.totals[&("input.py".to_owned(), f.id)].clone();
    if !io {
        // Preserve concrete IR upper bounds. The kernel supplies CPython
        // overhead and closes opaque native calls for these three units.
        let profile = kernel(&parsed, f);
        for u in [Unit6::CpuOps, Unit6::PeakRamBytes, Unit6::AllocVolumeBytes] {
            let model = profile.get(u);
            *cost.get_mut(u) = match cost.get(u) {
                Bound::Upper(e) if e.as_constant().is_some() => {
                    model.max(cost.get(u), &Domain::default())
                }
                _ => model.clone(),
            };
        }
    }
    let mut seek = None;
    if let Some(sql) = query {
        let eligible = outer_seek(sql, schema)?;
        seek = Some(eligible);
        // visit() counts each candidate at most once and a successful
        // inner primary-key probe at most once per outer row.
        let reads = sql.matches("visit(").count();
        cost.sql_rows_scanned = mul(&size(), &Bound::int(reads as i128));
        findings.push(json!({"outer_seek":eligible,"visit_sites":reads}));
    }
    Ok(Model {
        cost,
        trips,
        seek,
        findings,
    })
}

fn evaluate(model: &Model, contract: &Contract) -> Result<Value> {
    let mut result = json!({});
    for &n in &contract.sizes {
        let it = model.trips.count(n)?;
        let env = BTreeMap::from([
            ("n".into(), Rat::from_int(n.into())),
            ("iterations".into(), it),
            ("distinct".into(), it),
        ]);
        for name in &contract.units {
            let unit = Unit6::ALL
                .into_iter()
                .find(|u| u.name() == name)
                .ok_or("invalid unit")?;
            let bound = model.cost.get(unit);
            let e = bound.expr().ok_or_else(|| format!("{name}: {bound:?}"))?;
            let value = expr::eval_exact(e, &env)
                .and_then(Rat::ceil_int)
                .map_err(|why| format!("{name}: {why:?}"))?;
            result[n.to_string()][name] = json!(u64::try_from(value)?);
        }
    }
    Ok(result)
}

fn predict(pair: Pair, catalog: &CatalogV3) -> Result<Value> {
    let mut tables = Schema::default();
    if let Some(orm) = &pair.orm_schema {
        tables = schema(&[(Definition::SqlAlchemy, orm)])?;
    }
    if let Some(ddl) = &pair.ddl {
        // Physical DDL supersedes model declarations for the same table.
        tables
            .0
            .extend(schema(&[(Definition::Ddl(Dialect::SQLite), ddl)])?.0);
    }
    for table in tables.0.values_mut() {
        table.rows = size();
    }
    let io = pair
        .contract
        .units
        .iter()
        .any(|u| u.ends_with("roundtrips"));
    let side = |source: &str, key: &str| {
        model(
            source,
            &pair.contract.entry,
            &tables,
            pair.queries.as_ref().and_then(|q| q.get(key)),
            catalog,
            io,
        )
    };
    let a = side(&pair.before_source, "before")?;
    let b = side(&pair.after_source, "after")?;
    let before = evaluate(&a, &pair.contract)?;
    let after = evaluate(&b, &pair.contract)?;
    let comparison = CostComparison6::compare(&a.cost, &b.cost, &Domain::default());
    let last = pair
        .contract
        .sizes
        .iter()
        .max()
        .ok_or("missing sizes")?
        .to_string();
    let unit = &pair.primary_unit;
    let increase = after[&last][unit].as_u64().ok_or("missing primary unit")?
        > before[&last][unit].as_u64().ok_or("missing primary unit")?;
    let regression = match (a.seek, b.seek) {
        (Some(old), Some(new)) => old && !new,
        _ => increase,
    };
    let mut findings = b.findings;
    findings.push(
        json!({"comparison":comparison,"primary_unit":unit,"size":last,"previous_seek":a.seek}),
    );
    Ok(
        json!({"id":pair.id,"verdict":if regression{"regression"}else{"control"},"findings":findings,
        "predicted_bounds":{"before":before,"after":after}}),
    )
}

fn main() -> Result<()> {
    let catalog = load_embedded().map_err(|e| e.to_string())?;
    for line in std::io::stdin().lock().lines() {
        let pair = serde_json::from_str(&line?)?;
        println!("{}", predict(pair, catalog)?);
    }
    Ok(())
}
