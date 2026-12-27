#!/usr/bin/env python3
"""PHP's standard library as declarations: fetch, reduce, write.

    packs/php.py OUT [--cache DIR] [--pack standard|testing|laravel]

- JetBrains phpstorm-stubs, Apache-2.0: every function and class.
- Psalm's core stubs, MIT: the types of generic functions, iterators and
  collections, which take the place of the plain ones.

The other two packs are the public classes of what most projects call without
having it at hand: PHPUnit and its companions, Laravel (all MIT or BSD-3-Clause).

Only signatures, the first line of each description and the types survive.
"""
import argparse
import io
import re
import tarfile
import urllib.request
from pathlib import Path

GITHUB = "https://github.com/{}/archive/refs/tags/{}.tar.gz"
# Repository, tag, folder, licence.
PACKS = {
    "testing": [
        ("sebastianbergmann/phpunit", "11.5.58", "src/Framework", "BSD-3-Clause"),
        ("mockery/mockery", "1.6.15", "library", "BSD-3-Clause"),
        ("phpspec/prophecy", "v1.27.0", "src", "MIT"),
        ("phpspec/prophecy-phpunit", "v2.5.0", "src", "MIT"),
        ("php-fig/log", "3.0.2", "src", "MIT"),
        ("php-fig/container", "2.0.2", "src", "MIT"),
        ("php-fig/cache", "3.0.0", "src", "MIT"),
        ("php-fig/simple-cache", "3.0.0", "src", "MIT"),
        ("php-fig/event-dispatcher", "1.0.0", "src", "MIT"),
        ("php-fig/http-message", "2.0", "src", "MIT"),
        ("php-fig/http-client", "1.0.3", "src", "MIT"),
        ("php-fig/http-factory", "1.1.0", "src", "MIT"),
        ("php-fig/http-server-handler", "1.0.2", "src", "MIT"),
        ("php-fig/http-server-middleware", "1.0.2", "src", "MIT"),
    ],
    "laravel": [
        ("laravel/framework", "v13.49.0", "src", "MIT"),
        ("briannesbitt/Carbon", "3.16.1", "src", "MIT"),
    ],
}
SOURCES = {
    "jetbrains": "https://github.com/JetBrains/phpstorm-stubs/archive/refs/tags/v2026.3.1.tar.gz",
    "psalm": "https://github.com/vimeo/psalm/archive/refs/tags/6.22.0.tar.gz",
}
# What ships with PHP, and the extensions people install most.
EXTENSIONS = """
Core bcmath bz2 calendar ctype curl date dba dom enchant exif fileinfo filter fpm ftp gd gettext gmp
hash iconv imap intl json ldap libxml mbstring mcrypt mysql mysqli odbc openssl pcntl pcre PDO pgsql
Phar posix pspell random readline Reflection regex session shmop SimpleXML snmp soap sockets sodium
libsodium SPL SQLite sqlite3 standard superglobals sysvmsg sysvsem sysvshm tidy tokenizer uri xml
xmlreader xmlrpc xmlwriter xsl zip zlib Zend_OPcache com_dotnet FFI ffi
amqp apcu ast ds ev event gearman geoip gnupg igbinary imagick maxminddb memcache memcached mongodb
msgpack oauth oci8 opentelemetry parallel pcov rdkafka redis sqlsrv ssh2 uuid xdebug yaml zstd
"""
LANGUAGE = """<?php
/** Constructs that read like functions. */
/** Output one or more expressions. */
function echo(string ...$expressions): void {}
/** Output a string. */
function print(string $expression): int {}
/** Determine if a variable is declared and is different than null. */
function isset(mixed $var, mixed ...$vars): bool {}
/** Determine whether a variable is empty. */
function empty(mixed $var): bool {}
/** Unset a given variable. */
function unset(mixed $var, mixed ...$vars): void {}
/** Evaluate a string as PHP code. */
function eval(string $code): mixed {}
/** Set execution directives for a block of code. */
function declare(mixed $directive): void {}
/** Output a message and terminate the current script. */
function die(string|int $status = 0): never {}
/** Output a message and terminate the current script. */
function exit(string|int $status = 0): never {}
/**
 * Create a copy of an object.
 * @template T
 * @param T $object
 * @return T
 */
function clone(object $object): object {}
"""

