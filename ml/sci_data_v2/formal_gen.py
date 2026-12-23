"""Generateur deterministe multi-domaines de familles formellement verifiables.

Les programmes sont ecrits dans le sous-ensemble prouvable par ``sci``
(entiers/booleens annotes, ``+ - * // %``, comparaisons, ``and/or/not``,
``if/elif/else``, ternaires, retours anticipes, affectations augmentees). Une
famille fournit :

* des variantes semantiquement equivalentes de proximite syntaxique croissante
  (``Type-1`` mise en page, ``Type-2`` renommage alpha, ``Type-3`` statements
  inseres/decoupes/reordonnes, ``Type-4`` reecritures algebriques et de flot) ;
* des mutants quasi-clones semantiquement differents (negatifs difficiles) ;
* des fragments intra/inter-fonction avec spans d'octets UTF-8 exacts et le
  helper extrait (live-in -> live-out) servant d'objet de preuve ;
* des cas d'indetermination domines par des appels dynamiques/opaques.

Le label final n'est jamais decide ici : il provient de ``sci`` (oracle
formel) et la classe ``Type-k`` du classifieur syntaxique.
"""

from __future__ import annotations

import random
from collections.abc import Sequence
from dataclasses import dataclass, field

DOMAIN_VOCAB: dict[str, tuple[str, ...]] = {
    "auth_rbac": ("role", "grant", "level", "quota", "attempts", "scope"),
    "billing_ledger": ("amount", "fee", "credit", "debit", "balance", "tax"),
    "bioinformatics": ("reads", "depth", "score", "gap", "match", "codon"),
    "caching": ("hits", "misses", "ttl", "size", "evictions", "slot"),
    "chemistry": ("mass", "charge", "moles", "bonds", "valence", "ph"),
    "compression": ("window", "length", "offset", "symbol", "run", "bits"),
    "config_validation": ("limit", "default", "retries", "port", "timeout", "flags"),
    "crypto_encoding": ("key", "block", "nonce", "rounds", "pad", "word"),
    "database": ("rows", "pages", "cost", "index", "joins", "card"),
    "ecommerce": ("price", "qty", "discount", "stock", "cart", "coupon"),
    "finance": ("rate", "spread", "lot", "principal", "yield_", "term"),
    "gamedev": ("health", "armor", "damage", "speed", "frame", "level"),
    "geometry": ("x", "y", "width", "height", "radius", "angle"),
    "graphs": ("nodes", "edges", "degree", "weight", "hops", "root"),
    "iot_streams": ("reading", "sensor", "drift", "battery", "interval", "seq"),
    "linalg": ("row", "col", "pivot", "trace", "rank", "dim"),
    "logistics": ("parcels", "route", "load", "stops", "eta", "zone"),
    "networking": ("packets", "mtu", "latency", "jitter", "ttl_hops", "window"),
    "nlp": ("tokens", "vocab", "freq", "span", "pos", "lemma"),
    "observability": ("latency_ms", "errors", "samples", "budget", "p99", "alerts"),
    "parsing": ("depth", "token", "state", "line", "column", "indent"),
    "ranking_recsys": ("clicks", "views", "rank", "boost", "decay", "votes"),
    "scheduling": ("start", "end", "slack", "duration", "priority", "slot"),
    "search_trie": ("prefix", "nodes", "hits", "branch", "depth", "terms"),
    "signal_image": ("pixel", "gain", "offset", "kernel", "stride", "level"),
    "sql_etl": ("batch", "rows", "nulls", "chunk", "watermark", "lag"),
    "statistics": ("count", "total", "mean", "var", "bins", "trim"),
    "text_diff": ("inserted", "deleted", "common", "hunk", "context", "lines"),
    "timeseries": ("value", "lag", "trend", "season", "window", "step"),
    "workflow_dag": ("tasks", "deps", "retries", "level", "fanout", "done"),
}
DOMAINS: tuple[str, ...] = tuple(sorted(DOMAIN_VOCAB))
_LOCAL_STEMS = ("acc", "tmp", "part", "base", "adj", "step", "res", "val", "cur", "out")
_SUFFIXES = ("", "_v", "_n", "_x", "_k", "_q", "_r", "_s", "_t", "2")
_ARITH = ("+", "-", "*")
_CMP = ("<", "<=", ">", ">=", "==", "!=")
_NEG_CMP = {"<": ">=", "<=": ">", ">": "<=", ">=": "<", "==": "!=", "!=": "=="}
_SWAP_CMP = {"<": "<=", "<=": "<", ">": ">=", ">=": ">", "==": "!=", "!=": "=="}
_SWAP_OP = {"+": "-", "-": "+", "*": "+", "//": "%", "%": "//"}

