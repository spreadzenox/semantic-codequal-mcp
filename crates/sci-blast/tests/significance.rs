//! Size, vocabulary and boilerplate filters (`Significance`) on the
//! `fixtures/oss_noise` reproductions of real OSS false positives.

use sci_blast::{Noise, Profile, Significance};
use sci_ir::{FunctionIr, ModuleIr};
use std::path::PathBuf;

fn module(name: &str) -> ModuleIr {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/oss_noise")
        .join(name);
    let source = std::fs::read_to_string(path).unwrap();
    let module = sci_frontend_py::lower_python(name, &source);
    module.validate().unwrap();
    module
}

fn function<'m>(module: &'m ModuleIr, source: &str, name: &str) -> &'m FunctionIr {
    let start = source.find(&format!("def {name}(")).expect(name) as u64;
    module
        .functions
        .iter()
        .find(|function| function.span.start == start)
        .unwrap_or_else(|| panic!("function {name}"))
}

fn source(name: &str) -> String {
    std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/oss_noise")
            .join(name),
    )
    .unwrap()
}

#[test]
fn same_skeleton_with_different_library_symbols_is_not_reportable() {
    let module = module("encoding.py");
    let text = source("encoding.py");
    let encode = function(&module, &text, "base64_encode");
    let to_bytes = function(&module, &text, "int_to_bytes");
    let significance = Significance::between(
        &Profile::of_function(encode),
        &Profile::of_function(to_bytes),
    );
    assert!(!significance.reportable(), "{significance:?}");
    assert!(
        !significance.reportable_as_whole_functions(),
        "{significance:?}"
    );
    assert!(significance.noise.contains(&Noise::MicroFragment));
    assert!(significance.noise.contains(&Noise::DivergentSymbols));
    // An explicit comparison still returns its evidence with the verdict.
    let comparison =
        sci_blast::compare_chunks(encode, &encode.span, to_bytes, &to_bytes.span).unwrap();
    assert!(comparison.significance.is_some());
}

#[test]
fn constructor_chaining_is_boilerplate() {
    let module = module("exc.py");
    let profiles: Vec<_> = module
        .functions
        .iter()
        .filter(|function| function.id != 0)
        .map(Profile::of_function)
        .collect();
    let constructors: Vec<_> = profiles.iter().filter(|p| p.boilerplate).collect();
    assert_eq!(constructors.len(), 5, "{profiles:#?}");
    let significance = Significance::between(constructors[1], constructors[2]);
    assert!(significance.noise.contains(&Noise::Boilerplate));
    assert!(!significance.reportable());
    assert!(!significance.reportable_as_whole_functions());
    // `__str__` returns an attribute: not constructor boilerplate.
    let text = source("exc.py");
    assert!(!Profile::of_function(function(&module, &text, "__str__")).boilerplate);
}

#[test]
fn renamed_copy_and_repeated_loops_stay_reportable() {
    let original = module("encoding.py");
    let copy = module("agent_b64.py");
    let encode = function(&original, &source("encoding.py"), "base64_encode");
    let token = function(&copy, &source("agent_b64.py"), "encode_token");
    let significance =
        Significance::between(&Profile::of_function(encode), &Profile::of_function(token));
    assert!(
        significance.reportable_as_whole_functions(),
        "{significance:?}"
    );
    assert!(significance
        .symbol_agreement
        .is_some_and(|agreement| agreement >= sci_blast::MIN_COPY_AGREEMENT));

    let report = module("report.py");
    let found = sci_blast::BlastIndex::new(&report, sci_blast::Config::default())
        .unwrap()
        .search();
    assert!(
        found
            .candidates
            .iter()
            .any(
                |candidate| candidate.left.function == candidate.right.function
                    && candidate.significance.reportable()
            ),
        "{:#?}",
        found.candidates
    );
}
