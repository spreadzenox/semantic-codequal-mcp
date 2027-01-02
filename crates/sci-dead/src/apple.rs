//! Kotlin that is also built for Apple, whose methods Swift calls: `container.syncFriends()`.
use crate::{read::{Decl, Facts, How, Reach}, text};
use sci_uast::Lang;
use std::collections::HashMap;

/// Beginnings of the folders of what a shared module gives to Swift.
const SHARED: [&str; 7] = ["common", "ios", "apple", "macos", "native", "watchos", "tvos"];

/// `shared/src/iosMain/Container.kt`
fn shared(path: &str) -> bool {
    let set = path.split('/').skip_while(|p| *p != "src").nth(1).and_then(|p| p.strip_suffix("Main"));
    set.is_some_and(|p| SHARED.iter().any(|s| p.starts_with(s)))
}

/// What Swift calls is in use, and what it names with it. Swift often wraps it under
/// the same name, so a name that Swift declares too says nothing against it.
pub fn called(files: &mut [Facts]) {
    let swift = |f: &&Facts| f.lang == Some(Lang::Swift) && !f.test;
    let calls: HashMap<String, String> = files.iter().filter(swift).flat_map(|f| f.uses.iter().filter(|u| u.how == How::Member && u.called && !u.test && text::compound(&u.word)).map(|u| (u.word.clone(), f.path.clone()))).collect();
    let open = |d: &Decl| d.kind == "function" && d.public && !d.internal && !d.test && d.reach != Reach::Around;
    for facts in files.iter_mut().filter(|f| f.lang == Some(Lang::Kotlin) && shared(&f.path)) {
        for decl in facts.decls.iter_mut().filter(|d| open(d)) {
            if let Some(path) = calls.get(&decl.name) {
                decl.root.get_or_insert_with(|| format!("called by Swift in {path}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::run;

    const MAIN: &str = "package shop\nfun main() {\n    println(Till())\n}\n";

    /// The group of `Till.isCancelled`, in this file, when these others stand beside it.
    fn group(path: &str, word: &str, others: &[(&str, &str)]) -> &'static str {
        let till = format!("package shop\nclass Till {{\n    {word} isCancelled(): Boolean {{\n        val a = 1\n        return a == 2\n    }}\n}}\n");
        let mut files = vec![(path, till.as_str()), ("app/src/main/kotlin/shop/Main.kt", MAIN)];
        files.extend(others);
        run(&files).found.iter().find(|f| f.name == "Till.isCancelled").map_or("used", |f| f.group)
    }

    #[test]
    fn a_fake_of_the_tests_does_not_hide_a_call_of_python() {
        let at = "app/src/main/kotlin/shop/Till.kt";
        let call = ("app/src/main/python/pack.py", "def pack(till):\n    if till.isCancelled():\n        return 1\n    return 2\n\n\nprint(pack(None))\n");
        let fake = ("app/src/test/python/test_pack.py", "class Fake:\n    def isCancelled(self):\n        return False\n\n\ndef test_pack():\n    assert Fake().isCancelled() is False\n");
        let own = ("app/src/main/python/job.py", "class Job:\n    def isCancelled(self):\n        return False\n\n\nprint(Job())\n");
        assert_eq!((group(at, "fun", &[]), group(at, "fun", &[call]), group(at, "fun", &[call, fake])), ("small", "doubtful", "doubtful"));
        assert_eq!((group(at, "fun", &[fake]), group(at, "fun", &[call, own])), ("small", "small"));
    }

    #[test]
    fn swift_calls_what_kotlin_shares() {
        let swift = ("iosApp/App.swift", "class Model {\n    let till = Till()\n    func isCancelled() -> Bool {\n        return till.isCancelled()\n    }\n}\n");
        let at = |set: &str, word: &str| group(&format!("shared/src/{set}/kotlin/shop/Till.kt"), word, &[swift]);
        assert_eq!((at("iosMain", "fun"), at("commonMain", "fun")), ("used", "used"));
        // Two programs side by side share nothing, and Swift does not see what is private.
        assert_eq!((at("main", "fun"), at("androidMain", "fun"), at("iosMain", "private fun")), ("small", "small", "small"));
    }

    #[test]
    fn what_only_a_called_method_names_is_used_too() {
        let till = "package shop\nclass Till {\n    fun syncAll(): Int {\n        return countAll()\n    }\n    private fun countAll(): Int {\n        return 1\n    }\n}\n";
        let found = run(&[("shared/src/iosMain/kotlin/Till.kt", till), ("app/src/main/kotlin/shop/Main.kt", MAIN), ("iosApp/App.swift", "let count = Till().syncAll()\n")]).found;
        assert!(!found.iter().any(|f| f.name.starts_with("Till.")));
    }
}
