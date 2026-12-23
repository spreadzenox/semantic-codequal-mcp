//! Incremental Go parsing and conservative lowering to semantic IR.

mod lower;
mod scope;
mod types;

use sci_ir::*;
use tree_sitter::Parser;
pub use tree_sitter::{InputEdit, Point, Tree};

pub struct GoFrontend {
    parser: Parser,
}

impl Default for GoFrontend {
    fn default() -> Self {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_go::LANGUAGE.into())
            .expect("workspace pins a compatible Go grammar");
        Self { parser }
    }
}

#[derive(Clone, Debug)]
pub struct ParsedGo {
    path: String,
    source: String,
    tree: Tree,
}

impl GoFrontend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn parse(&mut self, path: impl Into<String>, source: impl Into<String>) -> ParsedGo {
        let source = source.into();
        let tree = self
            .parser
            .parse(&source, None)
            .expect("parser has a language and no cancellation");
        ParsedGo {
            path: path.into(),
            source,
            tree,
        }
    }

    /// Edit a copy of the previous CST before reusing it for the new UTF-8 snapshot.
    pub fn reparse(&mut self, parsed: &mut ParsedGo, source: impl Into<String>) {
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

impl ParsedGo {
    pub fn tree(&self) -> &Tree {
        &self.tree
    }
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn lower(&self) -> ModuleIr {
        lower::module(&self.path, &self.source, self.tree.root_node())
    }
}

pub fn lower_go(path: &str, source: &str) -> ModuleIr {
    GoFrontend::new().parse(path, source).lower()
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
impl Frontend for GoFrontend {
    fn lower(&mut self, input: Input<'_>) -> Result<Lowered, Vec<ValidationError>> {
        if input.dialect != Dialect::Go {
            return Ok(Lowered::Excluded("unsupported dialect".into()));
        }
        let module = self.parse(input.path, input.source).lower();
        module.validate()?;
        Ok(Lowered::Module(module))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sci_ir::SCHEMA_VERSION_V2;

    #[test]
    fn parses_supported_dialects() {
        let mut frontend = GoFrontend::new();
        for (dialect, path, source) in [
            (Dialect::Go, "main.go", "package main\nfunc main() {}\n"),
            (
                Dialect::Go,
                "sum.go",
                "package math\nfunc sum(a, b int) int { return a + b }\n",
            ),
        ] {
            let input = Input {
                dialect,
                path,
                source,
            };
            let Lowered::Module(module) = frontend.lower(input).unwrap() else {
                panic!("unexpected exclusion for {path}");
            };
            assert_eq!(module.schema_version, SCHEMA_VERSION_V2);
            assert_eq!(module.language, dialect.language());
            assert_eq!(module.files[0].path, path);
            assert_eq!(
                module.files[0].digest,
                blake3::hash(source.as_bytes()).to_hex().as_str()
            );
            module.validate().unwrap();
        }
    }
}
