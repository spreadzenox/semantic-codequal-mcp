"""Mutateurs deterministes de paires semantiques, negatives, cout et resolution.

Toutes les transformations operent sur l'AST d'une fonction Python complete et
produisent du code syntaxiquement valide. Les paires positives couvrent le
renommage alpha, le refactor boucle <-> comprehension, l'inline/factorisation
de bloc intra-fonction et la normalisation d'expressions pures. Les negatifs
sont des mutations minimales (bornes, operateurs, effet de bord, ordre). Les
paires de cout conservent des exemples deja optimaux pour mesurer le taux de
faux positifs. La degradation R3 -> R2 -> R1 -> R0 conserve l'identite de
fonction via les metadonnees d'ancetre.
"""

from __future__ import annotations

import ast
import copy
import hashlib
from dataclasses import asdict, dataclass, field
from typing import Any

POSITIVE_STRATEGIES: tuple[str, ...] = (
    "rename_alpha",
    "loop_comprehension",
    "inline_block",
    "normalize_expr",
)
NEGATIVE_STRATEGIES: tuple[str, ...] = (
    "invert_condition",
    "mutate_arithmetic",
    "mutate_logic",
    "off_by_one_range",
    "delete_side_effect",
    "swap_non_commutative",
)
RESOLUTION_LEVELS: tuple[int, ...] = (3, 2, 1, 0)
IMPROVABLE_TEMPLATES: tuple[str, ...] = (
    "membership_lookup",
    "string_join",
    "sort_outside_loop",
    "materialization",
    "repeated_copy",
    "nested_loop",
    "nested_dynamic",
)
ALREADY_OPTIMAL_TEMPLATES: tuple[str, ...] = (
    "already_optimal_constant",
    "already_optimal_linear",
    "already_optimal_set",
    "already_optimal_join",
)
COST_TEMPLATES: tuple[str, ...] = IMPROVABLE_TEMPLATES + ALREADY_OPTIMAL_TEMPLATES

KNOWN_BUILTINS: frozenset[str] = frozenset(
    {
        "abs",
        "all",
        "any",
        "bool",
        "chr",
        "dict",
        "enumerate",
        "filter",
        "float",
        "frozenset",
        "hash",
        "int",
        "isinstance",
        "iter",
        "len",
        "list",
        "map",
        "max",
        "min",
        "next",
        "ord",
        "print",
        "range",
        "repr",
        "reversed",
        "round",
        "set",
        "sorted",
        "str",
        "sum",
        "tuple",
        "zip",
    }
)


class MutatorError(Exception):
    """Erreur de mutation AST."""


@dataclass(frozen=True)
class MutantPair:
    """Paire/variante deterministe avec tracabilite de transformation."""

    strategy: str
    track: str
    polarity: str
    left_source: str
    right_source: str
    left_name: str
    right_name: str
    resolution_level: int = 3
    transform_origin: str = ""
    expected_label: str | None = None
    metadata: dict[str, Any] = field(default_factory=dict)
    ancestor_ids: tuple[str, ...] = ()
    function_id: str | None = None
    chunk_id: str | None = None
    template: str | None = None
    variant: int | None = None

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


def _parse_function(source: str, function_name: str | None = None) -> ast.FunctionDef:
    try:
        tree = ast.parse(source)
    except SyntaxError as exc:
        raise MutatorError(f"Source Python invalide: {exc}") from exc
    functions = [
        node
        for node in ast.walk(tree)
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    ]
    if not functions:
        raise MutatorError("Aucune fonction a muter")
    if function_name is not None:
        for node in functions:
            if node.name == function_name:
                return node  # type: ignore[return-value]
        raise MutatorError(f"Fonction {function_name!r} introuvable")
    return functions[0]  # type: ignore[return-value]


def _unparse_function(node: ast.FunctionDef | ast.AsyncFunctionDef) -> str:
    return ast.unparse(node).rstrip() + "\n"


def _ast_dump(node: ast.AST) -> str:
    return ast.dump(node, include_attributes=False)


def _sorted_nodes(node: ast.AST, node_type: type | tuple[type, ...]) -> list[Any]:
    found = [child for child in ast.walk(node) if isinstance(child, node_type)]
    return sorted(
        found,
        key=lambda item: (
            getattr(item, "lineno", 0),
            getattr(item, "col_offset", 0),
            _ast_dump(item),
        ),
    )


def _contains_name(node: ast.AST, name: str) -> bool:
    return any(
        isinstance(child, ast.Name) and child.id == name for child in ast.walk(node)
    )


class _RenameTransformer(ast.NodeTransformer):
    def __init__(self, mapping: dict[str, str]) -> None:
        self.mapping = mapping

    def visit_arg(self, node: ast.arg) -> ast.AST:
        if node.arg in self.mapping:
            node.arg = self.mapping[node.arg]
        return node

    def visit_Name(self, node: ast.Name) -> ast.AST:
        if node.id in self.mapping:
            node.id = self.mapping[node.id]
        return node


