#!/usr/bin/env python3
"""Declarations of the Rust standard library and of popular crates, without bodies.

    rust.py all <out dir> [cache dir]      std/, crates/ (those of rust.tsv) and SOURCES.tsv
    rust.py std <out dir>                  core, alloc, std, proc_macro
    rust.py crates <out dir> [name[@version]...]
    rust.py json <out dir> <file.json[.gz]>...    rustdoc JSON files already on disk

Reads what rustdoc itself says in JSON: the component `rust-docs-json` of the
Rust project (MIT or Apache-2.0) and the files docs.rs builds for every crate.
Each crate becomes a directory of plain Rust files: signatures, public fields
and the first line of each documentation comment. Macros are already expanded,
what cannot be used on stable Rust is left out.
"""
import gzip
import hashlib
import io
import json
import multiprocessing
import re
import shutil
import subprocess
import sys
import tarfile
import time
import urllib.request
from pathlib import Path

# The last nightly of 1.100, the version of the stable toolchain described.
NIGHTLY = "2026-09-25"
URL = f"https://static.rust-lang.org/dist/{NIGHTLY}/rust-docs-json-nightly-x86_64-unknown-linux-gnu.tar.xz"
SHA256 = "09540a16d637eb8d3934dd2539ebefbcbbe02674a367aa8d6329d518237d7d4a"
STD = ["core", "alloc", "std", "proc_macro"]
DOCS = "https://docs.rs/crate/{}/{}/json.gz"
AGENT = {"User-Agent": "declaration-pack-builder/1"}

SKIP_MODULES = {
    "core::core_arch", "core::arch", "core::core_simd", "core::simd", "core::intrinsics", "core::unicode",
    "core::contracts", "std::arch", "std::simd", "std::intrinsics", "std::sys", "std::backtrace_rs", "core::prelude::v1::ambiguous_macros_only",
    "std::prelude::v1::ambiguous_macros_only", "std::std_float", "std::autodiff", "core::autodiff", "core::offload", "std::offload",
}  # fmt: skip
# Traits the compiler proves alone, or that only say how fast something is.
MARKERS = set(
    "Send Sync Unpin UnwindSafe RefUnwindSafe Freeze UnsafeUnpin StructuralPartialEq UseCloned TrustedLen "
    "TrustedStep TrustedFused TrustedRandomAccess TrustedRandomAccessNoCoerce SourceIter InPlaceIterable "
    "InPlaceCollect PinCoerceUnsized DispatchFromDyn CoerceUnsized CoerceShared Reborrow DerefPure ConstParamTy_ "
    "UnsizedConstParamTy Tuple ZeroablePrimitive PinSafePointer CloneToUninit CloneFromCell TrivialClone Destruct".split()
)

