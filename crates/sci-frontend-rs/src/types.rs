//! Item table, type model and call-target inference.

use crate::scope::{children, text};
use sci_ir::FnId;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// A deliberately small static type model. Anything not proven is `Unknown`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Ty {
    Unknown,
    Unit,
    Never,
    Prim(String),
    Ref {
        mutable: bool,
        inner: Box<Ty>,
    },
    Ptr(Box<Ty>),
    /// A struct, enum or union declared in this file (qualified path).
    Local(String),
    /// A type parameter or `impl Trait` argument with its trait bounds.
    Generic {
        name: String,
        bounds: Vec<String>,
    },
    /// `dyn Trait` objects.
    Dyn(Vec<String>),
    /// A type from another crate (or the standard library).
    External {
        path: String,
        args: Vec<Ty>,
    },
    Tuple(Vec<Ty>),
    Array(Box<Ty>),
}

pub(crate) const INTERIOR: &[&str] = &[
    "Cell",
    "RefCell",
    "Mutex",
    "RwLock",
    "OnceCell",
    "OnceLock",
    "UnsafeCell",
    "LazyCell",
    "LazyLock",
];

impl Ty {
    pub fn atom(&self) -> Option<String> {
        Some(match self {
            Self::Unknown => return None,
            Self::Unit => "()".into(),
            Self::Never => "!".into(),
            Self::Prim(name) => name.clone(),
            Self::Ref { mutable, inner } => {
                format!("&{}{}", if *mutable { "mut " } else { "" }, inner.atom()?)
            }
            Self::Ptr(inner) => format!("*{}", inner.atom()?),
            Self::Local(path) => path.clone(),
            Self::Generic { .. } | Self::Dyn(_) => return None,
            Self::External { path, args } => {
                if args.is_empty() {
                    path.clone()
                } else {
                    let inner: Option<Vec<_>> = args.iter().map(Ty::atom).collect();
                    format!("{path}<{}>", inner?.join(", "))
                }
            }
            Self::Tuple(items) => {
                let inner: Option<Vec<_>> = items.iter().map(Ty::atom).collect();
                format!("({})", inner?.join(", "))
            }
            Self::Array(inner) => format!("[{}]", inner.atom()?),
        })
    }

    /// Strip references (auto-deref for method lookup).
    pub fn deref(&self) -> &Ty {
        match self {
            Self::Ref { inner, .. } => inner.deref(),
            other => other,
        }
    }

    pub fn head(&self) -> Option<&str> {
        match self.deref() {
            Self::External { path, .. } => path.rsplit("::").next(),
            _ => None,
        }
    }

    pub fn interior(&self) -> Option<&str> {
        let head = self.head()?;
        if INTERIOR.contains(&head) || head.starts_with("Atomic") {
            return Some(head);
        }
        // Shared ownership of an interior-mutable cell keeps the cell visible.
        if matches!(head, "Rc" | "Arc") {
            if let Self::External { args, .. } = self.deref() {
                return args.first().and_then(Ty::interior);
            }
        }
        None
    }

    pub fn is_bool(&self) -> bool {
        matches!(self, Self::Prim(name) if name == "bool")
    }