def rename_alpha(source: str) -> str | None:
    """Renommage alpha coherent des parametres et variables locales."""
    node = _parse_function(source)
    if isinstance(node, ast.AsyncFunctionDef):
        return None
    if _sorted_nodes(node, ast.Lambda) or any(
        isinstance(child, (ast.FunctionDef, ast.ClassDef))
        for child in ast.walk(node)
        if child is not node
    ):
        return None
    if any(
        isinstance(child, ast.Name)
        and child.id in {"locals", "eval", "exec", "vars", "globals"}
        and isinstance(child.ctx, ast.Load)
        for child in ast.walk(node)
    ):
        return None
    params: list[str] = [arg.arg for arg in node.args.posonlyargs + node.args.args]
    params.extend(arg.arg for arg in node.args.kwonlyargs)
    if node.args.vararg is not None:
        params.append(node.args.vararg.arg)
    if node.args.kwarg is not None:
        params.append(node.args.kwarg.arg)
    stored = {
        child.id
        for child in ast.walk(node)
        if isinstance(child, ast.Name) and isinstance(child.ctx, (ast.Store, ast.Del))
    }
    handlers = {
        child.name
        for child in ast.walk(node)
        if isinstance(child, ast.ExceptHandler) and child.name
    }
    forbidden = {"self", "cls"} | KNOWN_BUILTINS | {"True", "False", "None"}
    used_names = {
        child.id
        for child in ast.walk(node)
        if isinstance(child, ast.Name)
    } | set(params) | stored | handlers
    candidates = sorted((set(params) | stored | handlers) - forbidden)
    mapping: dict[str, str] = {}
    for name in candidates:
        if not name or name.startswith("__"):
            continue
        replacement = f"{name}_alt"
        suffix = 1
        while replacement in used_names or replacement in mapping.values():
            replacement = f"{name}_alt{suffix}"
            suffix += 1
        mapping[name] = replacement
    if not mapping:
        return None
    new_node = copy.deepcopy(node)
    transformed = _RenameTransformer(mapping).visit(new_node)
    ast.fix_missing_locations(transformed)
    if _ast_dump(transformed) == _ast_dump(node):
        return None
    return _unparse_function(transformed)  # type: ignore[arg-type]


class _PureExpressionChecker:
    """Verifie qu'une expression est pure (pas d'appel/effet de bord)."""

    ALLOWED = (
        ast.Name,
        ast.Constant,
        ast.BinOp,
        ast.UnaryOp,
        ast.BoolOp,
        ast.Compare,
        ast.Load,
        ast.Add,
        ast.Sub,
        ast.Mult,
        ast.Div,
        ast.FloorDiv,
        ast.Mod,
        ast.Pow,
        ast.Not,
        ast.USub,
        ast.UAdd,
        ast.And,
        ast.Or,
        ast.Eq,
        ast.NotEq,
        ast.Lt,
        ast.LtE,
        ast.Gt,
        ast.GtE,
        ast.Is,
        ast.IsNot,
        ast.In,
        ast.NotIn,
    )

    def is_pure(self, expr: ast.expr) -> bool:
        return all(isinstance(child, self.ALLOWED) for child in ast.walk(expr))


class _SubstituteName(ast.NodeTransformer):
    def __init__(self, name: str, replacement: ast.expr) -> None:
        self.name = name
        self.replacement = replacement
        self.count = 0

    def visit_Name(self, node: ast.Name) -> ast.AST:
        if node.id == self.name and isinstance(node.ctx, ast.Load):
            self.count += 1
            return ast.copy_location(copy.deepcopy(self.replacement), node)
        return node


def inline_block(source: str) -> str | None:
    """Inline une affectation locale pure a usage unique dans le return suivant."""
    node = _parse_function(source)
    body = node.body
    checker = _PureExpressionChecker()
    for index in range(len(body) - 1):
        stmt = body[index]
        nxt = body[index + 1]
        if (
            not isinstance(stmt, ast.Assign)
            or len(stmt.targets) != 1
            or not isinstance(stmt.targets[0], ast.Name)
        ):
            continue
        target = stmt.targets[0].id
        if not checker.is_pure(stmt.value) or _contains_name(stmt.value, target):
            continue
        if not isinstance(nxt, ast.Return) or nxt.value is None:
            continue
        loads = [
            child
            for child in ast.walk(node)
            if isinstance(child, ast.Name) and child.id == target
            and isinstance(child.ctx, ast.Load)
        ]
        stores = [
            child
            for child in ast.walk(node)
            if isinstance(child, ast.Name) and child.id == target
            and isinstance(child.ctx, (ast.Store, ast.Del))
        ]
        if len(loads) != 1 or len(stores) != 1:
            continue
        sub = _SubstituteName(target, stmt.value)
        new_value = sub.visit(copy.deepcopy(nxt.value))
        if sub.count != 1:
            continue
        nxt.value = new_value
        del body[index]
        ast.fix_missing_locations(node)
        return _unparse_function(node)
    return None


class _NormalizeExpressions(ast.NodeTransformer):
    _INVERT_COMPARE: dict[type[ast.cmpop], type[ast.cmpop]] = {
        ast.Eq: ast.NotEq,
        ast.NotEq: ast.Eq,
        ast.In: ast.NotIn,
        ast.NotIn: ast.In,
        ast.Lt: ast.GtE,
        ast.LtE: ast.Gt,
        ast.Gt: ast.LtE,
        ast.GtE: ast.Lt,
    }
    _INT_BINOPS: dict[type[ast.operator], Any] = {
        ast.Add: lambda a, b: a + b,
        ast.Sub: lambda a, b: a - b,
        ast.Mult: lambda a, b: a * b,
        ast.FloorDiv: lambda a, b: a // b,
        ast.Mod: lambda a, b: a % b,
    }

    def visit_UnaryOp(self, node: ast.UnaryOp) -> ast.AST:
        self.generic_visit(node)
        if not isinstance(node.op, ast.Not):
            return node
        operand = node.operand
        if isinstance(operand, ast.UnaryOp) and isinstance(operand.op, ast.Not):
            return ast.copy_location(
                ast.Call(
                    func=ast.Name(id="bool", ctx=ast.Load()),
                    args=[operand.operand],
                    keywords=[],
                ),
                node,
            )
        if isinstance(operand, ast.Compare) and len(operand.ops) == 1:
            mapped = self._INVERT_COMPARE.get(type(operand.ops[0]))
            if mapped is not None:
                op = mapped()
                return ast.copy_location(
                    ast.Compare(
                        left=operand.left,
                        ops=[op],
                        comparators=operand.comparators,
                    ),
                    node,
                )
        return node

    def visit_BinOp(self, node: ast.BinOp) -> ast.AST:
        self.generic_visit(node)
        if (
            isinstance(node.left, ast.Constant)
            and isinstance(node.right, ast.Constant)
            and isinstance(node.left.value, int)
            and not isinstance(node.left.value, bool)
            and isinstance(node.right.value, int)
            and not isinstance(node.right.value, bool)
            and type(node.op) in self._INT_BINOPS
        ):
            try:
                value = self._INT_BINOPS[type(node.op)](node.left.value, node.right.value)
            except (ZeroDivisionError, OverflowError):
                return node
            if abs(value) <= 10**9:
                return ast.copy_location(ast.Constant(value=value), node)
        return node


