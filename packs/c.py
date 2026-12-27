#!/usr/bin/env python3
"""The declarations of the C and C++ standard libraries, without bodies.

    c.py <out dir> [musl.tar.gz [llvm-project.tar.gz]]

C and POSIX come from the headers of musl (MIT), C++ from those of LLVM libc++
(Apache-2.0 WITH LLVM-exception), both for linux/x86_64. Kept: names, types and
signatures. Left out: bodies, private members and what no program can name.
Types that libc++ computes with templates only a compiler can run (iterators,
`remove_reference`, …) are replaced by what they amount to: see TYPES and SAME.
"""
import hashlib
import io
import re
import sys
import tarfile
import urllib.request
from pathlib import Path

MUSL = "1.2.5"
# The archive of musl.libc.org, which is not always there: the digest is that of its release.
MUSL_URL = f"https://deb.debian.org/debian/pool/main/m/musl/musl_{MUSL}.orig.tar.gz"
MUSL_SHA256 = "a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7e4085d90102b8596fc7c75e4"
LLVM = "23.1.8"
LLVM_URL = f"https://codeload.github.com/llvm/llvm-project/tar.gz/refs/tags/llvmorg-{LLVM}"

# What the preprocessor of libc++ is told; anything else is 0.
KNOWN = {
    "__cplusplus": 202302, "_LIBCPP_STD_VER": 23, "__linux__": 1, "__x86_64__": 1, "__GNUC__": 4,
    "_LIBCPP_HAS_THREADS": 1, "_LIBCPP_HAS_LOCALIZATION": 1, "_LIBCPP_HAS_FILESYSTEM": 1,
    "_LIBCPP_HAS_WIDE_CHARACTERS": 1, "_LIBCPP_HAS_UNICODE": 1, "_LIBCPP_HAS_RTTI": 1,
    "_LIBCPP_HAS_EXCEPTIONS": 1, "_LIBCPP_HAS_MONOTONIC_CLOCK": 1, "_LIBCPP_HAS_CHAR8_T": 1,
    "_LIBCPP_HAS_TERMINAL": 1, "_LIBCPP_HAS_RANDOM_DEVICE": 1, "_LIBCPP_HAS_TIME_ZONE_DATABASE": 1,
    "_LIBCPP_HAS_EXPERIMENTAL_TZDB": 1, "_LIBCPP_HAS_EXPERIMENTAL_SYNCSTREAM": 1, "_LIBCPP_HAS_INT128": 1,
    "_LIBCPP_HAS_FSTREAM": 1, "_LIBCPP_HAS_ALIGNED_ALLOCATION": 1, "_LIBCPP_HAS_LIBRARY_ALIGNED_ALLOCATION": 1,
}