# What neither source says in words: Psalm computes these in its own code.
GENERIC = {
    "array_map": "@template T @template U @param (callable(T): U)|null $callback @param array<T> $array @return array<U>",
    "array_filter": "@template K @template V @param array<K, V> $array @param (callable(V, K): mixed)|null $callback @return array<K, V>",
    "array_values": "@template T @param array<T> $array @return list<T>",
    "array_walk": "@template K @template T @param array<K, T> $array @param callable(T, K): mixed $callback",
    "array_pop": "@template T @param array<T> $array @return T|null",
    "array_shift": "@template T @param array<T> $array @return T|null",
    "array_reverse": "@template K @template V @param array<K, V> $array @return array<K, V>",
    "array_slice": "@template K @template V @param array<K, V> $array @return array<K, V>",
    "array_splice": "@template K @template V @param array<K, V> $array @return array<K, V>",
    "array_unique": "@template K @template V @param array<K, V> $array @return array<K, V>",
    "array_merge": "@template K @template V @param array<K, V> ...$arrays @return array<K, V>",
    "array_replace": "@template K @template V @param array<K, V> $array @return array<K, V>",
    "array_chunk": "@template T @param array<T> $array @return list<array<T>>",
    "array_fill": "@template T @param T $value @return array<int, T>",
    "array_fill_keys": "@template K @template T @param array<K> $keys @param T $value @return array<K, T>",
    "array_reduce": "@template T @template R @param array<T> $array @param callable(R, T): R $callback @param R $initial @return R",
    "array_find": "@template T @param array<T> $array @param callable(T): bool $callback @return T|null",
    "array_any": "@template T @param array<T> $array @param callable(T): bool $callback",
    "array_all": "@template T @param array<T> $array @param callable(T): bool $callback",
    "current": "@template T @param array<T>|object $array @return T|false",
    "end": "@template T @param array<T>|object $array @return T|false",
    "next": "@template T @param array<T>|object $array @return T|false",
    "prev": "@template T @param array<T>|object $array @return T|false",
    "reset": "@template T @param array<T>|object $array @return T|false",
    "usort": "@template T @param array<T> $array @param callable(T, T): int $callback",
    "uasort": "@template T @param array<T> $array @param callable(T, T): int $callback",
    "call_user_func": "@template T @param callable(): T $callback @return T",
    "call_user_func_array": "@template T @param callable(): T $callback @return T",
    "iterator_to_array": "@template K @template V @param Traversable<K, V>|array<K, V> $iterator @return array<K, V>",
}

TOKEN = re.compile(
    r"""(?P<doc>/\*\*.*?\*/)|(?P<comment>/\*.*?\*/|//[^\n]*|\#(?!\[)[^\n]*)
    |(?P<string>'(?:\\.|[^'\\])*'|"(?:\\.|[^"\\])*")
    |(?P<heredoc><<<\s*['"]?(?P<tag>\w+)['"]?\n.*?\n\s*(?P=tag))
    |(?P<attr>\#\[)|(?P<open><\?php)|(?P<space>\s+)
    |(?P<word>[\w\\$]+)|(?P<sign>.)""",
    re.S | re.X,
)
KEEP = re.compile(
    r"@(?:(?:psalm|phpstan)-)?(template-(?:extends|implements|use)|template(?:-covariant|-contravariant)?|param|"
    r"return|var|method|property(?:-read|-write)?|mixin|extends|implements|use)(?![-\w])\s*(.*)",
    re.S,
)


def tokens(source):
    return [(m.lastgroup if m.lastgroup != "tag" else "heredoc", m.group()) for m in TOKEN.finditer(source)]


def written_type(text):
    """Split `array<int, Foo> $x …` after the type."""
    depth, at, n = 0, 0, len(text)
    while at < n:
        c = text[at]
        if c in "<({[":
            depth += 1
        elif c in ">)}]":
            depth -= 1
        elif c.isspace() and depth <= 0:
            rest = text[at:].lstrip()
            before = text[:at].rstrip()
            if not (rest[:1] in "|&" or before[-1:] in "|&:,"):
                break
            at = n - len(rest)
            continue
        at += 1
    return " ".join(text[:at].split()), text[at:].strip()