def normalize_expr(source: str) -> str | None:
    """Normalise des expressions pures (negations, comparaisons, constantes)."""
    node = _parse_function(source)
    original = _ast_dump(node)
    transformed = _NormalizeExpressions().visit(copy.deepcopy(node))
    ast.fix_missing_locations(transformed)
    if _ast_dump(transformed) == original:
        return None
    return _unparse_function(transformed)


def _replace_body_returns(
    body: list[ast.stmt],
    used_names: set[str],
) -> tuple[list[ast.stmt], bool, str | None]:
    new_body: list[ast.stmt] = []
    changed = False
    temp_name: str | None = None
    for stmt in body:
        if (
            isinstance(stmt, ast.Return)
            and isinstance(stmt.value, ast.ListComp)
            and len(stmt.value.generators) == 1
            and not stmt.value.generators[0].is_async
        ):
            comp = stmt.value
            gen = comp.generators[0]
            if any(isinstance(child, ast.NamedExpr) for child in ast.walk(comp)):
                new_body.append(stmt)
                continue
            temp = "_comp_out"
            suffix = 1
            while temp in used_names:
                temp = f"_comp_out{suffix}"
                suffix += 1
            used_names.add(temp)
            temp_name = temp
            inner: list[ast.stmt] = [
                ast.Expr(
                    value=ast.Call(
                        func=ast.Attribute(
                            value=ast.Name(id=temp, ctx=ast.Load()),
                            attr="append",
                            ctx=ast.Load(),
                        ),
                        args=[copy.deepcopy(comp.elt)],
                        keywords=[],
                    )
                )
            ]
            for condition in reversed(gen.ifs):
                inner = [
                    ast.If(
                        test=copy.deepcopy(condition),
                        body=inner,
                        orelse=[],
                    )
                ]
            loop = ast.For(
                target=copy.deepcopy(gen.target),
                iter=copy.deepcopy(gen.iter),
                body=inner,
                orelse=[],
            )
            init = ast.Assign(
                targets=[ast.Name(id=temp, ctx=ast.Store())],
                value=ast.List(elts=[], ctx=ast.Load()),
            )
            new_body.extend([init, loop, ast.Return(value=ast.Name(id=temp, ctx=ast.Load()))])
            changed = True
            continue
        if isinstance(stmt, (ast.If, ast.For, ast.While, ast.With, ast.Try)):
            for attr in ("body", "orelse", "finalbody"):
                nested = getattr(stmt, attr, None)
                if isinstance(nested, list):
                    updated, nested_changed, nested_temp = _replace_body_returns(
                        nested, used_names
                    )
                    if nested_changed:
                        setattr(stmt, attr, updated)
                        changed = True
                        temp_name = nested_temp or temp_name
            for handler in getattr(stmt, "handlers", []):
                updated, nested_changed, nested_temp = _replace_body_returns(
                    handler.body, used_names
                )
                if nested_changed:
                    handler.body = updated
                    changed = True
                    temp_name = nested_temp or temp_name
        new_body.append(stmt)
    return new_body, changed, temp_name


def _listcomp_to_loop_statements(
    comp: ast.ListComp,
    *,
    target_name: str,
) -> list[ast.stmt] | None:
    if (
        len(comp.generators) != 1
        or comp.generators[0].is_async
        or any(isinstance(child, ast.NamedExpr) for child in ast.walk(comp))
    ):
        return None
    gen = comp.generators[0]
    inner: list[ast.stmt] = [
        ast.Expr(
            value=ast.Call(
                func=ast.Attribute(
                    value=ast.Name(id=target_name, ctx=ast.Load()),
                    attr="append",
                    ctx=ast.Load(),
                ),
                args=[copy.deepcopy(comp.elt)],
                keywords=[],
            )
        )
    ]
    for condition in reversed(gen.ifs):
        inner = [
            ast.If(test=copy.deepcopy(condition), body=inner, orelse=[])
        ]
    loop = ast.For(
        target=copy.deepcopy(gen.target),
        iter=copy.deepcopy(gen.iter),
        body=inner,
        orelse=[],
    )
    init = ast.Assign(
        targets=[ast.Name(id=target_name, ctx=ast.Store())],
        value=ast.List(elts=[], ctx=ast.Load()),
    )
    return [
        init,
        loop,
        ast.Return(value=ast.Name(id=target_name, ctx=ast.Load())),
    ]


def comprehension_to_loop(source: str) -> str | None:
    """Refactore une liste en comprehension en boucle explicite equivalente."""
    node = _parse_function(source)
    used = {child.id for child in ast.walk(node) if isinstance(child, ast.Name)}
    body = node.body
    for index in range(len(body) - 1):
        stmt = body[index]
        nxt = body[index + 1]
        if (
            isinstance(stmt, ast.Assign)
            and len(stmt.targets) == 1
            and isinstance(stmt.targets[0], ast.Name)
            and isinstance(stmt.value, ast.ListComp)
            and isinstance(nxt, ast.Return)
            and isinstance(nxt.value, ast.Name)
            and nxt.value.id == stmt.targets[0].id
        ):
            statements = _listcomp_to_loop_statements(
                stmt.value, target_name=stmt.targets[0].id
            )
            if statements is not None:
                body[index : index + 2] = statements
                ast.fix_missing_locations(node)
                return _unparse_function(node)
    new_body, changed, _ = _replace_body_returns(node.body, used)
    if not changed:
        return None
    node.body = new_body
    ast.fix_missing_locations(node)
    return _unparse_function(node)


