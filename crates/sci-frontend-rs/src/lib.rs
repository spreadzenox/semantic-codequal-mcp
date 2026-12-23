//! Incremental Rust parsing and conservative lowering to semantic IR v2.
//!
//! Every item with a body (free functions, inherent and trait methods,
//! trait default methods, closures and `async` blocks) becomes a
//! [`FunctionIr`]; function 0 is the module unit holding `use` trees,
//! `mod` declarations, item markers and `const`/`static` initializers.

mod lower;
mod scope;
mod types;

use sci_ir::*;
use tree_sitter::Parser;
pub use tree_sitter::{InputEdit, Point, Tree};

pub struct RustFrontend {
    parser: Parser,
}

impl Default for RustFrontend {
    fn default() -> Self {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_rust::LANGUAGE.into())
            .expect("workspace pins a compatible Rust grammar");
        Self { parser }
    }
}

/// A parsed snapshot of one Rust source file.
#[derive(Clone, Debug)]
pub struct ParsedRust {
    path: String,
    source: String,
    tree: Tree,
    recovered: bool,
}

impl RustFrontend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn parse(&mut self, path: impl Into<String>, source: impl Into<String>) -> ParsedRust {
        let source = source.into();
        let (tree, recovered) = self.parse_tree(&source, None);
        ParsedRust {
            path: path.into(),
            source,
            tree,
            recovered,
        }
    }

    /// Edit a copy of the previous CST before reusing it for the new UTF-8
    /// snapshot. The tree is only ever reused with the same (Rust) grammar.
    pub fn reparse(&mut self, parsed: &mut ParsedRust, source: impl Into<String>) {
        let source = source.into();
        if parsed.source == source {
            return;
        }
        // Only reuse a tree parsed from the original bytes.
        let previous = (!parsed.recovered).then(|| {
            let mut tree = parsed.tree.clone();
            tree.edit(&changed_range(&parsed.source, &source));
            tree
        });
        (parsed.tree, parsed.recovered) = self.parse_tree(&source, previous.as_ref());
        parsed.source = source;
    }

    fn parse_tree(&mut self, source: &str, previous: Option<&Tree>) -> (Tree, bool) {
        let tree = self
            .parser
            .parse(source, previous)
            .expect("parser has a language and no cancellation");
        if !tree.root_node().has_error() {
            return (tree, false);
        }

        // tree-sitter-rust lexes primitive names such as `str` specially and
        // can parse `str![[...]]` as indexing with an erroneous bang. Rust
        // allows these names in the macro namespace. Retry with same-width
        // identifiers only at candidate macro heads in erroneous subtrees.
        // All names, spans and the digest still come from the original source.
        const PRIMITIVES: &[&str] = &[
            "str", "bool", "char", "f32", "f64", "usize", "isize", "u8", "u16", "u32", "u64",
            "u128", "i8", "i16", "i32", "i64", "i128",
        ];
        let mut names = Vec::new();
        let mut pending = vec![tree.root_node()];
        while let Some(node) = pending.pop() {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if child.has_error() {
                    pending.push(child);
                } else if matches!(child.kind(), "identifier" | "primitive_type")
                    && PRIMITIVES.contains(&scope::text(child, source))
                    && source[child.end_byte()..]
                        .trim_start()
                        .strip_prefix('!')
                        .is_some_and(|rest| rest.trim_start().starts_with(['[', '(', '{']))
                {
                    names.push(child.byte_range());
                }
            }
        }
        if names.is_empty() {
            return (tree, false);
        }
        let mut retry = source.as_bytes().to_vec();
        for name in &names {
            retry[name.start] = b'x';
        }
        let recovered = self
            .parser
            .parse(retry, None)
            .expect("parser has a language and no cancellation");
        let root = recovered.root_node();
        if !root.has_error()
            && names.iter().all(|name| {
                root.named_descendant_for_byte_range(name.start, name.end)
                    .is_some_and(|id| {
                        id.byte_range() == *name
                            && id.parent().is_some_and(|parent| {
                                parent.kind() == "macro_invocation"
                                    && parent.child_by_field_name("macro") == Some(id)
                            })
                    })
            })
        {
            (recovered, true)
        } else {
            (tree, false)
        }
    }
}

impl ParsedRust {
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Whether Tree-sitter had to recover from syntax errors.
    pub fn has_error(&self) -> bool {
        self.tree.root_node().has_error()
    }

    pub fn lower(&self) -> ModuleIr {
        let digest = blake3::hash(self.source.as_bytes()).to_hex().to_string();
        let units = scope::Units::new(self.tree.root_node(), &self.source);
        ModuleIr {
            schema_version: SCHEMA_VERSION_V2,
            language: Language::Rust,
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

/// Parse and lower one file without validation.
pub fn lower_rust(path: &str, source: &str) -> ModuleIr {
    RustFrontend::new().parse(path, source).lower()
}

impl Frontend for RustFrontend {
    fn lower(&mut self, input: Input<'_>) -> Result<Lowered, Vec<ValidationError>> {
        if input.dialect != Dialect::Rs {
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

    #[test]
    fn parses_supported_dialects() {
        let mut frontend = RustFrontend::new();
        for (path, source) in [
            ("main.rs", "fn main() {}"),
            ("sum.rs", "pub fn sum(a: i32, b: i32) -> i32 { a + b }"),
        ] {
            let input = Input {
                dialect: Dialect::Rs,
                path,
                source,
            };
            let Lowered::Module(module) = frontend.lower(input).unwrap() else {
                panic!("unexpected exclusion for {path}");
            };
            assert_eq!(module.schema_version, SCHEMA_VERSION_V2);
            assert_eq!(module.language, Language::Rust);
            assert_eq!(module.files[0].path, path);
            assert_eq!(
                module.files[0].digest,
                blake3::hash(source.as_bytes()).to_hex().as_str()
            );
            module.validate().unwrap();
        }
        let excluded = frontend
            .lower(Input {
                dialect: Dialect::Py,
                path: "x.py",
                source: "",
            })
            .unwrap();
        assert!(matches!(excluded, Lowered::Excluded(_)));
    }

    #[test]
    fn changed_range_respects_utf8() {
        let edit = changed_range("let é = 1;", "let è = 1;");
        assert_eq!(edit.start_byte, 4);
        assert_eq!(edit.old_end_byte, 6);
        assert_eq!(edit.new_end_byte, 6);
    }
}
