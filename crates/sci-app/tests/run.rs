//! `sci slow --run`: what the user's own tests send to the database, counted.
use sci_app::App;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

const STORE: &str = r#"
def ask(db, sql, *v):
    return db.execute(sql, v).fetchall()

def lines(db, order):
    return ask(db, "-- of one order\n SELECT name FROM lines WHERE order_id = ?", order)

def page(db):
    out = []
    for (i,) in ask(db, "SELECT id FROM orders"):
        out.append(lines(db, i))
    return out

def rate(db):
    return ask(db, "SELECT value FROM settings WHERE key = 'secret-vat'")

def bill(db):
    first = rate(db)
    second = rate(db)
    return first, second, rate(db)

def add(db, n):
    db.execute("INSERT INTO orders(id) VALUES (?)", (n,))

def add_line(db, order, name):
    db.execute("INSERT INTO lines(name, order_id) VALUES (?, ?)", (name, order))

def names(db, orders):
    return [ask(db, "SELECT name FROM lines WHERE order_id = ?", i) for i in orders]

def saved(db, orders):
    for i in orders:
        if not ask(db, "SELECT name FROM seen WHERE name = ?", i):
            db.execute("INSERT INTO seen(name) VALUES (?)", (i,))

def fixed(db):
    for k in ("a", "b", "c", "d"):
        ask(db, "SELECT value FROM settings WHERE key = ?", k)
"#;

const TESTS: &str = r#"
import os, sqlite3, unittest
from shop import store

SCHEMA = "CREATE TABLE orders(id INTEGER PRIMARY KEY); CREATE TABLE lines(name, order_id); CREATE TABLE settings(key TEXT PRIMARY KEY, value); CREATE TABLE seen(name)"

class Shop(unittest.TestCase):
    def shop(self, where):
        new = not os.path.exists(where)
        db = sqlite3.connect(where)
        self.addCleanup(db.close)
        if new:
            db.executescript(SCHEMA)
        store.add(db, None)
        store.add_line(db, 1, "tea")
        db.commit()
        return db

    def test_page(self):
        db = self.shop(":memory:")
        self.assertEqual(len(store.page(db)), 1)
        store.bill(db)
        store.fixed(db)
        for n in (3, 12):
            store.names(db, range(n))
            store.saved(db, range(n))

    def test_files(self):
        for name in ("mine.db", "made.db"):
            db = self.shop(name)
            store.page(db)
            print(name, db.execute("SELECT count(*) FROM orders").fetchone()[0])

    def test_later(self):
        db = self.shop("made.db")
        store.page(db)
        with open("later.txt", "w") as f:
            print(db.execute("SELECT count(*) FROM orders").fetchone()[0], file=f)

    def test_refused(self):
        with self.assertRaises(sqlite3.OperationalError):
            store.ask(sqlite3.connect(":memory:"), "SELECT nothing FROM nowhere")
"#;

const COMMAND: &str = "python3 -B -m unittest tests.test_shop";
/// Rows of a database, counted by the same Python.
const COUNT: &str = "import sqlite3, sys; print(sqlite3.connect(sys.argv[1]).execute('SELECT count(*) FROM orders').fetchone()[0])";
const MINE: &str = "import sqlite3; d = sqlite3.connect('mine.db'); d.executescript('CREATE TABLE orders(id INTEGER PRIMARY KEY); CREATE TABLE lines(name, order_id); INSERT INTO orders VALUES (1), (2)')";

fn python(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("python3").current_dir(dir).args(args).output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Nothing where there is no Python.
fn shop() -> Option<tempfile::TempDir> {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in [("shop/__init__.py", ""), ("shop/store.py", STORE), ("tests/__init__.py", ""), ("tests/test_shop.py", TESTS)] {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    python(dir.path(), &["-c", MINE])?;
    Some(dir)
}

fn ran(dir: &Path, all: bool) -> Value {
    sci_app::ran(&App::open(dir, None).unwrap(), &[COMMAND.to_owned()], all, None).unwrap()
}

fn kind<'a>(answer: &'a Value, kind: &str) -> Vec<&'a Value> {
    answer["found"].as_array().unwrap().iter().filter(|f| f["kind"] == kind).collect()
}

