//! What differs between languages, as data. The interpreter has one opcode per
//! operation and asks this table.
use sci_uast::Lang;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Truth {
    /// Empty containers, zero and null are false.
    Empty,
    /// JavaScript: zero, `""`, null, undefined, NaN; containers are true.
    Scalars,
    /// PHP: like `Empty`, and `"0"`.
    Php,
    /// Ruby: only nil and false.
    NilFalse,
    /// Zero and null (C, C++), or a real boolean.
    Zero,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    Raise,
    Undefined,
    Null,
    /// Go maps, C++ `operator[]`.
    Zero,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Char,
    Utf16,
    Byte,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    Big,
    /// Every number is a double.
    Double,
    Wrap(u32),
    Panic(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub lang: Lang,
    /// `7 / 2` on integers is 3.5.
    pub div_float: bool,
    /// `-7 / 2` rounds down, and `%` takes the sign of the divisor.
    pub floor: bool,
    pub truth: Truth,
    pub miss_index: Miss,
    pub miss_key: Miss,
    pub negative_index: bool,
    pub unit: Unit,
    /// `s[i]` is a number.
    pub char_is_int: bool,
    pub overflow: Overflow,
    /// `a && b` gives one of its operands.
    pub logic_value: bool,
    /// `let` in a block is not seen after it.
    pub block_scope: bool,
    /// A name assigned in a function is local to it.
    pub assign_local: bool,
    /// Cases run into the next one without a `break`.
    pub fall_through: bool,
    /// `==` converts between strings and numbers.
    pub loose_eq: bool,
    /// Containers compare by address.
    pub identity_eq: bool,
    /// Reading `s + 1` as text concatenation.
    pub concat_any: bool,
}

pub fn of(lang: Lang) -> Rules {
    use Lang::*;
    let js = matches!(lang, JavaScript | TypeScript);
    Rules {
        lang,
        div_float: matches!(lang, Python | Php) || js,
        floor: matches!(lang, Python | Ruby),
        truth: match lang {
            Python => Truth::Empty,
            Php => Truth::Php,
            Ruby => Truth::NilFalse,
            JavaScript | TypeScript => Truth::Scalars,
            _ => Truth::Zero,
        },
        miss_index: match lang {
            Ruby | Php => Miss::Null,
            JavaScript | TypeScript => Miss::Undefined,
            _ => Miss::Raise,
        },
        miss_key: match lang {
            Ruby | Php | Java | Kotlin | Swift => Miss::Null,
            JavaScript | TypeScript => Miss::Undefined,
            Go | Cpp => Miss::Zero,
            _ => Miss::Raise,
        },
        // C#: `^1` is read as `-1` by its adapter, so it counts from the end.
        negative_index: matches!(lang, Python | Ruby | CSharp),
        unit: match lang {
            Python | Ruby | Swift => Unit::Char,
            JavaScript | TypeScript | CSharp | Java | Kotlin => Unit::Utf16,
            _ => Unit::Byte,
        },
        char_is_int: matches!(lang, C | Cpp | Go),
        overflow: match lang {
            Python | Ruby => Overflow::Big,
            JavaScript | TypeScript => Overflow::Double,
            Php | Go => Overflow::Wrap(64),
            Rust | Swift => Overflow::Panic(64),
            C | Cpp | CSharp | Java | Kotlin => Overflow::Wrap(32),
        },
        logic_value: matches!(lang, Python | Ruby) || js,
        block_scope: !matches!(lang, Python | Ruby | Php),
        assign_local: matches!(lang, Python | Ruby | Php),
        fall_through: matches!(lang, C | Cpp | Php | CSharp | Java) || js,
        loose_eq: matches!(lang, Php),
        identity_eq: js || matches!(lang, CSharp | Java),
        concat_any: js || matches!(lang, CSharp | Java | Kotlin),
    }
}

impl Rules {
    /// The name this language gives to a failure of the machine itself.
    pub fn error(&self, kind: Fail) -> &'static str {
        use Fail::*;
        use Lang::*;
        match (self.lang, kind) {
            (Python, Type) => "TypeError",
            (Python, Null) => "AttributeError",
            (Python | Ruby, Index) => "IndexError",
            (Python | Ruby, Key) => "KeyError",
            (Python, Value) => "ValueError",
            (Python, Zero) => "ZeroDivisionError",
            (Python, Unbound) => "UnboundLocalError",
            (Python, StopIter) => "StopIteration",
            (Python, Assert) => "AssertionError",
            (Ruby, Null) => "NoMethodError",
            (Ruby, Zero) => "ZeroDivisionError",
            (Ruby, Value | Type) => "ArgumentError",
            (Ruby, StopIter) => "StopIteration",
            (JavaScript | TypeScript, Index | Value) => "RangeError",
            (JavaScript | TypeScript, Unbound) => "ReferenceError",
            (JavaScript | TypeScript, _) => "TypeError",
            (CSharp, Null) => "NullReferenceException",
            (CSharp, Index) => "IndexOutOfRangeException",
            (CSharp, Key) => "KeyNotFoundException",
            (CSharp, Zero) => "DivideByZeroException",
            (CSharp, Value) => "FormatException",
            (CSharp, _) => "InvalidOperationException",
            (Java | Kotlin, Null) => "NullPointerException",
            (Java | Kotlin, Index) => "IndexOutOfBoundsException",
            (Java | Kotlin, Key) => "NoSuchElementException",
            (Java | Kotlin, Zero) => "ArithmeticException",
            (Java | Kotlin, Value) => "NumberFormatException",
            (Java | Kotlin, _) => "ClassCastException",
            (Php, Zero) => "DivisionByZeroError",
            (Php, _) => "TypeError",
            _ => "panic",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fail {
    Type,
    Null,
    Index,
    Key,
    Value,
    Zero,
    Unbound,
    StopIter,
    Assert,
}

/// Does a handler for `caught` stop an exception `raised`? By name, with the
/// built-in hierarchies that real handlers rely on.
pub fn catches(caught: &str, raised: &str) -> bool {
    let last = |s: &str| {
        let s = s.rsplit(['.', ':', '\\']).next().unwrap_or("");
        s.strip_prefix("const").map(str::trim_start).filter(|r| r.starts_with(char::is_uppercase)).unwrap_or(s).trim_end_matches(['&', '*']).to_owned()
    };
    let (caught, raised) = (last(caught), last(raised));
    let is = |names: &[&str]| names.contains(&raised.as_str());
    caught == raised
        || match caught.as_str() {
            "BaseException" | "Throwable" | "..." | "" => true,
            "Exception" | "exception" | "StandardError" | "Error" => {
                !is(&["KeyboardInterrupt", "SystemExit", "GeneratorExit"])
            }
            "LookupError" => is(&["KeyError", "IndexError"]),
            "ArithmeticError" => is(&["ZeroDivisionError", "OverflowError"]),
            "OSError" | "IOError" | "EnvironmentError" => is(&[
                "OSError", "IOError", "EnvironmentError", "FileNotFoundError", "PermissionError",
                "FileExistsError", "NotADirectoryError", "IsADirectoryError", "TimeoutError",
                "ConnectionError", "BrokenPipeError", "ConnectionResetError",
            ]),
            "ImportError" => is(&["ModuleNotFoundError"]),
            "ValueError" => is(&["UnicodeDecodeError", "UnicodeEncodeError", "UnicodeError", "JSONDecodeError"]),
            "NameError" => is(&["UnboundLocalError"]),
            // Java
            "RuntimeException" => is(&[
                "NullPointerException", "IndexOutOfBoundsException", "NoSuchElementException", "ArithmeticException", "NumberFormatException",
                "ClassCastException", "IllegalArgumentException", "IllegalStateException", "UnsupportedOperationException",
                "ArrayIndexOutOfBoundsException", "StringIndexOutOfBoundsException", "ConcurrentModificationException", "UncheckedIOException",
            ]),
            "IllegalArgumentException" => is(&["NumberFormatException"]),
            "ArrayIndexOutOfBoundsException" | "StringIndexOutOfBoundsException" => is(&["IndexOutOfBoundsException"]),
            "IOException" => is(&["FileNotFoundException"]),
            "RuntimeError" => is(&["RecursionError", "NotImplementedError"]),
            _ => false,
        }
}