def loop_to_comprehension(source: str) -> str | None:
    """Refactore une boucle d'accumulation de liste/somme en comprehension."""
    node = _parse_function(source)
    body = node.body
    for index in range(len(body) - 2):
        init, loop, ret = body[index], body[index + 1], body[index + 2]
        if (
            isinstance(init, ast.Assign)
            and len(init.targets) == 1
            and isinstance(init.targets[0], ast.Name)
            and isinstance(init.value, ast.List)
            and not init.value.elts
            and isinstance(loop, ast.For)
            and not loop.orelse
            and isinstance(ret, ast.Return)
            and isinstance(ret.value, ast.Name)
            and ret.value.id == init.targets[0].id
        ):
            name = init.targets[0].id
            loads = sum(
                1
                for child in ast.walk(node)
                if isinstance(child, ast.Name)
                and child.id == name
                and isinstance(child.ctx, ast.Load)
            )
            stores = sum(
                1
                for child in ast.walk(node)
                if isinstance(child, ast.Name)
                and child.id == name
                and isinstance(child.ctx, ast.Store)
            )
            if loads != 2 or stores != 1:
                continue
            conditions: list[ast.expr] = []
            inner = loop.body
            while len(inner) == 1 and isinstance(inner[0], ast.If) and not inner[0].orelse:
                conditions.append(copy.deepcopy(inner[0].test))
                inner = inner[0].body
            if len(inner) != 1 or not isinstance(inner[0], ast.Expr):
                continue
            call = inner[0].value
            if not (
                isinstance(call, ast.Call)
                and isinstance(call.func, ast.Attribute)
                and isinstance(call.func.value, ast.Name)
                and call.func.value.id == name
                and call.func.attr == "append"
                and len(call.args) == 1
                and not call.keywords
            ):
                continue
            comp = ast.ListComp(
                elt=copy.deepcopy(call.args[0]),
                generators=[
                    ast.comprehension(
                        target=copy.deepcopy(loop.target),
                        iter=copy.deepcopy(loop.iter),
                        ifs=conditions,
                        is_async=0,
                    )
                ],
            )
            replacement = ast.Return(value=comp)
            body[index : index + 3] = [replacement]
            ast.fix_missing_locations(node)
            return _unparse_function(node)
        if (
            isinstance(init, ast.Assign)
            and len(init.targets) == 1
            and isinstance(init.targets[0], ast.Name)
            and isinstance(init.value, ast.Constant)
            and init.value.value == 0
            and isinstance(loop, ast.For)
            and not loop.orelse
            and len(loop.body) == 1
            and isinstance(loop.body[0], ast.AugAssign)
            and isinstance(loop.body[0].target, ast.Name)
            and loop.body[0].target.id == init.targets[0].id
            and isinstance(loop.body[0].op, ast.Add)
            and isinstance(ret, ast.Return)
            and isinstance(ret.value, ast.Name)
            and ret.value.id == init.targets[0].id
        ):
            name = init.targets[0].id
            loads = sum(
                1
                for child in ast.walk(node)
                if isinstance(child, ast.Name)
                and child.id == name
                and isinstance(child.ctx, ast.Load)
            )
            stores = sum(
                1
                for child in ast.walk(node)
                if isinstance(child, ast.Name)
                and child.id == name
                and isinstance(child.ctx, ast.Store)
            )
            if loads != 1 or stores != 2:
                # une lecture finale et deux ecritures (init + +=)
                continue
            genexp = ast.GeneratorExp(
                elt=copy.deepcopy(loop.body[0].value),
                generators=[
                    ast.comprehension(
                        target=copy.deepcopy(loop.target),
                        iter=copy.deepcopy(loop.iter),
                        ifs=[],
                        is_async=0,
                    )
                ],
            )
            replacement = ast.Return(
                value=ast.Call(
                    func=ast.Name(id="sum", ctx=ast.Load()),
                    args=[genexp],
                    keywords=[],
                )
            )
            body[index : index + 3] = [replacement]
            ast.fix_missing_locations(node)
            return _unparse_function(node)
    return None


def loop_comprehension(source: str) -> str | None:
    """Applique le refactor boucle <-> comprehension si un motif sur existe."""
    result = comprehension_to_loop(source)
    if result is not None:
        return result
    return loop_to_comprehension(source)


class _InvertCompareOps(ast.NodeTransformer):
    def __init__(self) -> None:
        self.done = False
        self.mapping: dict[type[ast.cmpop], type[ast.cmpop]] = {
            ast.Lt: ast.LtE,
            ast.LtE: ast.Lt,
            ast.Gt: ast.GtE,
            ast.GtE: ast.Gt,
            ast.Eq: ast.NotEq,
            ast.NotEq: ast.Eq,
            ast.In: ast.NotIn,
            ast.NotIn: ast.In,
            ast.Is: ast.IsNot,
            ast.IsNot: ast.Is,
        }

    def visit_Compare(self, node: ast.Compare) -> ast.AST:
        self.generic_visit(node)
        if not self.done:
            for index, op in enumerate(node.ops):
                replacement = self.mapping.get(type(op))
                if replacement is not None:
                    node.ops[index] = replacement()
                    self.done = True
                    break
        return node