# rustdoc leaves out what `alloc` and `std` add to types of `core`, and what is
# declared on `dyn Trait`.
EXTRA = {
    ("core", "any"): """impl dyn ::core::any::Any {
    /// Returns `true` if the inner type is the same as `T`.
    pub fn is<T: ::core::any::Any>(&self) -> bool;
    /// Returns some reference to the inner value if it is of type `T`, or `None` if it isn't.
    pub fn downcast_ref<T: ::core::any::Any>(&self) -> ::core::option::Option<&T>;
    /// Returns some mutable reference to the inner value if it is of type `T`, or `None` if it isn't.
    pub fn downcast_mut<T: ::core::any::Any>(&mut self) -> ::core::option::Option<&mut T>;
}
impl ::core::fmt::Debug for dyn ::core::any::Any {
    fn fmt(&self, f: &mut ::core::fmt::Formatter) -> ::core::fmt::Result {}
}
""",
    ("core", "error"): """impl dyn ::core::error::Error {
    /// Returns `true` if the inner type is the same as `T`.
    pub fn is<T: ::core::error::Error>(&self) -> bool;
    /// Returns some reference to the inner value if it is of type `T`, or `None` if it isn't.
    pub fn downcast_ref<T: ::core::error::Error>(&self) -> ::core::option::Option<&T>;
    /// Returns some mutable reference to the inner value if it is of type `T`, or `None` if it isn't.
    pub fn downcast_mut<T: ::core::error::Error>(&mut self) -> ::core::option::Option<&mut T>;
}
""",
    ("alloc", "boxed"): """impl dyn ::core::error::Error {
    /// Attempts to downcast the box to a concrete type.
    pub fn downcast<T: ::core::error::Error>(self: ::alloc::boxed::Box<Self>) -> ::core::result::Result<::alloc::boxed::Box<T>, ::alloc::boxed::Box<Self>>;
}
""",
    ("alloc", "io", "error"): """impl ::core::io::error::Error {
    /// Creates a new I/O error from a known kind of error as well as an arbitrary error payload.
    pub fn new<E>(kind: ::core::io::error::ErrorKind, error: E) -> ::core::io::error::Error where E: ::core::convert::Into<::alloc::boxed::Box<dyn ::core::error::Error + ::core::marker::Send + ::core::marker::Sync>>;
    /// Creates a new I/O error from an arbitrary error payload.
    pub fn other<E>(error: E) -> ::core::io::error::Error where E: ::core::convert::Into<::alloc::boxed::Box<dyn ::core::error::Error + ::core::marker::Send + ::core::marker::Sync>>;
    /// Consumes the `Error`, returning its inner error (if any).
    pub fn into_inner(self) -> ::core::option::Option<::alloc::boxed::Box<dyn ::core::error::Error + ::core::marker::Send + ::core::marker::Sync>>;
    /// Attempts to downcast the custom boxed error to `E`.
    pub fn downcast<E>(self) -> ::core::result::Result<E, Self> where E: ::core::error::Error;
}
""",
    ("std", "io", "error"): """impl ::core::io::error::Error {
    /// Returns an error representing the last OS error which occurred.
    pub fn last_os_error() -> ::core::io::error::Error;
    /// Creates a new instance of an [`Error`] from a particular OS error code.
    pub fn from_raw_os_error(code: i32) -> ::core::io::error::Error;
}
""",
    ("alloc", "ffi", "c_str"): """impl ::core::ffi::c_str::CStr {
    /// Converts a `CStr` into a `Cow<str>`.
    pub fn to_string_lossy(&self) -> ::alloc::borrow::Cow<str>;
    /// Converts a `Box<CStr>` into a [`CString`] without copying or allocating.
    pub fn into_c_string(self: ::alloc::boxed::Box<Self>) -> ::alloc::ffi::c_str::CString;
}
""",
    ("alloc", "slice"): """impl<T> [T] {
    /// Sorts the slice in ascending order, preserving initial order of equal elements.
    pub fn sort(&mut self) where T: ::core::cmp::Ord;
    /// Sorts the slice in ascending order with a comparison function, preserving initial order of equal elements.
    pub fn sort_by<F>(&mut self, compare: F) where F: ::core::ops::function::FnMut(&T, &T) -> ::core::cmp::Ordering;
    /// Sorts the slice in ascending order with a key extraction function, preserving initial order of equal elements.
    pub fn sort_by_key<K, F>(&mut self, f: F) where F: ::core::ops::function::FnMut(&T) -> K, K: ::core::cmp::Ord;
    /// Sorts the slice in ascending order with a key extraction function, called once per element.
    pub fn sort_by_cached_key<K, F>(&mut self, f: F) where F: ::core::ops::function::FnMut(&T) -> K, K: ::core::cmp::Ord;
    /// Copies `self` into a new `Vec`.
    pub fn to_vec(&self) -> ::alloc::vec::Vec<T> where T: ::core::clone::Clone;
    /// Converts `self` into a vector without clones or allocation.
    pub fn into_vec(self: ::alloc::boxed::Box<Self>) -> ::alloc::vec::Vec<T>;
    /// Creates a vector by copying a slice `n` times.
    pub fn repeat(&self, n: usize) -> ::alloc::vec::Vec<T> where T: ::core::marker::Copy;
    /// Flattens a slice of `T` into a single value `Self::Output`.
    pub fn concat<Item: ?Sized>(&self) -> <Self as ::alloc::slice::Concat<Item>>::Output where Self: ::alloc::slice::Concat<Item>;
    /// Flattens a slice of `T` into a single value `Self::Output`, placing a given separator between each.
    pub fn join<Separator>(&self, sep: Separator) -> <Self as ::alloc::slice::Join<Separator>>::Output where Self: ::alloc::slice::Join<Separator>;
}
impl [u8] {
    /// Returns a vector containing a copy of this slice where each byte is mapped to its ASCII upper case equivalent.
    pub fn to_ascii_uppercase(&self) -> ::alloc::vec::Vec<u8>;
    /// Returns a vector containing a copy of this slice where each byte is mapped to its ASCII lower case equivalent.
    pub fn to_ascii_lowercase(&self) -> ::alloc::vec::Vec<u8>;
}
""",
    ("alloc", "str"): """impl str {
    /// Converts a `Box<str>` into a `Box<[u8]>` without copying or allocating.
    pub fn into_boxed_bytes(self: ::alloc::boxed::Box<str>) -> ::alloc::boxed::Box<[u8]>;
    /// Replaces all matches of a pattern with another string.
    pub fn replace<P: ::core::str::pattern::Pattern>(&self, from: P, to: &str) -> ::alloc::string::String;
    /// Replaces first N matches of a pattern with another string.
    pub fn replacen<P: ::core::str::pattern::Pattern>(&self, pat: P, to: &str, count: usize) -> ::alloc::string::String;
    /// Returns the lowercase equivalent of this string slice, as a new `String`.
    pub fn to_lowercase(&self) -> ::alloc::string::String;
    /// Returns the uppercase equivalent of this string slice, as a new `String`.
    pub fn to_uppercase(&self) -> ::alloc::string::String;
    /// Converts a `Box<str>` into a `String` without copying or allocating.
    pub fn into_string(self: ::alloc::boxed::Box<str>) -> ::alloc::string::String;
    /// Creates a new `String` by repeating a string `n` times.
    pub fn repeat(&self, n: usize) -> ::alloc::string::String;
    /// Returns a copy of this string where each character is mapped to its ASCII upper case equivalent.
    pub fn to_ascii_uppercase(&self) -> ::alloc::string::String;
    /// Returns a copy of this string where each character is mapped to its ASCII lower case equivalent.
    pub fn to_ascii_lowercase(&self) -> ::alloc::string::String;
}
""",
}
NUMBERS = set("i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f16 f32 f64 f128 bool".split())
# Between plain numbers the language itself says what these give.
ARITHMETIC = set(
    "Add Sub Mul Div Rem BitAnd BitOr BitXor Shl Shr AddAssign SubAssign MulAssign DivAssign RemAssign BitAndAssign "
    "BitOrAssign BitXorAssign ShlAssign ShrAssign".split()
)