# Type functions, by what they amount to.
SAME = """namespace std {
template <class T> using __identity_t = T;
template <class T> using __type_identity_t = T;
template <class T> using type_identity_t = T;
template <class T> using remove_reference_t = T;
template <class T> using __remove_reference_t = T;
template <class T> using __libcpp_remove_reference_t = T;
template <class T> using remove_cv_t = T;
template <class T> using __remove_cv_t = T;
template <class T> using remove_const_t = T;
template <class T> using __remove_const_t = T;
template <class T> using remove_cvref_t = T;
template <class T> using __remove_cvref_t = T;
template <class T> using decay_t = T;
template <class T> using __decay_t = T;
template <class T> using __unwrap_ref_decay_t = T;
template <class T> using unwrap_ref_decay_t = T;
template <class T> using make_unsigned_t = T;
template <class T> using make_signed_t = T;
template <class T> using add_const_t = const T;
template <class T> using add_pointer_t = T*;
template <class T> using __add_pointer_t = T*;
template <class T> using add_lvalue_reference_t = T&;
template <class T> using __add_lvalue_reference_t = T&;
template <class T> using add_rvalue_reference_t = T&&;
template <class T> using __add_rvalue_reference_t = T&&;
template <class T> using remove_pointer_t = __pointee<T>;
template <class T> using __remove_pointer_t = __pointee<T>;
template <class T> using remove_extent_t = T;
template <class T> using __remove_extent_t = T;
template <class T> using iter_value_t = __pointee<T>;
template <class T> using iter_reference_t = __pointee<T>;
template <class T> using __iter_value_type = __pointee<T>;
template <class T> using __iter_reference = __pointee<T>;
template <class T> using __iterator_value_type = __pointee<T>;
template <class T> using __iterator_reference = __pointee<T>;
template <class T, class U> using common_type_t = T;
template <class T, class U> using __common_type_t = T;
template <class T, class U> using __promote_t = T;
template <bool B, class T> using enable_if_t = T;
template <bool B, class T> using __enable_if_t = T;
template <class F> using invoke_result_t = __result<F>;
template <class F> using __invoke_result_t = __result<F>;
template <class T> struct iterator_traits {
  using value_type = __pointee<T>;
  using reference = __pointee<T>&;
  using pointer = __pointee<T>*;
  using difference_type = ptrdiff_t;
};
template <class T> struct remove_reference { using type = T; };
template <class T> struct remove_const { using type = T; };
template <class T> struct remove_cv { using type = T; };
template <class T> struct remove_cvref { using type = T; };
template <class T> struct decay { using type = T; };
template <class T> struct add_pointer { using type = T*; };
template <class T> struct remove_pointer { using type = __pointee<T>; };
template <bool B, class T> struct enable_if { using type = T; };
template <class T, class U> struct common_type { using type = T; };
template <class T> T&& declval();
template <class T> __begin<T> begin(T& c);
template <class T> __begin<T> end(T& c);
template <class T> __begin<T> cbegin(const T& c);
template <class T> __begin<T> cend(const T& c);
template <class T> __begin<T> rbegin(T& c);
template <class T> __begin<T> rend(T& c);
template <class T> __begin<T> crbegin(const T& c);
template <class T> __begin<T> crend(const T& c);
template <class T, class R> class __iter {
public:
  using value_type = T;
  using reference = R&;
  using pointer = R*;
  using difference_type = ptrdiff_t;
  using iterator_category = random_access_iterator_tag;
  R& operator*() const;
  R* operator->() const;
  R& operator[](ptrdiff_t n) const;
  __iter& operator++();
  __iter operator++(int);
  __iter& operator--();
  __iter operator--(int);
  __iter operator+(ptrdiff_t n) const;
  __iter& operator+=(ptrdiff_t n);
  __iter operator-(ptrdiff_t n) const;
  __iter& operator-=(ptrdiff_t n);
  __iter base() const;
};
}
"""

# Element of a container; what its nested types amount to follows from it.
TYPES = {
    "vector": "_Tp", "deque": "_Tp", "list": "_Tp", "forward_list": "_Tp", "array": "_Tp",
    "span": "_Tp", "initializer_list": "_Ep", "valarray": "_Tp",
    "basic_string": "_CharT", "basic_string_view": "_CharT",
    "set": "_Key", "multiset": "_Key", "unordered_set": "_Value", "unordered_multiset": "_Value",
    "flat_set": "_Key", "flat_multiset": "_Key",
    "map": "pair<const _Key, _Tp>", "multimap": "pair<const _Key, _Tp>",
    "unordered_map": "pair<const _Key, _Tp>", "unordered_multimap": "pair<const _Key, _Tp>",
    "flat_map": "pair<const _Key, _Tp>", "flat_multimap": "pair<const _Key, _Tp>",
}
# Members that libc++ keeps in specialised bases.
ADDED = {"optional": ["void reset();"], "unique_ptr": ["_Tp& operator[](size_t __i) const;"]}
FIXED = {"set", "multiset", "unordered_set", "unordered_multiset", "initializer_list", "basic_string_view"}


def nested(name):
    element = TYPES[name]
    plain = "const " + element if name in FIXED else element
    move, still = f"__iter<{element}, {plain}>", f"__iter<{element}, const {element}>"
    return {
        "value_type": element, "reference": plain + "&", "const_reference": f"const {element}&",
        "pointer": plain + "*", "const_pointer": f"const {element}*",
        "size_type": "size_t", "difference_type": "ptrdiff_t",
        "iterator": move, "const_iterator": still, "reverse_iterator": move, "const_reverse_iterator": still,
        "__emplace_back_result_t": plain + "&", "local_iterator": move, "const_local_iterator": still,
    }