def doc(comment):
    """The first line and the types of a docblock."""
    if not comment:
        return ""
    body = re.sub(r"^\s*\*? ?", "", comment[3:-2], flags=re.M).strip()
    parts = re.split(r"^\s*(?=@)", body, flags=re.M)
    first = re.sub(r"<[^>]+>", "", parts[0]).strip() if not body.startswith("@") else ""
    first = re.sub(r"\s+", " ", first.split("\n\n")[0]).strip()
    first = re.sub(r"^\((PHP|PECL|No version)[^)]*\)\s*", "", first)
    first = re.split(r"(?<=[.!?])\s", first)[0][:160].replace("*/", "")
    lines, best = [], {}
    for part in parts:
        m = KEEP.match(part)
        if not m:
            continue
        tag, rest = m.group(1), m.group(2)
        strong = part.startswith(("@psalm", "@phpstan"))
        if tag in ("param", "return", "var") or tag.startswith("property"):
            kind, rest = written_type(rest)
            name = re.match(r"[&.\s]*(\$\w+)", rest) if tag != "return" else None
            name = name.group(1) if name else ""
            if not kind or kind.startswith("$") and kind != "$this":
                continue
            text = f"@{tag} {kind} {name}".rstrip()
            key = (tag, name)
        else:
            text = f"@{tag} " + " ".join(rest.split("\n\n")[0].split())
            text = text.replace("@template-extends", "@extends").replace("@template-implements", "@implements")
            key = (tag, rest.split()[0] if tag.startswith("template") and rest.split() else text)
        if key in best:
            if strong:
                lines[best[key]] = text
            continue
        best[key] = len(lines)
        lines.append(text)
    if not lines:
        return f"/** {first} */" if first else ""
    return "/**\n" + "".join(f" * {x}\n" for x in ([first] if first else []) + lines) + " */"


def skip_group(toks, at):
    """Index after the group opened at `at`."""
    depth = 0
    while at < len(toks):
        kind, text = toks[at]
        if kind == "attr" or kind == "sign" and text in "([{":
            depth += 1
        elif kind == "sign" and text in ")]}":
            depth -= 1
            if depth == 0:
                return at + 1
        at += 1
    return at


def gone(attribute):
    """Said to exist only up to a PHP older than 8."""
    text = "".join(t for _, t in attribute)
    m = re.search(r"ElementAvailable\(.*?to:\s*['\"]([\d.]+)", text)
    return bool(m) and m.group(1) < "8.0"


def params(toks):
    """Parameters without attributes, nor those of an older PHP."""
    out, one, dead, depth, at = [], [], False, 0, 0
    while at < len(toks):
        kind, text = toks[at]
        if kind == "attr":
            end = skip_group(toks, at)
            dead |= gone(toks[at:end])
            at = end
            continue
        if kind in ("doc", "comment"):
            at += 1
            continue
        if kind == "sign" and text in "([{":
            depth += 1
        elif kind == "sign" and text in ")]}":
            depth -= 1
        if text == "," and depth == 0:
            if not dead:
                out.append(one)
            one, dead = [], False
        else:
            one.append(text if kind != "space" else " ")
        at += 1
    if "".join(one).strip() and not dead:
        out.append(one)
    return ", ".join("".join(p).strip() for p in out)


