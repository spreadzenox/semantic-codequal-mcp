//! C and C++: read and linked apart from the other languages, because what a
//! name means depends on includes, overloads and template arguments.
pub mod form;
pub mod link;
pub mod read;

use crate::rules::{Bare, Rules, BASE};
use sci_uast::Lang;

pub const RULES: Rules = Rules {
    lang: Lang::C,
    shared_module: true,
    bare_import: Bare::Star,
    builtins: "c",
    natives: [
        "c.string",
        "c.int",
        "c.double",
        "c.bool",
        "c.bytes",
        "c.array",
        "std.map",
        "std.set",
        "c.generator",
        "std.function",
    ],
    ..BASE
};

pub const CPP: Rules = Rules {
    lang: Lang::Cpp,
    implicit_this: true,
    ..RULES
};