def fetch(url, digest=None):
    request = urllib.request.Request(url, headers={"User-Agent": "declarations/1.0"})
    data = urllib.request.urlopen(request, timeout=600).read()
    if digest and hashlib.sha256(data).hexdigest() != digest:
        sys.exit(f"{url}: not the expected archive")
    return data


def bare(text):
    """Without comments; lines joined."""
    text = text.replace("\\\n", " ")
    pattern = r'//[^\n]*|/\*.*?\*/|("(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])*\')'
    return re.sub(pattern, lambda m: m.group(1) or " ", text, flags=re.S)


def truth(text):
    text = re.sub(r"\bdefined\s*\(?\s*(\w+)\s*\)?", lambda m: str(int(m.group(1) in KNOWN)), text)
    text = re.sub(r"\b__has_\w+\s*\([^()]*(?:\([^()]*\))?[^()]*\)", "0", text)
    text = re.sub(r"\b(\d+)[uUlL]+\b", r"\1", text)
    text = re.sub(r"\b[A-Za-z_]\w*\b(?:\s*\([^()]*\))?", lambda m: str(KNOWN.get(m.group(0), 0)), text)
    text = text.replace("&&", " and ").replace("||", " or ")
    text = re.sub(r"!(?!=)", " not ", text)
    try:
        return bool(eval(text, {"__builtins__": {}}))
    except Exception:
        return False


def choose(text):
    """Lines the preprocessor keeps, and the files they include."""
    out, stack = [], []
    for line in text.split("\n"):
        found = re.match(r"\s*#\s*(\w+)\s*(.*)", line)
        live = all(s[0] for s in stack)
        if not found:
            if live:
                out.append(line)
            continue
        word, rest = found.groups()
        if word in ("if", "ifdef", "ifndef"):
            value = truth(rest) if word == "if" else (rest.split()[0] in KNOWN) == (word == "ifdef")
            # The guard of a file.
            value = value or word == "ifndef"
            stack.append([value, value])
        elif word == "elif" and stack:
            value = not stack[-1][1] and truth(rest)
            stack[-1] = [value, stack[-1][1] or value]
        elif word == "else" and stack:
            stack[-1] = [not stack[-1][1], True]
        elif word == "endif" and stack:
            stack.pop()
        elif word == "include" and live:
            out.append(line)
    return "\n".join(out)


