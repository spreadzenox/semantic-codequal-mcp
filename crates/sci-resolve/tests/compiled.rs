//! The classes of compiled libraries are asked for as the calls lead to them.
use sci_resolve::{read, Packages, Project};
use std::cell::RefCell;

const LIBRARY: &[(&str, &str, &str)] = &[
    ("lib.Maker", "lib/Maker.java", "package lib;\npublic class Maker {\npublic lib.Made make() { }\n}\n"),
    ("lib.Made", "lib/Made.java", "package lib;\npublic class Made extends lib.Base {\npublic lib.Made take(lib.Step... p0) { }\n}\n"),
    ("lib.Base", "lib/Base.java", "package lib;\npublic abstract class Base {\nprotected lib.Base take(lib.Step p0, lib.Step p1) { }\nprotected lib.Base turn() { }\npublic void end() { }\n}\n"),
    ("lib.Step", "lib/Step.java", "package lib;\npublic interface Step {\npublic int go(int p0);\n}\n"),
];

/// What the calls of a file reach, in order, and the classes asked for in each round.
fn reached(source: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let parse = |path: &str, text: &str| sci_langs::read(path, text);
    let mut p = Project::new(vec![read(&parse("A.kt", source).unwrap(), source, "A.kt", "", false)]);
    let rounds = RefCell::new(Vec::new());
    let answers = p.resolve_with(&Packages {
        open: &|_| None,
        real: &str::to_owned,
        parse: &parse,
        classes: &|asked, known| {
            rounds.borrow_mut().push(asked.to_vec());
            let wanted = LIBRARY.iter().filter(|(name, ..)| asked.iter().any(|a| a == name) && !known(name));
            wanted.map(|(_, path, text)| ((*path).to_owned(), (*text).to_owned())).collect()
        },
    });
    (answers[0].iter().map(|a| p.name(&a.target)).collect(), rounds.into_inner())
}

#[test]
fn the_type_that_a_method_gives_is_asked_for_next() {
    let (names, rounds) = reached("package a\nimport lib.Maker\nfun f(m: Maker) { m.make().end() }\n");
    assert_eq!(names, ["lib.Maker.make", "lib.Base.end"]);
    assert_eq!(rounds[0], ["lib.Maker"]);
    assert!(rounds[1].contains(&"lib.Made".to_owned()), "{rounds:?}");
}

#[test]
fn a_protected_overload_is_only_for_the_classes_below() {
    let (names, _) = reached("package a\nimport lib.Maker\nfun f(m: Maker) { m.make().take({ it }, { it }) }\n");
    assert_eq!(names[1], "lib.Made.take");
    let (names, _) = reached("package a\nimport lib.Base\nclass Own : Base() { fun f() { turn() } }\n");
    assert!(names.contains(&"lib.Base.turn".to_owned()), "{names:?}");
}