    pub fn is_integer(&self) -> bool {
        matches!(self, Self::Prim(name) if name.starts_with(['i', 'u']) || name == "{integer}")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Receiver {
    None,
    Value,
    Ref,
    RefMut,
}

pub(crate) struct TypeDef<'tree> {
    pub kind: &'static str,
    pub module: Vec<String>,
    pub copy: bool,
    pub fields: BTreeMap<String, Node<'tree>>,
    pub alias: Option<Node<'tree>>,
    pub drop_fn: Option<FnId>,
}

pub(crate) struct TraitDef {
    pub methods: BTreeMap<String, Option<FnId>>,
}

pub(crate) struct ImplDef<'tree> {
    pub node: Node<'tree>,
    pub module: Vec<String>,
    pub self_path: Option<String>,
    pub trait_path: Option<String>,
    pub methods: BTreeMap<String, FnId>,
    pub generic: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UseEntry {
    /// The bound name, or `*` for a glob import.
    pub alias: String,
    pub path: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Resolved {
    Fn(FnId),
    Type(String),
    Trait(String),
    Variant(String, String),
    Const(String, bool),
    Module(String),
    Macro(String),
    External(String),
}

pub(crate) struct Items<'tree> {
    pub source: &'tree str,
    pub fns: BTreeMap<String, FnId>,
    pub types: BTreeMap<String, TypeDef<'tree>>,
    pub traits: BTreeMap<String, TraitDef>,
    pub impls: Vec<ImplDef<'tree>>,
    pub uses: BTreeMap<String, Vec<UseEntry>>,
    pub mods: BTreeSet<String>,
    /// const/static path -> (is static mut, type node)
    pub consts: BTreeMap<String, (bool, Option<Node<'tree>>)>,
    pub macros: BTreeSet<String>,
    pub variants: BTreeMap<String, BTreeSet<String>>,
}

pub(crate) const PRIMS: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32",
    "f64", "bool", "char", "str",
];

/// Names that the Rust prelude brings into scope from the standard library.
const PRELUDE: &[&str] = &[
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "Vec",
    "String",
    "Box",
    "ToString",
    "ToOwned",
    "Clone",
    "Copy",
    "Default",
    "Drop",
    "Fn",
    "FnMut",
    "FnOnce",
    "Iterator",
    "IntoIterator",
    "Extend",
    "From",
    "Into",
    "TryFrom",
    "TryInto",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "AsRef",
    "AsMut",
    "Send",
    "Sync",
    "Sized",
    "drop",
];

pub(crate) fn join(path: &[String]) -> String {
    path.join("::")
}

/// Split a path expression into plain segments, dropping generic arguments.
pub(crate) fn segments(node: Node<'_>, source: &str) -> Vec<String> {
    match node.kind() {
        "scoped_identifier" | "scoped_type_identifier" => {
            let mut parts = node
                .child_by_field_name("path")
                .map(|path| segments(path, source))
                .unwrap_or_default();
            if let Some(name) = node.child_by_field_name("name") {
                parts.push(text(name, source).to_owned());
            }
            parts
        }
        "generic_type" | "generic_type_with_turbofish" | "generic_function" => node
            .child_by_field_name("type")
            .or_else(|| node.child_by_field_name("function"))
            .map(|inner| segments(inner, source))
            .unwrap_or_default(),
        "bracketed_type" => vec![text(node, source).to_owned()],
        _ => vec![text(node, source).to_owned()],
    }
}

impl<'tree> Items<'tree> {
    fn local_item(&self, path: &str) -> Option<Resolved> {
        if let Some(&id) = self.fns.get(path) {
            return Some(Resolved::Fn(id));
        }
        if self.types.contains_key(path) {
            return Some(Resolved::Type(path.to_owned()));
        }
        if self.traits.contains_key(path) {
            return Some(Resolved::Trait(path.to_owned()));
        }
        if let Some((is_mut, _)) = self.consts.get(path) {
            return Some(Resolved::Const(path.to_owned(), *is_mut));
        }
        if self.mods.contains(path) {
            return Some(Resolved::Module(path.to_owned()));
        }
        if let Some((owner, variant)) = path.rsplit_once("::") {
            if self
                .variants
                .get(owner)
                .is_some_and(|variants| variants.contains(variant))
            {
                return Some(Resolved::Variant(owner.to_owned(), variant.to_owned()));
            }
        }
        None
    }