def invert_condition(source: str) -> str | None:
    """Inverse une comparaison (ou nie une condition if/while)."""
    node = _parse_function(source)
    original = _ast_dump(node)
    transformer = _InvertCompareOps()
    transformed = transformer.visit(copy.deepcopy(node))
    if transformer.done:
        ast.fix_missing_locations(transformed)
        if _ast_dump(transformed) == original:
            return None
        return _unparse_function(transformed)
    if_node: ast.If | None = None
    for candidate in _sorted_nodes(transformed, (ast.If, ast.While)):
        test = candidate.test
        if isinstance(test, ast.UnaryOp) and isinstance(test.op, ast.Not):
            continue
        candidate.test = ast.UnaryOp(op=ast.Not(), operand=test)
        if_node = candidate
        break
    if if_node is None:
        return None
    ast.fix_missing_locations(transformed)
    return _unparse_function(transformed)


class _ArithmeticMutator(ast.NodeTransformer):
    _MAP: dict[type[ast.operator], type[ast.operator]] = {
        ast.Add: ast.Sub,
        ast.Sub: ast.Add,
        ast.Mult: ast.Add,
        ast.FloorDiv: ast.Mod,
        ast.Mod: ast.FloorDiv,
        ast.Div: ast.Mult,
        ast.Pow: ast.Mult,
        ast.BitAnd: ast.BitOr,
        ast.BitOr: ast.BitAnd,
    }

    def __init__(self) -> None:
        self.done = False

    def visit_BinOp(self, node: ast.BinOp) -> ast.AST:
        self.generic_visit(node)
        if not self.done and type(node.op) in self._MAP:
            node.op = self._MAP[type(node.op)]()
            self.done = True
        return node

    def visit_AugAssign(self, node: ast.AugAssign) -> ast.AST:
        self.generic_visit(node)
        if not self.done and type(node.op) in self._MAP:
            node.op = self._MAP[type(node.op)]()
            self.done = True
        return node


def mutate_arithmetic(source: str) -> str | None:
    """Mute un operateur arithmetique (Add<->Sub, Mult->Add, etc.)."""
    node = _parse_function(source)
    mutator = _ArithmeticMutator()
    transformed = mutator.visit(copy.deepcopy(node))
    if not mutator.done:
        return None
    ast.fix_missing_locations(transformed)
    return _unparse_function(transformed)


class _LogicMutator(ast.NodeTransformer):
    def __init__(self) -> None:
        self.done = False

    def visit_BoolOp(self, node: ast.BoolOp) -> ast.AST:
        self.generic_visit(node)
        if not self.done:
            node.op = ast.Or() if isinstance(node.op, ast.And) else ast.And()
            self.done = True
        return node


def mutate_logic(source: str) -> str | None:
    """Mute un operateur logique booleen (and <-> or)."""
    node = _parse_function(source)
    mutator = _LogicMutator()
    transformed = mutator.visit(copy.deepcopy(node))
    if not mutator.done:
        return None
    ast.fix_missing_locations(transformed)
    return _unparse_function(transformed)


def mutate_off_by_one_range(source: str) -> str | None:
    """Erreur de borne: range(n) -> range(n-1) (ou inverse)."""
    node = _parse_function(source)
    calls = sorted(
        (
            child
            for child in ast.walk(node)
            if isinstance(child, ast.Call)
            and isinstance(child.func, ast.Name)
            and child.func.id == "range"
            and child.args
            and not any(isinstance(arg, ast.Starred) for arg in child.args)
        ),
        key=lambda item: (item.lineno, item.col_offset),
    )
    if not calls:
        return None
    call = calls[0]
    stop_index = 0 if len(call.args) == 1 else 1
    stop = call.args[stop_index]
    if (
        isinstance(stop, ast.BinOp)
        and isinstance(stop.op, ast.Sub)
        and isinstance(stop.right, ast.Constant)
        and stop.right.value == 1
    ):
        call.args[stop_index] = copy.deepcopy(stop.left)
    else:
        call.args[stop_index] = ast.BinOp(
            left=stop,
            op=ast.Sub(),
            right=ast.Constant(value=1),
        )
    ast.fix_missing_locations(node)
    return _unparse_function(node)


def _remove_first_effect_statement(
    body: list[ast.stmt],
) -> tuple[bool, bool]:
    for index, stmt in enumerate(body):
        if isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Call):
            if len(body) == 1:
                body[index] = ast.Pass()
            else:
                del body[index]
            return True, False
        if isinstance(stmt, (ast.If, ast.For, ast.While, ast.With, ast.Try)):
            for attr in ("body", "orelse", "finalbody"):
                nested = getattr(stmt, attr, None)
                if isinstance(nested, list):
                    changed, inner_changed = _remove_first_effect_statement(nested)
                    if changed:
                        return True, inner_changed
            for handler in getattr(stmt, "handlers", []):
                changed, inner_changed = _remove_first_effect_statement(handler.body)
                if changed:
                    return True, inner_changed
    return False, False


def delete_side_effect(source: str) -> str | None:
    """Supprime le premier statement d'appel a effet de bord."""
    node = _parse_function(source)
    original = _ast_dump(node)
    changed, _ = _remove_first_effect_statement(node.body)
    if not changed:
        return None
    ast.fix_missing_locations(node)
    if _ast_dump(node) == original:
        return None
    return _unparse_function(node)


class _SwapOperands(ast.NodeTransformer):
    _NON_COMMUTATIVE = (ast.Sub, ast.Div, ast.FloorDiv, ast.Mod, ast.Pow)

    def __init__(self) -> None:
        self.done = False

    def visit_BinOp(self, node: ast.BinOp) -> ast.AST:
        self.generic_visit(node)
        if self.done:
            return node
        if _ast_dump(node.left) != _ast_dump(node.right) and (
            isinstance(node.op, self._NON_COMMUTATIVE)
            or (
                isinstance(node.op, ast.Add)
                and any(
                    isinstance(child, ast.Constant) and isinstance(child.value, str)
                    for child in (*ast.walk(node.left), *ast.walk(node.right))
                )
            )
        ):
            node.left, node.right = node.right, node.left
            self.done = True
        return node