# --- Expressions ---------------------------------------------------------------
# ('v', name) | ('c', int) | ('b', op, l, r) | ('cmp', op, l, r) | ('and', a, b)
# | ('or', a, b) | ('not', a) | ('ite', cond, a, b)

Expr = tuple


def _prec(expr: Expr) -> int:
    kind = expr[0]
    if kind in ("v", "c"):
        return 100
    if kind == "b":
        return {"+": 10, "-": 10, "*": 20, "//": 20, "%": 20}[expr[1]]
    if kind == "cmp":
        return 6
    if kind == "not":
        return 5
    if kind == "and":
        return 4
    if kind == "or":
        return 3
    return 1  # ite


def render_expr(expr: Expr, names: dict[str, str], *, spaced: bool = True) -> str:
    kind = expr[0]
    sp = " " if spaced else ""
    if kind == "v":
        return names.get(expr[1], expr[1])
    if kind == "c":
        return str(expr[1]) if expr[1] >= 0 else f"({expr[1]})"
    if kind == "b":
        op, left, right = expr[1], expr[2], expr[3]
        p = _prec(expr)
        ls = render_expr(left, names, spaced=spaced)
        rs = render_expr(right, names, spaced=spaced)
        if _prec(left) < p:
            ls = f"({ls})"
        # Gauche-associatif : parentheses a droite si priorite <= (non commutatif).
        if _prec(right) < p or (_prec(right) == p and right[0] == "b"):
            rs = f"({rs})"
        if op in ("//", "%", "*") and not spaced:
            return f"{ls}{op}{rs}"
        return f"{ls}{sp}{op}{sp}{rs}"
    if kind == "cmp":
        ls = render_expr(expr[2], names, spaced=spaced)
        rs = render_expr(expr[3], names, spaced=spaced)
        if _prec(expr[2]) <= 6:
            ls = f"({ls})"
        if _prec(expr[3]) <= 6:
            rs = f"({rs})"
        return f"{ls} {expr[1]} {rs}"
    if kind in ("and", "or"):
        p = _prec(expr)
        parts = []
        for sub in expr[1:]:
            text = render_expr(sub, names, spaced=spaced)
            parts.append(f"({text})" if _prec(sub) < p or _prec(sub) == 1 else text)
        return f" {kind} ".join(parts)
    if kind == "not":
        inner = render_expr(expr[1], names, spaced=spaced)
        return f"not ({inner})" if _prec(expr[1]) < 5 else f"not {inner}"
    if kind == "ite":
        cond = render_expr(expr[1], names, spaced=spaced)
        a = render_expr(expr[2], names, spaced=spaced)
        b = render_expr(expr[3], names, spaced=spaced)
        if _prec(expr[2]) <= 1:
            a = f"({a})"
        return f"{a} if {cond} else {b}"
    raise ValueError(kind)


def substitute(expr: Expr, env: dict[str, Expr]) -> Expr:
    kind = expr[0]
    if kind == "v":
        return env.get(expr[1], expr)
    if kind == "c":
        return expr
    if kind in ("b", "cmp"):
        return (kind, expr[1], substitute(expr[2], env), substitute(expr[3], env))
    if kind in ("and", "or"):
        return (kind, *[substitute(sub, env) for sub in expr[1:]])
    if kind == "not":
        return ("not", substitute(expr[1], env))
    if kind == "ite":
        return ("ite", substitute(expr[1], env), substitute(expr[2], env), substitute(expr[3], env))
    raise ValueError(kind)


