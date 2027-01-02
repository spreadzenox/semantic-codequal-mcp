//! The alerts that need the whole project, on small ones.
use sci_slow::whole::alerts::{alerts, Alert};
use sci_slow::whole::{facts, link::Web};

fn told(files: &[(&str, &str)]) -> Vec<Alert> {
    let mut read: Vec<facts::File> = files
        .iter()
        .map(|(path, source)| match path.ends_with(".sql") || path.ends_with(".prisma") {
            true => facts::define(source, path),
            false => facts::read(&sci_langs::read(path, source).expect("a language"), source, path),
        })
        .collect();
    read.sort_by(|a, b| a.path.cmp(&b.path));
    alerts(&Web::new(read), &|_| true)
}

fn of<'a>(all: &'a [Alert], kind: &str) -> Vec<&'a Alert> {
    all.iter().filter(|a| a.kind == kind).collect()
}

const PY: &str = r#"
import sqlite3
from fastapi import FastAPI
app = FastAPI()
SCHEMA = """
CREATE TABLE IF NOT EXISTS events (id INTEGER PRIMARY KEY, contact_id INTEGER, kind TEXT, created_at TEXT);
CREATE TABLE IF NOT EXISTS settings (key TEXT, value TEXT);
"""

def add_event(conn, contact):
    conn.execute("INSERT INTO events (contact_id, kind, created_at) VALUES (?, 'x', ?)", (contact, now()))

@app.post("/hook")
def hook(contact: int):
    add_event(conn, contact)

@app.get("/contact/{contact}")
def page(contact: int):
    theme = conn.execute("SELECT value FROM settings WHERE key = 'theme'").fetchone()
    return conn.execute("SELECT * FROM events WHERE contact_id = ? ORDER BY created_at DESC", (contact,)).fetchall()
"#;

#[test]
fn a_query_without_its_index_is_told_with_the_index_to_add() {
    let all = told(&[("app.py", PY)]);
    let [a] = of(&all, "index")[..] else { panic!("{all:#?}") };
    assert!(a.fix.contains("ON events(contact_id, created_at)"), "{}", a.fix);
    assert!(a.when.contains("GET /contact/{contact}"), "{}", a.when);
    // The settings are few: nothing on them.
    assert!(!all.iter().any(|a| a.what.contains("settings")), "{all:#?}");
    let with = PY.replace("CREATE TABLE IF NOT EXISTS settings", "CREATE INDEX i ON events(contact_id, created_at); CREATE TABLE IF NOT EXISTS settings");
    assert!(of(&told(&[("app.py", &with)]), "index").is_empty());
}

#[test]
fn a_schema_made_at_each_opening_is_told_with_who_opens() {
    let store = r#"
import sqlite3
def init_schema(conn):
    conn.execute("CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY, body TEXT)")
    conn.execute("INSERT OR IGNORE INTO notes (id, body) VALUES (1, 'a')")
def open_db(path):
    conn = sqlite3.connect(path)
    init_schema(conn)
    return conn
"#;
    let page = r#"
import asyncio
from fastapi import FastAPI
from store import open_db
app = FastAPI()
@app.get("/stream")
async def stream():
    while True:
        conn = open_db("x.db")
        yield 1
        await asyncio.sleep(2)
"#;
    let all = told(&[("page.py", page), ("store.py", store)]);
    let [a] = of(&all, "setup")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("every 2 s for each open client"), "{}", a.when);
    let main = "from store import open_db\nif __name__ == '__main__':\n    open_db('x.db')\n";
    assert!(of(&told(&[("page.py", main), ("store.py", store)]), "setup").is_empty());
}

/// One row per `species_id`: no journal, however the table is named. With its own id it grows.
#[test]
fn a_table_with_one_row_per_species_is_no_journal() {
    let source = r#"
from flask import Blueprint
from sqlalchemy import Column, DateTime, Integer, text
from sqlalchemy.orm import declarative_base
bp = Blueprint("pam", __name__)
Base = declarative_base()
class AnalyticsLog(Base):
    __tablename__ = "analytics_log"
    species_id = Column(Integer, primary_key=True)
    detection_count = Column(Integer, nullable=False)
    last_calculated_at = Column(DateTime(timezone=True), nullable=False)
def _get_species_to_process(session):
    current_counts = session.execute(text("SELECT species_id, COUNT(detection_id) AS count FROM detections GROUP BY species_id")).fetchall()
    log_counts = session.execute(text("SELECT species_id, detection_count FROM analytics_log")).fetchall()
    return [r for r in current_counts if r not in log_counts]
@bp.route("/run-analytics", methods=["POST"])
def pam_run_analytics():
    return str(_get_species_to_process(None))
"#;
    let all = told(&[("app.py", source)]);
    assert!(!all.iter().any(|a| a.what.contains("analytics_log")), "{all:#?}");
    // Its own id: it grows like a journal. Its rows are compared, so no `LIMIT` is the remedy.
    let grown = source.replace("species_id = Column(Integer, primary_key=True)", "id = Column(Integer, primary_key=True)\n    species_id = Column(Integer, nullable=False)");
    let all = told(&[("app.py", &grown)]);
    let [a] = of(&all, "all-rows")[..] else { panic!("{all:#?}") };
    assert_eq!(a.fix, "Ask only for the columns and rows that are used.", "{a:#?}");
    // Every column is asked for, and every row is used: nothing is left to say.
    let star = grown.replace("SELECT species_id, detection_count FROM analytics_log", "SELECT * FROM analytics_log");
    let all = told(&[("app.py", &star)]);
    let [a] = of(&all, "all-rows")[..] else { panic!("{all:#?}") };
    assert!(a.fix.is_empty(), "{a:#?}");
}

/// `IF NOT EXISTS` creates nothing again: no lock without writes, no `PRAGMA` off SQLite.
#[test]
fn a_schema_asked_again_at_each_request_needs_no_lock_or_pragma() {
    let pg = r#"
from fastapi import FastAPI
app = FastAPI()
def ensure_schema(conn):
    conn.execute("CREATE TABLE IF NOT EXISTS notes (id SERIAL PRIMARY KEY, at TIMESTAMPTZ)")
@app.post("/notes")
def go(conn):
    ensure_schema(conn)
    return "ok"
"#;
    let all = told(&[("app.py", pg)]);
    let [a] = of(&all, "setup")[..] else { panic!("{all:#?}") };
    assert!(a.what.contains("asks the base again whether its tables exist"), "{a:#?}");
    assert!(!a.what.contains("creates the schema"), "{a:#?}");
    assert!(!a.grows.contains("lock"), "{a:#?}");
    assert!(!a.fix.contains("PRAGMA"), "{a:#?}");
    assert!(a.fix.contains("once, when the program starts"), "{a:#?}");
    // On SQLite the remedy may still name `PRAGMA user_version`.
    let lite = pg.replace("import sqlite3\n", "").replace("id SERIAL PRIMARY KEY, at TIMESTAMPTZ", "id INTEGER PRIMARY KEY, body TEXT");
    let lite = format!("import sqlite3\n{lite}");
    let all = told(&[("app.py", &lite)]);
    let [a] = of(&all, "setup")[..] else { panic!("{all:#?}") };
    assert!(a.fix.contains("PRAGMA user_version"), "{a:#?}");
    // Behind a flag that it sets itself, it is not asked again.
    let kept = lite.replace("def ensure_schema(conn):\n    conn.execute", "_done = False\ndef ensure_schema(conn):\n    global _done\n    if _done:\n        return\n    _done = True\n    conn.execute");
    assert!(of(&told(&[("app.py", &kept)]), "setup").is_empty());
}

#[test]
fn the_same_file_parsed_for_each_step_is_told() {
    let source = r#"
import yaml
from fastapi import FastAPI
app = FastAPI()
def load_points(cfg):
    return yaml.safe_load(open(cfg.path).read())
def judge(cfg, step):
    return [p for p in load_points(cfg) if p == step]
@app.get("/graph")
def graph(cfg):
    points = load_points(cfg)
    return [judge(cfg, s) for s in ("a", "b", "c")], points
"#;
    let all = told(&[("app.py", source)]);
    assert!(of(&all, "again").iter().any(|a| a.what.contains("load_points") && a.what.contains("graph")), "{all:#?}");
    let kept = source.replace("def load_points", "@lru_cache\ndef load_points");
    assert!(of(&told(&[("app.py", &kept)]), "again").is_empty());
}

#[test]
fn a_name_shared_by_many_functions_links_to_none_of_them() {
    let load = "import yaml\ndef load_points(cfg):\n    return yaml.safe_load(open(cfg.path).read())\n";
    let main = "from fastapi import FastAPI\nfrom load_points import load_points\napp = FastAPI()\ndef judge(cfg, step):\n    return [p for p in load_points(cfg) if p == step]\n@app.get(\"/graph\")\ndef graph(cfg):\n    points = load_points(cfg)\n    return [judge(cfg, s) for s in (\"a\", \"b\", \"c\")], points\n";
    let linked = told(&[("load_points.py", load), ("main.py", main)]);
    assert!(of(&linked, "again").iter().any(|a| a.what.contains("load_points") && a.what.contains("graph")), "{linked:#?}");
    // The same name in forty more files: following it from every call is not done.
    let mut owned: Vec<(String, String)> = vec![("load_points.py".to_owned(), load.to_owned()), ("main.py".to_owned(), main.to_owned())];
    for i in 0..40 {
        owned.push((format!("d{i}.py"), "def load_points(cfg):\n    return cfg\n".to_owned()));
    }
    let files: Vec<(&str, &str)> = owned.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    let shared = told(&files);
    assert!(of(&shared, "again").is_empty(), "{shared:#?}");
}

/// Two `main` packages, each with its own `helper`: a call goes to its own package's only.
#[test]
fn a_call_in_a_main_package_goes_to_its_own_only() {
    let page = |query: &str| format!("package main\n\nimport \"net/http\"\n\nfunc page(w http.ResponseWriter, r *http.Request) {{\n\thelper(r.FormValue(\"email\"))\n}}\n\nfunc main() {{\n\thttp.HandleFunc(\"/\", page)\n}}\n\nfunc helper(email string) string {{\n\treturn \"{query}:\" + email\n}}\n");
    let read: Vec<facts::File> = [("a/main.go", page("users")), ("b/main.go", page("teams"))].iter().map(|(p, s)| facts::read(&sci_langs::read(p, s).expect("a language"), s, p)).collect();
    let web = Web::new(read);
    let linked: Vec<(&str, &str)> = web.edges.iter().filter(|e| web.fun(e.to).name == "helper").map(|e| (web.path(e.from), web.path(e.to))).collect();
    // Each helper is linked, from the page of its own folder only: never from the other folder's.
    assert_eq!(linked, [("a/main.go", "a/main.go"), ("b/main.go", "b/main.go")]);
}

/// `Calendar.getInstance().apply { }` is no call of `LaterScheduler.apply`,
/// and `Constraints.Builder().build()` is no call of `FolderIndex.build`:
/// a receiver that is an imported type, or a library value, is not the one
/// project method of that name. A bare `build()` of the same class still is.
#[test]
fn a_library_receiver_is_not_the_project_method_of_its_name() {
    let files = [
        ("com/aicleaner/ui/screens/MainScreen.kt", "package com.aicleaner.ui.screens\n\nimport java.util.Calendar\n\nclass PastRow {\n    fun formatPastTime(timestamp: Long): String {\n        val then = Calendar.getInstance().apply { timeInMillis = timestamp }\n        return then.toString()\n    }\n}\n"),
        ("com/aicleaner/proactive/NudgeWorker.kt", "package com.aicleaner.proactive\n\nimport androidx.work.Constraints\n\nobject LaterScheduler {\n    fun apply(intervalMinutes: Long) {\n        schedule(intervalMinutes)\n    }\n    fun schedule(intervalMinutes: Long) {\n        val request = Constraints.Builder().setRequiresBatteryNotLow(true).build()\n        println(request)\n    }\n}\n"),
        ("com/aicleaner/index/StorageIndex.kt", "package com.aicleaner.index\n\nclass FolderIndex {\n    fun rebuild(): Int {\n        return build()\n    }\n    fun build(): Int {\n        return 1\n    }\n}\n"),
    ];
    let read: Vec<facts::File> = files.iter().map(|(p, s)| facts::read(&sci_langs::read(p, s).expect("kotlin"), s, p)).collect();
    let web = Web::new(read);
    let linked = |from: &str, to: &str| web.edges.iter().any(|e| web.fun(e.from).name == from && web.fun(e.to).name == to);
    assert!(!linked("formatPastTime", "apply"), "{:?}", web.edges.iter().map(|e| (web.fun(e.from).name.clone(), web.fun(e.to).name.clone())).collect::<Vec<_>>());
    assert!(!linked("schedule", "build"));
    assert!(linked("rebuild", "build"));
    assert!(linked("apply", "schedule"));
}

/// What `LaunchedEffect` and `pointerInput` are given runs when their key
/// changes; what `clickable` is given runs on a tap. Neither is a render.
#[test]
fn an_effect_in_compose_is_not_a_render() {
    use sci_slow::whole::starts::When;
    let when_of_load = |body: &str| {
        let source = format!("package demo\nimport androidx.compose.runtime.Composable\nimport androidx.compose.runtime.LaunchedEffect\nimport androidx.compose.ui.Modifier\nimport androidx.compose.ui.input.pointer.pointerInput\nimport androidx.compose.foundation.clickable\nimport androidx.compose.material3.Text\nimport java.io.File\nclass Store {{\n    fun load(): String = File(\"data.json\").readText()\n}}\n@Composable\nfun Screen(store: Store) {{\n    {body}\n}}\n");
        let read = vec![facts::read(&sci_langs::read("Main.kt", &source).expect("kotlin"), &source, "Main.kt")];
        let web = Web::new(read);
        let at = web.files[0].funs.iter().position(|f| f.name == "load").expect("load");
        web.beats[web.id(0, at)].as_ref().map(|b| b.when)
    };
    assert_eq!(when_of_load("LaunchedEffect(Unit) { store.load() }"), Some(When::Open));
    assert_eq!(when_of_load("Text(\"x\", Modifier.pointerInput(Unit) { store.load() })"), Some(When::Open));
    assert_eq!(when_of_load("Text(\"x\", Modifier.clickable { store.load() })"), Some(When::Act));
    assert_eq!(when_of_load("store.load()"), Some(When::Render));
}

/// A single-word method is linked only when the receiver is named for its class.
#[test]
fn a_single_word_method_on_its_class_named_receiver_is_linked() {
    let source = "package demo\nclass Store {\n    fun load(): String = \"x\"\n}\nclass Screen {\n    fun show(store: Store): String {\n        return store.load()\n    }\n    fun hide(other: Store): String {\n        return other.load()\n    }\n}\n";
    let read = vec![facts::read(&sci_langs::read("Main.kt", source).expect("kotlin"), source, "Main.kt")];
    let web = Web::new(read);
    let linked = |from: &str, to: &str| web.edges.iter().any(|e| web.fun(e.from).name == from && web.fun(e.to).name == to);
    assert!(linked("show", "load"), "{:?}", web.edges.iter().map(|e| (web.fun(e.from).name.clone(), web.fun(e.to).name.clone())).collect::<Vec<_>>());
    assert!(!linked("hide", "load"));
}

#[test]
fn a_function_that_calls_itself_twice_for_each_child() {
    let all = told(&[("a.py", "def walk(n):\n    return [walk(c) for c in n.children if walk(c)]\n")]);
    assert_eq!(of(&all, "doubles").len(), 1, "{all:#?}");
    let once = told(&[("a.py", "def walk(n):\n    if n.leaf:\n        return walk(n.next)\n    return walk(n.next)\n")]);
    assert!(of(&once, "doubles").is_empty(), "{once:#?}");
}