#[test]
fn what_is_sent_as_often_as_there_are_rows_is_told() {
    let Some(dir) = shop() else { return };
    let answer = ran(dir.path(), true);
    assert_eq!(answer["run"]["end"], "exit status: 0", "{answer}");
    assert_eq!((&answer["run"]["faults"], &answer["run"]["more"]["faults"]), (&0.into(), &0.into()), "{answer}");
    // Neither the four keys of the program, nor the rate asked three times.
    let loops: Vec<&Value> = kind(&answer, "repeats").into_iter().filter(|f| f["extra"].is_null()).collect();
    assert_eq!(loops.len(), 1, "{answer}");
    assert_eq!((loops[0]["path"].as_str(), loops[0]["line"].as_u64(), loops[0]["in"].as_str()), (Some("shop/store.py"), Some(11), Some("page")));
    let seen = loops[0]["seen"][0].as_str().unwrap();
    assert!(seen.contains("11 with ten times as many") && seen.contains("the whole of lines is read each time"), "{seen}");
}

#[test]
fn a_question_for_each_element_handed_in_is_told_unless_the_loop_writes_the_answer() {
    let Some(dir) = shop() else { return };
    let answer = ran(dir.path(), true);
    let lists: Vec<&str> = kind(&answer, "list").iter().filter_map(|f| f["in"].as_str()).collect();
    assert_eq!(lists, ["names"], "{answer}");
}

#[test]
fn without_a_run_it_says_how_to_run() {
    let Some(dir) = shop() else { return };
    let answer = sci_app::slow(&App::open(dir.path(), None).unwrap(), None, false).unwrap();
    assert_eq!(answer["run"], "sci slow --run \"python -m unittest\"", "{answer}");
    let about = answer["about"].as_str().unwrap();
    assert!(about.ends_with("not proven; give --run \"python -m unittest\" to measure, --all to see it"), "{about}");
}

#[test]
fn a_database_that_was_there_is_not_touched() {
    let Some(dir) = shop() else { return };
    ran(dir.path(), false);
    // Two runs of the tests, one row each: nothing of ours.
    assert_eq!(python(dir.path(), &["-c", COUNT, "mine.db"]).unwrap(), "4");
    // Made by the command: as its first run left it, two tests, one row each.
    assert_eq!(python(dir.path(), &["-c", COUNT, "made.db"]).unwrap(), "2");
    // The second test found the row of the first without its copies: 1 + 10.
    assert_eq!(std::fs::read_to_string(dir.path().join("later.txt")).unwrap().trim(), "11");
}