def negate(cond: Expr) -> Expr:
    if cond[0] == "cmp":
        return ("cmp", _NEG_CMP[cond[1]], cond[2], cond[3])
    if cond[0] == "not":
        return cond[1]
    if cond[0] == "and":
        return ("or", *[negate(sub) for sub in cond[1:]])
    if cond[0] == "or":
        return ("and", *[negate(sub) for sub in cond[1:]])
    return ("not", cond)


def rewrite_algebra(expr: Expr, rng: random.Random) -> Expr:
    """Reecritures exactes sur Z : commutativite, distributivite, doublement."""
    kind = expr[0]
    if kind in ("v", "c"):
        return expr
    if kind == "b":
        op, left, right = expr[1], rewrite_algebra(expr[2], rng), rewrite_algebra(expr[3], rng)
        if op == "*" and right[0] == "b" and right[1] in ("+", "-") and rng.random() < 0.8:
            return ("b", right[1], ("b", "*", left, right[2]), ("b", "*", left, right[3]))
        if op == "*" and left[0] == "b" and left[1] in ("+", "-") and rng.random() < 0.8:
            return ("b", left[1], ("b", "*", left[2], right), ("b", "*", left[3], right))
        if op == "*" and right == ("c", 2):
            return ("b", "+", left, left)
        if op in ("+", "*") and rng.random() < 0.7:
            return ("b", op, right, left)
        if op == "-" and right[0] == "c" and rng.random() < 0.6:
            return ("b", "+", left, ("c", -right[1]))
        return ("b", op, left, right)
    if kind == "cmp":
        op, left, right = expr[1], rewrite_algebra(expr[2], rng), rewrite_algebra(expr[3], rng)
        flipped = {"<": ">", "<=": ">=", ">": "<", ">=": "<=", "==": "==", "!=": "!="}
        if rng.random() < 0.6:
            return ("cmp", flipped[op], right, left)
        return ("cmp", op, left, right)
    if kind in ("and", "or"):
        subs = [rewrite_algebra(sub, rng) for sub in expr[1:]]
        if rng.random() < 0.5:
            subs = list(reversed(subs))
        return (kind, *subs)
    if kind == "not":
        return negate(rewrite_algebra(expr[1], rng))
    if kind == "ite":
        cond = rewrite_algebra(expr[1], rng)
        a, b = rewrite_algebra(expr[2], rng), rewrite_algebra(expr[3], rng)
        if rng.random() < 0.5:
            return ("ite", negate(cond), b, a)
        return ("ite", cond, a, b)
    return expr


# --- Programmes ----------------------------------------------------------------


@dataclass
class Branch:
    cond: Expr | None  # None => else
    value: Expr


@dataclass
class Program:
    """``def f(params) -> int`` : affectations, chaine if/elif/else, retour."""

    params: list[str]
    bool_params: list[str]
    assigns: list[tuple[str, Expr]]
    result: str
    branches: list[Branch]
    ret: Expr
    domain: str
    doc: str = ""
    dead: list[tuple[str, Expr]] = field(default_factory=list)


def _vocab_names(domain: str, rng: random.Random, count: int, taken: set[str]) -> list[str]:
    stems = list(DOMAIN_VOCAB[domain])
    rng.shuffle(stems)
    out: list[str] = []
    for stem in stems + [f"{s}{i}" for i in range(9) for s in stems]:
        name = stem + rng.choice(_SUFFIXES)
        if name not in taken:
            taken.add(name)
            out.append(name)
        if len(out) == count:
            break
    return out


def _rand_arith(rng: random.Random, atoms: Sequence[str], depth: int) -> Expr:
    if depth <= 0 or rng.random() < 0.25:
        if rng.random() < 0.7 and atoms:
            return ("v", rng.choice(list(atoms)))
        return ("c", rng.randint(1, 9))
    op = rng.choices(("+", "-", "*", "//", "%"), weights=(5, 4, 4, 1, 1))[0]
    left = _rand_arith(rng, atoms, depth - 1)
    if op in ("//", "%"):
        return ("b", op, left, ("c", rng.randint(2, 7)))
    right = _rand_arith(rng, atoms, depth - 1)
    if left == right:
        right = ("c", rng.randint(1, 9))
    return ("b", op, left, right)