def swap_non_commutative(source: str) -> str | None:
    """Echange les operandes d'une operation non commutative."""
    node = _parse_function(source)
    transformer = _SwapOperands()
    transformed = transformer.visit(copy.deepcopy(node))
    if transformer.done:
        ast.fix_missing_locations(transformed)
        return _unparse_function(transformed)
    # Fallback: echange deux statements d'effet consecutifs.
    for parent in ast.walk(node):
        for attr in ("body", "orelse", "finalbody"):
            statements = getattr(parent, attr, None)
            if not isinstance(statements, list):
                continue
            for index in range(len(statements) - 1):
                first, second = statements[index], statements[index + 1]
                if (
                    isinstance(first, ast.Expr)
                    and isinstance(second, ast.Expr)
                    and isinstance(first.value, ast.Call)
                    and isinstance(second.value, ast.Call)
                    and _ast_dump(first) != _ast_dump(second)
                ):
                    statements[index], statements[index + 1] = second, first
                    ast.fix_missing_locations(node)
                    return _unparse_function(node)
    # Fallback final: inverse les operandes d'une comparaison simple.
    compares = _sorted_nodes(node, ast.Compare)
    for compare in compares:
        if (
            len(compare.ops) == 1
            and isinstance(compare.ops[0], (ast.Lt, ast.LtE, ast.Gt, ast.GtE))
            and _ast_dump(compare.left) != _ast_dump(compare.comparators[0])
        ):
            compare.left, compare.comparators[0] = compare.comparators[0], compare.left
            ast.fix_missing_locations(node)
            return _unparse_function(node)
    return None


_NEGATIVE_FUNCTIONS = {
    "invert_condition": invert_condition,
    "mutate_arithmetic": mutate_arithmetic,
    "mutate_logic": mutate_logic,
    "off_by_one_range": mutate_off_by_one_range,
    "delete_side_effect": delete_side_effect,
    "swap_non_commutative": swap_non_commutative,
}


def generate_negative_mutations(source: str) -> list[tuple[str, str]]:
    """Retourne les mutations negatives minimales applicables (ordre stable)."""
    results: list[tuple[str, str]] = []
    for strategy in NEGATIVE_STRATEGIES:
        mutated = _NEGATIVE_FUNCTIONS[strategy](source)
        if mutated is not None and mutated.strip() != source.strip():
            results.append((strategy, mutated))
    return results


def generate_positive_mutations(source: str) -> list[tuple[str, str]]:
    """Retourne les mutations positives semantiques applicables (ordre stable)."""
    funcs = {
        "rename_alpha": rename_alpha,
        "loop_comprehension": loop_comprehension,
        "inline_block": inline_block,
        "normalize_expr": normalize_expr,
    }
    results: list[tuple[str, str]] = []
    for strategy in POSITIVE_STRATEGIES:
        mutated = funcs[strategy](source)
        if mutated is not None and mutated.strip() != source.strip():
            results.append((strategy, mutated))
    return results


class _StripAnnotations(ast.NodeTransformer):
    def visit_arg(self, node: ast.arg) -> ast.AST:
        node.annotation = None
        return node

    def visit_FunctionDef(self, node: ast.FunctionDef) -> ast.AST:
        node.returns = None
        self.generic_visit(node)
        return node

    def visit_AsyncFunctionDef(self, node: ast.AsyncFunctionDef) -> ast.AST:
        node.returns = None
        self.generic_visit(node)
        return node

    def visit_AnnAssign(self, node: ast.AnnAssign) -> ast.AST:
        self.generic_visit(node)
        if isinstance(node.target, ast.Name) and node.value is not None:
            return ast.Assign(targets=[node.target], value=node.value)
        return ast.Pass()


def _dynamic_builtin_expr(name: str, *, hoisted: bool) -> ast.expr:
    if hoisted:
        base: ast.expr = ast.Name(id="__dyn_builtins", ctx=ast.Load())
    else:
        base = ast.Call(
            func=ast.Name(id="__import__", ctx=ast.Load()),
            args=[ast.Constant(value="builtins")],
            keywords=[],
        )
    return ast.Call(
        func=ast.Name(id="getattr", ctx=ast.Load()),
        args=[base, ast.Constant(value=name)],
        keywords=[],
    )


class _DynamicCalls(ast.NodeTransformer):
    def __init__(self, *, hoisted: bool, limit: int | None = None) -> None:
        self.hoisted = hoisted
        self.limit = limit
        self.replaced = 0

    def visit_Call(self, node: ast.Call) -> ast.AST:
        self.generic_visit(node)
        if isinstance(node.func, ast.Name) and node.func.id in KNOWN_BUILTINS:
            if self.limit is not None and self.replaced >= self.limit:
                return node
            new_func = _dynamic_builtin_expr(node.func.id, hoisted=self.hoisted)
            node.func = new_func
            self.replaced += 1
        return node

    def visit_Import(self, node: ast.Import) -> ast.AST:
        if not self.hoisted:
            return node
        assignments: list[ast.stmt] = []
        for alias in node.names:
            binding = alias.asname or alias.name.split(".")[0]
            module = alias.name if alias.asname else alias.name.split(".")[0]
            assignments.append(
                ast.Assign(
                    targets=[ast.Name(id=binding, ctx=ast.Store())],
                    value=ast.Call(
                        func=ast.Name(id="__import__", ctx=ast.Load()),
                        args=[ast.Constant(value=module)],
                        keywords=[],
                    ),
                )
            )
        if len(assignments) == 1:
            return assignments[0]
        return ast.If(
            test=ast.Constant(value=True),
            body=assignments,
            orelse=[],
        )

    def visit_ImportFrom(self, node: ast.ImportFrom) -> ast.AST:
        if not self.hoisted or node.module is None:
            return node
        base = ast.Call(
            func=ast.Name(id="__import__", ctx=ast.Load()),
            args=[ast.Constant(value=node.module)],
            keywords=[],
        )
        assignments: list[ast.stmt] = []
        for alias in node.names:
            if alias.name == "*":
                continue
            binding = alias.asname or alias.name
            module_expr = copy.deepcopy(base)
            value = ast.Call(
                func=ast.Name(id="getattr", ctx=ast.Load()),
                args=[module_expr, ast.Constant(value=alias.name)],
                keywords=[],
            )
            assignments.append(
                ast.Assign(targets=[ast.Name(id=binding, ctx=ast.Store())], value=value)
            )
        if not assignments:
            return ast.Pass()
        if len(assignments) == 1:
            return assignments[0]
        return ast.If(test=ast.Constant(value=True), body=assignments, orelse=[])