TOKEN = re.compile(r'\s*("(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'|[A-Za-z_~]\w*|\d[\w.\']*|[<>=!]=(?!>)|<=>|::|->\*?|&&|\|\||\.\.\.|#[^\n]*|.)', re.S)
OPEN, CLOSE = {"(": ")", "[": "]", "{": "}"}, {")", "]", "}"}
SPACES = {
    "_LIBCPP_BEGIN_NAMESPACE_STD": "namespace std {", "_LIBCPP_END_NAMESPACE_STD": "}",
    "_LIBCPP_BEGIN_UNVERSIONED_NAMESPACE_STD": "namespace std {", "_LIBCPP_END_UNVERSIONED_NAMESPACE_STD": "}",
    "_LIBCPP_BEGIN_NAMESPACE_FILESYSTEM": "namespace std { namespace filesystem {",
    "_LIBCPP_END_NAMESPACE_FILESYSTEM": "} }",
    "_LIBCPP_BEGIN_NAMESPACE_EXPERIMENTAL": "namespace std { namespace experimental {",
    "_LIBCPP_END_NAMESPACE_EXPERIMENTAL": "} }",
}
DROPPED = {"inline", "constexpr", "consteval", "constinit", "noexcept", "_NOEXCEPT", "explicit", "typename",
           "_LIBCPP_CONSTEXPR", "register", "volatile", "_ALIGNAS_TYPE", "_ALIGNAS"}


def close(tokens, i):
    """Index after the bracket opened at `i`."""
    depth = 0
    while i < len(tokens):
        if tokens[i] in OPEN:
            depth += 1
        elif tokens[i] in CLOSE:
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    return i


def angle(tokens, i):
    """Index after the `<` opened at `i`."""
    depth = 0
    while i < len(tokens):
        t = tokens[i]
        if t in OPEN:
            i = close(tokens, i)
            continue
        if t == "<":
            depth += 1
        elif t == ">":
            depth -= 1
            if depth == 0:
                return i + 1
        elif t in (";", "{"):
            return i
        i += 1
    return i


def condition(tokens, i):
    """Index after the constraint that starts at `i`."""
    while i < len(tokens):
        while tokens[i] == "!":
            i += 1
        if tokens[i] == "(":
            i = close(tokens, i)
        elif tokens[i] == "requires":
            i += 1
            if tokens[i] == "(":
                i = close(tokens, i)
            i = close(tokens, i)
        else:
            while True:
                i += 1
                if tokens[i] == "<":
                    i = angle(tokens, i)
                if tokens[i] == "(":
                    i = close(tokens, i)
                if tokens[i] != "::":
                    break
                i += 1
        if tokens[i] not in ("&&", "||"):
            return i
        i += 1
    return i


def tokenize(text):
    text = re.sub(r"\b(_LIBCPP_\w+)\b", lambda m: SPACES.get(m.group(1), m.group(1)), text)
    text = text.replace("_VSTD::", "std::").replace("std::__1::", "std::")
    raw = [t for t in TOKEN.findall(text) if t.strip()]
    out, i = [], 0
    while i < len(raw):
        t = raw[i]
        if t.startswith("_LIBCPP_") or t in DROPPED or t in ("_NOEXCEPT_", "alignas", "__attribute__", "_LIBCPP_ALIGNAS"):
            i += 1
            called = t.isupper() or t in ("_NOEXCEPT_", "noexcept", "explicit", "alignas", "__attribute__")
            if called and i < len(raw) and raw[i] == "(" and t not in ("_NOEXCEPT", "_LIBCPP_CONSTEXPR"):
                i = close(raw, i)
        elif t == "[" and i + 1 < len(raw) and raw[i + 1] == "[":
            i = close(raw, i)
        else:
            out.append(t)
            i += 1
    return out


WORD = re.compile(r"[\w\"']$")


def spell(tokens):
    out = ""
    for t in tokens:
        if out and WORD.search(out) and re.match(r"[\w\"'~]", t) or out.endswith((",", ">")) and t not in (">", ">=", ",", "::", "(", ")", "&", "&&", "*", ";", "...", "<"):
            out += " "
        out += t
    return out


# Only conditions, or parameters without a name.
NAMELESS = "template <?> "


def template(tokens):
    """`template <…>` without conditions, defaults and nameless parameters."""
    inner, parts, start, depth = tokens[2:-1], [], 0, 0
    for i, t in enumerate(inner + [","]):
        depth += (t in OPEN or t == "<") - (t in CLOSE or t == ">")
        if t == "," and depth == 0:
            parts.append(inner[start:i])
            start = i + 1
    kept = []
    for part in parts:
        depth = 0
        for i, t in enumerate(part):
            depth += (t in OPEN or t == "<") - (t in CLOSE or t == ">")
            if t == "=" and depth == 0:
                part = part[:i]
                break
        if len(part) > 1 and re.fullmatch(r"[A-Za-z_]\w*", part[-1]) and part[-1] not in ("int", "bool", "class"):
            kept.append(spell(part))
        elif len(part) == 1 and re.fullmatch(r"[A-Za-z_]\w*", part[0]) and part[0] not in ("int", "bool", "class"):
            kept.append("class " + part[0])  # `typename T`
    return f"template <{', '.join(kept)}> " if kept else NAMELESS


def split(tokens):
    """One declaration at a time: its tokens, and those of its body."""
    i = 0
    while i < len(tokens):
        if tokens[i] in (";", "}"):
            i += 1
            continue
        if tokens[i].startswith("#"):
            yield [tokens[i]], None
            i += 1
            continue
        if tokens[i] in ("public", "private", "protected") and tokens[i + 1:i + 2] == [":"]:
            yield [tokens[i], ":"], None
            i += 2
            continue
        head, start, view = [], i, False
        while i < len(tokens) and tokens[i] == "template" and tokens[i + 1:i + 2] == ["<"]:
            end = angle(tokens, i + 1)
            if "__can_be_converted_to_string_view_v" in tokens[i:end]:
                view, i = True, end
                continue
            head += ["\0" + template(tokens[i:end])] if end > i + 3 else ["\0template <> "]
            i = end
            if i < len(tokens) and tokens[i] == "requires":
                i = condition(tokens, i + 1)
        kind = next((t for t in tokens[i:i + 6] if t in ("class", "struct", "union", "enum", "namespace", "extern")), None)
        body = None
        seen = False
        while i < len(tokens):
            t = tokens[i]
            if t == ";":
                i += 1
                break
            if t == "requires":
                i = condition(tokens, i + 1)
                continue
            if t == "(":
                end = close(tokens, i)
                head += tokens[i:end]
                seen, i = seen or kind not in ("class", "struct") or ":" not in head, end
                continue
            if t == "=" and seen and tokens[i + 1:i + 2] not in (["delete"], ["default"], ["0"]) and head[-1] != "operator":
                pass
            if t == ":" and seen and kind not in ("class", "struct", "enum"):
                # The list of a constructor.
                i += 1
                while i < len(tokens):
                    while tokens[i] not in ("(", "{", ";"):
                        i = angle(tokens, i) if tokens[i] == "<" else i + 1
                    if tokens[i] == ";":
                        break
                    i = close(tokens, i)
                    if tokens[i:i + 1] == ["..."]:
                        i += 1
                    if tokens[i:i + 1] != [","]:
                        break
                    i += 1
                continue
            if t == "{":
                end = close(tokens, i)
                body = tokens[i + 1:end - 1]
                i = end
                if "=" in head and not seen:
                    body = None
                    continue
                if kind in ("class", "struct", "union", "enum") and not seen:
                    # `struct { … } name;`
                    while i < len(tokens) and tokens[i] != ";" and tokens[i] not in ("template", "namespace", "public"):
                        i += 1
                break
            head.append(t)
            i += 1
        if i == start:
            i += 1
        if view:
            text = ["basic_string_view", "<", "_CharT", ",", "_Traits", ">"]
            head = [w for t in head for w in (text if t == "_Tp" else [t])]
        if head:
            yield head, body


def declared(head):
    """The name a head declares: the word before `(`, or the last one."""
    at = head.index("(") if "(" in head else len(head)
    if "operator" in head[:at + 1]:
        return "operator"
    if "=" in head[:at]:
        at = head.index("=")
    words = [t for t in head[:at] if re.fullmatch(r"~?[A-Za-z_]\w*", t)]
    return words[-1] if words else ""


def reduce(tokens, out, pad, owner=None, public=True):
    types = nested(owner) if owner in TYPES else {}
    for head, body in split(tokens):
        first = head[0]
        if first.startswith("#"):
            out.append(first)
            continue
        if len(head) == 2 and head[1] == ":":
            public = first != "private"
            continue
        front = "".join(t[1:] for t in head if t.startswith("\0"))
        head = [t for t in head if not t.startswith("\0")]
        if not head or head[0] in ("static_assert", "concept", "friend", "asm") or front == "template <> ":
            continue
        if head[0] == "namespace" or head[0] == "extern" and body is not None and '"C"' in head:
            if body is None or head[1:2] == ["__detail"]:
                continue
            inner = []
            reduce(body, inner, pad)
            if head[0] == "extern" or head[1:2] in (["__fs"], ["__1"]) or len(head) == 1:
                out += inner
            elif inner:
                out += [f"{pad}namespace {spell(head[1:])} {{", *inner, pad + "}"]
            continue
        kind = next((t for t in head[:3] if t in ("class", "struct", "union", "enum")), None)
        front_of = head[:head.index(":")] if ":" in head else head
        if NAMELESS in front:
            if "(" not in head or kind and "(" not in front_of:
                continue
            front = front.replace(NAMELESS, "")
        if kind and "(" not in front_of and "=" not in front_of:
            at = head.index(kind)
            title = head[at + 1:]
            special = "<" in title[:title.index(":") if ":" in title else None]
            if special or not public and body is not None or not title and kind != "enum":
                continue
            name = next((t for t in title if re.fullmatch(r"[A-Za-z_]\w*", t) and t != "class"), "")
            if f" {name} " in SAME.replace("{", " ").replace("<", " ") and name and re.search(rf"struct {name} ", SAME):
                continue
            if kind == "enum":
                out.append(f"{pad}{spell(head)}" + (f" {{ {spell(body)} }};" if body is not None else ";"))
            elif body is None:
                if len(title) == 1:
                    out.append(f"{pad}{front}{spell(head)};")
                elif public:
                    out.append(f"{pad}{front}{spell(head)};")
            else:
                inner = [f"{pad}  {line}" for line in ADDED.get(name, [])]
                reduce(body, inner, pad + "  ", name, kind != "class")
                out += [f"{pad}{front}{spell(head)} {{", *(["public:"] if kind == "class" and inner else []), *inner, pad + "};"]
            continue
        name = declared(head)
        alias = head[0] in ("using", "typedef")
        at = head.index("(") if "(" in head else 0
        if owner is None and at and not alias:
            # A member defined outside, a deduction guide, an internal of libc++.
            guide = "->" in head and at == 1
            if name in FREE or guide or name.startswith("__") or "::" in head[max(at - 2, 0):at] or "operator" in head and "::" in head[head.index("operator") - 1:head.index("operator")]:
                continue
        if not public and not alias:
            continue
        if name in types and alias:
            out.append(f"{pad}using {name} = {types.pop(name)};")
            continue
        if name in SKIP or name in nested("vector") and alias and owner in TYPES:
            continue
        if owner is not None and name.startswith("__") and not alias:
            continue
        if head[-2:] == ["=", "delete"]:
            continue
        if head[-2:] in (["=", "default"], ["=", "0"]):
            head = head[:-2]
        if not alias and "=" in head and "operator" not in head and "(" not in head[:head.index("=")]:
            head = head[:head.index("=")]
        out.append(f"{pad}{front}{spell(head)};")


SKIP = set(re.findall(r"using (\w+) =", SAME)) - set(nested("vector")) - {"iterator_category", "type"}


FREE = {"begin", "end", "cbegin", "cend", "rbegin", "rend", "crbegin", "crend", "declval"}


def cpp(name, text):
    text = choose(bare(text))
    out = []
    reduce(tokenize(text), out, "")
    text = "\n".join(re.sub(r"^#\s+include", "#include", l.strip() if l.startswith("#") else l) for l in out)
    text = re.sub(r"tuple_element<\s*(\w+),\s*((?:tuple|pair|array)<[^;>]*>)\s*>::type", r"__part<\1, \2>", text)
    text = re.sub(r"(?:tuple_element_t|variant_alternative_t)<\s*(\w+),\s*(\w+<[^;>]*>)\s*>", r"__part<\1, \2>", text)
    text = re.sub(r"\b__alloc_traits::(size_type|difference_type)\b", lambda m: {"s": "size_t", "d": "ptrdiff_t"}[m.group(1)[0]], text)
    text = re.sub(r"\n(namespace \w+ \{\n\})(?=\n)", "", text)
    if "#include" not in text and "{" not in text and ";" not in text:
        return ""
    return text + "\n"


def types_of(text):
    """`TYPEDEF int x;` and `STRUCT a { … };` of `alltypes.h.in`."""
    text = re.sub(r"^TYPEDEF (.*?) (\w+(?:\[.*\])?);$", r"typedef \1 \2;", text, flags=re.M)
    text = re.sub(r"^(STRUCT|UNION)\s+(\w+)(.*)$", lambda m: f"{m.group(1).lower()} {m.group(2)}{m.group(3)}", text, flags=re.M)
    for a, b in (("_Addr", "long"), ("_Reg", "long"), ("_Int64", "long")):
        text = re.sub(rf"\b{a}\b", b, text)
    return text


def musl(files, out):
    for path, text in files.items():
        text = bare(text)
        if path == "bits/alltypes.h":
            text = types_of(text)
        if path == "sched.h":
            # Declared again for its macros; <string.h> and <stdlib.h> own them.
            text = re.sub(r"^\w+ \*?\s*\*?(memcpy|memcmp|memset|calloc|free)\s*\(.*\);\n", "", text, flags=re.M)
        text = re.sub(r"#\s*ifdef __cplusplus\s*extern \"C\" \{\s*#\s*endif|#\s*ifdef __cplusplus\s*\}\s*#\s*endif", "", text)
        text = re.sub(r"\b(__restrict|restrict|_Noreturn|__inline)\b", "", text)
        text = re.sub(r"__attribute__\s*\(\(.*?\)\)", "", text)
        text = re.sub(r"^\s*#\s*(define|undef) (__NEED_\w+|_\w+_H)\b.*\n", "", text, flags=re.M)
        text = "\n".join(re.sub(r"[ \t]+", " ", l).rstrip() for l in text.split("\n") if l.strip())
        target = out / "posix" / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text + "\n")


