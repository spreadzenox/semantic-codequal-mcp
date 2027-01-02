//! What the writer must know of a language. Data only: a new language is a new
//! line of the table, not a new way to write.
use sci_uast::{Lang, Op};

pub struct Facts {
    /// How a method names another one of the same object, and of the same class
    /// when there is no object. The receiver parameter, where the language has
    /// one, is used instead of `this`.
    pub this: &'static str,
    pub class: &'static str,
    /// `{private}`, `{name}`, `{params}`, `{result}`.
    pub function: &'static str,
    pub method: &'static str,
    pub static_method: &'static str,
    pub close: &'static str,
    /// `{name}`, `{type}`. Without types, `{name}` alone.
    pub param: &'static str,
    pub result: &'static str,
    /// A parameter that may be left out: `{param}`, `{value}`.
    pub default: Option<&'static str>,
    /// An argument given by the name of its parameter.
    pub named: Option<&'static str>,
    /// Several values, returned and received: `{}` holds the list.
    pub tuple: Option<(&'static str, &'static str)>,
    /// Receives a new variable, and one that exists.
    pub bind: (&'static str, &'static str),
    pub end: &'static str,
    /// Types must be written, or the file does not compile.
    pub typed: bool,
    pub types: fn(Op) -> Option<&'static str>,
    /// A function is seen above the line that declares it.
    pub hoisted: bool,
    /// Between a function and what follows.
    pub gap: &'static str,
    pub comment: &'static str,
}

const SCRIPT: Facts = Facts {
    this: "this.",
    class: "this.",
    function: "{async}function {name}({params}){result} {",
    method: "{async}{name}({params}){result} {",
    static_method: "static {async}{name}({params}){result} {",
    close: "}",
    param: "{name}: {type}",
    result: ": {type}",
    default: Some("{name} = {value}"),
    named: None,
    tuple: Some(("[{}]", "[{}]")),
    bind: ("const {} = ", "{} = "),
    end: ";",
    typed: false,
    types: |_| None,
    hoisted: true,
    gap: "\n",
    comment: "//",
};

const C: Facts = Facts {
    this: "",
    class: "",
    function: "static {result} {name}({params}) {",
    method: "",
    static_method: "",
    param: "{type} {name}",
    result: "{type}",
    default: None,
    tuple: None,
    bind: ("{type} {} = ", "{} = "),
    typed: true,
    types: |op| match op {
        Op::Str => Some("const char *"),
        Op::Int => Some("int"),
        _ => None,
    },
    hoisted: false,
    ..SCRIPT
};