/// Each library: the models, a route that adds rows, a route that looks for
/// some, the words of the fix, and what in the models makes it needless.
#[test]
fn each_library_is_read() {
    struct Case<'a>(&'a str, Vec<(&'a str, &'a str)>, &'a str, (&'a str, &'a str));
    let cases = [
        Case("Django", vec![
            ("shop/models.py", "from django.db import models\nclass Order(models.Model):\n    email = models.CharField(max_length=99)\n    created = models.DateTimeField()\n"),
            ("shop/views.py", "from .models import Order\ndef add(request):\n    Order.objects.create(email=request.POST['email'])\ndef find(request):\n    return Order.objects.filter(email=request.GET['email'])\n"),
        ], "fields=[\"email\"]", ("max_length=99", "max_length=99, db_index=True")),
        Case("SQLAlchemy", vec![
            ("models.py", "from sqlalchemy import Column, Integer, String\nclass Order(Base):\n    __tablename__ = 'orders'\n    id = Column(Integer, primary_key=True)\n    email = Column(String)\n"),
            ("api.py", "from fastapi import FastAPI\nfrom models import Order\napp = FastAPI()\n@app.get('/orders')\ndef find(email, db):\n    return db.query(Order).filter(Order.email == email).all()\n"),
        ], "\"email\"", ("Column(String)", "Column(String, index=True)")),
        Case("Prisma", vec![
            ("prisma/schema.prisma", "datasource db {\n  provider = \"postgresql\"\n}\nmodel Order {\n  id Int @id\n  email String\n}\n"),
            ("src/api.ts", "app.get('/orders', async (req, res) => {\n  res.json(await prisma.order.findMany({ where: { email: req.query.email } }))\n})\n"),
        ], "@@index([email])", ("  email String\n", "  email String\n  @@index([email])\n")),
        Case("Rails", vec![
            ("db/schema.rb", "ActiveRecord::Schema.define do\n  create_table \"orders\" do |t|\n    t.string \"email\"\n  end\nend\n"),
            ("app/models/order.rb", "class Order < ApplicationRecord\nend\n"),
            ("app/controllers/orders_controller.rb", "class OrdersController < ApplicationController\n  def find\n    @orders = Order.where(email: params[:email])\n  end\nend\n"),
        ], "add_index :orders, [:email]", ("t.string \"email\"\n", "t.string \"email\"\n    t.index [\"email\"], name: \"i\"\n")),
        Case("Laravel", vec![
            ("database/migrations/1.php", "<?php\nSchema::create('orders', function (Blueprint $table) {\n    $table->id();\n    $table->string('email');\n});\n"),
            ("app/Models/Order.php", "<?php\nclass Order extends Model {}\n"),
            ("app/Http/Controllers/OrderController.php", "<?php\nclass OrderController extends Controller {\n  public function find($request) {\n    return Order::where('email', $request->email)->get();\n  }\n}\n"),
        ], "index(['email'])", ("$table->string('email');", "$table->string('email')->index();")),
        Case("GORM", vec![
            ("model.go", "package m\n\ntype Order struct {\n\tID uint `gorm:\"primaryKey\"`\n\tEmail string `gorm:\"size:99\"`\n}\n"),
            ("api.go", "package m\n\nfunc find(w http.ResponseWriter, r *http.Request) {\n\tvar orders []Order\n\tdb.Where(\"email = ?\", r.FormValue(\"email\")).Find(&orders)\n}\n"),
        ], "email", ("size:99", "size:99;index")),
    ];
    let mut wrong = Vec::new();
    for Case(name, files, fix, (from, to)) in &cases {
        let all = told(files);
        let found = of(&all, "index");
        if !found.iter().any(|a| a.fix.to_ascii_lowercase().contains(&fix.to_ascii_lowercase())) {
            wrong.push(format!("{name}: not told: {all:#?}"));
        }
        let changed: Vec<(&str, String)> = files.iter().map(|(p, s)| (*p, s.replace(from, to))).collect();
        let changed: Vec<(&str, &str)> = changed.iter().map(|(p, s)| (*p, s.as_str())).collect();
        if !of(&told(&changed), "index").is_empty() {
            wrong.push(format!("{name}: told with its index"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn what_a_page_computes_at_each_render() {
    let page = r#"
import { listEntries } from './store'
import { smooth } from './math'
export function Chart({ day }) {
  const [entries, setEntries] = useState([])
  useEffect(() => { listEntries().then(setEntries) }, [])
  const line = smooth(entries)
  return <svg>{line.length}{day}</svg>
}
"#;
    let store = "export async function listEntries() {\n  const rows = JSON.parse(await file.text())\n  return rows\n}\n";
    let math = "export function smooth(list) {\n  return list.map((p) => list.filter((q) => q.day === p.day).length)\n}\n";
    let all = told(&[("Chart.jsx", page), ("math.js", math), ("store.js", store)]);
    let [a] = of(&all, "render")[..] else { panic!("{all:#?}") };
    assert!(a.what.contains("smooth") && a.fix.contains("useMemo"), "{a:#?}");
    let kept = page.replace("smooth(entries)", "useMemo(() => smooth(entries), [entries])");
    assert!(of(&told(&[("Chart.jsx", &kept), ("math.js", math), ("store.js", store)]), "render").is_empty());
}

#[test]
fn two_ways_to_the_same_answer() {
    let source = r#"
import json
from fastapi import FastAPI
app = FastAPI()
def series(rows):
    return [sum(1 for q in rows if q == p) for p in rows]
def month(rows):
    return max(series(rows))
def year(rows):
    return min(series(rows))
@app.get("/report")
def report(day):
    rows = json.loads(open("x").read())
    return month(rows), year(rows)
"#;
    let all = told(&[("app.py", source)]);
    let found = of(&all, "again");
    assert!(found.iter().any(|a| a.what.contains("`series` 2 times")), "{all:#?}");
    // Only one of the two runs.
    let one = source.replace("    return month(rows), year(rows)", "    if day:\n        return month(rows)\n    return year(rows)");
    assert!(of(&told(&[("app.py", &one)]), "again").is_empty());
}

/// Asked before and after a program that may change the answer: twice on purpose.
#[test]
fn what_is_checked_again_after_a_start_is_no_waste() {
    let heal = |between: &str| format!("const {{ execSync }} = require('child_process');\nfunction ping(dir) {{\n  return JSON.parse(execSync('db ping', {{ cwd: dir }})).up;\n}}\nfunction restart(dir) {{\n  execSync('db start', {{ cwd: dir }});\n}}\nfunction heal(dir) {{\n  if (ping(dir)) return 'fine';\n  {between}\n  if (ping(dir)) return 'healed';\n  return 'broken';\n}}\napp.get('/heal', (req, res) => res.json(heal('main')));\n");
    let again = |between: &str| of(&told(&[("a.js", &heal(between))]), "again").len();
    assert_eq!(again("console.log('down');"), 1);
    assert_eq!(again("execSync('db start', { cwd: dir });"), 0);
    assert_eq!(again("restart(dir);"), 0);
}

/// `delete` of a set, in a project that says nothing of a database.
#[test]
fn a_set_is_not_a_table() {
    let source = "const seen = new Set();\nfunction forget(name) {\n  seen.delete(name);\n}\nprocess.stdin.on('end', () => {\n  const lines = text.split('\\n');\n  for (const line of lines) forget(line);\n});\n";
    assert!(of(&told(&[("a.js", source)]), "per-element").is_empty());
}

/// What the caller gives is not computed again by the default.
#[test]
fn a_default_that_is_given_does_not_run() {
    let source = |ask: &str| format!("import json\nfrom fastapi import FastAPI\napp = FastAPI()\ndef days(rows):\n    return [sum(1 for q in rows if q == p) for p in rows]\ndef best(rows, known=None):\n    {ask}\n    return max(known)\n@app.get('/report')\ndef report():\n    rows = json.loads(open('x').read())\n    known = days(rows)\n    return known, best(rows, known)\n");
    let given = source("if known is None:\n        known = days(rows)");
    let told_of = |s: &str| of(&told(&[("app.py", s)]), "again").len();
    assert_eq!(told_of(&given), 0);
    assert_eq!(told_of(&given.replace("best(rows, known)", "best(rows)")), 1);
    let page = "import { days } from './days'\nexport function parts(rows, { max = 3, days: known } = {}) {\n  const all = known ?? days(rows)\n  return all.slice(0, max)\n}\napp.get('/r', async (req, res) => {\n  const rows = JSON.parse(await file.text())\n  const all = days(rows)\n  res.json([all, parts(rows, { days: all })])\n})\n";
    let days = "export const days = (rows) => rows.map((p) => rows.filter((q) => q === p).length)\n";
    let told_js = |s: &str| of(&told(&[("a.js", s), ("days.js", days)]), "again").len();
    let or_none = page.replace("known ?? days(rows)", "days(rows || [])");
    assert_eq!(told_js(&or_none), 1);
    // What is kept in a map is not a write that changes the answer.
    let days_kept = "const seen = new Map()\nexport const days = (rows) => {\n  seen.delete(rows.length)\n  return rows.map((p) => rows.filter((q) => q === p).length)\n}\n";
    let twice = page.replace("{ days: all }", "{ max: 2 }");
    assert_eq!(of(&told(&[("a.js", &twice), ("days.js", days_kept)]), "again").len(), 1);
    assert_eq!(told_js(page), 0);
    assert_eq!(told_js(&page.replace("{ days: all }", "{ max: 2 }")), 1);
}

/// Each card listens by itself, and reads all there is.
#[test]
fn one_event_that_makes_every_card_read_the_store() {
    let store = "export async function listRows(opts = {}) {\n  const db = await openDB()\n  return new Promise((resolve) => {\n    const req = db.transaction('rows').objectStore('rows').getAll()\n    req.onsuccess = () => resolve(req.result)\n  })\n}\n";
    let card = |n: usize, limit: &str| format!("import {{ listRows }} from './store'\nexport function Card{n}() {{\n  const [rows, setRows] = useState([])\n  useEffect(() => {{\n    const load = () => listRows({{ type: 'k{n}', limit: {limit} }}).then(setRows)\n    load()\n    window.addEventListener('rows-changed', load)\n    return () => window.removeEventListener('rows-changed', load)\n  }}, [])\n  return <b>{{rows.length}}</b>\n}}\n");
    let app = |limit: &str| {
        let cards: Vec<(String, String)> = (0..5).map(|n| (format!("Card{n}.jsx"), card(n, limit))).collect();
        let mut files: Vec<(&str, &str)> = cards.iter().map(|(p, s)| (p.as_str(), s.as_str())).collect();
        files.push(("store.js", store));
        told(&files).into_iter().filter(|a| a.what.contains("`rows-changed` makes 5 places")).count()
    };
    assert_eq!((app("Infinity"), app("20")), (1, 0));
}

const STORE: &str = "import json\nfrom pathlib import Path\nJOBS = Path('data') / 'jobs.json'\ndef read_json(path):\n    return json.loads(path.read_text())\ndef write_json(path, value):\n    path.write_text(json.dumps(value))\ndef load_jobs():\n    return read_json(JOBS)\ndef save_job(job):\n    jobs = load_jobs()\n    jobs.append(job)\n    write_json(JOBS, jobs)\n";

/// The path is known two calls above the line that reads the file.
#[test]
fn a_store_read_whole_by_a_timer() {
    let run = "import time\nfrom store import load_jobs\ndef due():\n    return [j for j in load_jobs() if j['due']]\ndef serve():\n    while True:\n        for j in due():\n            print(j)\n        time.sleep(2)\n";
    let all = told(&[("store.py", STORE), ("run.py", run)]);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("every 2 s") && a.when.contains("serve → due → load_jobs") && a.what.contains("JOBS"), "{a:#?}");
    // Seldom, once, or looked at only when its date moved.
    for (from, to) in [("time.sleep(2)", "time.sleep(3600)"), ("while True", "if True")] {
        assert!(of(&told(&[("store.py", STORE), ("run.py", &run.replace(from, to))]), "whole").is_empty(), "{to}");
    }
    let dated = STORE.replace("    return read_json(JOBS)", "    if JOBS.stat().st_mtime == SEEN:\n        return CACHE\n    return read_json(JOBS)");
    assert!(of(&told(&[("store.py", &dated), ("run.py", run)]), "whole").is_empty());
    // Nobody writes it: it stays small.
    let fixed = STORE.replace("    write_json(JOBS, jobs)\n", "");
    assert!(of(&told(&[("store.py", &fixed), ("run.py", run)]), "whole").is_empty());
}

#[test]
fn a_store_written_again_for_each_element() {
    let run = "from fastapi import FastAPI\nfrom store import save_job\napp = FastAPI()\n@app.post('/jobs')\ndef add_all(jobs):\n    for job in jobs:\n        save_job(job)\n";
    let all = told(&[("store.py", STORE), ("web.py", run)]);
    let [a] = of(&all, "rewrite")[..] else { panic!("{all:#?}") };
    assert!((&*a.places[0].path, a.places[0].line) == ("web.py", 7) && a.fix.contains("once before the loop"), "{a:#?}");
    // An enum, and what is done once by hand.
    for (from, to) in [("jobs):", "kind):\n    jobs = Kind"), ("/jobs", "/import")] {
        assert!(of(&told(&[("store.py", STORE), ("web.py", &run.replace(from, to))]), "rewrite").is_empty(), "{to}");
    }
    // One file for each element is another matter.
    let apart = STORE.replace("def save_job(job):\n    jobs = load_jobs()", "def save_job(job):\n    path = Path('data') / job['id']\n    jobs = read_json(path)").replace("write_json(JOBS, jobs)", "write_json(path, jobs)");
    assert!(of(&told(&[("store.py", &apart), ("web.py", run)]), "rewrite").is_empty());
}

#[test]
fn what_starts_itself_again_is_a_timer() {
    let page = "const fs = require('fs')\nconst FILE = 'messages.json'\nfunction read() {\n  return JSON.parse(fs.readFileSync(FILE, 'utf8'))\n}\nfunction save(state) {\n  fs.writeFileSync(FILE, JSON.stringify(state))\n}\nfunction poll() {\n  show(read())\n  setTimeout(poll, 500)\n}\npoll()\n";
    let all = told(&[("a.js", page)]);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("every 500 ms"), "{a:#?}");
    let go = "package main\nimport (\n\t\"os\"\n\t\"time\"\n)\nconst StateFile = \"messages.json\"\nfunc load() []byte {\n\tb, _ := os.ReadFile(StateFile)\n\treturn b\n}\nfunc save(b []byte) {\n\tos.WriteFile(StateFile, b, 0o600)\n}\nfunc watch(done chan bool) {\n\tticker := time.NewTicker(2 * time.Second)\n\tfor {\n\t\tselect {\n\t\tcase <-ticker.C:\n\t\t\tshow(load())\n\t\tcase <-done:\n\t\t\treturn\n\t\t}\n\t}\n}\n";
    let all = told(&[("main.go", go)]);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("every 2 s"), "{a:#?}");
}

/// A sleep taken only to check a time guard is the tick, not the cadence.
#[test]
fn a_time_guard_sets_the_cadence_not_the_sleep() {
    let run = "import time\nfrom store import load_jobs\ndef serve():\n    last = 0\n    while True:\n        time.sleep(0.1)\n        now = time.monotonic()\n        if now - last < 2.0:\n            continue\n        last = now\n        for j in load_jobs():\n            print(j)\n";
    let all = told(&[("store.py", STORE), ("run.py", run)]);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("every 2 s"), "{}", a.when);
    // Without the guard, the sleep is the cadence.
    let plain = run.replace("        if now - last < 2.0:\n            continue\n", "");
    let all = told(&[("store.py", STORE), ("run.py", &plain)]);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("every 100 ms"), "{}", a.when);
    // A guard by a name the file gives keeps its cadence; by one it does not,
    // no cadence is said.
    let named = run.replace("def serve():", "EVERY = 2.0\ndef serve():").replace("< 2.0", "< EVERY");
    let all = told(&[("store.py", STORE), ("run.py", &named)]);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("every 2 s"), "{}", a.when);
    let unknown = run.replace("def serve():", "def serve(every):").replace("< 2.0", "< every");
    let all = told(&[("store.py", STORE), ("run.py", &unknown)]);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("at each turn"), "{}", a.when);
}

/// A sleep after a wait for an event only lets events gather: the loop
/// runs at each event, not every second. Without the wait, it is the sleep.
#[test]
fn a_sleep_after_an_event_wait_is_not_the_period() {
    let run = "import threading, time\nfrom store import load_jobs\nev = threading.Event()\ndef serve():\n    while True:\n        ev.wait()\n        time.sleep(1)\n        for j in load_jobs():\n            print(j)\n";
    let all = told(&[("store.py", STORE), ("run.py", run)]);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("at each event") && !a.when.contains("every 1 s"), "{}", a.when);
    let plain = run.replace("        ev.wait()\n", "");
    let all = told(&[("store.py", STORE), ("run.py", &plain)]);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("every 1 s"), "{}", a.when);
    // The Rust form: `notify.notified().await`, then a sleep of one second.
    let rust = r####"use std::time::Duration;
struct Notifier;
impl Notifier { async fn notified(&self) {} }
struct Conn;
impl Conn {
    fn execute(&self, _sql: &str) {}
    fn query_map(&self, _sql: &str, _p: [&str; 1]) -> Vec<i32> { vec![] }
}
struct Db { conn: Conn }
impl Db {
    fn init(&self) { self.conn.execute("CREATE TABLE items (id INTEGER PRIMARY KEY, group_id TEXT, seq INTEGER)"); }
    fn items(&self, group_id: &str) -> Vec<i32> { self.conn.query_map("SELECT id FROM items WHERE group_id = ?1 ORDER BY seq", [group_id]) }
}
fn run_sync(db: &Db, groups: &[&str]) { for g in groups { let _ = db.items(g); } }
fn start(notify: Notifier, db: Db, groups: Vec<&'static str>) {
    db.init();
    tokio::spawn(async move {
        loop {
            notify.notified().await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            run_sync(&db, &groups);
        }
    });
}
"####;
    let all = told(&[("src/main.rs", rust)]);
    let idx = of(&all, "index");
    assert_eq!(idx.len(), 1, "{all:#?}");
    assert!(idx[0].when.contains("at each event") && !idx[0].when.contains("every 1 s"), "{}", idx[0].when);
}

/// The same guard, with the difference held in a name first.
#[test]
fn a_time_guard_by_a_difference_held_in_a_name() {
    let run = "import time\nfrom store import load_jobs\ndef serve():\n    last = 0\n    while True:\n        time.sleep(0.1)\n        elapsed = time.monotonic() - last\n        if elapsed < 2.0:\n            continue\n        last = time.monotonic()\n        for j in load_jobs():\n            print(j)\n";
    let all = told(&[("store.py", STORE), ("run.py", run)]);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("every 2 s"), "{}", a.when);
}

const KEEP: &str = r#"
import Foundation
final class HistoryStore {
    static let shared = HistoryStore()
    private let fileURL = URL.documentsDirectory.appending(path: "history.json")
    func loadHistory() -> [Entry] {
        guard let data = try? Data(contentsOf: fileURL) else { return [] }
        return (try? JSONDecoder().decode([Entry].self, from: data)) ?? []
    }
    func appendEntry(_ entry: Entry) {
        var all = loadHistory()
        all.append(entry)
        try? JSONEncoder().encode(all).write(to: fileURL)
    }
}
"#;

#[test]
fn a_swift_store_read_by_what_repeats() {
    let view = r#"
import SwiftUI
struct HistoryView: View {
    @State private var entries: [Entry] = []
    @State private var query = ""
    let tick = Timer.publish(every: 2, on: .main, in: .common).autoconnect()
    var body: some View {
        List(entries) { Text($0.title) }
            .onAppear { reload() }
            .onReceive(tick) { _ in reload() }
    }
    private func reload() {
        entries = HistoryStore.shared.loadHistory()
    }
}
"#;
    let both = |view: &str| told(&[("App/HistoryStore.swift", KEEP), ("App/HistoryView.swift", view)]);
    let all = both(view);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.when.starts_with("every 2 s"), "{a:#?}");
    // Once when it opens; at each key typed in a field; each move of a finger; each hour.
    let timer = ".onReceive(tick) { _ in reload() }";
    assert!(of(&both(&view.replace(timer, "")), "whole").is_empty());
    assert!(of(&both(&view.replace("every: 2,", "every: 3600,")), "whole").is_empty());
    for often in [
        ".searchable(text: $query).onChange(of: query) { reload() }",
        ".gesture(DragGesture().onChanged { _ in reload() })",
        ".task { while !Task.isCancelled { reload(); try? await Task.sleep(for: .seconds(1)) } }",
    ] {
        let all = both(&view.replace(timer, often));
        assert_eq!(of(&all, "whole").len(), 1, "{often}: {all:#?}");
    }
    // A choice in a menu is no key typed.
    assert!(of(&both(&view.replace(timer, ".onChange(of: choice) { reload() }")), "whole").is_empty());
    // A drop, and what is dropped on it, are acts, not renders.
    for act in [".onDrop(of: [\"public.text\"], isTargeted: nil) { _ in reload(); return true }", ".dropDestination(for: String.self) { _, _ in reload(); return true }"] {
        let all = both(&view.replace(timer, act));
        assert!(of(&all, "whole").is_empty(), "{act}: {all:#?}");
    }
    // Written again for each element.
    let shelf = "import UIKit\nfinal class Shelf: UIViewController {\n    @IBAction func keepAll(_ sender: Any) {\n        for entry in entries {\n            HistoryStore.shared.appendEntry(entry)\n        }\n    }\n}\n";
    let all = told(&[("App/HistoryStore.swift", KEEP), ("App/Shelf.swift", shelf)]);
    let [a] = of(&all, "rewrite")[..] else { panic!("{all:#?}") };
    assert_eq!((&*a.places[0].path, a.places[0].line), ("App/Shelf.swift", 5));
}

/// A card runs the closure it was given. Only the view that gave it can
/// stand before it in a chain: the other card's closure is not its own.
/// `save` writes the store (and adds to it), without which a whole store
/// that nothing writes is never told as `whole` at all.
#[test]
fn a_closure_runs_only_for_who_gave_it() {
    let store = r#"
import Foundation
final class Store {
    func expensiveOffsets() -> [String: Double] {
        guard let data = UserDefaults.standard.data(forKey: "key"),
              let dict = try? JSONDecoder().decode([String: Double].self, from: data) else { return [:] }
        return dict
    }
    func offsetHz(for id: String) -> Double? {
        expensiveOffsets()[id]
    }
    func calibration(for id: String) -> Double {
        offsetHz(for: id) ?? 0
    }
    func downlinkHz() -> Double {
        calibration(for: "a|b")
    }
    func save(_ v: Double, for id: String) {
        var dict = expensiveOffsets()
        dict[id] = v
        if let data = try? JSONEncoder().encode(dict) {
            UserDefaults.standard.set(data, forKey: "key")
        }
    }
}
"#;
    let views = r#"
import SwiftUI
struct SectionCard<Content: View>: View {
    let title: String
    let content: Content
    init(_ title: String, @ViewBuilder content: () -> Content) {
        self.title = title
        self.content = content()
    }
    var body: some View {
        VStack { Text(title); content }
    }
}
struct AnalysisView: View {
    @EnvironmentObject var store: Store
    var body: some View {
        TimelineLike { page() }
    }
    @ViewBuilder
    func page() -> some View {
        SectionCard("Live") {
            Text("\(store.downlinkHz())")
        }
    }
}
struct MoonCard: View {
    var body: some View {
        SectionCard("Moon") {
            Text("Track Moon")
        }
    }
}
struct TimelineLike<Content: View>: View {
    let content: Content
    init(@ViewBuilder content: () -> Content) {
        self.content = content()
    }
    var body: some View { content }
}
"#;
    let all = told(&[("store.swift", store), ("views.swift", views)]);
    let whole = of(&all, "whole");
    let hits: Vec<_> = whole.iter().filter(|a| a.what.contains("key")).collect();
    assert_eq!(hits.len(), 1, "{all:#?}");
    assert!(hits[0].when.contains("AnalysisView") && !hits[0].when.contains("MoonCard"), "{}", hits[0].when);
    // Without the view that gives the closure, MoonCard runs nothing of it.
    let moon = "import SwiftUI\nstruct SectionCard<Content: View>: View {\n    let content: Content\n    init(@ViewBuilder content: () -> Content) { self.content = content() }\n    var body: some View { content }\n}\nstruct MoonCard: View {\n    var body: some View { SectionCard { Text(\"Track Moon\") } }\n}\n";
    let all = told(&[("store.swift", store), ("views.swift", moon)]);
    assert!(!all.iter().any(|a| a.what.contains("key")), "{all:#?}");
}