def _rand_cond(rng: random.Random, atoms: Sequence[str], bools: Sequence[str]) -> Expr:
    base = ("cmp", rng.choice(_CMP[:4]), ("v", rng.choice(list(atoms))), _rand_arith(rng, atoms, 1))
    if base[2] == base[3]:
        base = ("cmp", base[1], base[2], ("c", rng.randint(0, 20)))
    if bools and rng.random() < 0.35:
        return (rng.choice(("and", "or")), ("v", rng.choice(list(bools))), base)
    if rng.random() < 0.25:
        other = (
            "cmp",
            rng.choice(_CMP[:4]),
            ("v", rng.choice(list(atoms))),
            ("c", rng.randint(0, 30)),
        )
        return (rng.choice(("and", "or")), base, other)
    return base


def random_program(rng: random.Random, domain: str) -> Program:
    taken: set[str] = set()
    n_params = rng.randint(2, 4)
    params = _vocab_names(domain, rng, n_params, taken)
    bool_params: list[str] = []
    if rng.random() < 0.3:
        bool_params = [f"is_{rng.choice(DOMAIN_VOCAB[domain]).rstrip('_')}"]
        if bool_params[0] in taken:
            bool_params = ["enabled"]
        taken.add(bool_params[0])
    n_locals = rng.randint(1, 3)
    locals_ = [f"{rng.choice(_LOCAL_STEMS)}_{i}" for i in range(n_locals)]
    atoms = list(params)
    assigns: list[tuple[str, Expr]] = []
    for name in locals_:
        expr = _rand_arith(rng, atoms, rng.randint(1, 2))
        if expr[0] in ("v", "c"):
            expr = ("b", "+", ("v", rng.choice(atoms)), ("c", rng.randint(1, 9)))
        assigns.append((name, expr))
        atoms.append(name)
    result = "result"
    n_branches = rng.randint(1, 3)
    branches: list[Branch] = []
    for _ in range(n_branches):
        branches.append(Branch(_rand_cond(rng, atoms, bool_params), _rand_arith(rng, atoms, 2)))
    branches.append(Branch(None, _rand_arith(rng, atoms, 2)))
    ret = rng.choice(
        (
            ("v", result),
            ("b", "+", ("v", result), ("v", rng.choice(atoms))),
            ("b", "-", ("v", result), ("c", rng.randint(1, 5))),
            ("b", "*", ("v", result), ("c", rng.randint(2, 4))),
        )
    )
    doc = f"{domain.replace('_', ' ')}: {rng.choice(DOMAIN_VOCAB[domain])} rule"
    return Program(params, bool_params, assigns, result, branches, ret, domain, doc)


def _indent(level: int) -> str:
    return "    " * level


@dataclass
class Style:
    fname: str
    names: dict[str, str]
    typed: bool = True
    comments: bool = False
    docstring: bool = False
    blank_lines: bool = False
    spaced: bool = True


def render_program(prog: Program, style: Style) -> str:
    n = style.names
    sig_params = []
    for p in prog.params:
        sig_params.append(f"{n.get(p, p)}: int" if style.typed else n.get(p, p))
    for p in prog.bool_params:
        sig_params.append(f"{n.get(p, p)}: bool" if style.typed else n.get(p, p))
    ret_ann = " -> int" if style.typed else ""
    lines = [f"def {style.fname}({', '.join(sig_params)}){ret_ann}:"]
    if style.docstring:
        lines.append(f'{_indent(1)}"""{prog.doc}."""')
    for name, expr in prog.assigns + prog.dead:
        if style.comments:
            lines.append(f"{_indent(1)}# derive {n.get(name, name)}")
        lines.append(
            f"{_indent(1)}{n.get(name, name)} = {render_expr(expr, n, spaced=style.spaced)}"
        )
        if style.blank_lines:
            lines.append("")
    res = n.get(prog.result, prog.result)
    for index, branch in enumerate(prog.branches):
        if branch.cond is None:
            if index == 0:
                lines.append(
                    f"{_indent(1)}{res} = {render_expr(branch.value, n, spaced=style.spaced)}"
                )
                break
            lines.append(f"{_indent(1)}else:")
        else:
            kw = "if" if index == 0 else "elif"
            lines.append(f"{_indent(1)}{kw} {render_expr(branch.cond, n, spaced=style.spaced)}:")
        if style.comments and index == 0:
            lines.append(f"{_indent(2)}# main case")
        lines.append(f"{_indent(2)}{res} = {render_expr(branch.value, n, spaced=style.spaced)}")
    lines.append(f"{_indent(1)}return {render_expr(prog.ret, n, spaced=style.spaced)}")
    return "\n".join(lines) + "\n"