def degrade_source(source: str, level: int) -> str:
    """Retourne la variante degradee R3/R2/R1/R0 d'une fonction.

    R3 = source originale (annotations conservees); R2 = annotations retirees;
    R1 = R2 + appels builtins connus remplaces par getattr dynamique;
    R0 = R1 + import dynamique hoiste (__dyn_builtins) et imports internes
    convertis en __import__/getattr.
    """
    if isinstance(level, bool) or not isinstance(level, int) or level not in RESOLUTION_LEVELS:
        raise MutatorError(f"Niveau de resolution invalide: {level!r}")
    if level == 3:
        return source
    node = _parse_function(source)
    if level == 2:
        transformed = _StripAnnotations().visit(copy.deepcopy(node))
        ast.fix_missing_locations(transformed)
        return _unparse_function(transformed)  # type: ignore[arg-type]
    if level == 1:
        stripped = _StripAnnotations().visit(copy.deepcopy(node))
        transformed = _DynamicCalls(hoisted=False).visit(stripped)
        ast.fix_missing_locations(transformed)
        return _unparse_function(transformed)  # type: ignore[arg-type]
    stripped = _StripAnnotations().visit(copy.deepcopy(node))
    transformed = _DynamicCalls(hoisted=True).visit(stripped)
    assert isinstance(transformed, (ast.FunctionDef, ast.AsyncFunctionDef))
    used = {child.id for child in ast.walk(transformed) if isinstance(child, ast.Name)}
    dyn_name = "__dyn_builtins"
    suffix = 1
    while dyn_name in used:
        dyn_name = f"__dyn_builtins{suffix}"
        suffix += 1
    if dyn_name != "__dyn_builtins":
        for child in ast.walk(transformed):
            if isinstance(child, ast.Name) and child.id == "__dyn_builtins":
                child.id = dyn_name
    init_assign = ast.Assign(
        targets=[ast.Name(id=dyn_name, ctx=ast.Store())],
        value=ast.Call(
            func=ast.Name(id="__import__", ctx=ast.Load()),
            args=[ast.Constant(value="builtins")],
            keywords=[],
        ),
    )
    body = list(transformed.body)
    insert_at = 0
    if (
        body
        and isinstance(body[0], ast.Expr)
        and isinstance(body[0].value, ast.Constant)
        and isinstance(body[0].value.value, str)
    ):
        insert_at = 1
    body.insert(insert_at, init_assign)
    transformed.body = body
    ast.fix_missing_locations(transformed)
    return _unparse_function(transformed)  # type: ignore[arg-type]


def degradation_series(source: str, levels: tuple[int, ...] = RESOLUTION_LEVELS) -> dict[int, str]:
    """Produit les variantes R3, R2, R1, R0 en conservant le nom de fonction."""
    return {level: degrade_source(source, level) for level in levels}


@dataclass(frozen=True)
class CostPairSpec:
    template: str
    variant: int
    reference_source: str
    candidate_source: str
    function_name: str
    expected_polarity: str
    polarity: str

    def to_pair(self) -> MutantPair:
        return MutantPair(
            strategy=self.template,
            track="cost",
            polarity=self.polarity,
            left_source=self.reference_source,
            right_source=self.candidate_source,
            left_name=self.function_name,
            right_name=self.function_name,
            resolution_level=3,
            transform_origin=f"cost:{self.template}",
            metadata={
                "template": self.template,
                "variant": self.variant,
                "expected_polarity": self.expected_polarity,
            },
            template=self.template,
            variant=self.variant,
        )


