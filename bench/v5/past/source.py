"""The functions of a source file, read by tree-sitter: a reader that owes nothing to sci.

A body is kept in three forms:
- `same`: a digest of its tokens where the names bound inside it (parameters, variables) are numbered in
  order of appearance. Two bodies with the same digest are the same code up to renaming. Names that come
  from outside (functions called, properties, literals) stay as they are.
- `lines`: the same tokens line by line, every bound name written `§`, to compare small edits.
- `grams`: digests of three tokens in a row of that form, to measure how close two bodies are.
"""
import hashlib
import importlib
import re
from collections import Counter

from tree_sitter import Language, Parser, Query, QueryCursor

GRAMMARS = {
    "javascript": ("tree_sitter_javascript", "language", "js jsx mjs cjs"),
    "typescript": ("tree_sitter_typescript", "language_typescript", "ts mts cts"),
    "tsx": ("tree_sitter_typescript", "language_tsx", "tsx"),
    "python": ("tree_sitter_python", "language", "py"),
    "java": ("tree_sitter_java", "language", "java"),
    "kotlin": ("tree_sitter_kotlin", "language", "kt kts"),
    "swift": ("tree_sitter_swift", "language", "swift"),
    "go": ("tree_sitter_go", "language", "go"),
    "rust": ("tree_sitter_rust", "language", "rs"),
    "ruby": ("tree_sitter_ruby", "language", "rb"),
    "php": ("tree_sitter_php", "language_php", "php"),
    "c": ("tree_sitter_c", "language", "c h"),
    "cpp": ("tree_sitter_cpp", "language", "cc cpp cxx hpp hh"),
    "csharp": ("tree_sitter_c_sharp", "language", "cs"),
}
LANGUAGE = {"." + e: name for name, (_, _, ends) in GRAMMARS.items() for e in ends.split()}
FUNCTIONS = {
    "javascript": "function_declaration generator_function_declaration method_definition arrow_function function_expression",
    "python": "function_definition",
    "java": "method_declaration constructor_declaration",
    "kotlin": "function_declaration",
    "swift": "function_declaration init_declaration",
    "go": "function_declaration method_declaration",
    "rust": "function_item",
    "ruby": "method singleton_method",
    "php": "function_definition method_declaration",
    "c": "function_definition",
    "csharp": "method_declaration constructor_declaration local_function_statement",
}
FUNCTIONS["typescript"] = FUNCTIONS["tsx"] = FUNCTIONS["javascript"]
FUNCTIONS["cpp"] = FUNCTIONS["c"]
# Where names are bound: whole nodes, and fields of nodes.
BINDERS = frozenset("""formal_parameters parameters lambda_parameters function_value_parameters variable_declaration
    parameter_list parameter closure_parameters method_parameters block_parameters inferred_parameters
    parameter_declaration catch_formal_parameter self_parameter""".split())
BOUND = frozenset({
    ("variable_declarator", "name"), ("arrow_function", "parameter"), ("catch_clause", "parameter"), ("for_in_statement", "left"),
    ("assignment", "left"), ("for_statement", "left"), ("for_in_clause", "left"), ("named_expression", "name"), ("as_pattern", "alias"),
    ("enhanced_for_statement", "name"), ("lambda_expression", "parameters"), ("short_var_declaration", "left"), ("var_spec", "name"),
    ("range_clause", "left"), ("let_declaration", "pattern"), ("for_expression", "pattern"), ("let_condition", "pattern"),
    ("init_declarator", "declarator"), ("declaration", "declarator"), ("foreach_statement", "left"), ("for_statement", "item"),
    ("property_declaration", "name"), ("if_statement", "bound_identifier"), ("guard_statement", "bound_identifier"),
})
NAMES = frozenset({"identifier", "simple_identifier", "variable_name"})
WRAPPERS = re.compile(rb"^(React\.)?(useCallback|memo|forwardRef)$")
CLASSES = re.compile(r"class|^impl_item$|^object_declaration$|^interface_declaration$|^struct|^enum_|^module$|^trait_item$|^protocol")
WORD = re.compile(rb"[A-Za-z_$][\w$]*")
MAX_BYTES = 1_500_000
_loaded = {}


def language(path):
    dot = path.rfind(".")
    return LANGUAGE.get(path[dot:].lower()) if dot > 0 else None


def grammar(name):
    if name not in _loaded:
        module, make, _ = GRAMMARS[name]
        lang = Language(getattr(importlib.import_module(module), make)())
        query = Query(lang, " ".join(f"({kind}) @f" for kind in FUNCTIONS[name].split()))
        _loaded[name] = Parser(lang), query
    return _loaded[name]


def digest(text):
    return hashlib.blake2b(text if isinstance(text, bytes) else text.encode("utf-8", "replace"), digest_size=8).digest()


def _text(node):
    return node.text.decode("utf-8", "replace")