def items(toks):
    """(kind, name, doc, head, members or None) of each declaration."""
    out, at, comment, dead = [], 0, "", False
    n = len(toks)
    head = []
    while at < n:
        kind, text = toks[at]
        if kind == "attr":
            end = skip_group(toks, at)
            dead |= gone(toks[at:end])
            at = end
            continue
        if kind == "doc":
            comment = text
        elif kind in ("comment", "open"):
            pass
        elif kind == "space":
            head.append(" ")
        elif text == ";":
            words = "".join(head).split()
            if not dead and words and words[0] not in ("use", "namespace"):
                out.append(["line", member_name(words), comment, "".join(head).strip() + ";", None])
            elif words and words[0] == "namespace":
                out.append(["namespace", words[1], "", "", None])
            elif words and words[0] == "use":
                out.append(["use", "", "", "".join(head).strip() + ";", None])
            head, comment, dead = [], "", False
        elif text == "(" and "function" in "".join(head).split():
            end = skip_group(toks, at)
            words = "".join(head).split()
            name = words[words.index("function") + 1 :]
            name = "".join(name).lstrip("&")
            sign = "".join(head).strip() + "(" + params(toks[at + 1 : end - 1]) + ")"
            at = end
            tail = []
            while at < n and toks[at][1] not in "{;":
                if toks[at][0] not in ("comment", "doc"):
                    tail.append(toks[at][1] if toks[at][0] != "space" else " ")
                at += 1
            body = at < n and toks[at][1] == "{"
            end = skip_group(toks, at) if body else at + 1
            sign += "".join(tail).rstrip()
            if not dead:
                out.append(["function", name, comment, sign, body])
            at, head, comment, dead = end, [], "", False
            continue
        elif text == "{":
            end = skip_group(toks, at)
            words = "".join(head).split()
            if words and words[0] == "use":
                # `use A, B { a as b; }`
                out.append(["use", "", "", " ".join(words) + ";", None])
                at, head, comment, dead = end, [], "", False
                continue
            kinds = [w for w in words if w in ("class", "interface", "trait", "enum", "namespace")]
            if kinds and not dead:
                name = words[words.index(kinds[0]) + 1] if len(words) > 1 else ""
                inside = items(toks[at + 1 : end - 1])
                out.append([kinds[0], name, comment, " ".join(words), inside])
            elif not kinds:
                # `if (!function_exists(…)) { … }`
                out.extend(items(toks[at + 1 : end - 1]))
            at, head, comment, dead = end, [], "", False
            continue
        elif text == "}":
            head = []
        else:
            head.append(text)
        at += 1
    return out


def member_name(words):
    text = " ".join(words)
    m = re.search(r"\$(\w+)|const\s+(?:[\w\\|?]+\s+)?(\w+)\s*=|case\s+(\w+)", text)
    return next((g for g in m.groups() if g), "") if m else ""


def show(item, inside=False):
    kind, name, comment, head, more = item
    comment = doc(comment)
    comment = comment + "\n" if comment else ""
    if kind == "function":
        return comment + head + (" {}" if more else ";") + "\n"
    if kind == "line":
        if not inside and not head.startswith("const "):
            return ""
        # Values are not needed, except to know a constant exists.
        head = re.sub(r"=\s*(<<<.*|'(?:\\.|[^'\\])*'|\"(?:\\.|[^\"\\])*\");$", "= '';", head, flags=re.S)
        return comment + head + "\n"
    if kind == "use":
        return head + "\n"
    return comment + head + " {\n" + "".join(show(m, True) for m in more) + "}\n"


def spaces(found):
    """Group the items of a file by namespace."""
    out, name = {}, ""
    for item in found:
        if item[0] == "namespace" and item[4] is None:
            name = item[1]
        elif item[0] == "namespace":
            out.setdefault(item[1], []).extend(item[4])
        else:
            out.setdefault(name, []).append(item)
    return out


def refine(plain, better):
    """Types of `better` in place of those of `plain`."""
    named = {(i[0] == "function", i[1].lower()): i for i in better}
    for item in plain:
        if item[0] == "function" and item[1] in GENERIC:
            item[2] = merge(item[2], "/**\n" + GENERIC[item[1]].replace("@", "\n@").strip() + "\n*/")
            continue
        other = named.get((item[0] == "function", item[1].lower()))
        if not other or item[0] in ("line", "use"):
            continue
        if item[0] == "function":
            if other[2]:
                item[2] = merge(item[2], other[2])
        else:
            item[2] = merge(item[2], other[2])
            theirs = {m[1].lower(): m for m in other[4] if m[0] == "function"}
            for m in item[4]:
                if m[0] == "function" and m[1].lower() in theirs:
                    m[2] = merge(m[2], theirs[m[1].lower()][2])


