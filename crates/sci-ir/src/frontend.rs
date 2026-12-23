use crate::{Language, ModuleIr, ValidationError};
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dialect {
    Py,
    Ts,
    Tsx,
    Js,
    Jsx,
    Go,
    Rs,
}

impl Dialect {
    pub fn from_path(path: &str) -> Option<Self> {
        Some(match Path::new(path).extension()?.to_str()? {
            "py" => Self::Py,
            "ts" | "mts" | "cts" => Self::Ts,
            "tsx" => Self::Tsx,
            "js" | "mjs" | "cjs" => Self::Js,
            "jsx" => Self::Jsx,
            "go" => Self::Go,
            "rs" => Self::Rs,
            _ => return None,
        })
    }

    pub fn language(self) -> Language {
        match self {
            Self::Py => Language::Python,
            Self::Ts | Self::Tsx => Language::TypeScript,
            Self::Js | Self::Jsx => Language::JavaScript,
            Self::Go => Language::Go,
            Self::Rs => Language::Rust,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
    pub path: &'a str,
    pub source: &'a str,
    pub dialect: Dialect,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Lowered {
    Module(ModuleIr),
    Excluded(String),
}

pub trait Frontend {
    fn lower(&mut self, input: Input<'_>) -> Result<Lowered, Vec<ValidationError>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SCHEMA_VERSION, SCHEMA_VERSION_V2};

    #[test]
    fn dialects_and_wire_names() {
        for (extensions, dialect, language) in [
            ("py", Dialect::Py, "python"),
            ("ts mts cts", Dialect::Ts, "typescript"),
            ("tsx", Dialect::Tsx, "typescript"),
            ("js mjs cjs", Dialect::Js, "javascript"),
            ("jsx", Dialect::Jsx, "javascript"),
            ("go", Dialect::Go, "go"),
            ("rs", Dialect::Rs, "rust"),
        ] {
            for ext in extensions.split_whitespace() {
                assert_eq!(
                    Dialect::from_path(&format!("pkg/index.{ext}")),
                    Some(dialect)
                );
            }
            assert_eq!(serde_json::to_value(dialect.language()).unwrap(), language);
        }
        assert_eq!(Dialect::from_path("index.d.ts"), Some(Dialect::Ts));
        assert_eq!(Dialect::from_path("src.js/index"), None);
        assert_eq!(Dialect::from_path("index.py.txt"), None);
    }

    #[test]
    fn accepts_only_known_schemas() {
        assert_eq!((SCHEMA_VERSION, SCHEMA_VERSION_V2), (1, 2));
        for schema_version in 0..=3 {
            let module = ModuleIr {
                schema_version,
                language: Language::Python,
                files: vec![],
                functions: vec![],
            };
            assert_eq!(module.validate().is_ok(), matches!(schema_version, 1 | 2));
        }
    }
}