def _own_name(node):
    """The name a function is declared with, or given at once: `const f = () => …`."""
    name = node.child_by_field_name("name")
    if name is None and node.type == "function_definition":
        at = node.child_by_field_name("declarator")
        while at is not None and at.child_by_field_name("declarator") is not None:
            at = at.child_by_field_name("declarator")
        name = at
    if name is None and node.type == "init_declaration":
        return "init"
    if name is not None:
        return _text(name)
    at = node.parent
    if at is not None and at.type == "arguments":
        call = at.parent
        callee = call.child_by_field_name("function") if call is not None else None
        if callee is None or not WRAPPERS.match(callee.text):
            return None
        at = call.parent
    if at is None:
        return None
    field = {"variable_declarator": "name", "pair": "key", "field_definition": "property", "public_field_definition": "name",
             "assignment_expression": "left"}.get(at.type)
    named = at.child_by_field_name(field) if field else None
    if named is None or named.type in ("object_pattern", "array_pattern", "computed_property_name"):
        return None
    return _text(named).split(".")[-1].strip("'\"#")


def _scope(node):
    out = []
    at = node.parent
    while at is not None:
        name = None
        if CLASSES.search(at.type):
            named = at.child_by_field_name("name") or at.child_by_field_name("type")
            name = _text(named) if named is not None else None
        elif "function" in at.type or "method" in at.type:
            name = _own_name(at)
        elif at.type == "pair" and at is not node.parent:
            key = at.child_by_field_name("key")  # an entry of a table
            name = _text(key).strip("'\"") if key is not None else None
        if name:
            out.append(name)
        at = at.parent
    return out[::-1]


def _leaves(node):
    stack = [node]
    while stack:
        at = stack.pop()
        if "comment" in at.type:
            continue
        if at.child_count == 0 or at.type == "variable_name":
            if at.end_byte > at.start_byte:
                yield at
        else:
            stack.extend(reversed(at.children))


def _bound(node, own):
    names = {own}
    stack = [node]
    while stack:
        at = stack.pop()
        kind = at.type
        if at.child_count == 0:
            continue
        for i, child in enumerate(at.children):
            if kind in BINDERS or (kind, at.field_name_for_child(i)) in BOUND:
                names.update(_text(x) for x in _leaves(child)
                             if x.type in NAMES or x.type == "shorthand_property_identifier_pattern")
            stack.append(child)
    return names


class Body:
    """What a function says, kept once for every version of a file that holds the same text."""
    __slots__ = ("same", "size", "lines", "grams", "refs", "text", "own")

    def __init__(self, node, name):
        body = node.child_by_field_name("body") or next((c for c in node.children if c.type == "function_body"), node)
        bound = _bound(node, name)
        order, tokens, plain, rows, refs = {}, [], [], {}, Counter()
        before = ""
        for leaf in _leaves(body):
            text = _text(leaf)
            if text == ";":
                continue
            local = text in bound or leaf.type == "variable_name" and text != "$this"  # PHP marks its variables
            if local and leaf.type in NAMES and before not in (".", "?.", "->", "::"):
                tokens.append(f"§{order.setdefault(text, len(order))}")
                plain.append("§")
            else:
                if "identifier" in leaf.type or leaf.type in ("name", "constant", "variable_name"):
                    refs[text] += 1
                tokens.append(text)
                plain.append(text)
            rows.setdefault(leaf.start_point[0], []).append(plain[-1])
            before = text
        self.size = len(tokens)
        self.same = digest("\0".join(tokens))
        self.lines = tuple(" ".join(r) for r in rows.values())
        self.grams = frozenset(hash_of(plain[i:i + 3]) for i in range(max(1, len(plain) - 2)))
        self.refs = refs
        self.text = _text(node)
        self.own = sum(x == name.encode() for x in WORD.findall(node.text))  # its own name in its own text


    def words(self):
        return Counter(w for x in WORD.findall(self.text.encode()) for w in words(x.decode()))


def hash_of(tokens):
    return int.from_bytes(digest("\0".join(tokens)), "big")


def words(name):
    name = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", name)
    return [w for w in re.split(r"[^a-z0-9]+", re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1 \2", name).lower()) if len(w) > 1]


def close(a, b):
    """Share of three-token runs two bodies have in common, from 0 to 1."""
    both = len(a.grams & b.grams)
    return both / (len(a.grams) + len(b.grams) - both)


class Function:
    __slots__ = ("name", "scope", "first", "last", "body", "id", "path")

    def __init__(self, name, scope, first, last, body):
        self.name, self.scope, self.first, self.last, self.body = name, scope, first, last, body
        self.id = self.path = None

    @property
    def full(self):
        return ".".join([*self.scope, self.name])


class Reader:
    """Reads blobs; one Body for each different text of a function."""

    def __init__(self):
        self.bodies = {}
        self.unread = 0

    def read(self, path, data):
        """`(functions, words of the file with their counts)`."""
        name = language(path)
        if name is None or len(data) > MAX_BYTES or b"\0" in data[:8000] or len(data) > 300 * (data.count(b"\n") + 20):
            self.unread += name is not None
            return [], Counter()
        parser, query = grammar(name)
        root = parser.parse(data).root_node
        found = []
        for node in QueryCursor(query).captures(root).get("f", ()):
            own = _own_name(node)
            if not own:
                continue
            key = (name, own, digest(node.text))
            body = self.bodies.get(key)
            if body is None:
                body = self.bodies[key] = Body(node, own)
            found.append(Function(own, _scope(node), node.start_point[0] + 1, node.end_point[0] + 1, body))
        found.sort(key=lambda f: (f.first, -f.last))
        return found, Counter(x.decode() for x in WORD.findall(data))
