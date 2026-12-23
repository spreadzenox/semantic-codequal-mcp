//! Incremental Python parsing and conservative lowering to semantic IR.

mod lower;
mod scope;

use sci_ir::*;
use tree_sitter::Parser;
pub use tree_sitter::{InputEdit, Point, Tree};

pub struct PythonFrontend {
    parser: Parser,
}

impl Default for PythonFrontend {
    fn default() -> Self {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .expect("workspace pins a compatible Python grammar");
        Self { parser }
    }
}

#[derive(Clone, Debug)]
pub struct ParsedPython {
    path: String,
    source: String,
    tree: Tree,
}

impl PythonFrontend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn parse(&mut self, path: impl Into<String>, source: impl Into<String>) -> ParsedPython {
        let source = source.into();
        let tree = self
            .parser
            .parse(&source, None)
            .expect("parser has a language and no cancellation");
        ParsedPython {
            path: path.into(),
            source,
            tree,
        }
    }

    /// Edit a copy of the previous CST before reusing it for the new UTF-8 snapshot.
    pub fn reparse(&mut self, parsed: &mut ParsedPython, source: impl Into<String>) {
        let source = source.into();
        if parsed.source == source {
            return;
        }
        let edit = changed_range(&parsed.source, &source);
        let mut previous = parsed.tree.clone();
        previous.edit(&edit);
        parsed.tree = self
            .parser
            .parse(&source, Some(&previous))
            .expect("parser has a language and no cancellation");
        parsed.source = source;
    }
}

impl ParsedPython {
    pub fn tree(&self) -> &Tree {
        &self.tree
    }
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn lower(&self) -> ModuleIr {
        let digest = blake3::hash(self.source.as_bytes()).to_hex().to_string();
        let root = self.tree.root_node();
        let units = scope::Units::new(root, &self.source);
        ModuleIr {
            schema_version: SCHEMA_VERSION,
            language: Language::Python,
            files: vec![SourceFile {
                id: 0,
                path: self.path.clone(),
                digest: digest.clone(),
            }],
            functions: units
                .items
                .iter()
                .map(|unit| lower::lower(unit, &units, &self.path, &digest, &self.source))
                .collect(),
        }
    }
}

pub fn lower_python(path: &str, source: &str) -> ModuleIr {
    PythonFrontend::new().parse(path, source).lower()
}

/// Polyglot entry point. Only `Dialect::Py` is lowered, byte-for-byte as
/// [`lower_python`] (schema v1, so the Python ML ABI never drifts); any other
/// dialect is excluded rather than parsed with the Python grammar.
impl Frontend for PythonFrontend {
    fn lower(&mut self, input: Input<'_>) -> Result<Lowered, Vec<ValidationError>> {
        if input.dialect != Dialect::Py {
            return Ok(Lowered::Excluded("unsupported dialect".into()));
        }
        let module = self.parse(input.path, input.source).lower();
        module.validate()?;
        Ok(Lowered::Module(module))
    }
}

fn changed_range(old: &str, new: &str) -> InputEdit {
    let mut start = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let mut suffix = old[start..]
        .bytes()
        .rev()
        .zip(new[start..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    let old_end = old.len() - suffix;
    let new_end = new.len() - suffix;
    let point = |text: &str, offset| {
        let prefix: &str = &text[..offset];
        Point::new(
            prefix.bytes().filter(|&byte| byte == b'\n').count(),
            prefix.rsplit('\n').next().map_or(0, str::len),
        )
    };
    InputEdit {
        start_byte: start,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_position: point(old, start),
        old_end_position: point(old, old_end),
        new_end_position: point(new, new_end),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCES: [&str; 4] = [
        "def f(x):\n    return x + 1\n",
        "def f(xs):\n    out = []\n    for x in xs:\n        out.append(x)\n    return out\n",
        "class C:\n    def m(self):\n        return 1\n",
        "def f(:\n",
    ];

    #[test]
    fn frontend_trait_matches_the_v1_lowering_byte_for_byte() {
        let mut frontend = PythonFrontend::new();
        for source in SOURCES {
            let reference = lower_python("pkg/f.py", source);
            let input = Input {
                path: "pkg/f.py",
                source,
                dialect: Dialect::Py,
            };
            let Lowered::Module(module) = frontend.lower(input).unwrap() else {
                panic!("Python must not be excluded");
            };
            assert_eq!(module.schema_version, SCHEMA_VERSION);
            assert_eq!(module.language, Language::Python);
            assert_eq!(module, reference);
            assert_eq!(
                module.to_canonical_json().unwrap(),
                reference.to_canonical_json().unwrap()
            );
        }
    }

    #[test]
    fn non_python_dialects_are_excluded() {
        let mut frontend = PythonFrontend::new();
        for (dialect, path, source) in [
            (
                Dialect::Ts,
                "f.ts",
                "export function f(x: number) { return x + 1; }",
            ),
            (Dialect::Tsx, "f.tsx", "export const A = () => <div/>;"),
            (Dialect::Js, "f.js", "function f(x) { return x + 1; }"),
            (Dialect::Jsx, "f.jsx", "const A = () => <div/>;"),
            (
                Dialect::Go,
                "f.go",
                "package f\nfunc F(x int) int { return x + 1 }\n",
            ),
            (Dialect::Rs, "f.rs", "pub fn f(x: i64) -> i64 { x + 1 }"),
            // Python-looking source under a foreign dialect is still excluded.
            (Dialect::Go, "f.go", "def f(x):\n    return x + 1\n"),
        ] {
            let input = Input {
                path,
                source,
                dialect,
            };
            assert_eq!(
                frontend.lower(input).unwrap(),
                Lowered::Excluded("unsupported dialect".into()),
                "{path}"
            );
        }
    }
}
