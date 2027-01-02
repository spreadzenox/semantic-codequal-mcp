use sci_dup::Level;
use sci_engine::copies::Family;
use sci_engine::Engine;
use std::fs;

fn told(files: &[(&str, &str)]) -> Vec<Family> {
    let (dir, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (path, text) in files {
        fs::write(dir.path().join(path), text).unwrap();
    }
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    engine.copies(&state, &engine.functions(&state), true)
}

const OTHER: &str = "
def area(width, height):
    if width < 0 or height < 0:
        raise ValueError('negative size')
    return width * height

def greet(person):
    title = person.title or ''
    return 'Dear ' + title + ' ' + person.surname

def load_colors(path):
    with open(path) as handle:
        return [line.strip() for line in handle if line.startswith('#')]
";

#[test]
fn the_same_job_in_other_words_is_a_family() {
    let a = "
import subprocess

def start_services(units):
    \"\"\"Reload systemd, then enable and start each unit; the errors by unit.\"\"\"
    subprocess.run(['systemctl', '--user', 'daemon-reload'], check=True)
    errors = {}
    for unit in units:
        done = subprocess.run(['systemctl', '--user', 'enable', '--now', unit], capture_output=True, text=True)
        if done.returncode != 0:
            errors[unit] = done.stderr.strip()
    return errors
";
    let b = "
import subprocess

def _systemctl(*args):
    return subprocess.run(['systemctl', '--user', *args], capture_output=True, text=True)

def launch_all(names):
    \"\"\"Enable and start the systemd units, after a reload. Returns what failed.\"\"\"
    _systemctl('daemon-reload')
    failed = []
    for name in names:
        result = _systemctl('enable', '--now', name)
        if result.returncode:
            failed.append(f'{name}: {result.stderr.strip()}')
    return failed
";
    let found = told(&[("a.py", a), ("b.py", b), ("c.py", OTHER)]);
    let names = |f: &Family| f.places.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    let job = found.iter().find(|f| f.level == Level::Job).expect("a family");
    assert_eq!(names(job), ["start_services", "launch_all"]);
    assert!(!found.iter().any(|f| names(f).contains(&"area".to_owned())));
}

#[test]
fn two_classes_of_one_name_are_looked_at_together() {
    let a = "
class RateLimiter:
    def __init__(self, most, window):
        self.most = most
        self.window = window
        self.hits = {}

    def allow(self, key, now):
        recent = [t for t in self.hits.get(key, []) if now - t < self.window]
        if len(recent) >= self.most:
            return False
        recent.append(now)
        self.hits[key] = recent
        return True
";
    let b = "
class RateLimiter:
    def __init__(self, per_minute):
        self.per_minute = per_minute
        self.stamps = []

    def _prune(self, now):
        cutoff = now - 60.0
        while self.stamps and self.stamps[0] < cutoff:
            self.stamps.pop(0)

    def allow(self, now):
        self._prune(now)
        if len(self.stamps) >= self.per_minute:
            return False
        self.stamps.append(now)
        return True
";
    let found = told(&[("a.py", a), ("b.py", b), ("c.py", OTHER)]);
    let class = found.iter().find(|f| f.level == Level::Class).expect("a family of classes");
    assert_eq!(class.places.iter().map(|p| (p.name.as_str(), p.lines)).collect::<Vec<_>>(), [("RateLimiter", (2, 14)), ("RateLimiter", (2, 17))]);
}

#[test]
fn a_class_is_named_at_its_declaration() {
    let a = "
@dataclass
class RateLimiter:
    def __init__(self, most, window):
        self.most = most
        self.window = window
        self.hits = {}

    def allow(self, key, now):
        recent = [t for t in self.hits.get(key, []) if now - t < self.window]
        if len(recent) >= self.most:
            return False
        recent.append(now)
        self.hits[key] = recent
        return True
";
    let b = "
@dataclass
class RateLimiter:
    def __init__(self, per_minute):
        self.per_minute = per_minute
        self.stamps = []

    def _prune(self, now):
        cutoff = now - 60.0
        while self.stamps and self.stamps[0] < cutoff:
            self.stamps.pop(0)

    def allow(self, now):
        self._prune(now)
        if len(self.stamps) >= self.per_minute:
            return False
        self.stamps.append(now)
        return True
";
    let found = told(&[("a.py", a), ("b.py", b), ("c.py", OTHER)]);
    let class = found.iter().find(|f| f.level == Level::Class).expect("a family of classes");
    // Line 3 is the class, not its decorator on line 2 or its first method on line 4.
    assert_eq!(class.places.iter().map(|p| p.lines.0).collect::<Vec<_>>(), [3, 3]);
}

const QUEUE: &str = "
def push(queue, item, most):
    if len(queue.items) >= most:
        queue.lost += 1
        return False
    queue.items.append(item)
    queue.ready.set()
    return True

def drain(queue, handle):
    done = 0
    while queue.items:
        item = queue.items.pop(0)
        handle(item)
        done += 1
    queue.ready.clear()
    return done
";

#[test]
fn a_file_for_each_system_is_not_a_copy_to_merge() {
    let apart = |own: &str| format!("{QUEUE}\ndef wake(queue):\n    {own}\n");
    let (a, b) = (apart("queue.pipe.write(b'x')"), apart("queue.event.signal(1, 2)"));
    let paths = |f: &&Family| f.places.iter().map(|p| p.path.clone()).collect::<Vec<_>>();
    let found = told(&[("queue_posix.py", &a), ("queue_win32.py", &b), ("c.py", OTHER)]);
    assert!(found.iter().any(|f| f.level == Level::Exact));
    assert_eq!(found.iter().filter(|f| f.likely()).map(|f| paths(&f)).collect::<Vec<_>>(), Vec::<Vec<String>>::new());
    // Beside a third place, the two are one.
    let found = told(&[("queue_posix.py", &a), ("queue_win32.py", &b), ("jobs.py", QUEUE), ("c.py", OTHER)]);
    let push = found.iter().find(|f| f.places.iter().all(|p| p.name == "push")).expect("a family");
    assert!(push.told && push.likely() && push.places.len() == 3);
    assert_eq!(push.saved, push.statements);
}

#[test]
fn a_file_copied_whole_is_told_once() {
    let changed = format!("{QUEUE}\ndef size(queue):\n    return len(queue.items)\n");
    let (dir, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (path, text) in [("app/queue.py", QUEUE), ("plugin/queue.py", &changed), ("c.py", OTHER)] {
        fs::create_dir_all(dir.path().join(path).parent().unwrap()).unwrap();
        fs::write(dir.path().join(path), text).unwrap();
    }
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let found = engine.copies(&state, &engine.functions(&state), true);
    let shown: Vec<_> = found.iter().filter(|f| f.told && f.likely()).map(|f| (f.level, f.places.iter().map(|p| p.path.as_str()).collect::<Vec<_>>())).collect();
    assert_eq!(shown, [(Level::Module, vec!["app/queue.py", "plugin/queue.py"])]);
}

#[test]
fn the_answer_kept_is_that_of_the_files_as_they_are() {
    let (dir, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let write = |path: &str, text: &str| fs::write(dir.path().join(path), text).unwrap();
    let ask = || {
        let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let mut found = engine.copies(&state, &engine.functions(&state), false);
        engine.prove(&mut found);
        found.iter().map(|f| (f.level, f.told, f.chance.to_bits(), format!("{:?} {:?}", f.why, f.verdict), f.places.iter().map(|p| (p.path.clone(), p.name.clone(), p.lines, p.steps)).collect::<Vec<_>>())).collect::<Vec<_>>()
    };
    write("one.py", QUEUE);
    write("two.py", QUEUE);
    let first = ask();
    assert!(!first.is_empty());
    assert_eq!(ask(), first);
    write("two.py", &format!("import os\n\n{QUEUE}"));
    let moved = ask();
    assert_ne!(moved, first);
    write("two.py", OTHER);
    assert!(ask().is_empty());
    write("two.py", QUEUE);
    assert_eq!(ask(), first);
    // Damaged on disk, it is made again.
    for home in fs::read_dir(cache.path()).unwrap().flatten().filter(|e| e.path().is_dir()) {
        for file in ["copies.bin", "proofs.bin"] {
            assert!(home.path().join(file).exists());
            fs::write(home.path().join(file), b"not this").unwrap();
        }
    }
    assert_eq!(ask(), first);
}
