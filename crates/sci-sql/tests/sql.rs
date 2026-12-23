use sci_cost::v3::{Bound, Expr, ExternalCosts, Mono, Rat, SiteKey};
use sci_ir::Span;
use sci_sql::*;
use Dialect::PostgreSql as Pg;
fn span() -> Span {
    Span {
        file: 1,
        start: 0,
        end: 500,
    }
}
fn schema(sql: &str) -> Schema {
    let mut s = Schema::default();
    apply_ddl(&mut s, Pg, sql, span()).unwrap();
    s
}
fn table<'a>(s: &'a Schema, n: &str) -> &'a Table {
    &s.0[&TableId {
        namespace: String::new(),
        name: n.into(),
    }]
}
fn sample() -> Schema {
    schema(
        "create table a(id int primary key, b int, c int, d text, deleted int);
 create index ab on a(b,c);
 create index ad on a(lower(d));
 create unique index ap on a(d) where deleted is null;
 create table z(id int primary key, x int references a(id))",
    )
}
fn has(p: &Plan, op: &Op) -> bool {
    &p.op == op || p.inputs.iter().any(|i| has(i, op))
}
fn seeks(p: &Plan) -> Vec<(&str, usize)> {
    let mut v = vec![];
    if let Op::Read(t, Access::Seek { prefix, .. }) = &p.op {
        v.push((t.name.as_str(), *prefix))
    }
    for child in &p.inputs {
        v.extend(seeks(child))
    }
    v
}
fn plans(sql: &str) -> Vec<Plan> {
    analyze(sql, Pg, &sample()).unwrap()
}
fn seek(sql: &str) -> bool {
    plans(sql).iter().any(|p| !seeks(p).is_empty())
}
fn constant(n: i128) -> Bound {
    Bound::Upper(Expr([(Mono::default(), Rat::new(n, 1).unwrap())].into()))
}

