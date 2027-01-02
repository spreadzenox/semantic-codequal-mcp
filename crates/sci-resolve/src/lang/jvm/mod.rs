//! Java and Kotlin: read and linked apart from the other languages, and
//! together, because the files of one call those of the other. Their compilers
//! write the answer down: every value has a type, an overload is chosen by the
//! types of its arguments, the type of a lambda comes from whoever takes it.
//! `link` does the small part of that work that names the target of a call;
//! what it cannot tell stays unknown, or one of the overloads that remain.
pub mod form;
pub mod link;
pub mod read;

use crate::rules::{Bare, Rules, BASE};
use sci_uast::{flag, Lang};

/// On a function of a compiled library: only the classes below its own may call
/// it. The tree has no word for it, and this one says nothing of a function.
pub(crate) const PROTECTED: u16 = flag::INCLUSIVE;

pub const RULES: Rules = Rules {
    lang: Lang::Java,
    implicit_this: true,
    fixed_types: true,
    shared_module: true,
    bare_import: Bare::Last,
    builtins: "java.lang",
    natives: [
        "java.lang.String",
        "java.lang.Integer",
        "java.lang.Double",
        "java.lang.Boolean",
        "java.lang.Byte",
        "java.util.List",
        "java.util.Map",
        "java.util.Set",
        "java.util.Iterator",
        "java.lang.Runnable",
    ],
    implements: "implements",
    ..BASE
};