def fresh_names(prog: Program, rng: random.Random) -> dict[str, str]:
    """Renommage alpha coherent (parametres, locaux, resultat)."""
    taken: set[str] = set()
    out: dict[str, str] = {}
    pool = _vocab_names(prog.domain, rng, len(prog.params) + 2, taken)
    for p in prog.params:
        cand = pool.pop() if pool else f"arg{len(out)}"
        if cand in prog.params:
            cand = f"{cand}_in"
        out[p] = cand
    for p in prog.bool_params:
        out[p] = f"{p}_flag"
    for name, _expr in prog.assigns + prog.dead:
        out[name] = f"{rng.choice(_LOCAL_STEMS)}{rng.choice(_SUFFIXES)}_{len(out)}"
    out[prog.result] = rng.choice(("outcome", "answer", "value_out", "res_final", "ret"))
    return out


def variant_type3(prog: Program, rng: random.Random) -> Program:
    """Statements inseres (mort), decoupes ou reordonnes : semantique intacte."""
    assigns = list(prog.assigns)
    dead = list(prog.dead)
    ops = rng.sample(("dead", "split", "reorder", "dead2"), k=rng.randint(1, 2))
    for op in ops:
        if op in ("dead", "dead2"):
            dead.append(
                (
                    f"unused_{len(dead)}",
                    ("b", "*", ("v", rng.choice(prog.params)), ("c", rng.randint(2, 9))),
                )
            )
        elif op == "split" and assigns:
            idx = rng.randrange(len(assigns))
            name, expr = assigns[idx]
            if expr[0] == "b" and expr[3][0] == "b":
                tmp = f"{name}_part"
                assigns[idx : idx + 1] = [
                    (tmp, expr[3]),
                    (name, ("b", expr[1], expr[2], ("v", tmp))),
                ]
        elif op == "reorder" and len(assigns) >= 2:
            a_name, a_expr = assigns[0]
            b_name, b_expr = assigns[1]
            if a_name not in _free(b_expr):
                assigns[0], assigns[1] = assigns[1], assigns[0]
    return Program(
        prog.params,
        prog.bool_params,
        assigns,
        prog.result,
        prog.branches,
        prog.ret,
        prog.domain,
        prog.doc,
        dead,
    )


def _free(expr: Expr) -> set[str]:
    kind = expr[0]
    if kind == "v":
        return {expr[1]}
    if kind == "c":
        return set()
    out: set[str] = set()
    for sub in expr[1:]:
        if isinstance(sub, tuple):
            out |= _free(sub)
    return out


def render_type4(prog: Program, style: Style, rng: random.Random) -> str:
    """Reecriture d'algorithme : inline des locaux, flot en retours anticipes
    ou ternaire imbrique, algebre reordonnee/distribuee."""
    env: dict[str, Expr] = {}
    for name, expr in prog.assigns:
        env[name] = substitute(expr, env)
    n = style.names
    sig = []
    for p in prog.params:
        sig.append(f"{n.get(p, p)}: int" if style.typed else n.get(p, p))
    for p in prog.bool_params:
        sig.append(f"{n.get(p, p)}: bool" if style.typed else n.get(p, p))
    ret_ann = " -> int" if style.typed else ""
    lines = [f"def {style.fname}({', '.join(sig)}){ret_ann}:"]
    branches = [
        (substitute(b.cond, env) if b.cond else None, substitute(b.value, env))
        for b in prog.branches
    ]
    branches = [
        (None if c is None else rewrite_algebra(c, rng), rewrite_algebra(v, rng))
        for c, v in branches
    ]
    res_name = prog.result
    ret_expr = substitute(prog.ret, env)

    def finish(value: Expr) -> Expr:
        return rewrite_algebra(substitute(ret_expr, {res_name: value}), rng)

    mode = rng.choice(("early", "ternary", "inverted"))
    if mode == "ternary" or len(branches) == 1:
        expr: Expr = branches[-1][1]
        for cond, value in reversed(branches[:-1]):
            expr = ("ite", cond, value, expr)
        lines.append(f"    return {render_expr(finish(expr), n)}")
    elif mode == "early":
        for cond, value in branches[:-1]:
            lines.append(f"    if {render_expr(cond, n)}:")
            lines.append(f"        return {render_expr(finish(value), n)}")
        lines.append(f"    return {render_expr(finish(branches[-1][1]), n)}")
    else:
        # Premier test inverse : else en tete, reste en ternaire.
        cond0, value0 = branches[0]
        rest: Expr = branches[-1][1]
        for cond, value in reversed(branches[1:-1]):
            rest = ("ite", cond, value, rest)
        lines.append(f"    if {render_expr(negate(cond0), n)}:")
        lines.append(f"        return {render_expr(finish(rest), n)}")
        lines.append("    else:")
        lines.append(f"        return {render_expr(finish(value0), n)}")
    return "\n".join(lines) + "\n"


