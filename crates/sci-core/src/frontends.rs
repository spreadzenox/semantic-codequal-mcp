//! Dispatch a repository-relative path without changing the Python v1 pipeline.

use sci_frontend_go::GoFrontend;
use sci_frontend_rs::RustFrontend;
use sci_frontend_ts::TypeScriptFrontend;
use sci_ir::{Dialect, Frontend, Input, Lowered, ValidationError};

pub fn lower_path(path: &str, source: &str) -> Result<Lowered, Vec<ValidationError>> {
    let Some(dialect) = Dialect::from_path(path) else {
        return Ok(Lowered::Excluded("unsupported extension".into()));
    };
    let input = Input {
        path,
        source,
        dialect,
    };
    match dialect {
        Dialect::Py => {
            let module = sci_frontend_py::lower_python(path, source);
            module.validate()?;
            Ok(Lowered::Module(module))
        }
        Dialect::Ts | Dialect::Tsx | Dialect::Js | Dialect::Jsx => {
            TypeScriptFrontend::new().lower(input)
        }
        Dialect::Go => GoFrontend::new().lower(input),
        Dialect::Rs => RustFrontend::new().lower(input),
    }
}

pub fn embedded_laws() -> Result<sci_norm::LawSet, sci_probes::ProbeError> {
    sci_probes::load_embedded().map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sci_ir::{Language, SCHEMA_VERSION_V2};

    #[test]
    fn python_matches_reference_and_unknown_paths_are_excluded() {
        let path = "f.py";
        let source = "def f(x): return x + 1\n";
        assert_eq!(
            lower_path(path, source).unwrap(),
            Lowered::Module(sci_frontend_py::lower_python(path, source))
        );
        assert!(matches!(
            lower_path("f.txt", source),
            Ok(Lowered::Excluded(_))
        ));
    }

    #[test]
    fn dispatches_v2_and_validates_paths() {
        for (path, source, language) in [
            ("f.mts", "const f: number = 1;", Language::TypeScript),
            ("f.cjs", "const f = 1;", Language::JavaScript),
            ("f.go", "package f\n", Language::Go),
            ("f.rs", "fn f() {}", Language::Rust),
        ] {
            let Lowered::Module(module) = lower_path(path, source).unwrap() else {
                panic!("excluded {path}")
            };
            assert_eq!(module.language, language);
            assert_eq!(module.schema_version, SCHEMA_VERSION_V2);
            assert!(lower_path(&format!("../{path}"), source).is_err());
        }
    }

    #[test]
    fn normalizer_receives_pinned_digest() {
        let laws = embedded_laws().unwrap();
        let probes = sci_probes::load_embedded().unwrap();
        assert_eq!(laws.digest, probes.digest);
        assert_eq!(laws.cells.len(), probes.cells.len());
    }
}
