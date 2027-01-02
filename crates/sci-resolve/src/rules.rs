//! What differs between languages when a name is looked up. Data only: a new
//! language is a new constant, not a new code path.
use crate::doc::Doc;
use crate::lang;
use crate::written::Written;
use sci_uast::Lang;
use std::collections::HashSet;

/// What `import a.b` without a list of names binds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bare {
    /// `a` (Python)
    First,
    /// `b` (Go, PHP)
    Last,
    /// Every name of the module (C#, C, Ruby)
    Star,
    /// Nothing (a script run for its effects)
    Nothing,
}

/// What the targets of a for-each loop receive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Each {
    /// `for a, b in xs` unpacks the element.
    Unpack,
    /// `for i, v := range xs`: two targets are the index and the element, one is the index.
    IndexFirst,
    /// `foreach (xs as $k => $v)`: two targets are the key and the element, one is the element.
    KeyValue,
}

#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub lang: Lang,
    /// A declaration lives until the end of its block, not of its function.
    pub block_scope: bool,
    /// Assigning to an unknown name declares it.
    pub assign_declares: bool,
    /// A free name inside a method may be a member of its class.
    pub implicit_this: bool,
    /// The first parameter of a method is the receiver.
    pub self_param: bool,
    /// Files of one module see each other's names without importing them.
    pub shared_module: bool,
    /// A variable has the type of its declaration, whatever is assigned to it
    /// later, and exists from that declaration on.
    pub fixed_types: bool,
    /// `with x as y` gives `y` what `x` hands over, not `x` itself.
    pub enters: bool,
    pub bare_import: Bare,
    pub each: Each,
    /// Method that builds an object; the name of the class counts as well.
    pub constructors: &'static [&'static str],
    /// Module whose names need no import.
    pub builtins: &'static str,
    /// Qualified classes of the literals and containers:
    /// str, int, float, bool, bytes, list, map, set, generator, function.
    pub natives: [&'static str; 10],
    /// Module and name of the classes a value of unknown type is most often of.
    pub usual: &'static [(&'static str, &'static str)],
    /// Variables and fields are spelled `$x`: never taken for a function or a class.
    pub sigil: bool,
    /// Among several parents, a class still comes before its own (C3).
    pub linear: bool,
    /// A member that the declared class lacks and one class below it has is that one.
    pub narrows: bool,
    /// A name missing from a known namespace belongs to a library that adds to it.
    pub open_modules: bool,
    /// Imports are seen by their own file only.
    pub private_imports: bool,
    /// Code inside `A.B` also sees the names of `A`.
    pub outer_spaces: bool,
    /// A method without types has those of the method it overrides.
    pub inherits_types: bool,
    /// `STRLEN` is `strlen`: names of functions, methods and classes have no case.
    pub folds: bool,
    /// `if (!$x instanceof T) return;` proves something for what follows.
    pub guards: bool,
    /// Word before the interfaces of a class: they promise methods, they do not give any.
    pub implements: &'static str,
    /// Methods that make an object callable, iterable, indexable.
    pub invoke: &'static str,
    pub iterate: &'static [&'static str],
    pub index: &'static str,
    /// Methods that answer for those a class does not have: on objects, on the class.
    pub any_member: &'static [&'static str],
    /// Reads the comment above a declaration.
    pub doc: Option<fn(&str) -> Doc>,
    /// Qualified module name of a file, among all the files of the project.
    pub module_of: fn(&str, &HashSet<&str>) -> String,
    /// Reads a type as this language spells it.
    pub written: fn(&str) -> Written,
    /// Files of an installed package that may be this module, best first.
    pub places: fn(&str) -> Vec<String>,
    /// Modules that `written` may name when module `.0` of file `.1` imports it, best first.
    pub candidates: fn(&str, &str, &str) -> Vec<String>,
}

pub(crate) const BASE: Rules = Rules {
    lang: Lang::Python,
    block_scope: true,
    assign_declares: false,
    implicit_this: false,
    self_param: false,
    shared_module: false,
    fixed_types: false,
    enters: false,
    bare_import: Bare::Nothing,
    each: Each::Unpack,
    constructors: &[],
    builtins: "",
    natives: [""; 10],
    usual: &[],
    sigil: false,
    linear: false,
    narrows: false,
    open_modules: false,
    private_imports: false,
    outer_spaces: true,
    inherits_types: false,
    folds: false,
    guards: false,
    implements: "",
    invoke: "__call__",
    iterate: &["__iter__"],
    index: "__getitem__",
    any_member: &[],
    doc: None,
    module_of: |_, _| String::new(),
    written: crate::written::parse,
    places: |_| Vec::new(),
    candidates: |_, _, written| vec![written.to_owned()],
};

pub fn of(lang: Lang) -> Rules {
    match lang {
        Lang::Python => lang::python::RULES,
        Lang::TypeScript => lang::script::RULES,
        Lang::JavaScript => Rules {
            lang,
            ..lang::script::RULES
        },
        Lang::Go => lang::go::RULES,
        Lang::Rust => lang::rust::RULES,
        Lang::C => lang::c::RULES,
        Lang::Cpp => lang::c::CPP,
        Lang::Swift => lang::swift::RULES,
        Lang::CSharp => lang::csharp::RULES,
        Lang::Java | Lang::Kotlin => lang::jvm::RULES,
        Lang::Ruby => lang::ruby::RULES,
        Lang::Php => lang::php::RULES,
    }
}