def mutate_program(prog: Program, rng: random.Random) -> tuple[Program, str]:
    """Mutant quasi-clone (operateur, constante, comparaison, branches)."""
    kinds = ["off_by_one", "operator", "comparison", "branch_swap", "return"]
    rng.shuffle(kinds)
    for kind in kinds:
        assigns = list(prog.assigns)
        branches = [Branch(b.cond, b.value) for b in prog.branches]
        ret = prog.ret
        if kind == "off_by_one":
            target = rng.randrange(len(branches))
            branches[target] = Branch(
                branches[target].cond, ("b", "+", branches[target].value, ("c", 1))
            )
        elif kind == "operator" and assigns:
            idx = rng.randrange(len(assigns))
            name, expr = assigns[idx]
            if expr[0] == "b" and expr[1] in _SWAP_OP:
                new_op = _SWAP_OP[expr[1]]
                right = expr[3] if new_op not in ("//", "%") else ("c", rng.randint(2, 5))
                assigns[idx] = (name, ("b", new_op, expr[2], right))
            else:
                continue
        elif kind == "comparison":
            conds = [i for i, b in enumerate(branches) if b.cond is not None and b.cond[0] == "cmp"]
            if not conds:
                continue
            i = rng.choice(conds)
            c = branches[i].cond
            branches[i] = Branch(("cmp", _SWAP_CMP[c[1]], c[2], c[3]), branches[i].value)
        elif kind == "branch_swap" and len(branches) >= 2:
            branches[0], branches[-1] = (
                Branch(branches[0].cond, branches[-1].value),
                Branch(None, branches[0].value),
            )
        elif kind == "return":
            ret = ("b", "-", prog.ret, ("c", rng.randint(1, 3)))
        else:
            continue
        mutant = Program(
            prog.params,
            prog.bool_params,
            assigns,
            prog.result,
            branches,
            ret,
            prog.domain,
            prog.doc,
            list(prog.dead),
        )
        return mutant, kind
    return Program(
        prog.params,
        prog.bool_params,
        prog.assigns,
        prog.result,
        prog.branches,
        ("b", "+", prog.ret, ("c", 1)),
        prog.domain,
        prog.doc,
        list(prog.dead),
    ), "return"


# --- Fragments --------------------------------------------------------------------


@dataclass
class Block:
    """Bloc de statements : live-ins -> live-out (fragment factorisable)."""

    live_in: list[str]
    out: str
    stmts: list[tuple[str, Expr]]  # affectations
    cond: Expr | None
    then: Expr
    other: Expr


def random_block(rng: random.Random, live_in: list[str], out: str) -> Block:
    stmts = [(out, _rand_arith(rng, live_in, 2))]
    if stmts[0][1][0] in ("v", "c"):
        stmts = [(out, ("b", "*", ("v", live_in[0]), ("c", rng.randint(2, 7))))]
    stmts.append((out, ("b", rng.choice(("+", "-")), ("v", out), _rand_arith(rng, live_in, 1))))
    cond = ("cmp", rng.choice(_CMP[:4]), ("v", out), ("c", rng.randint(0, 40)))
    then = ("b", "-", ("v", out), ("c", rng.randint(1, 15)))
    other = ("b", "+", ("v", out), ("v", rng.choice(live_in)))
    return Block(live_in, out, stmts, cond, then, other)