const SERVICE: &str = r#"
using System.Collections.Generic;
using System.IO;
class StoreService
{
    private bool _initialized;
    private List<string> _items = new();
    public void Initialize()
    {
        lock (this)
        {
            if (_initialized) return;
            _items = LoadUser();
            _initialized = true;
        }
    }
    public void All()
    {
        EnsureInit();
    }
    private void EnsureInit()
    {
        if (!_initialized) Initialize();
    }
    private static List<string> LoadUser()
    {
        return new List<string>(File.ReadAllText("store.json"));
    }
}
"#;

/// Work behind a flag that is set once is not done at each turn above it.
/// Put back to false, it may be done again.
#[test]
fn work_behind_a_once_flag_is_done_once() {
    let sites = |src: &str| facts::read(&sci_langs::read("Service.cs", src).expect("a language"), src, "Service.cs").sites;
    let every_once = |src: &str, name: &str, want: bool| {
        let all = sites(src);
        let hits: Vec<_> = all.iter().filter(|s| s.name == name).collect();
        !hits.is_empty() && hits.iter().all(|s| s.at.once == want)
    };
    assert!(every_once(SERVICE, "LoadUser", true));
    // The caller alone asks: no guard inside Initialize.
    let caller = SERVICE.replace("            if (_initialized) return;\n", "");
    assert!(every_once(&caller, "Initialize", true));
    // The flag put back to false elsewhere: it may run again.
    let reset = SERVICE.replace("    private static List<string> LoadUser()", "    public void Reset() { _initialized = false; }\n    private static List<string> LoadUser()");
    assert!(every_once(&reset, "LoadUser", false));
}

#[test]
fn what_looks_repeated_in_swift_and_is_not() {
    // The case of an enumeration has the name of the property around it.
    let tabs = "import SwiftUI\nstruct Tabs: View {\n    var body: some View { tabs(shown: true) }\n    func tabs(shown: Bool) -> some View {\n        Text(\"a\").modifier(Level(.tabs(shown: model.shown))).modifier(Level(.tabs(shown: model.shown)))\n    }\n}\n";
    // One of the two is left before the other.
    let walk = "func walk(_ items: [Item]) {\n    for item in items {\n        guard item.title != nil else {\n            if let children = item.children {\n                walk(children)\n            }\n            continue\n        }\n        if let children = item.children {\n            walk(children)\n        }\n    }\n}\n";
    // Each object asks once, for itself, and a stream is no list.
    let each = "final class Subscription {\n    func refresh() async { await fetchAll() }\n    func fetchAll() async -> Data? { try? await URLSession.shared.data(from: url).0 }\n}\nfinal class Service: UIViewController {\n    @IBAction func update(_ sender: Any) {\n        for subscription in subscriptions { subscription.refresh() }\n    }\n    override func viewDidAppear(_ animated: Bool) {\n        Task { for await _ in stream.values { reloadAll() } }\n    }\n    func reloadAll() { _ = try? Data(contentsOf: Self.file) }\n}\n";
    // A setting is in memory.
    let setting = "final class Menu {\n    let defaults = UserDefaults.standard\n    func toggle(_ widgets: [Widget]) {\n        for widget in widgets { place(widget) }\n    }\n    func place(_ widget: Widget) {\n        let at = defaults.object(forKey: \"position\") as? Int ?? 0\n        defaults.set(at + 1, forKey: \"position\")\n    }\n}\n";
    // One case of the list asks for it, not each of them; twice 10 ms after a tap is not felt.
    let effects = "final class Bridge: UIViewController {\n    @IBAction func run(_ sender: Any) {\n        for effect in effects {\n            switch effect {\n            case .sync: syncAll()\n            case .hide: hide()\n            }\n        }\n    }\n    func syncAll() { Task { await fetchAll() } }\n    func fetchAll() async -> Data? { try? await URLSession.shared.data(from: Self.url).0 }\n    func hide() {}\n    override func viewDidAppear(_ animated: Bool) {\n        first = load()\n        second = load()\n    }\n    func load() -> Data? { try? Data(contentsOf: Self.file) }\n}\n";
    // Made only while there is none.
    let state = "import SwiftUI\nstruct Find: View {\n    var body: some View { Results(state: model.state ?? listed()) }\n    func listed() -> [URL] {\n        guard let all = FileManager.default.enumerator(at: folder, includingPropertiesForKeys: nil) else { return [] }\n        return all.compactMap { $0 as? URL }\n    }\n}\n";
    // Another function of the same name; as many tasks as wanted.
    let value = "func value(forKey key: String, in all: [String: Any]) -> Double? {\n    if let home = all[\"a\"] as? [String: Any], let found = value(home[key]) {\n        return found\n    }\n    if let home = all[\"a\"] as? [Int: Any], let found = value(home[key]) {\n        return found\n    }\n    return nil\n}\nfunc value(_ raw: Any?) -> Double? { raw as? Double }\n";
    let upload = "import SwiftUI\nstruct Picker: View {\n    var body: some View { Text(\"a\").onChange(of: scrolled) { send() } }\n    func send() {\n        for _ in 0..<limit { next() }\n    }\n    func next() { Task { try? await URLSession.shared.data(from: url) } }\n}\n";
    // What a view is given to do later; a field that starts with the same letters; one thing for each.
    let later = "import SwiftUI\nstruct Rows: View {\n    @State var size = 1\n    var body: some View {\n        Row(tint: .red) { reset in\n            sync()\n            reset()\n        }\n        Row(onTap: { model.a(); sync() })\n        Slider(value: $all.fontSize).onChange(of: all.font) { sync() }\n        Picker(\"\", selection: Binding(get: { all.id }, set: { sync($0) })) { }\n    }\n    func sync(_ id: Int = 0) { _ = FileManager.default.enumerator(at: folder, includingPropertiesForKeys: nil) }\n}\n";
    let parts = "import SwiftUI\nstruct Parts: View {\n    var body: some View { Text(\"a\").task { await all() } }\n    func all() async {\n        await withTaskGroup(of: Void.self) { group in\n            for part in parts {\n                group.addTask {\n                    let source = part.source\n                    _ = await read(source)\n                }\n            }\n        }\n    }\n    func read(_ source: URL) async -> Data? { try? await URLSession.shared.data(from: source).0 }\n}\n";
    for source in [tabs, walk, each, setting, effects, state, value, upload, later, parts] {
        let all = told(&[("App/A.swift", source)]);
        assert!(all.is_empty(), "{source}\n{all:#?}");
    }
    let again = effects.replace("switch effect {\n            case .sync: syncAll()\n            case .hide: hide()\n            }", "syncAll()");
    assert_eq!(of(&told(&[("App/A.swift", &again)]), "again").len(), 1);
    assert_eq!(of(&told(&[("App/A.swift", &upload.replace("0..<limit", "photos"))]), "again").len(), 1);
    assert_eq!(of(&told(&[("App/A.swift", &later.replace("all.font)", "all.fontSize)"))]), "whole").len(), 1);
    assert_eq!(of(&told(&[("App/A.swift", &parts.replace("read(source)", "read(Self.url)"))]), "again").len(), 1);
    assert_eq!(of(&told(&[("App/A.swift", &state.replace("model.state ?? ", ""))]), "whole").len(), 1);
}

#[test]
fn a_list_kept_by_the_browser_grows() {
    let notes = "const STORAGE_KEY = 'notes'\nexport const notes = () => JSON.parse(localStorage.getItem(STORAGE_KEY) || '[]')\nexport function note(n) {\n  localStorage.setItem(STORAGE_KEY, JSON.stringify([...notes(), n]))\n}\n";
    let page = "import { notes } from './notes'\nexport function Page() {\n  return <p>{notes().length}</p>\n}\n";
    let all = told(&[("notes.js", notes), ("Page.jsx", page)]);
    let [a] = of(&all, "whole")[..] else { panic!("{all:#?}") };
    assert!(a.places[0].line == 2 && a.when.contains("render"), "{a:#?}");
}

/// A list cut to a fixed number before it is written stays small: reading
/// it whole is no alert. Uncut, it grows and is told, as above.
#[test]
fn a_list_cut_before_it_is_written_does_not_grow() {
    let page = "import { notes } from './notes'\nexport function Page() {\n  return <p>{notes().length}</p>\n}\n";
    let bounded = "const STORAGE_KEY = 'notes'\nconst MAX = 6\nexport const notes = () => JSON.parse(localStorage.getItem(STORAGE_KEY) || '[]')\nexport function note(n) {\n  localStorage.setItem(STORAGE_KEY, JSON.stringify([...notes(), n].slice(0, MAX)))\n}\n";
    assert!(of(&told(&[("notes.js", bounded), ("Page.jsx", page)]), "whole").is_empty(), "{:?}", told(&[("notes.js", bounded), ("Page.jsx", page)]));
    let py = "import json, time\nfrom pathlib import Path\nJOBS = Path('data') / 'jobs.json'\ndef load_jobs():\n    return json.loads(JOBS.read_text())\ndef save_job(item):\n    jobs = load_jobs()\n    jobs.append(item)\n    JOBS.write_text(json.dumps(jobs[:6]))\ndef serve():\n    n = 0\n    while True:\n        save_job(n)\n        n += 1\n        time.sleep(2)\n";
    assert!(of(&told(&[("app.py", py)]), "whole").is_empty(), "{:?}", told(&[("app.py", py)]));
    let plain = py.replace("jobs[:6]", "jobs");
    assert_eq!(of(&told(&[("app.py", &plain)]), "whole").len(), 1, "{:?}", told(&[("app.py", &plain)]));
}

/// Real code that looks slow and is not, one per line of the table.
#[test]
fn what_nobody_would_change_is_not_told() {
    let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
        ("a foreign key has its index", vec![
            ("api/models.py", "from django.db import models\nclass Check(models.Model):\n    name = models.TextField()\nclass Ping(models.Model):\n    owner = models.ForeignKey(Check, models.CASCADE)\n    created = models.DateTimeField()\n"),
            ("api/views.py", "from .models import Ping\ndef pings(request, check):\n    return Ping.objects.filter(owner=check)\n"),
        ]),
        ("a null is most of the rows, a constant many", vec![
            ("schema.prisma", "datasource db {\n  provider = \"postgresql\"\n}\nmodel Order {\n  id Int @id\n  image String?\n  removedAt DateTime?\n}\n"),
            ("src/api.ts", "app.get('/orders', async (req, res) => {\n  res.json([await prisma.order.count({ where: { removedAt: null } }), await prisma.order.count({ where: { image: 'unavailable' } })])\n})\n"),
        ]),
        ("a name of its own in the base", vec![
            ("schema.prisma", "model Session {\n  id String @id @map(\"session_id\")\n}\n"),
            ("src/api.ts", "app.get('/s', async (req, res) => {\n  res.json(await db.query(`SELECT * FROM \"Session\" WHERE session_id = $1`, [req.query.id]))\n})\n"),
        ]),
        ("a scope of the project", vec![
            ("database/migrations/1.php", "<?php\nSchema::create('songs', function (Blueprint $table) {\n    $table->id();\n    $table->string('path');\n});\n"),
            ("app/Http/Controllers/SongController.php", "<?php\nclass SongController extends Controller {\n  public function put($request) {\n    return Song::query()->wherePath($request->path)->first();\n  }\n}\n"),
        ]),
        ("the schema says the index that a migration did not", vec![
            ("db/migrate/1.rb", "class A < ActiveRecord::Migration\n  def change\n    create_table \"users\" do |t|\n      t.string \"username\"\n      t.string \"a\"\n      t.string \"b\"\n    end\n  end\nend\n"),
            ("db/schema.rb", "ActiveRecord::Schema.define do\n  create_table \"users\" do |t|\n    t.string \"username\", collation: \"NOCASE\"\n    t.index [\"username\"], name: \"u\", unique: true\n  end\nend\n"),
            ("app/controllers/users_controller.rb", "class UsersController < ApplicationController\n  def show\n    @user = User.find_by(username: params[:username])\n  end\nend\n"),
        ]),
        ("hooks are called where they are needed", vec![
            ("a.jsx", "export function useLocale() {\n  const rows = JSON.parse(localStorage.getItem('x'))\n  return rows.filter((r) => rows.some((q) => q.a === r.b))\n}\nexport function A() {\n  const l = useLocale()\n  const z = useZone()\n  return <b>{l}{z}</b>\n}\nfunction useZone() {\n  return useLocale()\n}\n"),
        ]),
        ("a reader moves on at each call", vec![
            ("cbor.js", "function readItem(state, depth) {\n  const out = new Map()\n  for (let i = 0; i < 3; i++) out.set(readItem(state, depth + 1), readItem(state, depth + 1))\n  return out\n}\n"),
        ]),
        ("a base made for one computation", vec![
            ("a.py", "import sqlite3\nfrom fastapi import FastAPI\napp = FastAPI()\n@app.get('/tokens')\ndef tokens(texts):\n    db = sqlite3.connect(':memory:')\n    db.execute('CREATE TABLE t (id INTEGER PRIMARY KEY, body TEXT)')\n    return db.execute('SELECT body FROM t').fetchall()\n"),
        ]),
        ("a box is ticked now and then", vec![
            ("a.jsx", "const prefs = () => JSON.parse(localStorage.getItem('prefs'))\nexport function Box() {\n  return <input type=\"checkbox\" onChange={() => save(prefs())} />\n}\n"),
        ]),
        ("what is called on each element is another call", vec![
            ("app/jobs/reply_job.rb", "class ReplyJob < ApplicationJob\n  def perform(comment)\n    readers.each do |u|\n      u.ring!(text: comment.body)\n    end\n  end\nend\n"),
            ("app/models/user.rb", "class User < ApplicationRecord\n  def ring!(params)\n    Bell.push(ring_key, params)\n  end\nend\n"),
            ("extras/bell.rb", "class Bell\n  def self.push(user, params)\n    Net::HTTP.get(URI(\"https://bell.example/#{user}\"))\n  end\nend\n"),
        ]),
        ("read again because it was written", vec![
            ("a.js", "app.get('/r', async (req, res) => {\n  let rows = await readRows()\n  if (rows.some((r) => r.dirty)) {\n    await refresh(rows)\n    rows = await readRows()\n  }\n  res.json(rows.length)\n})\nasync function readRows() {\n  return JSON.parse(fs.readFileSync('rows.json'))\n}\nasync function refresh(rows) {\n  await store(rows.filter((r) => r.dirty))\n}\n"),
        ]),
        ("the next one starts when this one is done", vec![
            ("up.ts", "async function proceed() {\n  const slots = LIMIT - active.length\n  for (let i = 0; i < slots; i++) {\n    await upload()\n  }\n}\nasync function upload() {\n  await fetch('/upload')\n  proceed()\n}\nemitter.on('song.failed', () => proceed())\n"),
        ]),
        ("one task of the table runs, not all", vec![
            ("tasks.js", "import { series } from './series'\nconst TASKS = {\n  day: (rows) => series(rows),\n  week: (rows) => series(rows),\n  month: (rows) => series(rows),\n}\napp.get('/r', async (req, res) => {\n  const rows = JSON.parse(await file.text())\n  res.json(TASKS[req.query.task](rows))\n})\n"),
            ("series.js", "export const series = (rows) => rows.map((p) => rows.filter((q) => q === p).length)\n"),
        ]),
        ("a step of a sentence asks nothing yet", vec![
            ("app/Builders/SongBuilder.php", "<?php\nclass SongBuilder extends Builder {\n  public function withPlays(): self {\n    return $this->addSelect(['plays' => DB::table('plays')->selectRaw('COUNT(*)')->get(), 'other' => DB::table('others')->get()]);\n  }\n}\n"),
            ("app/Http/Controllers/SongController.php", "<?php\nclass SongController extends Controller {\n  public function update($request) {\n    foreach ($request->ids as $id) {\n      Song::query()->withPlays()->findOrFail($id);\n    }\n  }\n}\n"),
        ]),
        ("a part of each element is another part", vec![
            ("a.ts", "import { image } from './image'\nexport async function batch() {\n  while (true) {\n    const links = await readLinks()\n    await Promise.all(links.map(async (link) => { await image(link, 'png') }))\n    await delay(1000)\n  }\n}\nbatch()\n"),
            ("image.ts", "import { load } from './load'\nexport const image = async ({ url, id }: Link, kind: string) => {\n  return save(await load(url as string), id)\n}\n"),
            ("load.ts", "export async function load(input: string, options = {}) {\n  return await fetch(input)\n}\n"),
        ]),
        ("a secret made once, behind a kept answer", vec![
            ("settings.py", "from functools import lru_cache\nSECRET = DATA / '.secret'\nNAMES = DATA / 'names.json'\ndef secret():\n    if SECRET.is_file():\n        return SECRET.read_text()\n    SECRET.write_text(new())\ndef names():\n    if NAMES.is_file():\n        return NAMES.read_text()\n    NAMES.write_text(new())\n@lru_cache\ndef settings():\n    return (secret(), names())\n"),
            ("web.py", "from fastapi import FastAPI\nfrom settings import settings, secret\napp = FastAPI()\n@app.post('/x')\ndef x(items):\n    for item in items:\n        send(item, settings(), secret())\n"),
        ]),
        ("one choice kept by the browser", vec![
            ("Page.tsx", "export function Page() {\n  const [range, setRange] = useState('')\n  const kept = JSON.parse(localStorage.getItem('range'))\n  const change = (r) => { localStorage.setItem('range', JSON.stringify(r)); setRange(r) }\n  return <Picker value={kept ?? range} onPick={change} />\n}\n"),
        ]),
        ("settings changed one by one, a name used twice", vec![
            ("a.js", "const STORAGE_KEY = 'goal'\nexport const goal = () => JSON.parse(localStorage.getItem(STORAGE_KEY) || '{}')\nexport const change = (part) => localStorage.setItem(STORAGE_KEY, JSON.stringify({ ...goal(), ...part }))\n"),
            ("b.js", "const STORAGE_KEY = 'notes'\nexport function note(n) {\n  const all = JSON.parse(localStorage.getItem(STORAGE_KEY) || '[]')\n  localStorage.setItem(STORAGE_KEY, JSON.stringify([...all, n]))\n}\n"),
            ("Page.jsx", "import { goal } from './a'\nexport function Page() {\n  return <p>{goal().value}</p>\n}\n"),
        ]),
        ("the text that came with the request", vec![
            ("web.py", "import yaml\nfrom fastapi import FastAPI\napp = FastAPI()\n@app.get('/check')\ndef check(text):\n    return yaml.safe_load(text)\n"),
        ]),
        ("a folder gone through because a person asked", vec![
            ("web.py", "from fastapi import FastAPI\napp = FastAPI()\n@app.post('/backup')\ndef backup():\n    return [add(f) for f in DATA.rglob('*')]\n@app.post('')\ndef keep_all():\n    return [add(f) for f in DATA.rglob('*')]\n@app.get('/prompts')\ndef prompts():\n    return list(PROMPTS_DIR.rglob('*.txt'))\n"),
        ]),
        ("one try after another", vec![
            ("a.py", "import json\nfrom fastapi import FastAPI\napp = FastAPI()\ndef load():\n    return json.loads(open('a.json').read())\n@app.get('/x')\ndef x(retries):\n    for attempt in range(retries):\n        points = load()\n        if points:\n            return points\n"),
        ]),
    ];
    let wrong: Vec<String> = cases.iter().filter_map(|(name, files)| {
        let all = told(files);
        (!all.is_empty()).then(|| format!("{name}: {all:#?}"))
    }).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `TABLE[name](…)` for each name runs each function of the table once.