def settle(root):
    """Leaves out files that declare nothing, and what includes them."""
    texts = {p: p.read_text() for p in root.rglob("*") if p.suffix in (".h", ".hpp")}
    names = {p: str(p.relative_to(root)).removesuffix(".hpp") for p in texts}
    kept = {}

    def follow(path, seen):
        """The files `path` includes, through those that declare nothing."""
        out = []
        for name in re.findall(r"^#include <(.*)>", texts[path], re.M):
            to = next((p for p in (root / name, root / (name + ".hpp")) if p in texts), None)
            if to is None:
                out += [name] if name.endswith(".h") and not name.startswith("__") else []
            elif to not in seen:
                seen.add(to)
                out += [names[to]] if solid(to) else follow(to, seen)
        return out

    def solid(path):
        body = re.sub(r"^#.*$|namespace \w+ \{|\}", "", texts[path], flags=re.M)
        return bool(body.strip()) or "/" not in names[path]

    for path, text in texts.items():
        if solid(path):
            own = [] if path.name == "__same.h" else ["__same.h"]
            lines = [f"#include <{n}>" for n in dict.fromkeys(own + follow(path, {path}))]
            kept[path] = "\n".join(lines + [l for l in text.split("\n") if not l.startswith("#include")])
    for path in texts:
        if path in kept:
            path.write_text(kept[path])
        else:
            path.unlink()