def render_block(
    block: Block, names: dict[str, str], level: int, *, dead: bool = False, split: bool = False
) -> list[str]:
    ind = _indent(level)
    o = names.get(block.out, block.out)
    lines = []
    for index, (name, expr) in enumerate(block.stmts):
        if split and index == 0 and expr[0] == "b":
            tmp = f"{o}_pre"
            lines.append(f"{ind}{tmp} = {render_expr(expr[2], names)}")
            lines.append(f"{ind}{names.get(name, name)} = {tmp} {expr[1]} {_paren(expr[3], names)}")
            continue
        lines.append(f"{ind}{names.get(name, name)} = {render_expr(expr, names)}")
    if dead:
        lines.append(f"{ind}{o}_trace = {names.get(block.live_in[0], block.live_in[0])} * 3")
    lines.append(f"{ind}if {render_expr(block.cond, names)}:")
    lines.append(f"{ind}    {o} = {render_expr(block.then, names)}")
    lines.append(f"{ind}else:")
    lines.append(f"{ind}    {o} = {render_expr(block.other, names)}")
    return lines


def _paren(expr: Expr, names: dict[str, str]) -> str:
    text = render_expr(expr, names)
    return f"({text})" if expr[0] == "b" else text


def mutate_block(block: Block, rng: random.Random) -> Block:
    choice = rng.choice(("cmp", "then", "other"))
    cond, then, other = block.cond, block.then, block.other
    if choice == "cmp" and cond is not None:
        cond = ("cmp", _SWAP_CMP[cond[1]], cond[2], ("b", "+", cond[3], ("c", 1)))
    elif choice == "then":
        then = ("b", "+", then, ("c", 2))
    else:
        other = ("b", "-", other, ("c", 1))
    return Block(block.live_in, block.out, block.stmts, cond, then, other)


def helper_source(lines: list[str], live_in: list[str], out: str, fname: str) -> str:
    """Helper extrait (objet de preuve) : params int -> live-out int."""
    base = min(len(line) - len(line.lstrip(" ")) for line in lines if line.strip())
    dedented = ["    " + line[base:] for line in lines]
    params = ", ".join(f"{p}: int" for p in live_in)
    return f"def {fname}({params}) -> int:\n" + "\n".join(dedented) + f"\n    return {out}\n"


@dataclass
class HostModule:
    """Module source + spans (octets UTF-8) des fonctions et fragments."""

    text: str
    functions: dict[str, tuple[int, int]]
    fragments: dict[str, tuple[int, int]]


def _byte_offsets(lines: list[str]) -> list[int]:
    offsets = [0]
    for line in lines:
        offsets.append(offsets[-1] + len((line + "\n").encode("utf-8")))
    return offsets


def build_host_module(
    funcs: list[tuple[str, list[str], list[tuple[str, int, int]]]],
    header: str = "",
) -> HostModule:
    """``funcs`` = [(nom, lignes, [(cle_fragment, ligne_debut, ligne_fin_excl)])]."""
    lines: list[str] = []
    if header:
        lines.extend(header.splitlines())
    func_ranges: dict[str, tuple[int, int]] = {}
    frag_ranges: dict[str, tuple[int, int]] = {}
    for name, flines, frags in funcs:
        start = len(lines)
        lines.extend(flines)
        func_ranges[name] = (start, len(lines))
        for key, a, b in frags:
            frag_ranges[key] = (start + a, start + b)
        lines.append("")
    offsets = _byte_offsets(lines)
    text = "\n".join(lines) + "\n"

    def span(rng: tuple[int, int]) -> tuple[int, int]:
        a, b = rng
        # fin exclusive sans le saut de ligne final du dernier statement
        return offsets[a], offsets[b] - 1

    return HostModule(
        text=text,
        functions={k: span(v) for k, v in func_ranges.items()},
        fragments={k: span(v) for k, v in frag_ranges.items()},
    )