#[test]
fn a_table_of_functions_is_no_multiplication() {
    let source = "import subprocess\nfrom fastapi import FastAPI\napp = FastAPI()\ndef health(conn):\n    return subprocess.run(['systemctl', 'status'])\ndef other(conn):\n    return 1\nPARTS = {'health': health, 'other': other}\n@app.get('/all')\ndef page(conn, sections):\n    return [PARTS[s](conn) for s in sections]\n";
    let all = told(&[("app.py", source)]);
    // One process for each request is told, not one for each part.
    assert!(all.iter().all(|a| a.kind == "whole"), "{all:#?}");
}

/// A function standing in a list is not run by who reads or passes that
/// list: only going through it and calling each one runs it.
#[test]
fn a_function_in_a_list_is_run_only_where_it_is_called() {
    let base = r#"
from pathlib import Path
import json
def list_packs():
    root = Path("packs")
    out = []
    if root.is_dir():
        for child in sorted(root.iterdir()):
            n_files = sum(1 for p in child.rglob("*") if p.is_file())
            out.append({"name": child.name, "files": n_files})
    return json.dumps(out)
TOOLS = [list_packs]
def build_agent():
    BODY
from fastapi import FastAPI
app = FastAPI()
@app.get("/x")
def page():
    return build_agent()
"#;
    let passed = base.replace("BODY", "return list(TOOLS)");
    assert!(of(&told(&[("app.py", &passed)]), "whole").is_empty(), "{:?}", told(&[("app.py", &passed)]));
    let looped = base.replace("BODY", "return [t() for t in TOOLS]");
    let all = told(&[("app.py", &looped)]);
    assert!(of(&all, "whole").iter().any(|a| a.what.contains("rglob") && a.when.contains("`TOOLS`")), "{all:#?}");
    let picked = base.replace("TOOLS = [list_packs]", "TOOLS = {\"packs\": list_packs}").replace("BODY", "return TOOLS[\"packs\"]()");
    let all = told(&[("app.py", &picked)]);
    assert!(of(&all, "whole").iter().any(|a| a.what.contains("rglob")), "{all:#?}");
}

/// Work right before a way out of a loop runs once for that loop: it takes
/// no pace and no turn from it. Work in the body still does.
#[test]
fn work_before_a_way_out_in_a_loop_is_not_repeated_by_it() {
    let source = r#"
import subprocess
import time
from pathlib import Path
def _log_path() -> Path:
    return Path("service.log")
def _tail(path: Path, lines: int = 6) -> str:
    return "\n".join(path.read_text(encoding="utf-8", errors="replace").splitlines()[-lines:])
def alive() -> bool:
    return False
def start(timeout: float = 30.0) -> float:
    log = _log_path()
    t0 = time.monotonic()
    with open(log, "a", encoding="utf-8") as fh:
        proc = subprocess.Popen(["svc"], stdout=fh, stderr=subprocess.STDOUT)
    while time.monotonic() - t0 < timeout:
        if alive():
            return time.monotonic() - t0
        code = proc.poll()
        if code not in (None, 0) and not alive():
            raise RuntimeError(f"failed ({code}):\n{_tail(log)}")
        time.sleep(1.0)
    raise RuntimeError(f"timed out:\n{_tail(log)}")
class Gate:
    def __init__(self):
        self.phase = "idle"
    def acquire(self):
        while True:
            if self.phase != "idle":
                time.sleep(1.0)
                continue
            if alive():
                return
            self.phase = "launching"
            try:
                start()
            finally:
                self.phase = "idle"
"#;
    assert!(of(&told(&[("app.py", source)]), "whole").is_empty(), "{:?}", told(&[("app.py", source)]));
    let body = source.replace("raise RuntimeError(f\"failed ({code}):\\n{_tail(log)}\")", "_tail(log)");
    let all = told(&[("app.py", &body)]);
    assert!(of(&all, "whole").iter().any(|a| a.what.contains("_log_path()")), "{all:#?}");
}

/// An answer kept under one key is asked once, however often the way to it
/// repeats. Kept under each element, it is asked for each.
#[test]
fn an_answer_kept_under_one_key_is_not_asked_for_each_element() {
    let source = r#"
import subprocess
import time
_cache: dict = {}
def card_bytes() -> int:
    out = subprocess.run(
        ["nvidia-smi", "--query-gpu=memory.total", "--format=csv,noheader,nounits"],
        capture_output=True, text=True, timeout=6,
    ).stdout
    return int(out.strip()) if out.strip() else 0
def auto() -> dict:
    if "auto" in _cache:
        return _cache["auto"]
    answer = {"bytes": card_bytes()}
    _cache["auto"] = answer
    return answer
def check_item(path: str) -> dict:
    return auto()
def process_batch(checked: list[str]) -> list[dict]:
    out = []
    for path in checked:
        out.append(check_item(path))
    return out
def poll(checked: list[str]) -> None:
    while True:
        process_batch(checked)
        time.sleep(0.5)
"#;
    assert!(of(&told(&[("gpu.py", source)]), "per-element").is_empty(), "{:?}", told(&[("gpu.py", source)]));
    let keyed = source
        .replace("def auto() -> dict:\n    if \"auto\" in _cache:\n        return _cache[\"auto\"]\n    answer = {\"bytes\": card_bytes()}\n    _cache[\"auto\"] = answer", "def auto(path: str) -> dict:\n    if path in _cache:\n        return _cache[path]\n    answer = {\"bytes\": card_bytes()}\n    _cache[path] = answer")
        .replace("    return auto()\n", "    return auto(path)\n");
    assert_eq!(of(&told(&[("gpu.py", &keyed)]), "per-element").len(), 1, "{:?}", told(&[("gpu.py", &keyed)]));
}

/// A cache held in a module, filled under a lock and returned after the
/// test, is asked once, whoever calls through it in a loop. Let go by
/// age, it is asked again then, and only then is said.
#[test]
fn a_module_cache_filled_under_a_lock_is_asked_once() {
    let source = r#"
import json, os, threading, time
USERS_FILE = "users.json"
users_lock = threading.RLock()
_users_cache = None
def _load_users_from_file():
    if not os.path.exists(USERS_FILE):
        return {}
    with open(USERS_FILE, "r", encoding="utf-8") as f:
        return json.load(f)
def load_users():
    global _users_cache
    with users_lock:
        if _users_cache is None:
            _users_cache = _load_users_from_file()
        return _users_cache
def save_users(users):
    global _users_cache
    with users_lock:
        with open(USERS_FILE, "w", encoding="utf-8") as f:
            json.dump(users, f)
        _users_cache = users
def _notify(targets):
    for t in targets:
        users = load_users()
        _ = users.get(t)
def check_and_alert(sent):
    for item in sent:
        _notify(item)
def _loop(sent):
    while True:
        time.sleep(60)
        check_and_alert(sent)
"#;
    assert!(of(&told(&[("app.py", source)]), "whole").is_empty(), "{:?}", told(&[("app.py", source)]));
    // No cache: the file is read at each turn, as before.
    let plain = source.replace("    global _users_cache\n    with users_lock:\n        if _users_cache is None:\n            _users_cache = _load_users_from_file()\n        return _users_cache\n", "    return _load_users_from_file()\n");
    let all = told(&[("app.py", &plain)]);
    assert!(all.iter().any(|a| a.when.starts_with("every 60 s")), "{all:#?}");
    // Let go by age: asked again each time its age is over, not every 60 s.
    let aged = source
        .replace("_users_cache = None\n", "_users_cache = None\n_loaded_at = 0.0\n")
        .replace("    global _users_cache\n    with users_lock:\n        if _users_cache is None:\n            _users_cache = _load_users_from_file()\n        return _users_cache\n", "    global _users_cache, _loaded_at\n    with users_lock:\n        if time.monotonic() - _loaded_at > 300:\n            _users_cache = _load_users_from_file()\n            _loaded_at = time.monotonic()\n        return _users_cache\n");
    let all = told(&[("app.py", &aged)]);
    assert!(!all.iter().any(|a| a.when.contains("every 60 s")), "{all:#?}");
}

/// `let path = path + "/x"`: a name that is said by itself, in the languages where it is another one.
#[test]
fn a_name_said_by_itself_has_an_end() {
    let swift = "func a(_ room: Any, _ config: [String: Any]) async {\n    guard let room = room as? Room else { return }\n    let config = await config\n    let text = text + \"b\"\n    await driver.run(room: room)\n    base.execute(config)\n    base.execute(text)\n}\n";
    let rust = "fn a(text: String) {\n    let text = text + \"b\";\n    base.execute(text);\n}\n";
    let kotlin = "fun a(room: Any) {\n    val room = room as Room\n    base.execute(room)\n}\n";
    for (path, source) in [("a.swift", swift), ("a.rs", rust), ("a.kt", kotlin)] {
        assert!(told(&[(path, source)]).is_empty(), "{path}");
    }
}

/// Registering is not running: each tool lists the folder when somebody asks for it.
#[test]
fn what_a_handler_does_is_not_done_where_it_is_registered() {
    let source = "import fs, { readFileSync } from 'fs'\nfunction loadAll(dir) { return fs.readdirSync(dir, { recursive: true }).map((f) => JSON.parse(readFileSync(f, 'utf8'))) }\nfunction registerList(s, dir) { s.tool('list', async () => loadAll(dir)) }\nfunction registerGet(s, dir) { s.tool('get', async () => loadAll(dir)) }\nexport function registerAll(s, dir) { registerList(s, dir); registerGet(s, dir) }\napp.post('/mcp', (req, res) => registerAll(make(), ROOT))\n";
    assert!(of(&told(&[("src/a.ts", source)]), "again").is_empty());
    // Called at once, both do it for the same.
    let now = source.replace("s.tool('list', async () => loadAll(dir))", "return loadAll(dir)").replace("s.tool('get', async () => loadAll(dir))", "return loadAll(dir)");
    assert_eq!(of(&told(&[("src/a.ts", &now)]), "again").len(), 1);
}

const EACH: &str = "import json, os\nfrom flask import Flask\napp = Flask(__name__)\ndef names(root):\n    return [json.load(open(p)) for p in os.listdir(root)]\n@app.get('/x')\ndef page():\n    root = ROOT\n    for LOOP:\n        BODY\n";

#[test]
fn a_loop_that_tries_again_asks_again_on_purpose() {
    let with = |over: &str, body: &str| of(&told(&[("app/a.py", &EACH.replace("LOOP", over).replace("BODY", body))]), "again").len();
    assert_eq!(with("verdict in load_verdicts()", "show(verdict, names(root))"), 1);
    assert_eq!(with("wait in retries", "show(wait, names(root))"), 0);
    assert_eq!(with("verdict in load_verdicts()", "show(verdict, names(root)); time.sleep(1)"), 0);
}

#[test]
fn what_a_memo_holds_is_made_once() {
    let source = EACH.replace("LOOP", "verdict in load_verdicts()").replace("BODY", "show(verdict, _memo('names', lambda: names(root)))");
    assert!(of(&told(&[("app/a.py", &source)]), "again").is_empty());
}

/// `client.listTools()` belongs to a library, even when a class here has a method of that name.
#[test]
fn a_method_of_a_library_is_not_ours() {
    let source = "class Kit { listTools(dir) { return readdirSync(dir).map((f) => JSON.parse(readFileSync(f, 'utf8'))) } }\napp.get('/x', (req, res) => { for (const p of loadProfiles()) { res.write(p, OBJECT.listTools(ROOT)) } })\n";
    let with = |object: &str| of(&told(&[("src/a.ts", &source.replace("OBJECT", object))]), "again").len();
    assert_eq!((with("kit"), with("client")), (1, 0));
}

/// Built once before the outer loop, the set would stay empty.
#[test]
fn a_list_that_grows_keeps_a_set_beside() {
    let source = "def story(group):\n    links = []\n    for finding in group:\n        links += [u for u in urls_of(finding) if u not in links]\n    return links\n";
    let tree = sci_langs::read("a.py", source).expect("a language");
    for f in sci_slow::explained(&tree, source, None, true).0 {
        assert!(!format!("{f:?}").contains("set built once"), "{f:?}");
    }
}

#[test]
fn the_list_says_where_when_and_what() {
    let source = "import { readFileSync } from 'fs'\nfunction load(path) { return JSON.parse(readFileSync(path, 'utf8')) }\nexport function show(names) {\n  for (const n of names) {\n    draw(load(n), load(n))\n  }\n}\nsetInterval(() => show(list()), 2000)\nfunction register(s) {\n  s.tool('get', async () => {\n    return load(PATH)\n  })\n}\n";
    let web = Web::new(vec![facts::read(&sci_langs::read("a.ts", source).expect("a language"), source, "a.ts")]);
    let all = sci_slow::whole::list::list(&web, &Default::default(), &|_| true);
    let said: Vec<String> = all.iter().map(|e| format!("{}-{} {} | {} | {}", e.lines.0, e.lines.1, e.name, e.start, e.why.join("; "))).collect();
    assert_eq!(said, [
        "3-7 show | timer 2 s setInterval | each names: runs load ×2",
        "2-2 load | timer 2 s setInterval > show | parses JSON.parse; 2 callers; reads a file readFileSync",
        "8-8  | timer 2 s setInterval | runs show",
        "10-12  | message tool `get` > registered in register | runs load",
    ]);
}

#[test]
fn the_list_says_how_many_rows_a_base_holds() {
    let web = Web::new(vec![facts::read(&sci_langs::read("app.py", PY).expect("a language"), PY, "app.py")]);
    let all = sci_slow::whole::list::list(&web, &[("events".to_owned(), 1_200_000)].into(), &|_| true);
    assert!(all.iter().any(|e| e.name == "page" && e.why.iter().any(|w| w.contains("(events: 1200000 rows)"))), "{all:#?}");
}

/// A `Walk` of the project goes through its objects: its body, not its name, says so.
#[test]
fn a_project_walk_is_no_folder_walk() {
    let listed = |path: &str, source: &str| {
        let web = Web::new(vec![facts::read(&sci_langs::read(path, source).expect("a language"), source, path)]);
        sci_slow::whole::list::list(&web, &Default::default(), &|_| true)
    };
    let folders = |all: &[sci_slow::whole::list::Entry]| all.iter().any(|e| e.why.iter().any(|w| w.contains("lists a folder")));
    let cs = "public class ContainerInline { public System.Collections.Generic.List<ContainerInline> Children = new(); }\npublic class Map {\n    public void Fill(System.Collections.Generic.List<ContainerInline> rows) { foreach (var c in rows) Walk(c); }\n    private void Walk(ContainerInline container) { foreach (var inline in container.Children) { if (inline is ContainerInline cc) Walk(cc); } }\n}\n";
    assert!(!folders(&listed("Map.cs", cs)), "{:?}", listed("Map.cs", cs));
    let cs_files = cs.replace("foreach (var inline in container.Children) { if (inline is ContainerInline cc) Walk(cc); }", "foreach (var f in System.IO.Directory.GetFiles(dir)) { Sink(f); }").replace("Walk(ContainerInline container)", "Walk(string dir)");
    assert!(folders(&listed("Map.cs", &cs_files)), "{:?}", listed("Map.cs", &cs_files));
    let kt = "class Node(val name: String, val children: List<Node> = emptyList())\nclass Walk(private val out: MutableList<String>) {\n    fun run(node: Node) { out.add(node.name); for (child in node.children) run(child) }\n}\nclass Resolver {\n    fun childrenOf(root: Node): List<String> { val found = mutableListOf<String>(); Walk(found).run(root); return found }\n}\n";
    assert!(!folders(&listed("A.kt", kt)), "{:?}", listed("A.kt", kt));
    let kt_files = kt.replace("out.add(node.name); for (child in node.children) run(child)", "for (f in File(\".\").walkTopDown()) out.add(f.name)");
    assert!(folders(&listed("A.kt", &kt_files)), "{:?}", listed("A.kt", &kt_files));
}

/// One frame ask runs once; a scroll ask at most once a frame; itself again, each frame.
#[test]
fn a_single_frame_ask_is_no_frame_loop() {
    let source = r#"
function show(el) { return el.getBoundingClientRect().top }
function measure(el) { return el.getBoundingClientRect().top }
function tick(el) {
  el.getBoundingClientRect()
  window.requestAnimationFrame(tick)
}
function arrive(el) {
  window.requestAnimationFrame(() => show(el))
}
function onScroll(el) {
  window.requestAnimationFrame(measure)
}
el.addEventListener('click', arrive)
scroller.addEventListener('scroll', onScroll)
"#;
    let all = told(&[("a.ts", source)]);
    let layouts = of(&all, "layout");
    assert!(layouts.iter().any(|a| a.places[0].function == "tick" && a.when.contains("at each frame, 60 times a second")), "{all:#?}");
    assert!(layouts.iter().any(|a| a.places[0].function == "measure" && a.when.contains("at most once a frame, while `scroll` goes on")), "{all:#?}");
    assert!(!layouts.iter().any(|a| a.places[0].function == "show"), "{all:#?}");
}

/// A function kept as a handler in a loop is not run by that loop: its own
/// event runs it. Called there, it is still told.
#[test]
fn a_handler_kept_in_a_loop_is_not_run_by_it() {
    let base = r#"
function show() { return document.getElementById("s").scrollHeight }
function draw() {
  for (const s of found) {
    const b = document.createElement("button");
    BODY
  }
}
document.getElementById("q").addEventListener("input", draw);
"#;
    let layouts = |body: &str| of(&told(&[("a.js", &base.replace("BODY", body))]), "layout").into_iter().cloned().collect::<Vec<_>>();
    for kept in ["b.onclick = show;", "b.other = show;"] {
        let said = layouts(kept);
        assert!(said.is_empty(), "{kept}: {said:#?}");
    }
    let wrapped = r#"
const run = (fn) => (e) => fn(e);
function show() { return document.getElementById("s").scrollHeight }
function draw() {
  for (const s of found) {
    const b = document.createElement("button");
    b.onclick = run(() => show());
  }
}
document.getElementById("q").addEventListener("input", draw);
"#;
    let all = told(&[("a.js", wrapped)]);
    assert!(of(&all, "layout").is_empty(), "{all:#?}");
    // Its own event is the trigger: `oninput`, without the loop.
    let typed = base.replace("BODY", "b.oninput = show;");
    let web = Web::new(vec![facts::read(&sci_langs::read("a.js", &typed).expect("a language"), &typed, "a.js")]);
    let Some(show) = (0..web.beats.len()).position(|f| web.fun(f).name == "show") else { panic!("no show") };
    let b = web.beats[show].as_ref().expect("a beat for show");
    assert!(matches!(b.when, sci_slow::whole::starts::When::Input) && b.said == "input" && b.loops.is_empty(), "{b:?}");
    // Called in the loop, it is told with the loop.
    let called = layouts("show();");
    assert!(called.iter().any(|a| a.when.contains("at each `input`") && a.when.contains("for each of `found`")), "{called:#?}");
}

/// Where a thing stands moves again on scroll; how big it is, on resize.
#[test]
fn a_position_is_measured_again_on_scroll_a_size_on_resize_only() {
    let pos = r#"
function geometry(body) {
  const page = body.querySelector(".md-preview");
  const els = [...page.querySelectorAll("[data-line]")].map((el) => ({ box: el.getBoundingClientRect() }));
  return { lineAt: (y) => els.find((e) => y >= e.box.top && y <= e.box.bottom) };
}
function move(e) {
  const geo = geometry(body);
  return geo.lineAt(e.clientY);
}
$("body").addEventListener("mousemove", move);
"#;
    let all = told(&[("a.js", pos)]);
    let [a] = of(&all, "layout")[..] else { panic!("{all:#?}") };
    assert!(a.fix.contains("`resize`") && a.fix.contains("`scroll`"), "{}", a.fix);
    let size = r#"
function widths() { return [...document.querySelectorAll(".x")].map((el) => el.clientWidth); }
function move() { return widths(); }
el.addEventListener("mousemove", move);
"#;
    let all = told(&[("a.js", size)]);
    let [a] = of(&all, "layout")[..] else { panic!("{all:#?}") };
    assert!(a.fix.contains("`resize`") && !a.fix.contains("scroll"), "{}", a.fix);
}