    /// Resolve the first segment of a path relative to a lexical item scope.
    fn resolve_head(&self, scope: &[String], module: &[String], head: &str) -> Option<Vec<String>> {
        match head {
            "crate" => return Some(vec!["crate".into()]),
            "self" => return Some(module.to_vec()),
            "super" => {
                let mut parent = module.to_vec();
                if parent.len() > 1 {
                    parent.pop();
                }
                return Some(parent);
            }
            _ => {}
        }
        // Lexically enclosing item scopes (nested fns), innermost first.
        for depth in (module.len()..=scope.len()).rev() {
            let mut candidate = scope[..depth].to_vec();
            candidate.push(head.to_owned());
            if self.local_item(&join(&candidate)).is_some() {
                return Some(candidate);
            }
        }
        for entry in self.uses.get(&join(module)).into_iter().flatten() {
            if entry.alias == head {
                return Some(self.absolute(module, &entry.path));
            }
        }
        for entry in self.uses.get(&join(module)).into_iter().flatten() {
            if entry.alias == "*" {
                let mut candidate = self.absolute(module, &entry.path);
                candidate.push(head.to_owned());
                if self.local_item(&join(&candidate)).is_some() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    /// Make a `use` path absolute; paths not rooted in this crate stay external.
    fn absolute(&self, module: &[String], path: &[String]) -> Vec<String> {
        let Some((head, rest)) = path.split_first() else {
            return vec![];
        };
        let mut base = match head.as_str() {
            "crate" => vec!["crate".to_owned()],
            "self" => module.to_vec(),
            "super" => {
                let mut parent = module.to_vec();
                if parent.len() > 1 {
                    parent.pop();
                }
                parent
            }
            _ => {
                let mut local = module.to_vec();
                local.push(head.clone());
                if self.mods.contains(&join(&local)) || self.local_item(&join(&local)).is_some() {
                    local
                } else {
                    vec![head.clone()]
                }
            }
        };
        base.extend(rest.iter().cloned());
        base
    }

    pub fn resolve(
        &self,
        scope: &[String],
        module: &[String],
        path: &[String],
    ) -> Option<Resolved> {
        let (head, rest) = path.split_first()?;
        if let Some(mut base) = self.resolve_head(scope, module, head) {
            base.extend(rest.iter().cloned());
            if base.first().is_some_and(|root| root == "crate") {
                let joined = join(&base);
                if let Some(item) = self.local_item(&joined) {
                    return Some(item);
                }
                // Associated items: `Type::name`.
                if let Some((owner, name)) = joined.rsplit_once("::") {
                    if self.types.contains_key(owner) {
                        return Some(Resolved::Variant(owner.to_owned(), name.to_owned()));
                    }
                }
                return None;
            }
            return Some(Resolved::External(join(&base)));
        }
        if path.len() == 1 && self.macros.contains(head) {
            return Some(Resolved::Macro(head.clone()));
        }
        if PRELUDE.contains(&head.as_str()) {
            return Some(Resolved::External(format!("std::{}", join(path))));
        }
        if path.len() > 1 || head.chars().next().is_some_and(char::is_uppercase) {
            return Some(Resolved::External(join(path)));
        }
        None
    }

    /// Methods available on a local nominal type: inherent first, then trait impls.
    pub fn methods(&self, ty: &str, name: &str) -> Vec<(FnId, Option<String>)> {
        let mut inherent = vec![];
        let mut traits = vec![];
        for imp in self
            .impls
            .iter()
            .filter(|imp| imp.self_path.as_deref() == Some(ty))
        {
            match (&imp.trait_path, imp.methods.get(name)) {
                (None, Some(&id)) => inherent.push((id, None)),
                (Some(tr), Some(&id)) => traits.push((id, Some(tr.clone()))),
                (Some(tr), None) => {
                    if let Some(Some(id)) = self.traits.get(tr).and_then(|t| t.methods.get(name)) {
                        traits.push((*id, Some(tr.clone())));
                    }
                }
                _ => {}
            }
        }
        if inherent.is_empty() {
            traits
        } else {
            inherent
        }
    }

    pub fn is_copy(&self, ty: &Ty) -> Option<bool> {
        match ty {
            Ty::Prim(name) => Some(name != "str"),
            Ty::Unit | Ty::Never | Ty::Ptr(_) => Some(true),
            Ty::Ref { mutable, .. } => Some(!mutable),
            Ty::Local(path) => self.types.get(path).map(|def| def.copy),
            Ty::Tuple(items) => items
                .iter()
                .try_fold(true, |all, item| self.is_copy(item).map(|copy| all && copy)),
            Ty::Array(inner) => self.is_copy(inner),
            Ty::External { .. } => match ty.head() {
                Some(head) if head.starts_with("Atomic") || INTERIOR.contains(&head) => Some(false),
                Some(
                    "Vec" | "String" | "Box" | "Rc" | "Arc" | "HashMap" | "HashSet" | "BTreeMap"
                    | "BTreeSet" | "VecDeque" | "PathBuf" | "OsString",
                ) => Some(false),
                _ => None,
            },
            Ty::Dyn(_) => Some(false),
            Ty::Generic { bounds, .. } => bounds.iter().any(|b| b == "Copy").then_some(true),
            Ty::Unknown => None,
        }
    }

    /// `Some(None)` when dropping has no user-visible effect, `Some(Some(id))`
    /// when a local `Drop` impl runs, `None` when drop glue is not proven.
    pub fn drop_glue(&self, ty: &Ty, depth: usize) -> Option<Option<FnId>> {
        if depth > 8 {
            return None;
        }
        if self.is_copy(ty) == Some(true) || matches!(ty, Ty::Ref { .. }) {
            return Some(None);
        }
        match ty {
            Ty::Local(path) => {
                let def = self.types.get(path)?;
                if let Some(id) = def.drop_fn {
                    return Some(Some(id));
                }
                if def.kind == "enum" {
                    return None;
                }
                for field in def.fields.values() {
                    let field_ty = self.parse_type(*field, &def.module, &def.module, None, &[]);
                    if self.drop_glue(&field_ty, depth + 1)?.is_some() {
                        return None;
                    }
                }
                Some(None)
            }
            Ty::External { args, .. } if ty.head() == Some("String") && args.is_empty() => {
                Some(None)
            }
            Ty::External { args, .. }
                if matches!(ty.head(), Some("Vec" | "Box" | "Option")) && !args.is_empty() =>
            {
                for arg in args {
                    self.drop_glue(arg, depth + 1)?.is_none().then_some(())?;
                }
                Some(None)
            }
            Ty::Tuple(items) => {
                for item in items {
                    self.drop_glue(item, depth + 1)?.is_none().then_some(())?;
                }
                Some(None)
            }
            _ => None,
        }
    }

    pub fn parse_type(
        &self,
        node: Node<'_>,
        scope: &[String],
        module: &[String],
        self_ty: Option<&Ty>,
        generics: &[(String, Vec<String>)],
    ) -> Ty {
        self.parse_type_at(node, scope, module, self_ty, generics, 0)
    }

    fn parse_type_at(
        &self,
        node: Node<'_>,
        scope: &[String],
        module: &[String],
        self_ty: Option<&Ty>,
        generics: &[(String, Vec<String>)],
        depth: usize,
    ) -> Ty {
        // Bounded: type aliases may be (illegally) cyclic in partial sources.
        if depth > 32 {
            return Ty::Unknown;
        }
        let parse = |child: Node<'_>| {
            self.parse_type_at(child, scope, module, self_ty, generics, depth + 1)
        };
        match node.kind() {
            "primitive_type" => Ty::Prim(self.text_of(node)),
            "unit_type" => Ty::Unit,
            "never_type" => Ty::Never,
            "reference_type" => Ty::Ref {
                mutable: children(node).any(|child| child.kind() == "mutable_specifier"),
                inner: Box::new(node.child_by_field_name("type").map_or(Ty::Unknown, parse)),
            },
            "pointer_type" => Ty::Ptr(Box::new(
                node.child_by_field_name("type").map_or(Ty::Unknown, parse),
            )),
            "tuple_type" => Ty::Tuple(children(node).map(parse).collect()),
            "array_type" => Ty::Array(Box::new(
                node.child_by_field_name("element")
                    .map_or(Ty::Unknown, parse),
            )),
            "dynamic_type" => Ty::Dyn(
                node.child_by_field_name("trait")
                    .map_or(vec![], |tr| vec![self.trait_name(tr, scope, module)]),
            ),
            "abstract_type" => Ty::Generic {
                name: "impl".into(),
                bounds: node
                    .child_by_field_name("trait")
                    .map_or(vec![], |tr| vec![self.trait_name(tr, scope, module)]),
            },
            "bounded_type" => Ty::Dyn(
                children(node)
                    .filter(|child| child.kind() != "lifetime")
                    .map(|child| self.trait_name(child, scope, module))
                    .collect(),
            ),
            "type_identifier" | "scoped_type_identifier" | "generic_type" => {
                let path = segments(node, self.source);
                let args: Vec<_> = node
                    .child_by_field_name("type_arguments")
                    .into_iter()
                    .flat_map(children)
                    .filter(|child| !matches!(child.kind(), "lifetime" | "type_binding"))
                    .map(parse)
                    .collect();
                if path.len() == 1 {
                    let name = &path[0];
                    if name == "Self" {
                        return self_ty.cloned().unwrap_or(Ty::Generic {
                            name: "Self".into(),
                            bounds: vec![],
                        });
                    }
                    if PRIMS.contains(&name.as_str()) {
                        return Ty::Prim(name.clone());
                    }
                    if let Some((_, bounds)) = generics.iter().find(|(param, _)| param == name) {
                        return Ty::Generic {
                            name: name.clone(),
                            bounds: bounds.clone(),
                        };
                    }
                }
                match self.resolve(scope, module, &path) {
                    Some(Resolved::Type(local)) => {
                        let def = &self.types[&local];
                        match def.alias {
                            Some(alias) => self.parse_type_at(
                                alias,
                                &def.module,
                                &def.module,
                                None,
                                &[],
                                depth + 8,
                            ),
                            None => Ty::Local(local),
                        }
                    }
                    Some(Resolved::External(path)) => Ty::External { path, args },
                    _ => Ty::External {
                        path: join(&path),
                        args,
                    },
                }
            }
            _ => Ty::Unknown,
        }
    }

    pub fn trait_name(&self, node: Node<'_>, scope: &[String], module: &[String]) -> String {
        let path = segments(node, self.source);
        match self.resolve(scope, module, &path) {
            Some(Resolved::Trait(local)) => local,
            Some(Resolved::External(path)) => path,
            _ => join(&path),
        }
    }

    fn text_of(&self, node: Node<'_>) -> String {
        text(node, self.source).to_owned()
    }
}