def main():
    out = Path(sys.argv[1])
    given = [Path(p).read_bytes() for p in sys.argv[2:4]]
    files = {}
    data = given[0] if given else fetch(MUSL_URL, MUSL_SHA256)
    if hashlib.sha256(data).hexdigest() != MUSL_SHA256:
        sys.exit("musl: not the expected archive")
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        root = f"musl-{MUSL}/"
        for prefix, target in (("include/", ""), ("arch/generic/", ""), ("arch/x86_64/", "")):
            for member in tar:
                name = member.name.removeprefix(root)
                if name.startswith(prefix) and member.isfile() and re.search(r"\.h(\.in)?$", name):
                    path = target + name.removeprefix(prefix)
                    text = tar.extractfile(member).read().decode()
                    path = "bits/alltypes.h" if path.endswith("alltypes.h.in") else path.removesuffix(".in")
                    files[path] = files.get(path, "") + text if path == "bits/alltypes.h" else text
    musl(files, out)
    data = given[1] if len(given) > 1 else fetch(LLVM_URL)
    count = 0
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        for member in tar:
            name = member.name.split("/", 1)[-1]
            if not member.isfile() or not name.startswith("libcxx/include/"):
                continue
            name = name.removeprefix("libcxx/include/")
            if name.startswith(("__cxx03/", "__config", "module", "CMake")) or name.endswith((".in", ".txt")) or name.startswith(("__pstl", "__support", "ext/")):
                continue
            # `<string.h>` and the like only wrap those of C.
            if "/" not in name and name.endswith(".h"):
                continue
            text = cpp(name, tar.extractfile(member).read().decode())
            if not text:
                continue
            target = out / "cxx" / (name if name.endswith(".h") else name + ".hpp")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text)
            count += 1
    (out / "cxx" / "__same.h").write_text(SAME)
    settle(out / "cxx")
    rows = [("musl", MUSL, "MIT", MUSL_URL), ("libc++", LLVM, "Apache-2.0 WITH LLVM-exception", LLVM_URL)]
    (out / "SOURCES.tsv").write_text("".join("\t".join(row) + "\n" for row in rows))
    print(f"{len(files)} files of musl {MUSL}, {count} of libc++ {LLVM}")


if __name__ == "__main__":
    main()