/// One size read on a hot event, with nothing changed before it in the turn, costs nothing.
#[test]
fn a_single_size_read_on_scroll_is_told_only_once_the_page_changed() {
    let read = |before: &str| format!("function onScroll(e) {{\n{before}  return document.getElementById('box').clientWidth;\n}}\nscroller.addEventListener('scroll', onScroll);\n");
    assert!(of(&told(&[("a.js", &read(""))]), "layout").is_empty());
    let written = read("  document.getElementById('box').style.width = e.scrollY + 'px';\n");
    assert_eq!(of(&told(&[("a.js", &written)]), "layout").len(), 1);
    let helped = "function stretch(box) {\n  box.style.width = '9px';\n}\nfunction onScroll(e) {\n  stretch(document.getElementById('box'));\n  return document.getElementById('box').clientWidth;\n}\nscroller.addEventListener('scroll', onScroll);\n";
    assert_eq!(of(&told(&[("a.js", helped)]), "layout").len(), 1);
}

/// A position is a read like another, and once at each `resize` is the remedy itself.
#[test]
fn a_single_position_read_is_told_only_once_the_page_changed_and_never_for_a_resize() {
    let read = |event: &str, before: &str| format!("function at(e) {{\n{before}  return box.getBoundingClientRect().top;\n}}\nwindow.addEventListener('{event}', at);\n");
    let written = "  box.style.width = '9px';\n";
    for (event, before, count) in [("pointermove", "", 0), ("pointermove", written, 1), ("resize", "", 0), ("resize", written, 0)] {
        assert_eq!(of(&told(&[("a.js", &read(event, before))]), "layout").len(), count, "{event} {before}");
    }
}

/// A loop left at the first match is not gone through whole.
#[test]
fn a_loop_left_at_the_first_match_is_not_for_each_of_all() {
    let base = r#"
function onTabBarDragOver(e) {
  const strip = e.currentTarget;
  const tabsEls = Array.from(strip.querySelectorAll(".tab"));
  let idx = tabsEls.length;
  for (let i = 0; i < tabsEls.length; i++) {
    const r = tabsEls[i].getBoundingClientRect();
    if (e.clientX < r.left + r.width / 2) { idx = i; LEFT }
  }
  strip.dataset.idx = idx;
}
document.getElementById("tabbar").addEventListener("dragover", onTabBarDragOver);
"#;
    let layouts = |left: &str| of(&told(&[("a.js", &base.replace("LEFT", left))]), "layout").into_iter().cloned().collect::<Vec<_>>();
    for left in ["break;", "return;"] {
        let said = layouts(left);
        assert!(said.iter().any(|a| a.when.contains("for each of `tabsEls` until one stops it") && !a.when.contains("tabsEls.length")), "{left}: {said:#?}");
    }
    let full = layouts("");
    assert!(full.iter().any(|a| a.when.contains("for each of `tabsEls.length`")), "{full:#?}");
    // The length held in a name first: still a search by place.
    let held_name = base.replace("let idx = tabsEls.length;", "let idx = tabsEls.length;\n  const n = tabsEls.length;").replace("i < tabsEls.length", "i < n");
    let held = told(&[("a.js", &held_name.replace("LEFT", "return;"))]);
    let held = of(&held, "layout");
    assert!(held.iter().any(|a| a.when.contains("until one stops it")), "{held:#?}");
}

/// One size read twice in a frame is one place; a frame loop that stops
/// by itself is not told without end, and is left out when a
/// `ResizeObserver` already runs the read.
#[test]
fn a_frame_loop_that_stops_itself_is_told_once_while_it_moves() {
    let map = r#"
import { useEffect, useRef } from "react";
export function Canvas({ tick }: { tick(): boolean }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const touched = useRef(false);
  useEffect(() => {
    const canvas = ref.current!;
    let frame = 0;
    const fit = (): void => {
      const [w, h] = [canvas.clientWidth, canvas.clientHeight];
      if (!w) return;
      canvas.dataset.size = `${w}x${h}`;
    };
    const draw = (): void => {
      const [w, h] = [canvas.clientWidth, canvas.clientHeight];
      if (!touched.current) fit();
      canvas.dataset.draw = `${w}x${h}`;
    };
    const step = (): void => {
      let moving = true;
      for (let i = 0; i < 3 && moving; i++) moving = tick();
      draw();
      if (moving) frame = requestAnimationFrame(step);
    };
    step();
    const size = new ResizeObserver(draw);
    size.observe(canvas);
    return () => { cancelAnimationFrame(frame); size.disconnect(); };
  }, [tick]);
  return <canvas ref={ref} onPointerDown={() => { touched.current = true; }} />;
}
"#;
    let all = told(&[("Map.tsx", map)]);
    assert!(of(&all, "layout").is_empty(), "{all:#?}");
    let plain = map.replace("    const size = new ResizeObserver(draw);\n    size.observe(canvas);\n", "");
    let all = told(&[("Map.tsx", &plain)]);
    let layouts = of(&all, "layout");
    assert_eq!(layouts.len(), 1, "{all:#?}");
    assert!(layouts[0].when.contains("while `moving` holds") && !layouts[0].when.contains("60 times a second"), "{}", layouts[0].when);
    let endless = plain.replace("if (moving) frame = requestAnimationFrame(step);", "frame = requestAnimationFrame(step);");
    let all = told(&[("Map.tsx", &endless)]);
    assert!(of(&all, "layout").iter().any(|a| a.when.contains("60 times a second")), "{all:#?}");
}

/// A frame ask after a guard that leaves runs while the guard does not
/// hold, said the other way round when the guard is simple.
#[test]
fn a_frame_ask_after_a_leaving_guard_runs_while_it_does_not_hold() {
    let popup = "function draw(canvas: any): void {\n  const style = getComputedStyle(canvas);\n  canvas.dataset.color = style.color;\n}\nexport function start(canvas: any): void {\n  const frame = () => {\n    if (document.hidden) return;\n    requestAnimationFrame(frame);\n    draw(canvas);\n  };\n  requestAnimationFrame(frame);\n}\n";
    let all = told(&[("popup.ts", popup)]);
    let layouts = of(&all, "layout");
    assert_eq!(layouts.len(), 1, "{all:#?}");
    assert!(layouts[0].when.contains("while `document.hidden` does not hold"), "{}", layouts[0].when);
    // The guard written the other way: `while it holds`, as written.
    let shown = popup.replace("if (document.hidden) return;", "if (!document.hidden) return;");
    let all = told(&[("popup.ts", &shown)]);
    let layouts = of(&all, "layout");
    assert_eq!(layouts.len(), 1, "{all:#?}");
    assert!(layouts[0].when.contains("while `document.hidden` holds") && !layouts[0].when.contains("does not hold"), "{}", layouts[0].when);
    // A test turned round: `!==` becomes `===`.
    let mode = popup.replace("document.hidden", "mode").replace("if (mode) return;", "if (mode !== 'paused') return;");
    let all = told(&[("popup.ts", &mode)]);
    let layouts = of(&all, "layout");
    assert_eq!(layouts.len(), 1, "{all:#?}");
    assert!(layouts[0].when.contains("while `mode === 'paused'` holds"), "{}", layouts[0].when);
}

/// A frame ask behind a branch is not the lasting event around it; the
/// read in the handler itself, on resize and scroll, is the hot one.
#[test]
fn a_frame_ask_behind_a_branch_is_no_lasting_event() {
    let tour = r#"
import { useEffect, useState } from "react";
function readAnchorRect(anchor: string): DOMRect | null {
  const el = document.querySelector(anchor);
  if (!el) return null;
  const r = el.getBoundingClientRect();
  if (r.width === 0 || r.height === 0) return null;
  return r;
}
export function Tour({ anchor }: { anchor: string }) {
  const [rect, setRect] = useState<DOMRect | null>(null);
  useEffect(() => {
    const measure = (): void => {
      const el = document.querySelector(anchor);
      if (!el) { setRect(null); return; }
      const r = el.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) {
        const toggle = el.closest(".section")?.querySelector("button");
        if (toggle) { (toggle as HTMLButtonElement).click(); requestAnimationFrame(() => setRect(readAnchorRect(anchor))); return; }
        setRect(null); return;
      }
      setRect(r);
    };
    measure();
    window.addEventListener("resize", measure);
    window.addEventListener("scroll", measure, true);
    const ro = new ResizeObserver(measure);
    const el = document.querySelector(anchor);
    if (el) ro.observe(el);
    return () => { window.removeEventListener("resize", measure); window.removeEventListener("scroll", measure, true); ro.disconnect(); };
  }, [anchor]);
  return <div data-rect={rect ? "1" : "0"} />;
}
"#;
    let all = told(&[("Tour.tsx", tour)]);
    // Measured again on `resize` and on `scroll`, with nothing changed before: that is the remedy.
    assert!(of(&all, "layout").is_empty(), "{all:#?}");
    // The ask itself, unguarded in its handler, still counts: above.
    let direct = r#"
function measure(el: any) { return el.getBoundingClientRect().width }
function onScroll(el: any) { window.requestAnimationFrame(() => measure(el)); }
scroller.addEventListener("scroll", onScroll);
"#;
    let all = told(&[("a.ts", direct)]);
    assert!(of(&all, "layout").iter().any(|a| a.places[0].function == "measure" && a.when.contains("at most once a frame, while `scroll` goes on")), "{all:#?}");
}

/// A `break` in a switch leaves the switch, not the handler: the ask after it still runs on scroll.
#[test]
fn a_break_in_a_switch_is_no_leaving_branch_on_scroll() {
    let source = r#"
function measure(el: any) { return el.getBoundingClientRect().width }
function onScroll(el: any) {
  if (ready(el)) { switch (el.tag) { case 1: break; } }
  window.requestAnimationFrame(() => measure(el));
}
scroller.addEventListener("scroll", onScroll);
"#;
    let all = told(&[("a.ts", source)]);
    assert!(of(&all, "layout").iter().any(|a| a.places[0].function == "measure" && a.when.contains("at most once a frame, while `scroll` goes on")), "{all:#?}");
}

/// On some turns only, or with what the loop fills: no repeat with the same arguments.
#[test]
fn a_call_on_some_turns_only_is_no_repeat() {
    let body = |call: &str| format!("export function currenciesIn(out) {{\n  let total = 0\n  for (const rows of Object.values(out)) {{\n    for (const row of rows) total += JSON.parse(row.text).length\n  }}\n  return total\n}}\nconst TABLES = [{{ name: 'a' }}, {{ name: 'fx_rates' }}]\nexport function fetchAllTables(userId) {{\n  const out = {{}}\n  for (const {{ name }} of TABLES) {{\n    {call}\n  }}\n  return out\n}}\nbutton.addEventListener('click', () => fetchAllTables('u1'))\n");
    let again = |call: &str| of(&told(&[("a.ts", &body(call))]), "again").len();
    assert_eq!(again("const currencies = name === 'fx_rates' ? currenciesIn(out) : []\n    out[name] = currencies"), 0);
    assert_eq!(again("if (name === 'fx_rates') currenciesIn(out)"), 0);
    assert_eq!(again("name === 'fx_rates' && currenciesIn(out)"), 0);
    assert_eq!(again("if (name !== 'fx_rates') continue\n    currenciesIn(out)"), 0);
    assert_eq!(again("switch (name) { case 'fx_rates': currenciesIn(out) }"), 0);
    assert_eq!(again("currenciesIn(out)\n    out[name] = 1"), 0);
    assert_eq!(again("currenciesIn(TABLES)"), 1);
    // A test that lets most turns through is no excuse.
    assert_eq!(again("if (name.length) currenciesIn(TABLES)"), 1);
    assert_eq!(again("if (!name) continue\n    currenciesIn(TABLES)"), 1);
    assert_eq!(again("if (name === 'skipped') continue\n    currenciesIn(TABLES)"), 1);
}

/// An argument that changes at each turn, through plain functions that take
/// `self` first, and a call behind a test of one value of the loop's variable:
/// neither is the same work at each turn.
#[test]
fn a_changing_argument_and_a_guarded_call_are_no_repeat() {
    let head = "import yaml\nfrom fastapi import FastAPI\napp = FastAPI()\ndef expensive(path):\n    return yaml.safe_load(open(path).read())\n";
    let again = |source: &str| of(&told(&[("a.py", source)]), "again").iter().any(|a| a.what.contains("expensive"));
    let plain = |body: &str| format!("{head}def encoded(self, text):\n    return expensive(text)\ndef check(self, text):\n    return encoded(self, text)\ndef matches(self, text):\n    return check(self, text)\ndef hides(self, text, windows):\n    return {body}\n@app.get(\"/x\")\ndef page():\n    return hides(None, \"hello\", [(0, 2), (1, 3)])\n");
    assert!(!again(&plain("any(matches(self, part) for part in (text[a:b] for a, b in windows))")), "{:?}", told(&[("a.py", &plain("any(matches(self, part) for part in (text[a:b] for a, b in windows))"))]));
    assert!(again(&plain("[matches(self, \"fixed\") for a, b in windows]")));
    let guarded = |body: &str| format!("{head}def off_command():\n    return expensive(\"x\")\ndef line_of(status):\n{body}\ndef root(statuses):\n    return [line_of(s) for s in statuses]\nclass S:\n    id = \"a\"\n@app.get(\"/x\")\ndef page():\n    return root([S(), S()])\n");
    assert!(!again(&guarded("    if status.id == \"semgrep\":\n        return off_command()\n    return \"\"")));
    assert!(again(&guarded("    return off_command()")));
}

/// After the first call the loop is left, and two paths that exclude one
/// another: each runs the work at most once.
#[test]
fn a_call_that_leaves_and_two_paths_that_exclude_are_no_repeat() {
    let head = "import yaml\nfrom fastapi import FastAPI\napp = FastAPI()\ndef expensive(path):\n    return yaml.safe_load(open(path).read())\n";
    let again = |source: &str| !of(&told(&[("a.py", source)]), "again").is_empty();
    let store = |after: &str| format!("{head}def read_all(path):\n    return expensive(path)\ndef writing(path):\n    yield read_all(path)\ndef name_session(path, key, session):\n    with writing(path) as found:\n        pass\ndef rename(path, key, session):\n    name_session(path, key, session)\ndef find(path, key, session=None):\n    for name in (key, session):\n        for found in (name, session):\n            if found:\n                if session:\n                    rename(path, found, session)\n{after}    return None\n@app.get(\"/x\")\ndef page():\n    return find(\"fixes\", \"a\", \"b\")\n");
    assert!(!again(&store("                return found\n")));
    assert!(again(&store("                print(found)\n")));
    let decide = |after: &str| format!("{head}def fault_sentences(x):\n    return expensive(x)\ndef format_block(x):\n    return fault_sentences(x)\ndef only_checked(x):\n    if x == \"bad\":\n        return format_block(x)\n    return x\ndef dangerous(x):\n    return format_block(x)\ndef decide(x):\n    if x == \"bad\":\n        refused = only_checked(x)\n{after}    return dangerous(x)\n@app.get(\"/x\")\ndef page():\n    return decide(\"bad\")\n");
    assert!(!again(&decide("        if isinstance(refused, str):\n            return refused\n")));
    assert!(again(&decide("        print(refused)\n")));
}

/// A closure that reads what changes at each turn is not called with the same arguments.
/// What it captures is an argument.
#[test]
fn a_closure_that_captures_what_changes_is_not_the_same_call() {
    let captured = r#"
type Record = { url: string; id: string };
async function fetchDropped(record: Record, ids: string[]) {
  const doFetch = async () => {
    const base = record.url.replace(/\/$/, '');
    return fetch(`${base}/x`);
  };
  let res: Response;
  try { res = await doFetch(); } catch { res = await doFetch(); }
  return res;
}
export async function reconcile(poolPass: Array<{record: Record; dropped: string[]}>) {
  for (const { record, dropped } of poolPass) {
    await fetchDropped(record, dropped);
  }
}
export async function tick() { await reconcile([{record:{url:"http://a",id:"1"},dropped:["j1"]}]); }
setInterval(() => { void tick(); }, 10000);
"#;
    let all = told(&[("main.ts", captured)]);
    assert!(of(&all, "again").is_empty(), "{all:#?}");
    // It captures only what never changes: still told.
    let fixed = captured.replace("const base = record.url.replace(/\\/$/, '');\n    return fetch(`${base}/x`);", "return fetch('http://a/x');");
    let all = told(&[("main.ts", &fixed)]);
    assert!(of(&all, "again").iter().any(|a| a.what.contains("doFetch")), "{all:#?}");
}

/// A state set for each turn is not an argument either.
#[test]
fn work_that_reads_a_state_set_for_each_turn_is_not_the_same_call() {
    let stored = r#"
import { AsyncLocalStorage } from 'async_hooks';
const als = new AsyncLocalStorage<string>();
async function doFetch(): Promise<Response> { return fetch(als.getStore()!); }
async function fetchDropped(ids: string[]) {
  let res: Response;
  try { res = await doFetch(); } catch { res = await doFetch(); }
  return res;
}
export async function reconcile(items: string[]) {
  for (const item of items) {
    await als.run(item, () => fetchDropped([item]));
  }
}
export async function tick() { await reconcile(["a"]); }
setInterval(() => { void tick(); }, 10000);
"#;
    let all = told(&[("main.ts", stored)]);
    assert!(of(&all, "again").is_empty(), "{all:#?}");
    let context = r#"
import contextvars, requests
from fastapi import FastAPI
app = FastAPI()
current = contextvars.ContextVar("current")
def expensive():
    return requests.get(current.get())
def handle(item):
    expensive()
    expensive()
@app.get("/x")
def work(items):
    for item in items:
        current.set(item)
        handle(item)
"#;
    let all = told(&[("main.py", context)]);
    assert!(of(&all, "again").is_empty(), "{all:#?}");
    let local = r#"
import threading, requests
from fastapi import FastAPI
app = FastAPI()
local = threading.local()
def expensive():
    return requests.get(local.url)
def handle(item):
    expensive()
    expensive()
@app.get("/x")
def work(items):
    for item in items:
        local.url = item
        handle(item)
"#;
    let all = told(&[("main.py", local)]);
    assert!(of(&all, "again").is_empty(), "{all:#?}");
}

fn listed(files: &[(&str, &str)]) -> Vec<sci_slow::whole::list::Entry> {
    let read: Vec<facts::File> = files.iter().map(|(path, source)| facts::read(&sci_langs::read(path, source).expect("a language"), source, path)).collect();
    sci_slow::whole::list::list(&Web::new(read), &Default::default(), &|_| true)
}

fn why(all: &[sci_slow::whole::list::Entry], name: &str, said: &str) -> bool {
    all.iter().any(|e| e.name == name && e.why.iter().any(|w| w.contains(said)))
}