pub fn facts(lang: Lang) -> &'static Facts {
    match lang {
        Lang::Python => &Facts {
            this: "self.",
            class: "cls.",
            function: "{async}def {name}({params}){result}:",
            method: "{async}def {name}({params}){result}:",
            static_method: "@staticmethod\n{indent}{async}def {name}({params}){result}:",
            close: "",
            result: " -> {type}",
            named: Some("{name}={value}"),
            tuple: Some(("{}", "{}")),
            bind: ("{} = ", "{} = "),
            end: "",
            hoisted: false,
            gap: "\n\n",
            comment: "#",
            ..SCRIPT
        },
        Lang::JavaScript => &SCRIPT,
        Lang::TypeScript => &Facts {
            method: "private {async}{name}({params}){result} {",
            static_method: "private static {async}{name}({params}){result} {",
            typed: true,
            types: |op| match op {
                Op::Str => Some("string"),
                Op::Int | Op::Float => Some("number"),
                Op::Bool => Some("boolean"),
                _ => None,
            },
            ..SCRIPT
        },
        Lang::Go => &Facts {
            this: "",
            class: "",
            function: "func {name}({params}){result} {",
            method: "func ({receiver}) {name}({params}){result} {",
            param: "{name} {type}",
            result: " {type}",
            default: None,
            tuple: Some(("{}", "{}")),
            bind: ("{} := ", "{} = "),
            end: "",
            typed: true,
            types: |op| match op {
                Op::Str => Some("string"),
                Op::Int => Some("int"),
                Op::Bool => Some("bool"),
                _ => None,
            },
            ..SCRIPT
        },
        Lang::Rust => &Facts {
            this: "self.",
            class: "Self::",
            function: "{async}fn {name}({params}){result} {",
            method: "{async}fn {name}({params}){result} {",
            static_method: "{async}fn {name}({params}){result} {",
            result: " -> {type}",
            default: None,
            tuple: Some(("({})", "({})")),
            bind: ("let {} = ", "{} = "),
            typed: true,
            types: |op| match op {
                Op::Str => Some("&str"),
                Op::Bool => Some("bool"),
                _ => None,
            },
            ..SCRIPT
        },
        Lang::C => &C,
        Lang::Cpp => &Facts { default: Some("{name} = {value}"), ..C },
        Lang::Swift => &Facts {
            this: "self.",
            class: "Self.",
            function: "private func {name}({params}){result} {",
            method: "private func {name}({params}){result} {",
            static_method: "private static func {name}({params}){result} {",
            param: "_ {name}: {type}",
            result: " -> {type}",
            default: None,
            tuple: Some(("({})", "({})")),
            bind: ("let {} = ", "{} = "),
            end: "",
            typed: true,
            types: |op| match op {
                Op::Int => Some("Int"),
                Op::Str => Some("String"),
                Op::Bool => Some("Bool"),
                Op::Float => Some("Double"),
                _ => None,
            },
            ..SCRIPT
        },
        Lang::CSharp => &Facts {
            this: "",
            function: "",
            method: "private {async}{result} {name}({params})\n{indent}{",
            static_method: "private static {async}{result} {name}({params})\n{indent}{",
            default: Some("{name} = {value}"),
            named: Some("{name}: {value}"),
            bind: ("var {} = ", "{} = "),
            tuple: Some(("({})", "({})")),
            hoisted: true,
            types: |op| match op {
                Op::Str => Some("string"),
                Op::Int => Some("int"),
                Op::Bool => Some("bool"),
                Op::Char => Some("char"),
                _ => None,
            },
            ..C
        },
        Lang::Java => &Facts {
            this: "",
            function: "",
            method: "private {result} {name}({params}) {",
            static_method: "private static {result} {name}({params}) {",
            param: "{type} {name}",
            result: "{type}",
            default: None,
            named: None,
            tuple: None,
            bind: ("{type} {} = ", "{} = "),
            typed: true,
            hoisted: true,
            types: |op| match op {
                Op::Str => Some("String"), Op::Int => Some("int"),
                Op::Bool => Some("boolean"), Op::Char => Some("char"), _ => None,
            },
            ..C
        },
        Lang::Kotlin => &Facts {
            this: "",
            class: "",
            function: "private {async}fun {name}({params}){result} {",
            method: "private {async}fun {name}({params}){result} {",
            static_method: "private {async}fun {name}({params}){result} {",
            default: Some("{param} = {value}"),
            named: Some("{name} = {value}"),
            tuple: None,
            bind: ("val {} = ", "{} = "),
            end: "",
            typed: true,
            types: |op| match op {
                Op::Str => Some("String"),
                Op::Int => Some("Int"),
                Op::Bool => Some("Boolean"),
                Op::Char => Some("Char"),
                _ => None,
            },
            ..SCRIPT
        },
        Lang::Ruby => &Facts {
            this: "",
            class: "",
            function: "def {name}({params})",
            method: "def {name}({params})",
            static_method: "def self.{name}({params})",
            close: "end",
            tuple: Some(("[{}]", "{}")),
            bind: ("{} = ", "{} = "),
            end: "",
            hoisted: false,
            comment: "#",
            ..SCRIPT
        },
        Lang::Php => &Facts {
            this: "$this->",
            class: "self::",
            function: "function {name}({params}){result}\n{indent}{",
            method: "private function {name}({params}){result}\n{indent}{",
            static_method: "private static function {name}({params}){result}\n{indent}{",
            param: "{type} {name}",
            bind: ("{} = ", "{} = "),
            ..SCRIPT
        },
    }
}