#[test]
fn quoted_and_composite() {
    let s = schema(
        r#"create table if not exists app."Things"("ID" int, b int unique,c int, primary key("ID",b),constraint u unique(b,c));create unique index concurrently if not exists idx on app."Things"(lower(c),b) where b>0;"#,
    );
    let (id, t) = s.0.first_key_value().unwrap();
    assert_eq!(id.namespace, "app");
    assert_eq!(id.name, "Things");
    assert!(t.complete);
    assert_eq!(t.indexes.len(), 4);
    assert_eq!(t.indexes[1].keys, ["ID", "b"]);
    assert!(t.indexes[1].primary);
    assert_eq!(t.indexes[3].keys, ["lower(c)", "b"]);
    assert_eq!(t.indexes[3].predicate.as_deref(), Some("b > 0"));
}
#[test]
fn alter_drop() {
    let s=schema("create table a(x int,y int); create index ix on a(y); alter table a add column z int unique; alter table a add constraint uq unique(x,y);alter table a drop constraint uq; drop index ix; alter table a drop column x;create table b(id int);drop table b");
    assert_eq!(s.0.len(), 1);
    let a = table(&s, "a");
    assert!(a.complete);
    assert_eq!(a.indexes.len(), 1);
    assert_eq!(a.indexes[0].keys, ["z"]);
    assert!(!a.columns.contains("x"))
}
#[test]
fn ddl_dialects() {
    for d in [Pg, Dialect::Generic, Dialect::SQLite, Dialect::MySql] {
        let mut s = Schema::default();
        apply_ddl(
            &mut s,
            d,
            "create table a(id int primary key,x int unique); create index ix on a(x,id)",
            span(),
        )
        .unwrap();
        assert_eq!(table(&s, "a").indexes.len(), 3);
        assert!(!seeks(&analyze("select * from a where id=2", d, &s).unwrap()[0]).is_empty());
    }
}
#[test]
fn completeness() {
    for ddl in [
        "create index i on a(b);create table a(b int)",
        "create table a(b int); alter table a rename column b to c",
        "create table a(b int,b int)",
        "create table a(b int); create table a(c int)",
    ] {
        assert!(!table(&schema(ddl), "a").complete)
    }
}
#[test]
fn fk_not_index() {
    assert!(!seek("select * from z where x=1"))
}
#[test]
fn python() {
    let mut s = Schema::default();
    extract_sqlalchemy(
        &mut s,
        r#"class User(Base):
    __tablename__ = "users"
    __table_args__ = (UniqueConstraint("tenant","login"), Index("ix", "uid", "tenant"))
    id: Mapped[int] = mapped_column("uid", primary_key=True)
    tenant = Column(Integer, index=True)
    login = Column("username", String, unique=True)
    fake = "Column(Integer, index=True)"
"#,
        span(),
    )
    .unwrap();
    check_orm(&s)
}
fn check_orm(s: &Schema) {
    let t = table(s, "users");
    assert!(t.complete, "{t:?}");
    assert_eq!(t.columns.len(), 3);
    assert!(t.indexes.iter().any(|i| i.primary && i.keys == ["uid"]));
    assert!(t
        .indexes
        .iter()
        .any(|i| i.unique && i.keys == ["tenant", "username"]));
    assert!(t.indexes.iter().any(|i| i.keys == ["uid", "tenant"]));
    assert!(t.indexes.iter().any(|i| i.keys == ["tenant"]));
    assert!(t.indexes.iter().any(|i| i.unique && i.keys == ["username"]));
}
#[test]
fn typescript() {
    let mut s = Schema::default();
    extract_typeorm(
        &mut s,
        r#"@Entity("users")
@Unique(["tenant", "login"])
@Index("ix", ["id","tenant"])
export class User {
 @PrimaryGeneratedColumn({name:"uid"}) id!: number;
 @Index() @Column() tenant!: number;
 @Column({unique:true, name:"username"}) login!: string;
}
queryRunner.createIndex("users", new TableIndex({columnNames:["tenant","uid"], isUnique:true}));"#,
        span(),
    )
    .unwrap();
    check_orm(&s);
    assert!(table(&s, "users")
        .indexes
        .iter()
        .any(|i| i.unique && i.keys == ["tenant", "uid"]));
}
#[test]
fn prisma() {
    let mut s = Schema::default();
    extract_prisma(
        &mut s,
        r#"model User {
 id Int @id @map("uid")
 tenant Int
 login String @unique @map("username")
 @@unique([tenant, login])
 @@index([id, tenant])
 @@index([tenant])
 @@map("users")
}"#,
        span(),
    )
    .unwrap();
    check_orm(&s);
}
#[test]
fn left_prefix() {
    assert!(!seek("select * from a where c=1"));
    for (sql, prefix) in [
        ("select * from a where b=$1 and c>1", 2),
        ("select * from a where b>1 and c=4", 1),
        ("select * from a where b between 1 and 2", 1),
    ] {
        assert_eq!(seeks(&plans(sql)[0]), [("a", prefix)])
    }
}
#[test]
fn expression_partial_or() {
    assert!(seek("select * from a v where LOWER(v.d)='x'"));
    assert!(!seek("select * from a where upper(d)='x'"));
    assert!(!seek("select * from a where d='x'"));
    assert!(seek("select * from a where d='x' and deleted is null"));
    assert!(!seek("select * from a where id=1 or c=3"));
    let p = plans("select * from a where id=1 or b=3");
    assert_eq!(seeks(&p[0]).len(), 2);
    assert_ne!(p[0].rows, constant(1))
}
#[test]
fn unique_and_dml() {
    for q in [
        "select * from a where id=$1",
        "update a set c=1 where id=2",
        "delete from a where id=3",
        "select * from a where d='a' and deleted is null",
    ] {
        assert_eq!(plans(q)[0].rows, constant(1))
    }
    assert!(!seek("select * from a where id=null"))
}
#[test]
fn projections() {
    for q in [
        "with v as (select id as k from a) select * from v where k=$1",
        "select * from (select id as k from a) as v where v.k=1",
        "select * from (select id from a where id=1) as v",
    ] {
        assert!(seek(q))
    }
}
#[test]
fn outer_safety() {
    for kind in ["left", "right", "full"] {
        assert!(!seek(&format!(
            "select * from a {kind} join z on a.c=z.x where z.id=1 and a.id=2"
        )))
    }
    assert!(seek("select * from a left join z on a.c=z.id"));
    assert!(!seek("select * from a left join z on a.id=z.x"))
}
#[test]
fn joins() {
    let p = plans("select * from a join z on a.id=z.x join a t on t.id=z.id");
    assert!(p.iter().any(|x| has(x, &Op::HashJoin)));
    assert!(p.iter().any(|x| has(x, &Op::NestedLoop)));
    assert!(p.iter().any(|x| seeks(x).len() >= 2));
    assert!(p.iter().all(|x| x.cost.db_roundtrips == constant(1)));
}
#[test]
fn join_budget() {
    for n in [8, 9] {
        let q = format!(
            "select * from {}",
            (0..n)
                .map(|i| format!("a t{i}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        let p = plans(&q);
        assert_eq!(p.len(), if n == 8 { 8 } else { 1 });
        assert_eq!(p, plans(&q))
    }
}
#[test]
fn sort_group_limit() {
    let p = plans("select * from a order by id limit 5");
    assert!(!has(&p[0], &Op::Sort));
    assert_eq!(p[0].rows, constant(5));
    let full = table(&sample(), "a").rows.clone();
    for q in [
        "select * from a where c=1 limit 5",
        "select * from a order by c limit 5",
        "select * from a limit 5 offset 1",
    ] {
        assert_eq!(plans(q)[0].cost.sql_rows_scanned, full)
    }
    assert_eq!(
        plans("select * from a limit 5")[0].cost.sql_rows_scanned,
        constant(5)
    );
    let p = plans("select c,count(*) from a group by c order by c limit 5");
    assert!(has(&p[0], &Op::Group) && has(&p[0], &Op::Sort));
    assert!(format!("{:?}", p[0].cost.cpu_ops).contains("Log2"));
}
#[test]
fn classification() {
    use SqlFindingKind::*;
    let check = |sql, closed| {
        classify_query(sql, Pg, &sample(), closed)
            .unwrap()
            .1
            .into_iter()
            .map(|f| f.kind)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        check("select * from a where c=1", true),
        [FullScanRequired, UnpaginatedRead]
    );
    assert_eq!(
        check("select * from a", false),
        [PossibleScan, UnpaginatedRead]
    );
    assert_eq!(check("select * from a limit 1", true), [PossibleScan]);
    assert_eq!(check("select * from a where id=1", true), [PossibleScan]);
    assert_eq!(check("delete from a", true), [FullScanRequired]);
}
#[test]
fn abstention() {
    let p = plans("select * from absent");
    assert!(matches!(p[0].op, Op::Read(_, Access::Unknown)));
    assert!(matches!(p[0].cost.cpu_ops, Bound::Unknown(_)));
    for q in [
        "select * from ${table}",
        "select * from {{t}}",
        "select * from",
        "select * from a;select * from z",
    ] {
        assert!(analyze(q, Pg, &sample()).is_err())
    }
    assert_eq!(
        analyze(&" ".repeat(262145), Pg, &sample()),
        Err(SqlError::Budget)
    );
    assert_eq!(
        analyze(&"(".repeat(40), Pg, &sample()),
        Err(SqlError::Budget)
    )
}
#[test]
fn external() {
    let site = SiteKey {
        module: "m".into(),
        function: 0,
        inst: 1,
    };
    let mut costs = SqlExternalCosts::default();
    costs
        .analyze_site(site.clone(), "select * from a where id=1", Pg, &sample())
        .unwrap();
    let c = costs.lookup(&site).unwrap();
    assert_eq!(c.db_roundtrips, constant(1));
    assert_eq!(c.http_roundtrips, Bound::Upper(Expr::default()));
    assert!(matches!(c.sql_rows_scanned, Bound::Upper(_)));
    assert!(costs
        .analyze_site(site.clone(), "invalid", Pg, &sample())
        .is_err());
    assert!(matches!(
        costs.lookup(&site).unwrap().cpu_ops,
        Bound::Unknown(_)
    ));
}

#[test]
fn guarded_limits() {
    for q in [
        "select * from a order by random() limit 2",
        "select * from a order by 1 limit 2",
        "select * from a order by c nulls last limit 2",
    ] {
        let p = plans(q);
        assert!(has(&p[0], &Op::Sort));
        assert_eq!(p[0].cost.sql_rows_scanned, table(&sample(), "a").rows);
    }
    assert!(!has(
        &plans("select id as k from a order by k desc limit 1")[0],
        &Op::Sort
    ));
}
#[test]
fn cte_columns_and_subquery_boundaries() {
    assert!(seek(
        "with v(k) as (select id from a) select * from v where k=1"
    ));
    for sql in [
        "select (select id from a limit 1) from z",
        "select * from a where id in (select id from z)",
        "select * from (select id from a limit 2) v where id=1",
        "with v as materialized (select * from a) select * from v where id=1",
    ] {
        assert!(analyze(sql, Pg, &sample()).is_err(), "{sql}")
    }
}
#[test]
fn stronger_partial_conditions() {
    let s = schema(
        "create table a(b int,c int);create unique index ix on a(b) where c>=10 and b is not null",
    );
    for (q, yes) in [
        ("b=1 and c>10", true),
        ("b=1 and c=11", true),
        ("b=1 and c=2", false),
        ("b=1 and c=$2", false),
        ("b=1", false),
    ] {
        let p = analyze(&format!("select * from a where {q}"), Pg, &s).unwrap();
        assert_eq!(!seeks(&p[0]).is_empty(), yes, "{q}");
        if yes {
            assert!(p.iter().all(|p| p.rows == constant(1)))
        }
    }
}
#[test]
fn proof_requires_consumption_and_completeness() {
    for sql in [
        "select * from a where false",
        "select * from a where c=1 and c=2",
        "select min(c) from a",
    ] {
        assert_eq!(
            classify_query(sql, Pg, &sample(), true).unwrap().1[0].kind,
            SqlFindingKind::PossibleScan
        )
    }
    let mut s = sample();
    apply_ddl(&mut s, Pg, "drop index ab", span()).unwrap();
    assert!(!table(&s, "a").complete);
    assert_eq!(
        classify_query("select * from a where b=1", Pg, &s, true)
            .unwrap()
            .1[0]
            .kind,
        SqlFindingKind::PossibleScan
    )
}
#[test]
fn composite_primary_models() {
    let mut s = Schema::default();
    extract_sqlalchemy(&mut s,"class T(Base):\n    __tablename__='t'\n    a=Column(Integer, primary_key=True)\n    b=Column(Integer, primary_key=True)\n",span()).unwrap();
    extract_typeorm(
        &mut s,
        "@Entity({name:'u'}) class U { @PrimaryColumn() a: number; @PrimaryColumn() b: number; }",
        span(),
    )
    .unwrap();
    extract_prisma(&mut s, "model v {\n a Int\n b Int\n @@id([a,b])\n}", span()).unwrap();
    for name in ["t", "u", "v"] {
        let t = table(&s, name);
        assert_eq!(t.indexes.len(), 1);
        assert_eq!(t.indexes[0].keys, ["a", "b"]);
        assert!(t.indexes[0].primary);
        assert_ne!(
            analyze(&format!("select * from {name} where a=1"), Pg, &s).unwrap()[0].rows,
            constant(1)
        )
    }
}
#[test]
fn numeric_join_bounds() {
    let mut s = sample();
    for (k, t) in &mut s.0 {
        t.rows = constant(if k.name == "a" { 3 } else { 7 });
        t.width = constant(4)
    }
    let p = analyze("select * from a join z on a.c=z.x", Pg, &s).unwrap();
    for plan in p {
        assert_eq!(plan.rows, constant(21));
        if has(&plan, &Op::HashJoin) {
            assert_eq!(plan.cost.sql_rows_scanned, constant(10));
            assert_eq!(plan.cost.cpu_ops, constant(62));
        } else {
            assert!([constant(24), constant(28)].contains(&plan.cost.sql_rows_scanned))
        }
    }
}

#[test]
fn literal_boundaries_and_budget() {
    let mut s = Schema::default();
    extract_prisma(
        &mut s,
        r#"model Item { note String @default("x // @unique }") } // @id"#,
        span(),
    )
    .unwrap();
    assert!(table(&s, "Item").indexes.is_empty());
    let query = format!(
        "select * from a where {}",
        ["(id=1 or b=2)"; 6].join(" and ")
    );
    assert_eq!(analyze(&query, Pg, &sample()), Err(SqlError::Budget));
    let query = format!("select * from a where {}", ["id=1"; 300].join(" and "));
    assert_eq!(analyze(&query, Pg, &sample()), Err(SqlError::Budget));
}
