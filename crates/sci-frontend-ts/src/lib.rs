//! TypeScript and JavaScript parsing and file-level IR.
//!
//! Supported dialects are TS (`.ts`/`.mts`/`.cts`), TSX, JS (`.js`/`.mjs`/`.cjs`)
//! and JSX. Declaration files are preserved as type-only modules in IR v2: the
//! module carries the file metadata and snapshot digest with an empty function
//! table, because IR v2 has no module-level type declaration table. Excluded
//! paths, minified/bundled artifacts, empty sources and unsupported dialects
//! return [`Lowered::Excluded`].

pub mod exclude;
pub use exclude::{classify_exclusion, ExclusionInfo};
mod lower;
mod scope;
mod type_syntax;
mod types;

use sci_ir::{Dialect, Frontend, Input, Lowered, ValidationError};
use tree_sitter::Parser;

#[derive(Default)]
pub struct TypeScriptFrontend {
    parser: Parser,
}

pub use tree_sitter::{InputEdit, Point, Tree};

#[derive(Clone, Debug)]
pub struct ParsedTypeScript {
    path: String,
    dialect: Dialect,
    source: String,
    tree: Tree,
    recovered: bool,
}

fn grammar(dialect: Dialect) -> Option<tree_sitter::Language> {
    Some(
        match dialect {
            Dialect::Ts => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
            Dialect::Tsx => tree_sitter_typescript::LANGUAGE_TSX,
            Dialect::Js | Dialect::Jsx => tree_sitter_javascript::LANGUAGE,
            _ => return None,
        }
        .into(),
    )
}

impl TypeScriptFrontend {
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse any supported dialect, even if excluded from executable indexing.
    pub fn parse(&mut self, input: Input<'_>) -> Option<ParsedTypeScript> {
        self.parse_using(input, None)
    }

    fn parse_using(&mut self, input: Input<'_>, old: Option<&Tree>) -> Option<ParsedTypeScript> {
        self.parser
            .set_language(&grammar(input.dialect)?)
            .expect("workspace pins compatible grammars");
        let tree = self.parser.parse(input.source, old)?;
        let retry = if tree.root_node().has_error()
            && matches!(input.dialect, Dialect::Ts | Dialect::Tsx)
        {
            type_syntax::retry(&mut self.parser, input.source, tree.root_node())
        } else {
            None
        };
        Some(ParsedTypeScript {
            path: input.path.into(),
            dialect: input.dialect,
            source: input.source.into(),
            recovered: retry.is_some(),
            tree: retry.unwrap_or(tree),
        })
    }

    /// Returns false for unsupported input, leaving the snapshot intact.
    pub fn reparse(&mut self, parsed: &mut ParsedTypeScript, input: Input<'_>) -> bool {
        // Only reuse a tree parsed from the original bytes.
        let old =
            (!parsed.recovered && grammar(parsed.dialect) == grammar(input.dialect)).then(|| {
                let mut tree = parsed.tree.clone();
                tree.edit(&changed_range(&parsed.source, input.source));
                tree
            });
        let Some(next) = self.parse_using(input, old.as_ref()) else {
            return false;
        };
        *parsed = next;
        true
    }
}

impl ParsedTypeScript {
    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// Declaration files keep the CST for type consumers and only file metadata
    /// in IR v2, which has no module-level type declaration table.
    pub fn lower(&self) -> Result<Lowered, Vec<ValidationError>> {
        if let Some(info) = classify_exclusion(&self.path, &self.source) {
            return Ok(Lowered::Excluded(info.reason));
        }
        if self.source.trim().is_empty() {
            return Ok(Lowered::Excluded("empty source".into()));
        }
        self.lower_checked()
    }
    fn lower_checked(&self) -> Result<Lowered, Vec<ValidationError>> {
        let module = lower::module(
            Input {
                path: &self.path,
                source: &self.source,
                dialect: self.dialect,
            },
            self.tree.root_node(),
        );
        module.validate()?;
        Ok(Lowered::Module(module))
    }
}

impl Frontend for TypeScriptFrontend {
    fn lower(&mut self, input: Input<'_>) -> Result<Lowered, Vec<ValidationError>> {
        if let Some(info) = classify_exclusion(input.path, input.source) {
            return Ok(Lowered::Excluded(info.reason));
        }
        if input.source.trim().is_empty() {
            return Ok(Lowered::Excluded("empty source".into()));
        }
        let Some(parsed) = self.parse(input) else {
            return Ok(Lowered::Excluded(
                "unsupported dialect or unavailable tree".into(),
            ));
        };
        parsed.lower_checked()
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
    use sci_ir::SCHEMA_VERSION_V2;

    #[test]
    fn parses_supported_dialects() {
        let mut frontend = TypeScriptFrontend::new();
        for (dialect, path, source) in [
            (Dialect::Ts, "main.ts", "const x: number = 1;"),
            (Dialect::Tsx, "main.tsx", "const x: JSX.Element = <div />;"),
            (Dialect::Js, "main.js", "const x = () => 1;"),
            (Dialect::Jsx, "main.jsx", "const x = <div />;"),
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