def render_cost_pair(template: str, variant: int) -> CostPairSpec:
    """Rend une paire reference optimale vs candidat (optimal ou non optimal)."""
    if template not in COST_TEMPLATES:
        raise MutatorError(f"Template de cout inconnu: {template!r}")
    if isinstance(variant, bool) or not isinstance(variant, int) or variant < 0:
        raise MutatorError("variant doit etre un entier >= 0")
    name = f"solve_{template}_{variant:03d}"
    k = (variant % 7) + 1
    limit = 8 + (variant % 3)
    if template == "membership_lookup":
        ref = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    members = set(range(n))\n"
            f"    total = offset\n"
            f"    for value in range(n):\n"
            f"        if value in members:\n"
            f"            total += 1\n"
            f"    return total\n"
        )
        cand = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    members = list(range(n))\n"
            f"    total = offset\n"
            f"    for value in range(n):\n"
            f"        if value in members:\n"
            f"            total += 1\n"
            f"    return total\n"
        )
        polarity = "improvable"
    elif template == "string_join":
        ref = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    chunk = 'x' * 96\n"
            f"    parts = [chunk + str(i + offset) for i in range(n)]\n"
            f"    return len(''.join(parts))\n"
        )
        cand = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    chunk = 'x' * 96\n"
            f"    out = ''\n"
            f"    for i in range(n):\n"
            f"        out = out + chunk + str(i + offset)\n"
            f"    return len(out)\n"
        )
        polarity = "improvable"
    elif template == "sort_outside_loop":
        ref = (
            f"def {name}(n: int) -> int:\n"
            f"    limit = {limit}\n"
            f"    items = list(range(n))\n"
            f"    items.sort(reverse=True)\n"
            f"    return sum(items[:min(limit, len(items))])\n"
        )
        cand = (
            f"def {name}(n: int) -> int:\n"
            f"    limit = {limit}\n"
            f"    items = list(range(n))\n"
            f"    for _ in range(n):\n"
            f"        items = sorted(items, reverse=True)\n"
            f"    return sum(items[:min(limit, len(items))])\n"
        )
        polarity = "improvable"
    elif template == "materialization":
        ref = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    return sum((i + offset) * (i + offset) for i in range(n))\n"
        )
        cand = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    values = [(i + offset) * (i + offset) for i in range(n)]\n"
            f"    return sum(values)\n"
        )
        polarity = "improvable"
    elif template == "repeated_copy":
        ref = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    data = list(range(n))\n"
            f"    return (data[0] if data else 0) + offset\n"
        )
        cand = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    data = list(range(n))\n"
            f"    for _ in range(n):\n"
            f"        data = data[:]\n"
            f"    return (data[0] if data else 0) + offset\n"
        )
        polarity = "improvable"
    elif template == "nested_loop":
        ref = (
            f"def {name}(n: int) -> int:\n"
            f"    total = {k}\n"
            f"    for i in range(n):\n"
            f"        total += i\n"
            f"    return total\n"
        )
        cand = (
            f"def {name}(n: int) -> int:\n"
            f"    total = {k}\n"
            f"    for i in range(n):\n"
            f"        inner = 0\n"
            f"        for j in range(n):\n"
            f"            inner += j\n"
            f"        total += i\n"
            f"    return total\n"
        )
        polarity = "improvable"
    elif template == "nested_dynamic":
        ref = (
            f"def {name}(n: int) -> int:\n"
            f"    total = {k}\n"
            f"    for i in range(n):\n"
            f"        total += i\n"
            f"    return total\n"
        )
        cand = (
            f"def {name}(n: int) -> int:\n"
            f"    total = {k}\n"
            f"    dyn_range = getattr(__import__('builtins'), 'range')\n"
            f"    for i in dyn_range(n):\n"
            f"        for _j in dyn_range(n):\n"
            f"            pass\n"
            f"        total += i\n"
            f"    return total\n"
        )
        polarity = "improvable"
    elif template == "already_optimal_constant":
        ref = (
            f"def {name}(n: int) -> int:\n"
            f"    return n * 2 + {k}\n"
        )
        cand = (
            f"def {name}(n: int) -> int:\n"
            f"    value = n * 2\n"
            f"    return value + {k}\n"
        )
        polarity = "already_optimal"
    elif template == "already_optimal_linear":
        ref = (
            f"def {name}(n: int) -> int:\n"
            f"    total = {k}\n"
            f"    for value in range(n):\n"
            f"        if value % 2 == 0:\n"
            f"            total += value\n"
            f"    return total\n"
        )
        cand = (
            f"def {name}(n: int) -> int:\n"
            f"    total = {k}\n"
            f"    values = range(n)\n"
            f"    for item in values:\n"
            f"        if item % 2 == 0:\n"
            f"            total += item\n"
            f"    return total\n"
        )
        polarity = "already_optimal"
    elif template == "already_optimal_set":
        ref = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    members = set(range(n))\n"
            f"    total = offset\n"
            f"    for value in range(n):\n"
            f"        if value in members:\n"
            f"            total += 1\n"
            f"    return total\n"
        )
        cand = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    members = {{value for value in range(n)}}\n"
            f"    total = offset\n"
            f"    for item in range(n):\n"
            f"        if item in members:\n"
            f"            total += 1\n"
            f"    return total\n"
        )
        polarity = "already_optimal"
    elif template == "already_optimal_join":
        ref = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    parts = [str(offset + i) for i in range(n)]\n"
            f"    return len(''.join(parts))\n"
        )
        cand = (
            f"def {name}(n: int) -> int:\n"
            f"    offset = {k}\n"
            f"    pieces = [str(i + offset) for i in range(n)]\n"
            f"    return len(''.join(pieces))\n"
        )
        polarity = "already_optimal"
    else:
        raise MutatorError(f"Template non implemente: {template}")
    # Validation syntaxique immediate.
    _parse_function(ref, name)
    _parse_function(cand, name)
    return CostPairSpec(
        template=template,
        variant=variant,
        reference_source=ref,
        candidate_source=cand,
        function_name=name,
        expected_polarity=polarity,
        polarity=polarity,
    )


def generate_cost_pairs(count: int) -> list[MutantPair]:
    """Genere exactement ``count`` paires de cout avec ~40% deja optimales."""
    if isinstance(count, bool) or not isinstance(count, int) or count < 0:
        raise MutatorError("count doit etre un entier >= 0")
    pairs: list[MutantPair] = []
    improvable_idx = 0
    optimal_idx = 0
    for index in range(count):
        if index % 5 in (2, 4):
            template = ALREADY_OPTIMAL_TEMPLATES[optimal_idx % len(ALREADY_OPTIMAL_TEMPLATES)]
            variant = optimal_idx
            optimal_idx += 1
        else:
            template = IMPROVABLE_TEMPLATES[improvable_idx % len(IMPROVABLE_TEMPLATES)]
            variant = improvable_idx
            improvable_idx += 1
        pairs.append(render_cost_pair(template, variant).to_pair())
    return pairs


def pair_fingerprint(left_source: str, right_source: str, strategy: str) -> str:
    payload = f"{strategy}\x00{left_source}\x00{right_source}".encode()
    return hashlib.sha256(payload).hexdigest()[:24]