/// A key held down, a field set once by the function called, and a loop
/// over a number: none of them is work done tens of times a second,
/// for each of the number. Without the two guards the work is told.
#[test]
fn a_key_held_and_a_field_set_once_are_no_repeat() {
    let board = r####"
var el = { slot: document.getElementById('slot'), bodies: [], grow: 0 };
function room() { return el.slot.clientHeight; }
function tall() { var m = 0; el.bodies.forEach(function (b) { if (b.offsetHeight > m) m = b.offsetHeight; }); return m; }
function fit() {
  var k = 1.5;
  for (k = 1.5; k > 0.9; k -= 0.02) { if (tall() <= room()) break; }
  el.grow = k;
}
function tick() { if (!el.grow) fit(); }
function fill() { tick(); }
function show(k) { fill(); }
function letters(e) {
  if (e.repeat || e.ctrlKey) return;
  show(e.key);
}
document.addEventListener('keydown', letters);
"####;
    let layouts = |source: &str| told(&[("board.js", source)]).into_iter().filter(|a| a.kind == "layout").collect::<Vec<_>>();
    assert!(layouts(board).is_empty(), "{:?}", layouts(board));
    // Held keys alone do not save it: the field is set once, by fit.
    let held = board.replace("  if (e.repeat || e.ctrlKey) return;\n", "");
    assert!(layouts(&held).is_empty(), "{:?}", layouts(&held));
    // Put back to nothing elsewhere, or set only sometimes: it may run again.
    let reset = held.replace("function tick()", "function reset() { el.grow = 0; }\nfunction tick()");
    assert_eq!(layouts(&reset).len(), 2, "{:?}", layouts(&reset));
    let sometimes = held.replace("  el.grow = k;", "  if (k > 1) el.grow = k;");
    assert_eq!(layouts(&sometimes).len(), 2, "{:?}", layouts(&sometimes));
    // Neither guard: told at each key, and the loop is not its start value.
    let plain = held.replace("function tick() { if (!el.grow) fit(); }", "function tick() { fit(); }");
    let all = layouts(&plain);
    assert_eq!(all.len(), 2, "{all:#?}");
    assert!(all.iter().all(|a| a.when.contains("tens of times a second") && a.when.contains("at each turn of a loop") && !a.when.contains("1.5")), "{all:#?}");
    // A named loop is still said by what it goes through.
    let named = plain.replace("for (k = 1.5; k > 0.9; k -= 0.02)", "for (const step of steps)");
    let all = layouts(&named);
    assert!(all.iter().any(|a| a.when.contains("for each of `steps`")), "{all:#?}");
}

/// A fetch of the project is judged by what it does, not by its name.
/// Only the fetch of the browser or of Node, not declared here, is one.
#[test]
fn a_fetch_of_the_project_is_no_network_fetch() {
    let ruby = r####"
# frozen_string_literal: true
module KeySource
  module_function
  def fetch(env_var:, credentials_key:)
    ENV.fetch(env_var, nil) || credentials_value(credentials_key)
  end
  def fetch!(env_var:, credentials_key:, label:)
    fetch(env_var: env_var, credentials_key: credentials_key) ||
      raise("missing #{label}")
  end
  def credentials_value(credentials_key)
    return nil unless defined?(Rails) && Rails.application
    Rails.application.credentials[credentials_key]
  end
  def fetch_keypair!(env_var:, credentials_key:)
    decode(fetch!(env_var: env_var, credentials_key: credentials_key, label: "k"))
  end
end
"####;
    let no_network = |files: &[(&str, &str)]| !listed(files).iter().any(|e| e.why.iter().any(|w| w.contains("network fetch")));
    assert!(no_network(&[("lib/key_source.rb", ruby)]), "{:?}", listed(&[("lib/key_source.rb", ruby)]));
    let local = "export function fetch(url) { return url.length }\nexport async function go() { const x = await fetch('u'); return x }\n";
    assert!(no_network(&[("a.js", local)]), "{:?}", listed(&[("a.js", local)]));
    let imported = "import { fetch } from './mine.js'\nexport async function go() { const x = await fetch('u'); return x }\n";
    let mine = "export function fetch(url) { return url.length }\n";
    assert!(no_network(&[("a.js", imported), ("mine.js", mine)]), "{:?}", listed(&[("a.js", imported), ("mine.js", mine)]));
    let py = "def fetch(k):\n    return 1\ndef go():\n    return fetch('x')\n";
    assert!(no_network(&[("a.py", py)]), "{:?}", listed(&[("a.py", py)]));
    // The browser's own fetch, by its bare name, is still told.
    let global = "export async function go() { const x = await fetch('u'); return x }\n";
    assert!(why(&listed(&[("a.js", global)]), "go", "network fetch"), "{:?}", listed(&[("a.js", global)]));
}

/// Waits that need each other are one wait after another only in name:
/// what is counted is the longest set of which none reads another's
/// answer, through locals or behind an early way out on it.
#[test]
fn waits_one_after_another_counts_only_independent_waits() {
    let said = |source: &str| listed(&[("src/a.ts", source)]);
    let independent = "export async function f() {\n  const a = await foo();\n  const b = await bar();\n  const c = await baz();\n  return a + b + c;\n}\ndeclare function foo(): Promise<number>; declare function bar(): Promise<number>; declare function baz(): Promise<number>;\n";
    assert!(why(&said(independent), "f", "waits one after another: 3"), "{:?}", said(independent));
    // Each of these needs the registration, none needs another of them.
    let branch = "export async function f() {\n  const reg = await ready();\n  const x = await foo(reg);\n  const y = await bar(reg);\n  const z = await baz(reg);\n  return x + y + z;\n}\ndeclare function ready(): Promise<string>; declare function foo(r: string): Promise<number>; declare function bar(r: string): Promise<number>; declare function baz(r: string): Promise<number>;\n";
    assert!(why(&said(branch), "f", "waits one after another: 3"), "{:?}", said(branch));
    // Through a local that holds a part of an answer.
    let through = "export async function f() {\n  const reg = await ready();\n  const sub = await reg.getSub();\n  const ep = sub.endpoint;\n  const row = await db.eq(ep);\n  const other = await free();\n  return row + other;\n}\ndeclare function ready(): Promise<{ getSub(): Promise<{ endpoint: string }> }>; declare const db: { eq(e: string): Promise<number> }; declare function free(): Promise<number>;\n";
    assert!(why(&said(through), "f", "waits one after another: 2"), "{:?}", said(through));
    assert!(!why(&said(through), "f", "waits one after another: 4"), "{:?}", said(through));
    // A chain, behind early ways out on its own answers: nothing is counted.
    let chain = "declare const db: { from(t: string): { select(c: string): PromiseLike<{ data: Array<{ id: string }> | null }> } };\ndeclare const auth: { getUser(): Promise<{ data: { user: { id: string } | null } }> };\nexport async function PushSubscribeButton() {\n  const reg = await getRegistration();\n  const existing = await reg?.pushManager.getSubscription();\n  if (!reg || !existing) return;\n  const { data } = await auth.getUser();\n  if (!data.user) return;\n  const row = await db.from(\"push_subscriptions\").select(\"id\");\n  return row.data;\n}\ndeclare function getRegistration(): Promise<{ pushManager: { getSubscription(): Promise<object | null> } } | undefined>;\n";
    assert!(!why(&said(chain), "PushSubscribeButton", "waits one after another"), "{:?}", said(chain));
    // The second `Promise.all` works on the answers of the first, taken out
    // of a pattern and used in its array: nothing is left waiting in turn.
    let joined = "export async function fetchTwo(a: string, b: string) {\n  const [r1, r2] = await Promise.all([fetch(a), fetch(b)]);\n  const [j1, j2] = await Promise.all([r1.json(), r2.json()]);\n  return [j1, j2];\n}\n";
    assert!(!why(&said(joined), "fetchTwo", "waits one after another"), "{:?}", said(joined));
    assert!(why(&said(joined), "fetchTwo", "network fetch"), "{:?}", said(joined));
    // The same two batches, neither on the other: one after another, twice.
    let apart_batches = "export async function fetchTwo(a: string, b: string, c: string, d: string) {\n  await Promise.all([fetch(a), fetch(b)]);\n  await Promise.all([fetch(c), fetch(d)]);\n}\n";
    assert!(why(&said(apart_batches), "fetchTwo", "waits one after another: 2"), "{:?}", said(apart_batches));
}

/// Waits in branches that leave, or in other arms, never happen together:
/// one on each path is no wait after another, and no ask twice.
#[test]
fn waits_in_branches_that_leave_are_one_on_a_path() {
    let said = |source: &str| listed(&[("src/a.ts", source)]);
    let db = "declare const db: { prepare(q: string): { bind(...v: unknown[]): { run(): Promise<unknown> } } };\n";
    let gone = format!("{db}export async function f(id: string, kind: string) {{\n  if (kind === \"gone\") {{\n    await db.prepare(\"DELETE FROM t WHERE id = ?\").bind(id).run();\n    return;\n  }}\n  if (kind === \"failed\") {{\n    await db.prepare(\"UPDATE t SET err = ? WHERE id = ?\").bind(id).run();\n    return;\n  }}\n  await db.prepare(\"UPDATE t SET ok = 1 WHERE id = ?\").bind(id).run();\n}}\n");
    let all = said(&gone);
    assert!(!why(&all, "f", "waits one after another"), "{all:?}");
    assert!(!why(&all, "f", "asks db.prepare ×3"), "{all:?}");
    assert!(why(&all, "f", "asks db.prepare"), "{all:?}");
    // The other arm of one test is the same: one wait on each path.
    let arms = format!("{db}export async function f(id: string) {{\n  if (id) {{\n    await db.prepare(\"UPDATE t SET a = 1 WHERE id = ?\").bind(id).run();\n  }} else {{\n    await db.prepare(\"UPDATE t SET b = 1 WHERE id = ?\").bind(id).run();\n  }}\n}}\n");
    assert!(!why(&said(&arms), "f", "waits one after another"), "{:?}", said(&arms));
    // One after another on the same path still counts.
    let both = format!("{db}export async function f(id: string) {{\n  await db.prepare(\"UPDATE t SET a = 1 WHERE id = ?\").bind(id).run();\n  await db.prepare(\"UPDATE t SET b = 1 WHERE id = ?\").bind(id).run();\n}}\n");
    let all = said(&both);
    assert!(why(&all, "f", "waits one after another: 2"), "{all:?}");
    assert!(why(&all, "f", "asks db.prepare ×2"), "{all:?}");
}

/// A time that bounds another wait paces nothing; a sleep alone in its loop does.
#[test]
fn a_bound_is_no_timer_but_a_sleep_is() {
    let head = "using System;\nusing System.Threading;\nusing System.Threading.Tasks;\npublic class Svc {\n";
    let tail = "    public Task<string> AcceptAsync(CancellationToken ct) { return Task.FromResult(\"abcd\"); }\n    public Task DrainAsync(CancellationToken ct) { return Task.CompletedTask; }\n    public void HandleOne(string req) { Work(req); }\n    public int Work(string req) { int s = 0; for (int i = 0; i < 100; i++) { s += i; } return s; }\n}\n";
    let start = |all: &[sci_slow::whole::list::Entry], name: &str| all.iter().find(|e| e.name.rsplit('.').next() == Some(name)).map_or(String::new(), |e| e.start.clone());
    let bound_src = format!("{head}    public async Task ServeAsync(CancellationToken ct) {{\n        while (!ct.IsCancellationRequested) {{\n            var req = await AcceptAsync(ct);\n            HandleOne(req);\n            try {{ await DrainAsync(ct).WaitAsync(TimeSpan.FromSeconds(5), ct); }} catch {{ }}\n        }}\n    }}\n{tail}");
    let all = listed(&[("Svc.cs", &bound_src)]);
    assert!(!start(&all, "Work").contains("timer"), "{all:?}");
    // The same bound as a race with the work: still no timer.
    let raced = bound_src.replace("try { await DrainAsync(ct).WaitAsync(TimeSpan.FromSeconds(5), ct); } catch { }", "await Task.WhenAny(AcceptAsync(ct), Task.Delay(TimeSpan.FromSeconds(5), ct));");
    let all = listed(&[("Svc.cs", &raced)]);
    assert!(!start(&all, "Work").contains("timer"), "{all:?}");
    // Joined with the work, the delay holds each turn: a timer.
    let joined = bound_src.replace("try { await DrainAsync(ct).WaitAsync(TimeSpan.FromSeconds(5), ct); } catch { }", "await Task.WhenAll(AcceptAsync(ct), Task.Delay(TimeSpan.FromSeconds(5), ct));");
    assert!(start(&listed(&[("Svc.cs", &joined)]), "Work").contains("timer 5 s"), "{:?}", listed(&[("Svc.cs", &joined)]));
    // A delay between two turns is a timer.
    let lone = format!("{head}    public async Task ServeAsync(CancellationToken ct) {{\n        while (!ct.IsCancellationRequested) {{\n            await Task.Delay(TimeSpan.FromSeconds(5), ct);\n            HandleOne(\"x\");\n        }}\n    }}\n{tail}");
    let all = listed(&[("Svc.cs", &lone)]);
    assert!(start(&all, "Work").contains("timer 5 s"), "{all:?}");
    // So is one that stands after work that is waited for.
    let polls = lone.replace("HandleOne(\"x\");", "HandleOne(await AcceptAsync(ct));");
    assert!(start(&listed(&[("Svc.cs", &polls)]), "Work").contains("timer 5 s"));
}

/// A where with an equality, or a limit, is not read whole; a cut query keeps them.
#[test]
fn a_where_with_an_equality_is_not_read_whole() {
    let schema = "import { index, integer, sqliteTable, text, uniqueIndex } from \"drizzle-orm/sqlite-core\";\nexport const draftAttachments = sqliteTable(\"draft_attachments\", {\n  id: text(\"id\").primaryKey(),\n  identityKey: text(\"identity_key\").notNull(),\n  draftId: text(\"draft_id\").notNull(),\n  attachmentId: text(\"attachment_id\").notNull(),\n  filename: text(\"filename\").notNull(),\n}, (t) => [\n  uniqueIndex(\"da_idx\").on(t.identityKey, t.draftId, t.attachmentId),\n  index(\"da_idx2\").on(t.identityKey, t.draftId),\n]);\n";
    let list_src = "import { eq, and } from \"drizzle-orm\";\nimport type { AppDb } from \"./db\";\nimport { draftAttachments } from \"./schema\";\nexport async function listDraftAttachments(db: AppDb, identityKey: string, draftId: string) {\n  const rows = await db.select().from(draftAttachments)\n    .where(and(eq(draftAttachments.identityKey, identityKey), eq(draftAttachments.draftId, draftId)))\n    .all();\n  return rows.map((row) => ({ id: row.id, filename: row.filename }));\n}\n";
    let said = |src: &str| listed(&[("schema.ts", schema), ("list.ts", src)]);
    let all = said(list_src);
    assert!(!why(&all, "listDraftAttachments", "reads a table whole"), "{all:?}");
    assert!(why(&all, "listDraftAttachments", "query"), "{all:?}");
    // Without the where, the table is read whole.
    let bare = list_src.replace(".where(and(eq(draftAttachments.identityKey, identityKey), eq(draftAttachments.draftId, draftId)))", "");
    assert!(why(&said(&bare), "listDraftAttachments", "reads a table whole"), "{:?}", said(&bare));
    // A limit in its place is not whole either.
    let limited = bare.replace(".all()", ".limit(5).all()");
    assert!(!why(&said(&limited), "listDraftAttachments", "reads a table whole"), "{:?}", said(&limited));
    // A long query cut to its length keeps its WHERE and LIMIT, not its columns.
    let sql_src = "declare const db: { prepare(q: string): { all(): Promise<unknown> } };\nexport async function f() { return db.prepare(\"SELECT aaaaaaaaaaaaaaaa, bbbbbbbbbbbbbbbb, cccccccccccccccc FROM t WHERE id = ? LIMIT 5\").all(); }\n";
    let all = listed(&[("a.ts", sql_src)]);
    assert!(why(&all, "f", "WHERE id = ? LIMIT 5"), "{all:?}");
    assert!(!why(&all, "f", "aaaaaaaaaaaaaaaa"), "{all:?}");
}

/// A Worker's own handlers are their starts, not a route's start.
#[test]
fn a_workers_handlers_are_their_own_starts() {
    let src = r####"import { Hono } from "hono";
const app = new Hono();
declare const db: { prepare(q: string): { bind(...v: unknown[]): { run(): Promise<unknown> } } };
async function dispatch(record: { id: string }) { await db.prepare("INSERT INTO events VALUES (?)").bind(record.id).run(); }
async function handleInbound(message: { from: string }) { await db.prepare("INSERT INTO mail VALUES (?)").bind(message.from).run(); return { id: message.from }; }
async function getConfig(db2: unknown, email: string) { return { email }; }
app.get("/:namespace/:key", async (c) => {
  const email = c.req.param("key");
  const cfg = await getConfig(null, email);
  return c.json(cfg);
});
export default {
  fetch: app.fetch,
  async email(message: { from: string; to: string }, env: unknown, ctx: { waitUntil(p: Promise<unknown>): void }) {
    const record = await handleInbound(message);
    ctx.waitUntil(dispatch(record));
  },
  async scheduled(event: unknown, env: unknown, ctx: { waitUntil(p: Promise<unknown>): void }) {
    const record = await handleInbound({ from: "x" });
    ctx.waitUntil(dispatch(record));
  },
};
"####;
    let all = listed(&[("index.ts", src)]);
    let start = |name: &str| all.iter().find(|e| e.name == name).map_or(String::new(), |e| e.start.clone());
    assert!(start("email").starts_with("message email"), "{all:?}");
    assert!(start("scheduled").starts_with("message scheduled"), "{all:?}");
    assert!(!start("handleInbound").contains("GET"), "{all:?}");
    // What waitUntil runs has nobody waiting for it.
    assert!(start("dispatch").contains("start not seen"), "{all:?}");
    // The route itself keeps its start.
    assert!(all.iter().any(|e| e.start.contains("request GET /:namespace/:key")), "{all:?}");
}

/// A write between two runs makes the later a new reading, not the same work.
#[test]
fn a_write_between_two_runs_is_no_repeat() {
    let src = "declare const http: { get(path: string): Promise<unknown>; post(path: string, body: unknown): Promise<unknown> };\nasync function getIndex(): Promise<{ id: string; url: string }[]> {\n  return (await http.get(\"/reader/feeds\")) as { id: string; url: string }[];\n}\nasync function deleteFeed(id: string) { await http.post(\"/reader/delete\", { id }); }\nexport async function addFeed(url: string) {\n  const before = await getIndex();\n  const existing = before.filter((f) => f.url === url);\n  if (existing.length === 1) return existing[0];\n  await http.post(\"/reader/add_url\", { url });\n  const after = await getIndex();\n  const exact = after.filter((f) => f.url === url);\n  if (exact.length === 1) return exact[0];\n  const unexpected = after.find((f) => f.url !== url && !before.includes(f));\n  if (unexpected) {\n    await deleteFeed(unexpected.id);\n    const verified = await getIndex();\n    if (verified.some((f) => f.id === unexpected.id)) throw new Error(\"still there\");\n  }\n  throw new Error(\"not confirmed\");\n}\n";
    assert!(!why(&listed(&[("a.ts", src)]), "addFeed", "runs for the same getIndex"), "{:?}", listed(&[("a.ts", src)]));
    // With nothing written between them, the same work is still told.
    let plain = src.replace("  await http.post(\"/reader/add_url\", { url });\n", "").replace("    await deleteFeed(unexpected.id);\n", "");
    assert!(why(&listed(&[("a.ts", &plain)]), "addFeed", "runs for the same getIndex"), "{:?}", listed(&[("a.ts", &plain)]));
}

/// A handler made inside a loop, through a wrapper, runs on its event: not in the loop, nor at each key typed.
#[test]
fn a_wrapped_handler_runs_on_its_event() {
    let src = r#"const $ = (id) => document.getElementById(id);
const el = (tag, attrs) => Object.assign(document.createElement(tag), attrs);
const run = (fn) => (e) => { Promise.resolve(fn(e)).catch(console.error); };
let state = { sessions: [] };
const nearBottom = () => { const s = $("scroll"); return s.scrollHeight - s.scrollTop < 80; };
function show(id) { if (nearBottom()) $("scroll").scrollTop = $("scroll").scrollHeight; }
function drawSessions() {
  const nodes = [];
  for (const s of state.sessions) {
    nodes.push(el("button", { className: "session", onclick: run(() => show(s.id)) }));
  }
  $("sessions").replaceChildren(...nodes);
}
$("query").addEventListener("input", drawSessions);
"#;
    let all = told(&[("app.js", src)]);
    assert!(of(&all, "layout").is_empty(), "{all:?}");
    // Called in the loop, it is told.
    let all = told(&[("app.js", &src.replace("onclick: run(() => show(s.id))", "title: show(s.id)"))]);
    assert!(!of(&all, "layout").is_empty(), "{all:?}");
}

