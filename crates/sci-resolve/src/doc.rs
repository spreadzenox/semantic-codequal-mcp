//! What the comment above a declaration says about types. The tree drops
//! comments: `read` takes them from the source, and a language that types its
//! code there gives [`Rules::doc`](crate::rules::Rules).
use crate::written::Written;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    /// Type parameters.
    pub vars: Vec<String>,
    pub params: Vec<(String, Written)>,
    pub ret: Option<Written>,
    /// Types of variables; no name when it is the one declared below.
    pub values: Vec<(Option<String>, Written)>,
    /// Bases already in the code, with their type arguments.
    pub bases: Vec<Written>,
    pub mixins: Vec<Written>,
    pub fields: Vec<(String, Written)>,
    pub methods: Vec<Method>,
}

/// A method that only the comment declares.
#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    pub name: String,
    pub of_class: bool,
    /// Name, type, and whether it may be left out.
    pub params: Vec<(String, Option<Written>, bool)>,
    pub ret: Option<Written>,
}

/// The comment that ends right before byte `at`.
pub fn above(source: &str, at: u32) -> Option<&str> {
    let before = source.get(..at as usize)?.trim_end();
    let body = before.strip_suffix("*/")?;
    let start = body.rfind("/*")?;
    before[start..].starts_with("/**").then(|| &before[start..])
}
