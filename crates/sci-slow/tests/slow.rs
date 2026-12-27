//! Every function named `yes…` has one finding, every one named `no…` none:
//! each of these is a trap that somebody fell into.
use sci_slow::{explained, Calls, Same};
use sci_uast::Tree;

fn read(file: &str) -> (Tree, String) {
    let path = format!("{}/tests/cases/{file}", env!("CARGO_MANIFEST_DIR"));
    let source = std::fs::read_to_string(path).unwrap();
    (sci_langs::read(file, &source).unwrap(), source)
}

fn check(files: &[&str]) {
    let read: Vec<_> = files.iter().map(|f| read(f)).collect();
    let mut calls = Calls::default();
    for (tree, source) in &read {
        calls.learn(tree, source);
    }
    let asked: Vec<_> = read.iter().zip(files).flat_map(|((tree, source), file)| calls.asked(tree, source, file)).collect();
    calls.ask(asked);
    for ((tree, source), file) in read.iter().zip(files) {
        one(tree, source, file, (files.len() > 1).then_some(&calls), true);
    }
}

fn one(tree: &Tree, source: &str, file: &str, calls: Option<&Calls>, any_size: bool) {
    let (found, silent) = explained(tree, source, calls, any_size);
    let line = |at: u32| source[..at as usize].matches('\n').count() as u32 + 1;
    let mut wrong = Vec::new();
    for f in tree.functions() {
        let name = tree.name(f).rsplit('.').next().unwrap_or("").trim_start_matches("get").trim_start_matches('_').to_owned();
        let node = tree.node(f);
        if !name.to_lowercase().starts_with(['y', 'n']) {
            continue;
        }
        let inside: Vec<_> = found.iter().filter(|x| node.start <= x.start && x.end <= node.end).collect();
        let expected = name.to_lowercase().starts_with("yes") as usize;
        if inside.len() != expected {
            let why: Vec<_> = silent.iter().filter(|s| (line(node.start)..=line(node.end)).contains(&s.line)).collect();
            wrong.push(format!("{name}: {} findings {:?} {why:?}", inside.len(), inside.iter().map(|x| &x.message).collect::<Vec<_>>()));
        }
    }
    // Where no function holds the finding, its line says YES.
    let marked: Vec<u32> = source.lines().enumerate().filter(|(_, l)| l.contains("YES")).map(|(i, _)| i as u32 + 1).collect();
    for m in &marked {
        if !found.iter().any(|f| f.line == *m) {
            wrong.push(format!("line {m}: nothing"));
        }
    }
    let yes = marked.len() + tree.functions().filter(|f| tree.name(*f).rsplit('.').next().unwrap_or("").trim_start_matches("get").trim_start_matches('_').to_lowercase().starts_with("yes")).count();
    assert!(wrong.is_empty(), "{file}\n{}", wrong.join("\n"));
    assert_eq!(found.len(), yes, "{file}");
    for f in &found {
        assert!(f.gain.order_before > f.gain.order_after || f.fix.is_empty(), "{file} {}", f.message);
        assert!(!matches!(&f.same, Same::Untold { why } if why.is_empty()), "{file} {}", f.message);
    }
}

macro_rules! cases {
    ($($name:ident $feature:literal $($file:literal)+),+ $(,)?) => {
        $(#[cfg(feature = $feature)] #[test] fn $name() { check(&[$($file),+]) })+
    };
}

cases! {
    python "python" "python.py",
    typescript "typescript" "typescript.ts",
    go "go" "go.go",
    ruby "ruby" "ruby.rb",
    php "php" "php.php",
    csharp "csharp" "csharp.cs",
    rust "rust" "rust.rs",
    cpp "c" "cpp.cpp",
    django_project "python" "django/models.py" "django/jobs.py" "django/admin.py",
    rails_project "ruby" "rails/models.rb" "rails/report.rb",
    laravel_project "php" "laravel/models.php" "laravel/report.php",
    typescript_project "typescript" "nest/users.ts" "nest/orders.ts" "nest/resolver.ts",
}

/// Told unasked: what is large for sure, and costs more than the rest of its turn.
#[cfg(feature = "python")]
#[test]
fn unasked() {
    let (tree, source) = read("unasked.py");
    one(&tree, &source, "unasked.py", None, false);
}