# --- Indetermination (appels dynamiques/opaques) ---------------------------------

DYNAMIC_TEMPLATES: tuple[tuple[str, str], ...] = (
    (
        "getattr_dispatch",
        "def {f}(handler, {a}: int, {b}: int) -> int:\n"
        "    op = getattr(handler, '{attr}')\n"
        "    return op({a} + {b}) * {k}\n",
    ),
    (
        "eval_expr",
        "def {f}({a}: int, {b}: int) -> int:\n"
        "    expr = '{a} * {k} + {b}'\n"
        "    return eval(expr)\n",
    ),
    (
        "registry_call",
        "def {f}(registry, key, {a}: int) -> int:\n"
        "    action = registry[key]\n"
        "    return action({a}) + {k}\n",
    ),
    (
        "external_effect",
        "def {f}(client, {a}: int, {b}: int) -> int:\n"
        "    total = client.submit({a}, {b})\n"
        "    return total - {k}\n",
    ),
    (
        "dynamic_import",
        "def {f}(module_name, {a}: int) -> int:\n"
        "    mod = __import__(module_name)\n"
        "    return mod.{attr}({a}) * {k}\n",
    ),
)
DYNAMIC_VARIANTS: tuple[tuple[str, str], ...] = (
    (
        "getattr_dispatch",
        "def {f}(handler, {a}: int, {b}: int) -> int:\n"
        "    return {k} * getattr(handler, '{attr}')({b} + {a})\n",
    ),
    (
        "eval_expr",
        "def {f}({a}: int, {b}: int) -> int:\n    return eval('{b} + {a} * {k}')\n",
    ),
    (
        "registry_call",
        "def {f}(registry, key, {a}: int) -> int:\n    return {k} + registry[key]({a})\n",
    ),
    (
        "external_effect",
        "def {f}(client, {a}: int, {b}: int) -> int:\n    return client.submit({a}, {b}) - {k}\n",
    ),
    (
        "dynamic_import",
        "def {f}(module_name, {a}: int) -> int:\n"
        "    return {k} * getattr(__import__(module_name), '{attr}')({a})\n",
    ),
)


def dynamic_pair(rng: random.Random, domain: str, index: int) -> tuple[str, str, str]:
    """Paire dominee par un appel dynamique/opaque non tranchable."""
    t = index % len(DYNAMIC_TEMPLATES)
    kind, left_t = DYNAMIC_TEMPLATES[t]
    _kind2, right_t = DYNAMIC_VARIANTS[t]
    taken: set[str] = set()
    a, b = _vocab_names(domain, rng, 2, taken)
    a2, b2 = _vocab_names(domain, rng, 2, taken)
    attr = rng.choice(("apply", "compute", "resolve", "handle", "run"))
    k = rng.randint(2, 9)
    stem = rng.choice(DOMAIN_VOCAB[domain]).rstrip("_")
    left = left_t.format(f=f"{stem}_dispatch_{index}", a=a, b=b, attr=attr, k=k)
    right = right_t.format(f=f"{stem}_route_{index}", a=a2, b=b2, attr=attr, k=k)
    return kind, left, right


def boilerplate_class(rng: random.Random, domain: str, index: int) -> str:
    """Classe OO boilerplate (accesseurs/copie d'attributs) : negatif E."""
    taken: set[str] = set()
    fields = _vocab_names(domain, rng, 3, taken)
    cls = f"{domain.title().replace('_', '')}Record{index}"
    lines = [f"class {cls}:", f"    def __init__(self, {', '.join(fields)}):"]
    lines += [f"        self.{f} = {f}" for f in fields]
    for f in fields[:2]:
        lines += ["", f"    def get_{f}(self):", f"        return self.{f}"]
    return "\n".join(lines) + "\n"


__all__ = [
    "Block",
    "Branch",
    "DOMAINS",
    "DOMAIN_VOCAB",
    "HostModule",
    "Program",
    "Style",
    "boilerplate_class",
    "build_host_module",
    "dynamic_pair",
    "fresh_names",
    "helper_source",
    "mutate_block",
    "mutate_program",
    "random_block",
    "random_program",
    "render_block",
    "render_expr",
    "render_program",
    "render_type4",
    "variant_type3",
]