SERDE = """// serde: declarations only.
pub use ::serde_core::{de, forward_to_deserialize_any, ser, Deserialize, Deserializer, Serialize, Serializer};
pub use ::serde_derive::{Deserialize, Serialize};
"""


def fetch(url, sha=None):
    for left in (5, 4, 3, 2, 1, 0):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=AGENT), timeout=120) as r:
                data = r.read()
            break
        except OSError as error:
            if not left:
                raise RuntimeError(f"{url}: {error}") from None
            time.sleep(120 // 2**left)
    if sha and hashlib.sha256(data).hexdigest() != sha:
        sys.exit(f"unexpected content: {url}")
    return data


RAW = set(
    "abstract as async await become box break const continue crate do dyn else enum extern false final fn for gen if impl in "
    "let loop macro match mod move mut override priv pub ref return static struct super trait true try type typeof "
    "unsafe unsized use virtual where while yield".split()
)


def ident(name):
    return f"r#{name}" if name in RAW and name not in ("crate", "super") else name


class Crate:
    def __init__(self, doc):
        self.ix = {str(k): v for k, v in doc["index"].items()}
        self.paths = {str(k): v for k, v in doc["paths"].items()}
        self.root = str(doc["root"])
        self.others = {"core", "alloc", "std", *(c["name"] for c in doc["external_crates"].values())}
        self.name = self.ix[self.root]["name"].replace("-", "_")
        self.version = (doc["crate_version"] or "").split()[0]
        # module path -> {"own": module id or None, "lines": [...]}
        self.modules = {}
        self.done = set()

    # Types.

    def path_of(self, id):
        found = self.paths.get(str(id))
        return "::" + "::".join(map(ident, found["path"])) if found else None

    def named(self, t):
        path = self.path_of(t["id"]) or (t.get("path") or t.get("name") or "_")
        return path

    def args(self, a, turbofish=False):
        if not a:
            return ""
        if "parenthesized" in a:
            p = a["parenthesized"]
            out = "(" + ", ".join(self.ty(i) for i in p["inputs"]) + ")"
            return out + (f" -> {self.ty(p['output'])}" if p["output"] else "")
        if "angle_bracketed" not in a:
            return ""
        a, out = a["angle_bracketed"], []
        for x in a["args"]:
            if "type" in x:
                out.append(self.ty(x["type"]))
            elif "const" in x:
                e = x["const"]["expr"]
                out.append(e if re.fullmatch(r"\w+", e) else "{ 0 }")
            elif x == "infer":
                out.append("_")
        for c in a.get("constraints") or a.get("bindings") or []:
            b, name = c["binding"], ident(c["name"])
            if "equality" in b:
                e = b["equality"]
                out.append(f"{name} = {self.ty(e['type']) if 'type' in e else '0'}")
            elif bounds := self.bounds(b["constraint"]):
                out.append(f"{name}: {bounds}")
        return "<" + ", ".join(out) + ">" if out else ""

    def trait(self, t, header=False):
        a = t["args"]
        if header and a and "parenthesized" in a:
            # `impl Fn(A) for T` is written `impl Fn<(A,)> for T`.
            inputs = "".join(self.ty(i) + ", " for i in a["parenthesized"]["inputs"])
            return f"{self.named(t)}<({inputs})>"
        return self.named(t) + self.args(a)

    def bounds(self, many):
        out = []
        for b in many:
            if "trait_bound" in b:
                b = b["trait_bound"]
                mark = "?" if b["modifier"] == "maybe" else ""
                out.append(mark + self.trait(b["trait"]))
        return " + ".join(out)

    def ty(self, t):
        if t is None:
            return "()"
        if t == "infer":
            return "_"
        (kind, v), = t.items()
        if kind == "resolved_path":
            return self.named(v) + self.args(v["args"])
        if kind == "generic":
            return v
        if kind == "primitive":
            return "!" if v == "never" else v
        if kind == "tuple":
            return "(" + ", ".join(map(self.ty, v)) + ("," if len(v) == 1 else "") + ")"
        if kind == "slice":
            return f"[{self.ty(v)}]"
        if kind == "array":
            return f"[{self.ty(v['type'])}; {v['len'] if re.fullmatch(chr(92) + 'w+', v['len']) else 0}]"
        if kind == "borrowed_ref":
            inner = self.ty(v["type"])
            if " + " in inner and inner.startswith(("dyn ", "impl ")):
                inner = f"({inner})"
            return ("&mut " if v["is_mutable"] else "&") + inner
        if kind == "raw_pointer":
            inner = self.ty(v["type"])
            if " + " in inner and inner.startswith("dyn "):
                inner = f"({inner})"
            return ("*mut " if v["is_mutable"] else "*const ") + inner
        if kind == "dyn_trait":
            return "dyn " + " + ".join(self.trait(p["trait"]) for p in v["traits"])
        if kind == "impl_trait":
            return "impl " + (self.bounds(v) or "::core::marker::Sized")
        if kind == "function_pointer":
            s = v["sig"]
            out = "fn(" + ", ".join(self.ty(i[1]) for i in s["inputs"]) + ")"
            return out + (f" -> {self.ty(s['output'])}" if s["output"] else "")
        if kind == "qualified_path":
            trait = v.get("trait")
            args = self.args(v.get("args"))
            if not trait or not self.path_of(trait["id"]):
                return f"{self.ty(v['self_type'])}::{ident(v['name'])}{args}"
            return f"<{self.ty(v['self_type'])} as {self.trait(trait)}>::{ident(v['name'])}{args}"
        if kind == "pattern_type":
            return self.ty(v.get("type") or v.get("base"))
        return "_"

    def generics(self, g):
        """The parameters, and the where clause."""
        params, where = [], []
        for p in g["params"]:
            k = p["kind"]
            if "type" in k and not k["type"]["is_synthetic"]:
                b = self.bounds(k["type"]["bounds"])
                d = k["type"]["default"]
                params.append(p["name"] + (f": {b}" if b else "") + (f" = {self.ty(d)}" if d else ""))
            elif "const" in k:
                d = k["const"]["default"]
                default = f" = {d}" if d and re.fullmatch(r"\w+", d) else ""
                params.append(f"const {p['name']}: {self.ty(k['const']['type'])}{default}")
        for w in g["where_predicates"]:
            if "bound_predicate" in w:
                w = w["bound_predicate"]
                b = self.bounds(w["bounds"])
                if b:
                    where.append(f"{self.ty(w['type'])}: {b}")
            elif "eq_predicate" in w:
                pass
        return (
            "<" + ", ".join(params) + ">" if params else "",
            " where " + ", ".join(where) if where else "",
        )

    # Items.

    def usable(self, item):
        s = item.get("stability")
        return not s or s["level"] != "unstable"

    def doc(self, item, pad):
        text = (item.get("docs") or "").strip()
        first = re.split(r"\n\s*\n", text)[0].replace("\n", " ").strip() if text else ""
        return f"{pad}/// {first[:200]}\n" if first else ""

    def function(self, item, pad, vis):
        f = item["inner"]["function"]
        sig, head = f["sig"], f["header"]
        params, where = self.generics(f["generics"])
        inputs = []
        for name, t in sig["inputs"]:
            if name == "self":
                if t == {"generic": "Self"}:
                    inputs.append("self")
                    continue
                if "borrowed_ref" in t and t["borrowed_ref"]["type"] == {"generic": "Self"}:
                    inputs.append("&mut self" if t["borrowed_ref"]["is_mutable"] else "&self")
                    continue
            inputs.append(f"{ident(name) if re.fullmatch(chr(92) + 'w+', name) else '_'}: {self.ty(t)}")
        words = ("async " if head["is_async"] else "") + ("unsafe " if head["is_unsafe"] else "")
        ret = f" -> {self.ty(sig['output'])}" if sig["output"] else ""
        default = " {}" if vis == "" and f.get("has_body") else ";"
        return f"{self.doc(item, pad)}{pad}{vis}{words}fn {ident(item['name'])}{params}({', '.join(inputs)}){ret}{where}{default}\n"

    def members(self, ids, pad, vis, keep):
        out = ""
        for id in ids:
            item = self.ix.get(str(id))
            if item is None or not keep and not self.usable(item):
                continue
            inner = item["inner"]
            if "function" in inner:
                if vis == "pub " and item["visibility"] != "public":
                    continue
                out += self.function(item, pad, vis)
            elif "assoc_type" in inner:
                a = inner["assoc_type"]
                b = self.bounds(a.get("bounds") or [])
                params, _ = self.generics(a["generics"])
                value = a.get("type") or a.get("default")
                out += f"{pad}type {ident(item['name'])}{params}" + (f": {b}" if b else "") + (f" = {self.ty(value)}" if value else "") + ";\n"
            elif "assoc_const" in inner:
                if vis == "pub " and item["visibility"] != "public":
                    continue
                out += f"{pad}{vis}const {item['name']}: {self.ty(inner['assoc_const']['type'])};\n"
        return out

    def fields(self, ids, pad, vis):
        out = ""
        for id in ids:
            f = self.ix.get(str(id)) if id is not None else None
            if f and (not vis or f["visibility"] == "public"):
                out += f"{pad}{vis}{ident(f['name'])}: {self.ty(f['inner']['struct_field'])},\n"
        return out

    def shape(self, kind, vis):
        """The rest of a struct or variant: `;`, `(A, B);`, `{ a: A }`."""
        if kind in ("unit", "plain"):
            return ";", False
        if "tuple" in kind:
            items = [self.ix.get(str(i)) if i is not None else None for i in kind["tuple"]]
            if vis and not all(i and i["visibility"] == "public" for i in items):
                shown = [i for i in items if i and i["visibility"] == "public"]
                # `.0` is public only when it is the first field.
                if items[0] in shown:
                    return f"(pub {self.ty(items[0]['inner']['struct_field'])});", False
                return " {}", False
            return "(" + ", ".join(vis + self.ty(i["inner"]["struct_field"]) if i else "_" for i in items) + ");", False
        k = kind.get("plain") or kind.get("struct")
        body = self.fields(k["fields"], "    ", vis)
        return " {\n" + body + "}" if body else " {}", True

    def item(self, id, name=None):
        """The text of one declaration, or None for what is not described."""
        item = self.ix[id]
        inner = item["inner"]
        if not isinstance(inner, dict):
            return None
        kind = next(iter(inner))
        name = ident(name or item["name"] or "")
        doc, v = self.doc(item, ""), inner[kind]
        if kind == "function":
            return self.function(item, "", "pub ") if self.usable(item) else None
        if kind in ("struct", "union"):
            params, where = self.generics(v["generics"])
            shape = self.shape(v["kind"], "pub ")[0] if kind == "struct" else " {\n" + self.fields(v["fields"], "    ", "pub ") + "}"
            if shape.endswith(";"):
                return f"{doc}pub {kind} {name}{params}{shape[:-1]}{where};\n"
            return f"{doc}pub {kind} {name}{params}{where}{shape}\n"
        if kind == "enum":
            params, where = self.generics(v["generics"])
            out = f"{doc}pub enum {name}{params}{where} {{\n"
            for x in v["variants"]:
                x = self.ix.get(str(x))
                if x:
                    shape = self.shape(x["inner"]["variant"]["kind"], "")[0]
                    out += self.doc(x, "    ") + f"    {ident(x['name'])}{shape.rstrip(';')},\n"
            return out + "}\n"
        if kind == "trait":
            params, where = self.generics(v["generics"])
            b = self.bounds(v["bounds"])
            body = self.members(v["items"], "    ", "", not self.usable(item))
            return f"{doc}pub trait {name}{params}" + (f": {b}" if b else "") + f"{where} {{\n{body}}}\n"
        if kind == "trait_alias":
            params, where = self.generics(v["generics"])
            return f"{doc}pub trait {name}{params}: {self.bounds(v['params'])}{where} {{}}\n"
        if kind == "type_alias":
            params, where = self.generics(v["generics"])
            return f"{doc}pub type {name}{params}{where} = {self.ty(v['type'])};\n"
        if kind == "constant":
            return f"{doc}pub const {name}: {self.ty(v['type'])};\n"
        if kind == "static":
            return f"{doc}pub static {name}: {self.ty(v['type'])};\n"
        if kind == "macro" or kind == "proc_macro" and v["kind"] == "bang":
            return f"{doc}#[macro_export]\nmacro_rules! {name} {{\n    () => {{}};\n}}\n"
        if kind == "extern_type":
            return f"{doc}pub struct {name} {{}}\n"
        return None

    def impl(self, item):
        v = item["inner"]["impl"]
        if v["is_synthetic"] or v["blanket_impl"] or v.get("is_negative") or v.get("negative"):
            return None
        params, where = self.generics(v["generics"])
        trait = v["trait"]
        if not trait:
            body = self.members(v["items"], "    ", "pub ", False)
            return f"impl{params} {self.ty(v['for'])}{where} {{\n{body}}}\n" if body else None
        name = (trait.get("path") or trait.get("name")).rsplit("::", 1)[-1]
        if name in MARKERS:
            return None
        if name in ARITHMETIC and re.sub("[&]|mut ", "", self.ty(v["for"])) in NUMBERS:
            other = re.sub("[&<>]|mut ", "", self.args(trait["args"])) or "u8"
            if other in NUMBERS:
                return None
        keep = {str(i) for i in v["items"]}
        # Of the methods, only those an unstable trait or a public one declares.
        body = self.members(sorted(keep, key=int), "    ", "", True)
        return f"impl{params} {self.trait(trait, True)} for {self.ty(v['for'])}{where} {{\n{body}}}\n"

    # Modules.

    def module(self, path):
        for i in range(1, len(path) + 1):
            self.modules.setdefault(tuple(path[:i]), [])
        return self.modules[tuple(path)]

    def skipped(self, path):
        return any("::".join(path[:i]) in SKIP_MODULES for i in range(1, len(path) + 1))

    def place(self, id, home, name=None):
        """Write a declaration where it is defined; private modules included."""
        if id in self.done or id not in self.ix:
            return
        self.done.add(id)
        item = self.ix[id]
        found = self.paths.get(id)
        path = found["path"][:-1] if found and found["crate_id"] == 0 else home
        inner = item["inner"]
        if isinstance(inner, dict) and "module" in inner:
            return self.walk(id, [*path, item["name"]] if found is None else found["path"])
        if self.skipped(path):
            return
        text = self.item(id, name if not found else None)
        if text:
            self.module(path).append(text)

    def written(self, source, path):
        """The full path of `source`, as `use` has it inside module `path`."""
        first, *rest = source.removeprefix("::").split("::")
        base = {"crate": [self.name], "self": path, "super": path[:-1]}.get(first)
        if base is None and first not in self.others:
            # A private module next to it: `use json::*`.
            base, rest = path, [first, *rest]
        while base and rest and rest[0] == "super":
            base, rest = base[:-1], rest[1:]
        return "::" + "::".join(map(ident, [*(base or [first]), *rest]))

    def walk(self, id, path):
        if self.skipped(path):
            return
        lines = self.module(path)
        for child in self.ix[id]["inner"]["module"]["items"]:
            child = str(child)
            item = self.ix.get(child)
            if item is None:
                continue
            inner = item["inner"]
            if not isinstance(inner, dict):
                continue
            if "use" in inner:
                u = inner["use"]
                target = str(u["id"]) if u["id"] is not None else None
                full = self.path_of(target) if target else None
                vis = "pub " if item["visibility"] == "public" else "pub(crate) "
                if target in self.ix:
                    self.place(target, path, u["name"])
                if full is None and target in self.ix and not u["is_glob"]:
                    continue
                full = full or self.written(u["source"], path)
                if u["is_glob"]:
                    lines.append(f"{vis}use {full}::*;\n")
                elif full != "::" + "::".join(map(ident, [*path, u["name"]])):
                    last = full.rsplit("::", 1)[-1]
                    alias = "" if last == ident(u["name"]) else f" as {ident(u['name'])}"
                    lines.append(f"{vis}use {full}{alias};\n")
            elif "impl" not in inner:
                self.place(child, path)

    def write(self, out):
        self.done.add(self.root)
        self.walk(self.root, [self.name])
        by_file = {}
        for path in self.modules:
            by_file.setdefault("::".join(path[1:]), path)
        for item in self.ix.values():
            if not isinstance(item["inner"], dict) or "impl" not in item["inner"] or item["crate_id"] != 0:
                continue
            file = (item["span"] or {}).get("filename", "")
            if "/core_arch/" in file or "/portable-simd/" in file or "/core_simd/" in file:
                continue
            text = self.impl(item)
            if text is None:
                continue
            at = self.home(item, file)
            if not self.skipped(at):
                self.module(at).append(text)
        for at, text in EXTRA.items():
            if at[0] == self.name:
                self.module(at).append(text)
        root = Path(out) / self.name
        root.mkdir(parents=True, exist_ok=True)
        for old in root.glob("*.rs"):
            old.unlink()
        tree = {}
        for path in self.modules:
            node = tree
            for part in path[1:]:
                node = node.setdefault(part, {})
        head = f"// {self.name} {self.version}: declarations only, from the JSON of rustdoc.\n"
        body = head + "".join(self.modules.get((self.name,), []))
        for top in sorted(tree):
            text = self.inside((self.name, top), tree[top], 0)
            if text:
                body += f"pub mod {ident(top)};\n"
                (root / f"{top}.rs").write_text(head + text)
        (root / "lib.rs").write_text(body)

    def inside(self, path, tree, depth):
        text = "".join(self.modules[path])
        for name in sorted(tree):
            inner = self.inside((*path, name), tree[name], depth + 1)
            if inner:
                text += f"pub mod {ident(name)} {{\n{inner}}}\n"
        return text

    def home(self, item, file):
        """The module an impl is written in: that of its type, else of its trait."""
        v = item["inner"]["impl"]
        t = v["for"]
        while "borrowed_ref" in t:
            t = t["borrowed_ref"]["type"]
        for named in (t.get("resolved_path"), v["trait"]):
            found = self.paths.get(str(named["id"])) if named else None
            if found and found["crate_id"] == 0:
                return found["path"][:-1]
        parts = re.sub(r"^.*?src/", "", file).removesuffix(".rs").removesuffix("/mod").split("/")
        at = [self.name, *parts]
        while tuple(at) not in self.modules:
            at.pop()
            if not at:
                return [self.name]
        return at


def write(doc, out):
    if doc["index"][str(doc["root"])]["name"] == "serde":
        # Its documentation is built from a copy of `serde_core`.
        root = Path(out) / "serde"
        root.mkdir(parents=True, exist_ok=True)
        for old in root.glob("*.rs"):
            old.unlink()
        (root / "lib.rs").write_text(SERDE)
        return print("serde: names of serde_core")
    crate = Crate(doc)
    crate.write(out)
    size = sum(f.stat().st_size for f in (Path(out) / crate.name).glob("*.rs"))
    print(f"{crate.name} {crate.version}: {size // 1024} KiB")


def described(row, out, cache):
    """One crate of rust.tsv; docs.rs builds the JSON of every release."""
    name, version, _ = row
    kept = cache and cache / f"{name}.gz"
    if kept and kept.exists():
        doc = json.loads(gzip.decompress(kept.read_bytes()))
        if doc["crate_version"] == version:
            return write(doc, out)
    write(json.loads(gzip.decompress(fetch(DOCS.format(name, version)))), out)


def everything(out, cache):
    rows = [line.split("\t") for line in Path(__file__).with_name("rust.tsv").read_text().splitlines()]
    shutil.rmtree(out, ignore_errors=True)
    std = [sys.executable, "-I", __file__, "std", str(out / "std")]
    subprocess.run(std, check=True)
    # docs.rs refuses those who ask faster.
    with multiprocessing.Pool(3) as pool:
        pool.starmap(described, [(row, out / "crates", cache) for row in rows], chunksize=1)
    notes = [("rust-docs-json", f"nightly-{NIGHTLY}", "MIT OR Apache-2.0", URL)]
    notes += [(name, version, licence, f"https://static.crates.io/crates/{name}/{name}-{version}.crate") for name, version, licence in rows]
    (out / "SOURCES.tsv").write_text("".join("\t".join(row) + "\n" for row in notes))


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    verb, out = sys.argv[1], sys.argv[2]
    if verb == "std":
        data = Path(sys.argv[3]).read_bytes() if len(sys.argv) > 3 else fetch(URL, SHA256)
        with tarfile.open(fileobj=io.BytesIO(data)) as tar:
            for member in tar:
                name = Path(member.name)
                if name.suffix == ".json" and name.stem in STD:
                    write(json.load(tar.extractfile(member)), out)
    elif verb == "all":
        everything(Path(out), Path(sys.argv[3]) if len(sys.argv) > 3 else None)
    elif verb == "crates":
        for spec in sys.argv[3:]:
            name, _, version = spec.partition("@")
            data = fetch(DOCS.format(name, version or "latest"))
            write(json.loads(gzip.decompress(data)), out)
    elif verb == "json":
        for file in sys.argv[3:]:
            data = Path(file).read_bytes()
            write(json.loads(gzip.decompress(data) if file.endswith(".gz") else data), out)


if __name__ == "__main__":
    main()