/// One function that measures two things is one place to change.
#[test]
fn a_function_that_measures_twice_is_told_once() {
    let src = r#"function geometry(page) {
  const els = [...page.querySelectorAll("[data-line]")].map((el) => ({ box: el.getBoundingClientRect() }));
  return { area: page.getBoundingClientRect(), els };
}
function move(e) { const geo = geometry(document.body); if (e.clientY > geo.area.top) console.log(geo.els); }
document.addEventListener("mousemove", move);
"#;
    let all = told(&[("app.js", src)]);
    let layout = of(&all, "layout");
    assert_eq!(layout.len(), 1, "{all:?}");
    assert!(layout[0].fix.contains("on `scroll`"), "{all:?}");
}

/// A function given as an argument runs only where it is called: once
/// per call site, for the caller that gave it. A key handler that acts
/// only on Enter or Space is an act, not a stream of keys.
#[test]
fn a_given_function_runs_where_it_is_called() {
    let head = "import requests\nfrom flask import Flask\napp = Flask(__name__)\ndef expensive():\n    return requests.get('http://x')\n";
    let source = |show_body: &str, top_body: &str| format!("{head}def show(cb):\n{show_body}@app.get('/x')\ndef top():\n{top_body}");
    let once = source("    cb()\n", "    show(expensive)\n    show(expensive)\n");
    let all = told(&[("a.py", &once)]);
    assert!(!of(&all, "again").iter().any(|a| a.what.contains("`show` runs `expensive`")), "{all:#?}");
    let twice = source("    cb()\n    cb()\n", "    show(expensive)\n");
    let all = told(&[("a.py", &twice)]);
    assert!(of(&all, "again").iter().any(|a| a.what.contains("expensive")), "{all:#?}");
    let keys = "function load() { return fetch('/x'); }\nfunction activate() { load(); }\nfunction onKey(e) {\n  if (e.target !== e.currentTarget) return;\n  if (e.key === 'Enter') activate();\n  else if (e.key === ' ') { e.preventDefault(); activate(); }\n}\ndocument.addEventListener('keydown', onKey);\n";
    let all = listed(&[("a.js", keys)]);
    assert!(all.iter().any(|e| e.name == "activate" && e.start.starts_with("act keydown")), "{all:?}");
    let any_key = keys.replace("  if (e.target !== e.currentTarget) return;\n  if (e.key === 'Enter') activate();\n  else if (e.key === ' ') { e.preventDefault(); activate(); }\n", "  activate();\n");
    let all = listed(&[("a.js", &any_key)]);
    assert!(all.iter().any(|e| e.name == "activate" && e.start.starts_with("input keydown")), "{all:?}");
}

/// A key handler that works only for Enter, on a switch or by its code,
/// runs when that key is pressed, not tens of times a second.
#[test]
fn a_key_switch_and_a_key_code_are_acts() {
    let head = "function load() { return fetch('/x'); }\nfunction activate() { load(); }\n";
    let switched = format!("{head}function onKey(e) {{\n  switch (e.key) {{\n    case 'Enter': activate(); break;\n    default: break;\n  }}\n}}\ndocument.addEventListener('keydown', onKey);\n");
    let all = listed(&[("a.js", &switched)]);
    assert!(all.iter().any(|e| e.name == "activate" && e.start.starts_with("act keydown")), "{all:?}");
    let coded = format!("{head}function onKey(e) {{ if (e.keyCode === 13) activate(); }}\ndocument.addEventListener('keydown', onKey);\n");
    let all = listed(&[("a.js", &coded)]);
    assert!(all.iter().any(|e| e.name == "activate" && e.start.starts_with("act keydown")), "{all:?}");
    let any = coded.replace("e.keyCode === 13", "e.keyCode > 0");
    let all = listed(&[("a.js", &any)]);
    assert!(all.iter().any(|e| e.name == "activate" && e.start.starts_with("input keydown")), "{all:?}");
}

/// A function handed to a hook or a prop while a component renders does
/// not run at each render: only a call made by the body does.
#[test]
fn a_function_handed_to_a_hook_is_no_render() {
    let epoch = "const STORAGE_KEY = 'app_item_epoch';\nfunction readAll(): Record<string, number> {\n  try {\n    const v = JSON.parse(sessionStorage.getItem(STORAGE_KEY) || '{}');\n    return v && typeof v === 'object' ? v : {};\n  } catch { /* ignore */ }\n}\nexport function bumpEpoch(id: string | undefined, now: number = Date.now()): void {\n  if (!id) return;\n  try {\n    const all = readAll();\n    all[id] = now;\n    sessionStorage.setItem(STORAGE_KEY, JSON.stringify(all));\n  } catch { /* ignore */ }\n}\n";
    let editor = r####"import React, { useState } from 'react';
import { bumpEpoch } from './epoch';
function useUnsavedGuard(opts: { onSave: () => void }) {
  return { onSave: opts.onSave };
}
function ConfirmDialog({ onConfirm }: { onConfirm: () => void }) {
  return <button onClick={onConfirm}>OK</button>;
}
export const Editor: React.FC<{ itemId: string; dirty: boolean }> = ({ itemId, dirty }) => {
  const [count, setCount] = useState(0);
  const markChanged = () => {
    bumpEpoch(itemId);
  };
  const followOps = () => {
    markChanged();
  };
  const saveOps = async () => {
    await Promise.resolve();
    followOps();
    setCount(c => c + 1);
  };
  const { onSave } = useUnsavedGuard({
    onSave: dirty ? () => { void saveOps(); } : () => {},
  });
  return (
    <div>
      <span>{count}</span>
      <button onClick={onSave}>Guard</button>
      <ConfirmDialog onConfirm={() => { void saveOps(); }} />
    </div>
  );
};
"####;
    let all = told(&[("src/epoch.ts", epoch), ("src/Editor.tsx", editor)]);
    assert!(of(&all, "whole").is_empty(), "{all:#?}");
    // Called by the body itself, it runs at each render, as before.
    let direct = editor.replace("    setCount(c => c + 1);\n  };\n", "    setCount(c => c + 1);\n  };\n  void saveOps();\n");
    let all = told(&[("src/epoch.ts", epoch), ("src/Editor.tsx", &direct)]);
    assert!(of(&all, "whole").iter().any(|a| a.when.contains("at each render of `Editor`")), "{all:#?}");
}

/// The same words in two loops over two things are two arguments, and
/// keeping an answer is no advice when there is none to keep.
#[test]
fn same_words_in_two_loops_are_not_the_same_child() {
    let run = |body: &str, tail: &str| format!("pub struct Node {{ pub anon: Vec<usize>, pub children: Vec<usize> }}\npub struct Doc {{ pub nodes: Vec<Node> }}\nimpl Doc {{\n    pub fn walk(&self, id: usize) -> usize {{\n        let node = &self.nodes[id];\n        let mut n = 0;\n{body}        return n;\n    }}\n{tail}}}\n");
    let two_loops = run("        for &child in &node.anon { n += self.walk(child); }\n        for &child in &node.children { n += self.walk(child); }\n", "");
    assert!(of(&told(&[("a.rs", &two_loops)]), "doubles").is_empty(), "{:?}", told(&[("a.rs", &two_loops)]));
    let same_loop = run("        for &child in &node.anon { n += self.walk(child); n += self.walk(child); }\n", "");
    assert_eq!(of(&told(&[("a.rs", &same_loop)]), "doubles").len(), 1);
    let void_twice = "pub struct Node { pub anon: Vec<usize> }\npub struct Doc { pub nodes: Vec<Node> }\nimpl Doc {\n    pub fn walk(&self, id: usize) {\n        let node = &self.nodes[id];\n        for &child in &node.anon { self.walk(child); self.walk(child); }\n    }\n}\n";
    assert!(of(&told(&[("a.rs", void_twice)]), "doubles").is_empty());
}

/// Two closures of one name are two functions: each is the one in scope,
/// and a parameter is taken for each caller on its own.
#[test]
fn a_closure_is_the_one_in_scope_and_taken_per_caller() {
    let source = r#"
import requests
from flask import Flask
app = Flask(__name__)
def expensive():
    return requests.get('http://x')
def _cache_get(key, build):
    return build()
def _data(conn):
    def build():
        return expensive()
    return _cache_get('k', build)
def _thr(conn):
    return _cache_get('t', lambda: expensive())
def _dispatch(produce):
    return produce(None)
@app.get('/one')
def api_one():
    def produce(conn):
        return _data(conn)
    return _dispatch(produce)
@app.get('/two')
def api_two():
    def produce(conn):
        return _thr(conn)
    return _dispatch(produce)
"#;
    let all = told(&[("a.py", source)]);
    assert!(!of(&all, "again").iter().any(|a| a.what.contains("expensive") || a.what.contains("produce")), "{all:#?}");
    let listed_all = listed(&[("a.py", source)]);
    let starts: Vec<&str> = listed_all.iter().filter(|e| e.name == "produce").map(|e| e.start.as_str()).collect();
    assert!(starts.iter().any(|s| s.contains("api_one")), "{listed_all:?}");
    assert!(starts.iter().any(|s| s.contains("api_two")), "{listed_all:?}");
    let twice = source.replace("    return produce(None)", "    produce(None)\n    return produce(None)");
    let all = told(&[("a.py", &twice)]);
    assert!(of(&all, "again").iter().any(|a| a.what.contains("produce")), "{all:#?}");
}

/// Fallback steps run only when the step before missed: they are not
/// the same work three times at each run.
#[test]
fn fallback_steps_are_not_the_same_work_three_times() {
    let source = r#"
type Store = { load(ns: string, name: string): Promise<string | undefined>; list(ns: string): Promise<string[]> };
type Scanner = { listByPrefix(p: string): Promise<Array<{ key: string; value: string }>> };
type Log = { warn(msg: string): void };
const PREFIX = 'app/';
async function scanAll(scanner: Scanner, log: Log): Promise<Array<{ ns: string; name: string }>> {
  let entries: Array<{ key: string; value: string }>;
  try { entries = await scanner.listByPrefix(PREFIX); } catch { log.warn('fail'); return []; }
  const found: Array<{ ns: string; name: string }> = [];
  for (const entry of entries) {
    if (!entry.key) continue;
    found.push({ ns: entry.key, name: entry.value });
  }
  return found;
}
async function migrate(store: Store, scanner: Scanner | undefined, log: Log, name?: string): Promise<string | undefined> {
  if (!scanner) return undefined;
  const candidates = await scanAll(scanner, log);
  const matching = name ? candidates.filter((c) => c.name === name) : candidates;
  if (matching.length === 0) return undefined;
  const found = matching[0];
  return await store.load(found.ns, name ?? found.name);
}
export class Resolver {
  constructor(private store: Store, private scanner: Scanner | undefined, private log: Log) {}
  private async loadWithMigration(store: Store, name: string): Promise<string | undefined> {
    const direct = await store.load('default', name);
    if (direct) return direct;
    return await migrate(store, this.scanner, this.log, name);
  }
  private async listWithMigration(store: Store): Promise<string[]> {
    const direct = await store.list('default');
    if (direct.length > 0) return direct;
    const m = await migrate(store, this.scanner, this.log);
    return m ? [m] : direct;
  }
  async resolve(stackName?: string): Promise<string | undefined> {
    const ps = this.store;
    let config: string | undefined;
    if (stackName) {
      config = await this.loadWithMigration(ps, stackName);
      if (!config) {
        const names = await this.listWithMigration(ps);
        if (names.length > 0) config = await this.loadWithMigration(ps, names[0]);
      }
    } else {
      const names = await this.listWithMigration(ps);
      if (names.length > 0) config = await this.loadWithMigration(ps, names[0]);
    }
    return config;
  }
}
export function wire(r: Resolver) {
  return { onStackChange: () => { void r.resolve('s'); } };
}
"#;
    let all = listed(&[("resolver.ts", source)]);
    assert!(!why(&all, "Resolver.resolve", "runs for the same scanAll"), "{all:?}");
    let always = source.replace("    if (direct) return direct;\n", "").replace("    if (direct.length > 0) return direct;\n", "");
    let all = listed(&[("resolver.ts", &always)]);
    assert!(why(&all, "Resolver.resolve", "runs for the same scanAll"), "{all:?}");
}

/// In Python, an `on_*` name given to a plain function starts when that
/// function calls it; only a screen file makes it an event.
#[test]
fn a_python_on_name_is_an_event_only_for_a_screen() {
    let plain = "import asyncio, requests\nasync def complete(request, on_retry=None):\n    on_retry(1)\ndef expensive():\n    return requests.get('http://x')\nclass Run:\n    async def append(self, items):\n        for x in items:\n            await expensive()\nasync def call_model():\n    def on_retry(attempt):\n        asyncio.ensure_future(Run().append([attempt]))\n    await complete('r', on_retry=on_retry)\n";
    let all = listed(&[("task.py", plain)]);
    let append = all.iter().find(|e| e.name.ends_with("append")).expect("append");
    assert!(append.start.starts_with("start not seen"), "{append:?}");
    let gui = "import tkinter as tk\nimport requests\ndef handler():\n    return requests.get('http://x')\ndef make():\n    tk.Widget(on_hover=handler)\n";
    let read = vec![facts::read(&sci_langs::read("a.py", gui).expect("a language"), gui, "a.py")];
    let web = Web::new(read);
    let at = web.files[0].funs.iter().position(|f| f.name == "handler").expect("handler");
    assert!(matches!(web.beats[web.id(0, at)].as_ref().map(|b| b.when), Some(sci_slow::whole::starts::When::Act)));
}

/// What a loop gives its caller is not the same argument at each turn,
/// and what makes a new thing is not kept for every turn.
#[test]
fn a_loop_element_through_a_caller_is_not_the_same_argument() {
    let source = r#"
function withSession(account: string) { return fetch(account); }
function execute(account: string, operation: string) { withSession(account); console.log(operation); }
function top(ready: string[], account: string) {
  for (const operation of ready) execute(account, operation);
}
function top2(cfg: string, items: string[]) {
  for (const item of items) { withSession(cfg); withSession(cfg); }
}
function createThing() { return fetch('/x'); }
function makeNoise() { fetch('/x'); }
function makerTop(items: string[]) {
  for (const item of items) { createThing(); createThing(); makeNoise(); makeNoise(); }
}
window.addEventListener('click', () => { top([], 'a'); top2('c', []); makerTop([]); });
"#;
    let all = listed(&[("a.ts", source)]);
    assert!(!why(&all, "top", "runs for the same withSession"), "{all:?}");
    assert!(why(&all, "top2", "runs for the same withSession"), "{all:?}");
    assert!(!why(&all, "makerTop", "runs for the same createThing"), "{all:?}");
    assert!(why(&all, "makerTop", "runs for the same makeNoise"), "{all:?}");
}

/// A guard on the time since the last turn paces the work after it, not the
/// sleep the loop ticks with while it waits for that guard.
#[test]
fn a_time_guard_paces_the_work_not_the_sleep_tick() {
    let guarded = r#"
final class Copier {
    var cancelled = false
    func runBatch(_ p: Process, targets: [String]) -> Int64 {
        let measureInterval: TimeInterval = 0.5
        var lastMeasure = Date()
        var total: Int64 = 0
        while p.isRunning {
            Thread.sleep(forTimeInterval: 0.1)
            if cancelled { break }
            guard Date().timeIntervalSince(lastMeasure) >= measureInterval else { continue }
            lastMeasure = Date()
            total = targets.reduce(Int64(0)) { acc, t in acc + folderSize(t) }
        }
        return total
    }
    private func folderSize(_ path: String) -> Int64 {
        guard let enumerator = FileManager.default.enumerator(at: URL(fileURLWithPath: path), includingPropertiesForKeys: [.isRegularFileKey, .fileSizeKey]) else { return 0 }
        var total: Int64 = 0
        for case let url as URL in enumerator {
            guard let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]), values.isRegularFile == true else { continue }
            total += Int64(values.fileSize ?? 0)
        }
        return total
    }
}
"#;
    let all = told(&[("Copier.swift", guarded)]);
    assert!(all.iter().any(|a| a.when.contains("every 500 ms")), "{all:#?}");
    assert!(!all.iter().any(|a| a.when.contains("every 100 ms")), "{all:#?}");
    // Without the guard, the sleep is the pace.
    let plain = guarded.replace("            guard Date().timeIntervalSince(lastMeasure) >= measureInterval else { continue }\n            lastMeasure = Date()\n", "");
    let all = told(&[("Copier.swift", &plain)]);
    assert!(all.iter().any(|a| a.when.contains("every 100 ms")), "{all:#?}");
}

/// A handler given to what registers it is run by the event, not by the
/// function that registers it: no chain through that function.
#[test]
fn a_registered_handler_starts_at_the_request() {
    let source = r#"
struct Store;
impl Store {
    pub async fn list_items(&self, owner_id: &str) {
        let _ = sqlx::query!("select id from items where owner_id = $1", owner_id);
    }
}
pub async fn list_items_route(store: &Store) {
    store.list_items("abc").await;
}
pub fn real_work(store: &Store) {
    store.list_items("y");
}
pub fn api() {
    real_work(&Store);
    OpenApiRouter::new().routes(routes!(list_items_route));
}
pub fn routed() {
    let app = Router::new().route("/items", get(list_items_route));
}
"#;
    let all = listed(&[("main.rs", source)]);
    let start_of = |name: &str| all.iter().find(|e| e.name.ends_with(name)).map(|e| e.start.as_str()).unwrap_or("");
    assert!(start_of("list_items_route").contains("request"), "{all:?}");
    assert!(!start_of("list_items_route").contains("api"), "{all:?}");
    assert!(start_of("list_items").contains("request") && !start_of("list_items").contains("> api >"), "{all:?}");
    // A function truly called there keeps that caller in its chain.
    assert!(start_of("real_work").contains("api"), "{all:?}");
    let routed = listed(&[("main.rs", &source.replace("    OpenApiRouter::new().routes(routes!(list_items_route));\n", ""))]);
    assert!(routed.iter().find(|e| e.name.ends_with("list_items_route")).map_or("", |e| e.start.as_str()).contains("GET /items"), "{routed:?}");
}

/// `historyDeps().wasCentral(id)`: the methods of an object that a function gives back are asked through it.
#[test]
fn the_methods_of_an_object_given_back_are_followed() {
    let sql = "CREATE TABLE activity (id INTEGER PRIMARY KEY, central TEXT, at INTEGER);\n";
    let deps = "import { db } from './db';\nconst live = {\n  wasCentral: async (id) => db.prepare('SELECT 1 FROM activity WHERE central = ? LIMIT 1').get(id) !== undefined,\n};\nexport const deps = () => live;\n";
    let app = "import { deps } from './deps';\nimport { db } from './db';\nrouter.post('/sessions/:id/resume', async (req, res) => {\n  db.prepare('INSERT INTO activity (central, at) VALUES (?, ?)').run(req.params.id, Date.now());\n  res.json(await deps().wasCentral(req.params.id));\n});\n";
    let all = told(&[("schema.sql", sql), ("deps.ts", deps), ("app.ts", app)]);
    assert!(of(&all, "index").iter().any(|a| a.what.contains("activity")), "{all:#?}");
}