def merge(plain, better):
    """The description of one docblock, the tags of the other where it has any."""
    if not better:
        return plain
    first = doc(plain)
    line = re.match(r"/\*\*\s*(?:\* )?([^@\n*][^\n]*?)\s*(?:\*/)?$", first, re.M)
    kept, theirs = [], doc(better)
    for tag in re.findall(r"^ \* (@.*)$", first, re.M):
        kind = tag.split()[0]
        name = (re.findall(r"\$\w+", tag) or [""])[-1]
        if kind == "@param" and re.search(re.escape(name) + r"$", theirs, re.M):
            continue
        if kind == "@return" and "@return" in theirs:
            continue
        if kind == "@template" and re.search(rf"@template\S* {tag.split()[1]}\b", theirs):
            continue
        kept.append(tag)
    tags = re.findall(r"^ \* (@.*)$", theirs, re.M)
    head = [line.group(1)] if line else []
    return "/**\n" + "".join(f" * {x}\n" for x in head + tags + kept) + " */"


def fetch(name, cache, url=None):
    folder = cache / name
    if not folder.exists():
        request = urllib.request.Request(url or SOURCES[name], headers={"User-Agent": "fetch-script/1.0"})
        with urllib.request.urlopen(request, timeout=120) as r:
            data = r.read()
        with tarfile.open(fileobj=io.BytesIO(data)) as tar:
            for m in tar.getmembers():
                m.name = m.name.partition("/")[2]
                if m.name and (m.isfile() or m.isdir()):
                    tar.extract(m, folder, filter="data")
    return folder


def credit(out, rows):
    (out / "SOURCES.tsv").write_text("".join("\t".join(row) + "\n" for row in rows))


def frameworks(out, cache, sources):
    out.mkdir(parents=True, exist_ok=True)
    rows, count = [], 0
    for repo, tag, inside, licence in sources:
        url = GITHUB.format(repo, tag)
        folder = fetch(repo.replace("/", "_"), cache, url)
        for f in sorted((folder / inside).rglob("*.php")):
            found = [i for i in items(tokens(f.read_text(errors="replace"))) if i[0] != "line"]
            # One file each, as in the source: the imports are those of the file.
            text = "".join(f"namespace {i[1]};\n" if i[0] == "namespace" and i[4] is None else show(i) for i in found)
            if "function " not in text and "class " not in text and "interface " not in text:
                continue
            count += text.count("function ")
            target = out / repo.split("/")[1] / f.relative_to(folder / inside)
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text("<?php\n" + text)
        rows.append((repo, tag, licence, url))
    credit(out, rows)
    print(count, "functions and methods in", out)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("out", type=Path)
    ap.add_argument("--cache", type=Path, default=Path("target/declarations/php-src"))
    ap.add_argument("--pack", choices=["standard", *PACKS], default="standard")
    a = ap.parse_args()
    if a.pack != "standard":
        return frameworks(a.out, a.cache, PACKS[a.pack])
    jetbrains, psalm = fetch("jetbrains", a.cache), fetch("psalm", a.cache)
    better = {}
    for f in sorted((psalm / "stubs").rglob("*.phpstub")):
        if f.name == "phpparser.phpstub" or "Immutable" in f.name or "Versioned" in f.name:
            continue
        for space, found in spaces(items(tokens(f.read_text()))).items():
            better.setdefault(space, []).extend(found)
    a.out.mkdir(parents=True, exist_ok=True)
    (a.out / "language.php").write_text(LANGUAGE)
    count = 0
    for ext in EXTENSIONS.split():
        folder = jetbrains / ext.replace("Zend_", "Zend ")
        if not folder.is_dir():
            continue
        texts = {}
        for f in sorted(folder.rglob("*.php")):
            for space, found in spaces(items(tokens(f.read_text(errors="replace")))).items():
                refine(found, better.get(space, []))
                if ext == "Core":
                    found = [i for i in found if i[1] not in ("exit", "die", "clone")]
                body = "".join(show(i) for i in found)
                count += body.count("function ")
                texts[space] = texts.get(space, "") + body
        # One namespace a file: a name is looked up in that of its file.
        for space, body in texts.items():
            name = "-".join([ext, *space.split("\\")]).strip("-")
            (a.out / f"{name}.php").write_text("<?php\n" + (f"namespace {space};\n" if space else "") + body)
    named = (("phpstorm-stubs", "Apache-2.0", SOURCES["jetbrains"]), ("Psalm", "MIT", SOURCES["psalm"]))
    credit(a.out, [(n, u.rsplit("/", 1)[1].removesuffix(".tar.gz"), licence, u) for n, licence, u in named])
    print(count, "functions and methods in", a.out)


main()