#[test]
fn a_missing_index_is_proved_on_the_real_schema() {
    let Some(dir) = shop() else { return };
    let answer = ran(dir.path(), true);
    let first = &answer["found"][0];
    assert_eq!((first["kind"].as_str(), first["path"].as_str()), (Some("index"), Some("shop/store.py")), "{answer}");
    assert!(first["do"].as_str().unwrap().contains(r#"ON "lines"("order_id")"#), "{first}");
    assert!(first["grows"].as_str().unwrap().contains("units of the run added rows to `lines`"), "{first}");
    assert!(first["seen"][0].as_str().unwrap().contains("ms lost in each unit on 20,000 invented rows"), "{first}");
    assert!(!first["seen"][0].as_str().unwrap().contains("lost each time") && first["seen"][0].as_str().unwrap().contains("(one read "), "{first}");
}

#[test]
fn by_default_only_how_many_places_there_are_and_no_value_is_kept() {
    let Some(dir) = shop() else { return };
    let answer = ran(dir.path(), true);
    assert!(kind(&answer, "repeats").iter().any(|f| f["in"] == "fixed"), "{answer}");
    assert_eq!(kind(&answer, "again").len(), 1, "{answer}");
    let short = ran(dir.path(), false);
    // Two runs, and an index is told only when the clock says that it wins something: one place more or less.
    let n = short["left"].as_u64().unwrap();
    assert_eq!(short["found"], serde_json::json!([]), "{short}");
    assert!(n.abs_diff(answer["found"].as_array().unwrap().len() as u64) <= 1, "{short}\n{answer}");
    assert_eq!(short["note"], format!("{n} places found, none proven to be felt; --all shows them"));
    assert!(!answer.to_string().contains("secret-vat"), "a value was kept");
}

/// What `aiosqlite` does: a queue, and one thread that sends.
const QUEUE: &str = r#"
import asyncio, queue, sqlite3, threading

class Connection:
    def __init__(self):
        self.asked = queue.Queue()
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            loop, future, do, a = self.asked.get()
            loop.call_soon_threadsafe(future.set_result, do(*a))

    async def _execute(self, do, *a):
        loop = asyncio.get_running_loop()
        future = loop.create_future()
        self.asked.put((loop, future, do, a))
        return await future

    async def open(self):
        self.db = await self._execute(sqlite3.connect, ":memory:")

    async def fetch(self, sql, *v):
        return await self._execute(lambda: self.db.execute(sql, v).fetchall())
"#;
const WAITS: &str = "async def page(db):\n    for (i,) in await db.fetch('SELECT id FROM orders'):\n        await db.fetch('SELECT name FROM lines WHERE order_id = ?', i)\n";
const TEST_WAITS: &str = r#"
import asyncio, os, shutil, sys, tempfile, sqlite3, unittest
sys.path.insert(0, "venv/lib")
from aiosqlite.core import Connection
from shop import waits

class Waits(unittest.TestCase):
    def test_page(self):
        async def go():
            db = Connection()
            await db.open()
            await db.fetch("CREATE TABLE orders(id INTEGER PRIMARY KEY)")
            await db.fetch("CREATE TABLE lines(name, order_id)")
            await db.fetch("INSERT INTO orders VALUES (1), (2), (3)")
            await waits.page(db)
        asyncio.run(go())

    def test_thrown_away(self):
        if os.path.exists("last.txt"):
            return shutil.rmtree(open("last.txt").read())
        d = tempfile.mkdtemp()
        with open("last.txt", "w") as f:
            f.write(d)
        db = sqlite3.connect(os.path.join(d, "a.db"))
        db.execute("CREATE TABLE a(b)")
        db.close()
"#;

#[test]
fn a_thread_that_sends_for_others_does_not_hide_who_asked() {
    let Some(dir) = shop() else { return };
    for (path, text) in [("venv/lib/aiosqlite/__init__.py", ""), ("venv/lib/aiosqlite/core.py", QUEUE), ("shop/waits.py", WAITS), ("tests/test_waits.py", TEST_WAITS)] {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    // The second run also throws away a folder where the first had left a database.
    let answer = sci_app::ran(&App::open(dir.path(), None).unwrap(), &["python3 -B -m unittest tests.test_waits".to_owned()], true, None).unwrap();
    assert_eq!(answer["run"]["faults"], 0, "{answer}");
    assert!(kind(&answer, "repeats").iter().any(|f| f["in"] == "page" && f["path"] == "shop/waits.py"), "{answer}");
}

/// Their names together are longer than what one variable may hold.
const MANY: &str = r#"
import os, sqlite3, tempfile

d = tempfile.mkdtemp()
for i in range(900):
    db = sqlite3.connect(os.path.join(d, "a" * 180 + str(i)))
    db.execute("PRAGMA journal_mode = OFF")
    db.execute("PRAGMA synchronous = OFF")
    db.execute("CREATE TABLE a(b)")
    db.close()
"#;

#[test]
fn a_command_that_makes_many_databases_is_run_again() {
    let Some(dir) = shop() else { return };
    std::fs::write(dir.path().join("many.py"), MANY).unwrap();
    let answer = sci_app::ran(&App::open(dir.path(), None).unwrap(), &[format!("python3 -B many.py && {COMMAND}")], true, None).unwrap();
    assert!(answer["run"]["more"]["copied"].as_u64() > Some(0), "{answer}");
}

#[test]
fn a_repair_is_counted_on_the_same_tests() {
    let Some(dir) = shop() else { return };
    let git = |args: &[&str]| assert!(Command::new("git").current_dir(dir.path()).args(["-c", "user.name=a", "-c", "user.email=a@b.c"]).args(args).output().unwrap().status.success(), "{args:?}");
    git(&["init", "-q"]);
    git(&["add", "shop", "tests"]);
    git(&["commit", "-qm", "one"]);
    let app = App::open(dir.path(), None).unwrap();
    let against = || sci_app::against(&app, &[COMMAND.to_owned()], "HEAD").unwrap();
    let same = against();
    // Only what depends on `mine.db`, which the commit does not hold.
    assert!(same["changed"].as_array().unwrap().iter().all(|t| t["test"].as_str().unwrap().ends_with("test_files")), "{same}");
    let all = "    names = ask(db, \"SELECT name, order_id FROM lines\")\n    return [[n for (n, o) in names if o == i] for (i,) in ask(db, \"SELECT id FROM orders\")]\n";
    let (from, to) = (STORE.find("    out = []\n    for (i,)").unwrap(), STORE.find("def rate").unwrap());
    std::fs::write(dir.path().join("shop/store.py"), format!("{}{all}\n{}", &STORE[..from], &STORE[to..])).unwrap();
    let after = against();
    let page = after["changed"].as_array().unwrap().iter().find(|t| t["test"].as_str().unwrap().ends_with("test_page")).unwrap_or_else(|| panic!("{after}"));
    let sent = |n: usize| page["statements"][n].as_u64().unwrap();
    assert_eq!(sent(0) - sent(1), 9, "{page}");
    assert!(Command::new("git").current_dir(dir.path()).args(["worktree", "list"]).output().unwrap().stdout.iter().filter(|b| **b == b'\n').count() == 1, "a copy was left");
}

const FULL: &str = "import sqlite3, sys; d = sqlite3.connect(sys.argv[1]); d.executescript('CREATE TABLE orders(id INTEGER PRIMARY KEY); CREATE TABLE lines(name, order_id); CREATE TABLE settings(key TEXT PRIMARY KEY, value)'); d.executemany('INSERT INTO lines VALUES (?, ?)', [('a private word', i) for i in range(int(sys.argv[2]))]); d.commit()";

#[test]
fn a_base_of_the_user_says_what_counts_and_none_of_its_values() {
    let Some(dir) = shop() else { return };
    let told = |rows: &str| {
        let base = dir.path().join(format!("real{rows}.db"));
        python(dir.path(), &["-c", FULL, base.to_str().unwrap(), rows]).unwrap();
        let before = std::fs::read(&base).unwrap();
        let answer = sci_app::ran(&App::open(dir.path(), None).unwrap(), &[COMMAND.to_owned()], true, Some(&base)).unwrap();
        assert!(std::fs::read(&base).unwrap() == before && !dir.path().join(format!("real{rows}.db-shm")).exists());
        assert!(!answer.to_string().contains("private"), "{answer}");
        kind(&answer, "index").iter().find(|f| f["extra"].is_null()).map(|f| f["seen"][0].as_str().unwrap().to_owned())
    };
    // The same tests: a table that stays small needs no index.
    assert!(told("50000").unwrap().contains("the 50000 rows of your base"));
    assert_eq!(told("50"), None);
    assert!(sci_app::ran(&App::open(dir.path(), None).unwrap(), &[COMMAND.to_owned()], false, Some(Path::new("nowhere.db"))).is_err());
}

const TOTALS: &str = "def totals(db):\n    out = {}\n    for (uid,) in db.execute('select id from u').fetchall():\n        out[uid] = db.execute('select sum(total) from o where uid = ?', (uid,)).fetchone()[0]\n    return out\n";
/// The rows come from the test alone, as in most small projects.
const TEST_TOTALS: &str = r#"
import os, sqlite3, sys, unittest
from shop.totals import totals

class Totals(unittest.TestCase):
    def test_totals(self):
        if os.path.exists("broken"):
            self.fail("before anything is sent")
        there = os.path.exists("there.db")
        db = sqlite3.connect("there.db" if there else ":memory:")
        self.addCleanup(db.close)
        if not there:
            fill(db)
        self.assertEqual(len(totals(db)), 20)

def fill(db):
    db.execute("create table u(id integer primary key, name text)")
    db.execute("create table o(id integer primary key, uid integer, total integer)")
    for i in range(20):
        db.execute("insert into u(name) values (?)", ("n%d" % i,))
    db.executescript("".join("insert into o(uid, total) values (%d, %d);" % (i + 1, i) for i in range(20)))
    db.commit()

if __name__ == "__main__":
    fill(sqlite3.connect("there.db"))
"#;

fn sci(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_sci")).current_dir(dir).args(args).output().unwrap();
    (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned())
}

fn totals() -> Option<tempfile::TempDir> {
    let dir = shop()?;
    std::fs::write(dir.path().join("shop/totals.py"), TOTALS).unwrap();
    std::fs::write(dir.path().join("tests/test_totals.py"), TEST_TOTALS).unwrap();
    Some(dir)
}

const TOTAL: &str = "python3 -B -m unittest tests.test_totals";

#[test]
fn a_command_that_fails_is_said_first_and_fails_here_too() {
    let Some(dir) = totals() else { return };
    let (code, said) = sci(dir.path(), &["slow", "--run", "exit 3"]);
    assert!(code == Some(3) && said.starts_with("your command failed, code 3, before anything was sent") && !said.contains("0 places"), "{code:?} {said}");
    // Its second run fails, for it counts its rows: that is no fault of the tests.
    let (code, said) = sci(dir.path(), &["slow", "--run", TOTAL]);
    assert!(code == Some(0) && said.starts_with("the command ended with"), "{code:?} {said}");
    std::fs::write(dir.path().join("broken"), "").unwrap();
    assert_eq!(sci(dir.path(), &["slow", "--run", TOTAL]).0, Some(1));
    assert_eq!(sci(dir.path(), &["--json", "slow", "--run", TOTAL]).0, Some(1));
}

#[test]
fn rows_that_only_the_tests_add_are_multiplied_and_said_to_be_theirs() {
    let Some(dir) = totals() else { return };
    let answer = sci_app::ran(&App::open(dir.path(), None).unwrap(), &[TOTAL.to_owned()], true, None).unwrap();
    let loops = kind(&answer, "repeats");
    assert!(loops.iter().any(|f| f["in"] == "totals" && f["seen"][0].as_str().unwrap().starts_with("20 times with the rows of") && f["seen"][0].as_str().unwrap().contains("200 with ten times as many")), "{answer}");
    let index = kind(&answer, "index")[0];
    assert!(index["do"].as_str().unwrap().contains(r#"ON "o"("uid")"#) && index["extra"] == true, "{index}");
    assert!(index["grows"].as_str().unwrap().starts_with("only your tests add rows to `o` in this run, at tests/test_totals.py:"), "{index}");
}

#[test]
fn rows_that_were_there_are_counted_once_and_it_says_why() {
    let Some(dir) = totals() else { return };
    python(dir.path(), &["-B", "-c", "import runpy; runpy.run_module('tests.test_totals', run_name='__main__')"]).unwrap();
    let (code, said) = sci(dir.path(), &["slow", "--run", TOTAL]);
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("not run with more rows, so no repeat is proved: neither your project nor its tests were seen adding a row\ncounted in the one run, not proved to grow: shop/totals.py:4  totals: 20 times in one unit"), "{said}");
    assert!(sci(dir.path(), &["slow", "--all", "--run", TOTAL]).1.contains(r#"ON "o"("uid")"#));
}

#[test]
fn a_column_that_the_base_works_out_does_not_stop_the_copies() {
    let Some(dir) = totals() else { return };
    let worked = TEST_TOTALS.replace("total integer)\")", "total integer, half integer generated always as (total / 2) virtual)\")\n    db.execute(\"create unique index one on o(uid, half)\")");
    assert_ne!(worked, TEST_TOTALS);
    std::fs::write(dir.path().join("tests/test_totals.py"), worked).unwrap();
    let answer = sci_app::ran(&App::open(dir.path(), None).unwrap(), &[TOTAL.to_owned()], true, None).unwrap();
    assert!(kind(&answer, "repeats").iter().any(|f| f["in"] == "totals" && f["seen"][0].as_str().unwrap().contains("200 with ten times as many")), "{answer}");
}

const ZERO: &str = "def names(db):\n    out = []\n    for (i,) in db.execute('select id from u').fetchall():\n        out.append(db.execute('select name from u where id = ?', (i,)).fetchone())\n    return out\n";
const TEST_ZERO: &str = r#"
import sqlite3, unittest
from shop.zero import names

class Zero(unittest.TestCase):
    def test_zero(self):
        db = sqlite3.connect(":memory:")
        db.execute("create table u(id integer primary key, name text)")
        db.executemany("insert into u values (?, ?)", [(i, "n%d" % i) for i in range(6)])
        self.assertEqual(len(names(db)), 6)
"#;

#[test]
fn a_row_with_id_zero_is_copied_like_the_others() {
    let Some(dir) = shop() else { return };
    std::fs::write(dir.path().join("shop/zero.py"), ZERO).unwrap();
    std::fs::write(dir.path().join("tests/test_zero.py"), TEST_ZERO).unwrap();
    let answer = sci_app::ran(&App::open(dir.path(), None).unwrap(), &["python3 -B -m unittest tests.test_zero".to_owned()], true, None).unwrap();
    assert_eq!(answer["run"]["more"]["copied"].as_u64(), Some(54), "{answer}");
    assert!(kind(&answer, "repeats").iter().any(|f| f["in"] == "names" && f["seen"][0].as_str().unwrap().starts_with("6 times with the rows of") && f["seen"][0].as_str().unwrap().contains("60 with ten times as many")), "{answer}");
}

#[test]
fn options_after_a_quoted_command_are_scis_own() {
    let Some(dir) = totals() else { return };
    let (code, said) = sci(dir.path(), &["slow", "--run", TOTAL, "--all"]);
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains(r#"ON "o"("uid")"#), "{said}");
    // A first word without a space keeps all that follows as its own.
    std::fs::write(dir.path().join("argv.py"), "import sys\nif '--all' in sys.argv:\n    sys.exit(3)\n").unwrap();
    let (code, said) = sci(dir.path(), &["slow", "--run", "python3", "argv.py", "--all"]);
    assert_eq!(code, Some(3), "{said}");
    assert!(said.starts_with("your command failed, code 3, before anything was sent"), "{said}");
}