/// `seen.Contains(x)` walks only when `seen` is a list: a set, a dictionary and their
/// keys answer at once, wherever `seen` is declared. What nothing names is told only
/// as a walk if it is a list.
#[test]
fn a_hash_set_is_no_search() {
    let searches = |source: &str| {
        listed(&[("A.cs", source)])
            .iter()
            .flat_map(|e| e.why.iter())
            .filter(|w| w.contains("searches"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let silent = |source: &str| assert!(searches(source).is_empty(), "{:?}", searches(source));
    let walks = |source: &str, said: &str| {
        let got = searches(source);
        assert!(got.iter().any(|w| w.contains(said) && !w.contains("is a list")), "{got:?}");
    };
    // The example: a local set made from the keys.
    let local = "using System.Collections.Generic;\npublic class Lookup {\n    public int CountMatches(List<string> items, List<string> keys) {\n        var seen = new HashSet<string>(keys);\n        int count = 0;\n        foreach (var item in items) {\n            if (seen.Contains(item)) count++;\n        }\n        return count;\n    }\n}\n";
    silent(local);
    walks(&local.replace("HashSet", "List"), "searches seen.Contains");
    // Declared around the method, or given to it.
    let prog = |decl: &str, params: &str, test: &str| {
        let source = format!("using System.Collections.Generic;\nusing System.Collections.Immutable;\nusing System.Collections.Frozen;\npublic class L {{\n{decl}\n public int M({params}) {{\n  int n = 0;\n  foreach (var item in items) {{ if ({test}) n++; }}\n  return n;\n }}\n}}\n");
        searches(&source)
    };
    for (decl, params, test) in [
        (" private readonly HashSet<string> seen = new HashSet<string>();", "List<string> items", "seen.Contains(item)"),
        (" private readonly HashSet<string> seen = new HashSet<string>();", "List<string> items", "this.seen.Contains(item)"),
        (" public ISet<string> Seen { get; } = new HashSet<string>();", "List<string> items", "Seen.Contains(item)"),
        (" public HashSet<string> Seen { get; set; }", "List<string> items", "Seen.Contains(item)"),
        ("", "List<string> items, HashSet<string> seen", "seen.Contains(item)"),
        ("", "List<string> items, ISet<string> seen", "seen.Contains(item)"),
        ("", "List<string> items, IReadOnlySet<string> seen", "seen.Contains(item)"),
        ("", "List<string> items, SortedSet<string> seen", "seen.Contains(item)"),
        ("", "List<string> items, ImmutableHashSet<string> seen", "seen.Contains(item)"),
        ("", "List<string> items, FrozenSet<string> seen", "seen.Contains(item)"),
        ("", "List<string> items, Dictionary<string, int> seen", "seen.ContainsKey(item)"),
        ("", "List<string> items, System.Collections.Concurrent.ConcurrentDictionary<string, int> seen", "seen.ContainsKey(item)"),
    ] {
        let got = prog(decl, params, test);
        assert!(got.is_empty(), "{decl} {params} {test}: {got:?}");
    }
    for (decl, params, test) in [
        (" private readonly List<string> seen = new List<string>();", "List<string> items", "seen.Contains(item)"),
        (" public List<string> Seen { get; } = new List<string>();", "List<string> items", "Seen.Contains(item)"),
        ("", "List<string> items, List<string> seen", "seen.Contains(item)"),
    ] {
        let got = prog(decl, params, test);
        assert!(got.iter().any(|w| w.contains("searches") && !w.contains("is a list")), "{decl} {params}: {got:?}");
    }
    // A member of a typed value, and a member of a base class.
    let member = |made: &str| format!("using System.Collections.Generic;\npublic class State {{\n public {made} Seen {{ get; }} = new {made}();\n}}\npublic class L {{\n public int M(List<string> items, State state) {{\n  int n = 0;\n  foreach (var item in items) {{ if (state.Seen.Contains(item)) n++; }}\n  return n;\n }}\n}}\n");
    silent(&member("HashSet<string>"));
    walks(&member("List<string>"), "searches state.Seen.Contains");
    let base = |made: &str| format!("using System.Collections.Generic;\npublic class B {{\n protected readonly {made} seen = new {made}();\n}}\npublic class L : B {{\n public int M(List<string> items) {{\n  int n = 0;\n  foreach (var item in items) {{ if (seen.Contains(item)) n++; }}\n  return n;\n }}\n}}\n");
    silent(&base("HashSet<string>"));
    walks(&base("List<string>"), "searches seen.Contains");
    // Nothing says what it is: told only as a walk if it is a list.
    let unknown = prog("", "List<string> items, dynamic seen", "seen.Contains(item)");
    assert!(unknown.iter().any(|w| w.contains("searches seen.Contains if seen is a list")), "{unknown:?}");
}

/// The same question in each language: what answers at once is not a walk, what walks is still told.
#[test]
fn a_search_is_told_only_when_it_walks() {
    let searches = |path: &str, source: &str| {
        listed(&[(path, source)])
            .iter()
            .flat_map(|e| e.why.iter())
            .filter(|w| w.contains("searches"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let cases: &[(&str, &str, &str)] = &[
        // (path, source, what the list says; "" = nothing walks)
        ("A.java", "import java.util.*;\nclass L {\n int m(List<String> items, Set<String> seen) { int n = 0;\n  for (String item : items) { if (seen.contains(item)) n++; } return n; }\n}\n", ""),
        ("A.java", "import java.util.*;\nclass L {\n int m(List<String> items, Map<String, Integer> seen) { int n = 0;\n  for (String item : items) { if (seen.containsKey(item)) n++; } return n; }\n}\n", ""),
        ("A.java", "import java.util.*;\nclass L {\n int m(List<String> items, Map<String, Integer> seen) { int n = 0;\n  for (String item : items) { if (seen.keySet().contains(item)) n++; } return n; }\n}\n", ""),
        ("A.java", "import java.util.*;\nclass L {\n int m(List<String> items, List<String> seen) { int n = 0;\n  for (String item : items) { if (seen.contains(item)) n++; } return n; }\n}\n", "searches seen.contains"),
        ("A.kt", "class L {\n fun m(items: List<String>): Int {\n  val seen = setOf<String>()\n  var n = 0\n  for (item in items) { if (item in seen) n++ }\n  return n\n }\n}\n", ""),
        ("A.kt", "class L {\n fun m(items: List<String>, seen: Map<String, Int>): Int { var n = 0\n  for (item in items) { if (item in seen) n++ }\n  return n }\n}\n", ""),
        ("A.kt", "class L {\n fun m(items: List<String>, seen: List<String>): Int { var n = 0\n  for (item in items) { if (item in seen) n++ }\n  return n }\n}\n", "searches item in seen"),
        ("A.swift", "func m(_ items: [String], _ seen: Set<String>) -> Int { var n = 0\n for item in items { if seen.contains(item) { n += 1 } }\n return n }\n", ""),
        ("A.swift", "func m(_ items: [String], _ counts: [String: Int]) -> Int { var n = 0\n for item in items { if counts.keys.contains(item) { n += 1 } }\n return n }\n", ""),
        ("A.swift", "func m(_ items: [String], _ seen: [String]) -> Int { var n = 0\n for item in items { if seen.contains(item) { n += 1 } }\n return n }\n", "searches seen.contains"),
        ("A.ts", "export function m(items: string[], seen: Set<string>) { let n = 0;\n for (const item of items) { if (seen.has(item)) n++; }\n return n; }\n", ""),
        ("A.ts", "export function m(items: string[], seen: string[]) { let n = 0;\n for (const item of items) { if (seen.includes(item)) n++; }\n return n; }\n", "searches seen.includes"),
        ("A.py", "def m(items):\n    seen = set(items)\n    n = 0\n    for item in items:\n        if item in seen:\n            n += 1\n    return n\n", ""),
        ("A.py", "def m(items, seen: dict):\n    n = 0\n    for item in items:\n        if item in seen:\n            n += 1\n    return n\n", ""),
        ("A.py", "def m(items, seen: dict):\n    n = 0\n    for item in items:\n        if item in seen.keys():\n            n += 1\n    return n\n", ""),
        ("A.py", "def m(items, seen: list):\n    n = 0\n    for item in items:\n        if item in seen:\n            n += 1\n    return n\n", "searches item in seen"),
        ("A.py", "def m(items, seen):\n    n = 0\n    for item in items:\n        if item in seen:\n            n += 1\n    return n\n", "searches item in seen if seen is a list"),
        ("A.go", "package m\n\nfunc M(items []string, seen map[string]bool) int {\n\tn := 0\n\tfor _, item := range items {\n\t\tif seen[item] { n++ }\n\t}\n\treturn n\n}\n", ""),
        ("A.go", "package m\n\nimport \"slices\"\n\nfunc M(items []string, seen []string) int {\n\tn := 0\n\tfor _, item := range items {\n\t\tif slices.Contains(seen, item) { n++ }\n\t}\n\treturn n\n}\n", "searches slices.Contains"),
        ("A.rs", "use std::collections::HashSet;\npub fn m(items: &[String], seen: &HashSet<String>) -> usize {\n    let mut n = 0;\n    for item in items { if seen.contains(item) { n += 1; } }\n    n\n}\n", ""),
        ("A.rs", "use std::collections::HashMap;\npub fn m(items: &[String], seen: &HashMap<String, i32>) -> usize {\n    let mut n = 0;\n    for item in items { if seen.contains_key(item.as_str()) { n += 1; } }\n    n\n}\n", ""),
        ("A.rs", "pub fn m(items: &[String], seen: &Vec<String>) -> usize {\n    let mut n = 0;\n    for item in items { if seen.contains(item) { n += 1; } }\n    n\n}\n", "searches seen.contains"),
        ("A.php", "<?php\nfunction m($items, $seen) {\n    $n = 0;\n    foreach ($items as $item) {\n        if (isset($seen[$item])) { $n++; }\n    }\n    return $n;\n}\n", ""),
        ("A.php", "<?php\nfunction m($items, $seen) {\n    $n = 0;\n    foreach ($items as $item) {\n        if (in_array($item, $seen)) { $n++; }\n    }\n    return $n;\n}\n", "searches in_array"),
        ("A.rb", "require 'set'\ndef m(items)\n  seen = Set.new(items)\n  n = 0\n  items.each do |item|\n    n += 1 if seen.include?(item)\n  end\n  n\nend\n", ""),
        ("A.rb", "def m(items, seen)\n  n = 0\n  items.each do |item|\n    n += 1 if seen.key?(item)\n  end\n  n\nend\n", ""),
        ("A.rb", "def m(items)\n  seen = []\n  n = 0\n  items.each do |item|\n    n += 1 if seen.include?(item)\n  end\n  n\nend\n", "searches seen.include?"),
        ("A.cpp", "#include <unordered_set>\n#include <string>\n#include <vector>\nint m(const std::vector<std::string> &items, const std::unordered_set<std::string> &seen) {\n    int n = 0;\n    for (const auto &item : items) { if (seen.contains(item)) n++; }\n    return n;\n}\n", ""),
        ("A.cpp", "#include <set>\n#include <string>\n#include <vector>\nint m(const std::vector<std::string> &items, const std::set<std::string> &seen) {\n    int n = 0;\n    for (const auto &item : items) { if (seen.count(item)) n++; }\n    return n;\n}\n", ""),
        ("A.cpp", "#include <map>\n#include <string>\n#include <vector>\nint m(const std::vector<std::string> &items, const std::map<std::string, int> &seen) {\n    int n = 0;\n    for (const auto &item : items) { if (seen.find(item) != seen.end()) n++; }\n    return n;\n}\n", ""),
        ("A.cpp", "#include <algorithm>\n#include <string>\n#include <vector>\nint m(const std::vector<std::string> &items, const std::vector<std::string> &seen) {\n    int n = 0;\n    for (const auto &item : items) { if (std::find(seen.begin(), seen.end(), item) != seen.end()) n++; }\n    return n;\n}\n", "searches std::find"),
    ];
    let mut wrong = Vec::new();
    for &(path, source, said) in cases {
        let got = searches(path, source);
        let ok = if said.is_empty() { got.is_empty() } else { got.iter().any(|w| w.contains(said)) };
        if !ok {
            wrong.push(format!("{path}: wanted {said:?}, got {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A `contains` on a value whose written type is no list (a rectangle, a
/// range, a text, a type of the project) is no search of a list; the same
/// call on a list is still told, without the `if`, and what nothing names
/// is still told only as a walk if it is a list.
#[test]
fn a_contains_on_a_typed_non_list_is_no_search() {
    let searches = |path: &str, source: &str| {
        listed(&[(path, source)])
            .iter()
            .flat_map(|e| e.why.iter())
            .filter(|w| w.contains("searches"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let silent = |path: &str, source: &str| assert!(searches(path, source).is_empty(), "{path}: {:?}", searches(path, source));
    let walks = |path: &str, source: &str, said: &str| {
        let got = searches(path, source);
        assert!(got.iter().any(|w| w.contains(said) && !w.contains("is a list")), "{path}: {got:?}");
    };
    silent(
        "a.swift",
        "import Foundation\nstruct Box { var frame: CGRect }\nfunc pick(frames: [CGRect], p: CGPoint) -> CGRect? {\n    frames.first(where: { $0.contains(p) })\n}\nfunc pick2(boxes: [Box], p: CGPoint) -> Box? {\n    boxes.first(where: { $0.frame.contains(p) })\n}\n",
    );
    silent("a.swift", "func m(_ items: [String], _ seen: String) -> Int { var n = 0\n for item in items { if seen.contains(item) { n += 1 } }\n return n }\n");
    silent("a.swift", "func m(_ items: [Int], _ seen: Range<Int>) -> Int { var n = 0\n for item in items { if seen.contains(item) { n += 1 } }\n return n }\n");
    silent("a.rs", "pub fn m(items: &[String], seen: &String) -> usize {\n    let mut n = 0;\n    for item in items { if seen.contains(item.as_str()) { n += 1; } }\n    n\n}\n");
    silent("a.rs", "pub fn m(items: &[i64], seen: std::ops::Range<i64>) -> usize {\n    let mut n = 0;\n    for item in items { if seen.contains(item) { n += 1; } }\n    n\n}\n");
    silent(
        "a.rs",
        "pub struct Bag { xs: Vec<i64> }\nimpl Bag {\n    pub fn contains(&self, x: &i64) -> bool { self.xs.contains(x) }\n}\npub fn m(items: &[i64], bag: &Bag) -> usize {\n    let mut n = 0;\n    for item in items { if bag.contains(item) { n += 1; } }\n    n\n}\n",
    );
    silent("A.kt", "class L {\n fun m(items: List<String>, seen: IntRange): Int { var n = 0\n  for (item in items) { if (item in seen) n++ }\n  return n }\n}\n");
    silent("a.ts", "export function m(items: string[], seen: string) { let n = 0;\n for (const item of items) { if (seen.includes(item)) n++; }\n return n; }\n");
    silent("A.cs", "using System.Collections.Generic;\npublic class L {\n public int M(List<string> items, string seen) {\n  int n = 0;\n  foreach (var item in items) { if (seen.Contains(item)) n++; }\n  return n;\n }\n}\n");
    silent("A.java", "import java.util.*;\nclass L {\n int m(List<String> items, String seen) { int n = 0;\n  for (String item : items) { if (seen.contains(item)) n++; } return n; }\n}\n");
    walks("a.swift", "func m(_ items: [CGPoint], _ seen: [CGPoint], _ p: CGPoint) -> Int { var n = 0\n for item in items { if seen.contains(p) { n += 1 } }\n return n }\n", "searches seen.contains");
    walks("a.rs", "pub fn m(items: &[String], seen: &Vec<String>) -> usize {\n    let mut n = 0;\n    for item in items { if seen.contains(item) { n += 1; } }\n    n\n}\n", "searches seen.contains");
    walks("A.kt", "class L {\n fun m(items: List<String>, seen: List<String>): Int { var n = 0\n  for (item in items) { if (item in seen) n++ }\n  return n }\n}\n", "searches item in seen");
    walks("a.ts", "export function m(items: string[], seen: string[]) { let n = 0;\n for (const item of items) { if (seen.includes(item)) n++; }\n return n; }\n", "searches seen.includes");
    let unknown = searches("a.py", "def m(items, seen):\n    n = 0\n    for item in items:\n        if item in seen:\n            n += 1\n    return n\n");
    assert!(unknown.iter().any(|w| w.contains("searches item in seen if seen is a list")), "{unknown:?}");
}

#[test]
fn an_operand_that_is_not_evaluated_is_not_run() {
    let said = "template <class T> struct Box { T inner; };\ntemplate <class T>\nauto eval(const Box<T>& b) -> decltype(eval(b.inner)) { return eval(b.inner); }\n";
    assert!(of(&told(&[("wrap.h", said)]), "doubles").is_empty(), "{:?}", told(&[("wrap.h", said)]));
    let twice = "template <class T> struct Box { T inner; };\ntemplate <class T>\nint eval(const Box<T>& b) { return eval(b.inner) + eval(b.inner); }\n";
    assert_eq!(of(&told(&[("wrap.h", twice)]), "doubles").len(), 1, "{:?}", told(&[("wrap.h", twice)]));
}

#[test]
fn a_project_spawn_by_its_bare_name_is_followed_and_a_lazy_one_runs_once() {
    let mine = "export function createSource() {\n  let worker = null;\n  function spawn() {\n    return { postMessage() {} };\n  }\n  function requestMove() {\n    if (!worker) worker = spawn();\n    worker.postMessage(\"move\");\n  }\n  return { onMove: requestMove };\n}\n";
    assert!(!told(&[("a.ts", mine)]).iter().any(|a| a.what.contains("starts another program")), "{:?}", told(&[("a.ts", mine)]));
    let real = "import { spawn } from \"child_process\";\nexport function createSource() {\n  let worker = null;\n  function requestMove() {\n    if (!worker) worker = spawn(\"node\", [\"worker.js\"]);\n    worker.postMessage(\"move\");\n  }\n  return { onMove: requestMove };\n}\n";
    assert!(!told(&[("a.ts", real)]).iter().any(|a| a.what.contains("starts another program")), "{:?}", told(&[("a.ts", real)]));
    let plain = "import { spawn } from \"child_process\";\nexport function createSource() {\n  function requestMove() {\n    const worker = spawn(\"node\", [\"worker.js\"]);\n    worker.postMessage(\"move\");\n  }\n  return { onMove: requestMove };\n}\n";
    assert!(told(&[("a.ts", plain)]).iter().any(|a| a.what.contains("starts another program")), "{:?}", told(&[("a.ts", plain)]));
}

#[test]
fn a_style_read_in_a_handler_is_not_layout_and_in_a_loop_is_read_once() {
    let key = "const el = document.getElementById(\"x\");\ndocument.addEventListener(\"keydown\", () => {\n  const visible = Array.from(document.querySelectorAll(\".row\")).find((e) => getComputedStyle(e).display !== \"none\");\n  if (visible) el.textContent = \"seen\";\n});\n";
    assert!(of(&told(&[("a.ts", key)]), "layout").is_empty(), "{:?}", told(&[("a.ts", key)]));
    let size = key.replace(".display", ".offsetWidth");
    let all = told(&[("a.ts", &size)]);
    let sized = of(&all, "layout");
    assert_eq!(sized.len(), 1, "{:?}", told(&[("a.ts", &size)]));
    assert!(sized[0].fix.contains("ResizeObserver"), "{}", sized[0].fix);
    let popup = "function draw(canvas: any): void {\n  const style = getComputedStyle(canvas);\n  canvas.dataset.color = style.color;\n}\nexport function start(canvas: any): void {\n  const frame = () => {\n    if (document.hidden) return;\n    requestAnimationFrame(frame);\n    draw(canvas);\n  };\n  requestAnimationFrame(frame);\n}\n";
    let all = told(&[("a.ts", popup)]);
    let styled = of(&all, "layout");
    assert_eq!(styled.len(), 1, "{:?}", told(&[("a.ts", popup)]));
    assert!(styled[0].fix.contains("before the loop") && !styled[0].fix.contains("ResizeObserver"), "{}", styled[0].fix);
    assert!(styled[0].what.contains("styles, not the layout"), "{}", styled[0].what);
}
