from __future__ import annotations

import ast

from sci_data.mutators import (
    ALREADY_OPTIMAL_TEMPLATES,
    COST_TEMPLATES,
    RESOLUTION_LEVELS,
    degradation_series,
    degrade_source,
    generate_cost_pairs,
    generate_negative_mutations,
    generate_positive_mutations,
    inline_block,
    loop_comprehension,
    mutate_arithmetic,
    mutate_logic,
    mutate_off_by_one_range,
    normalize_expr,
    rename_alpha,
    render_cost_pair,
    swap_non_commutative,
)


def test_positive_mutators_valid_syntax_and_semantics() -> None:
    source = (
        "def f(xs: list[int], limit: int) -> list[int]:\n"
        "    threshold = limit + 1\n"
        "    return [item * 2 for item in xs if item > threshold and not (limit == 0)]\n"
    )
    renamed = rename_alpha(source)
    assert renamed is not None
    assert "xs_alt" in renamed
    assert "limit_alt" in renamed
    ast.parse(renamed)

    comp_to_loop = loop_comprehension(
        "def g(xs: list[int]) -> list[int]:\n    return [x + 1 for x in xs if x > 0]\n"
    )
    assert comp_to_loop is not None
    assert "for x in xs" in comp_to_loop
    assert "_comp_out.append" in comp_to_loop
    ast.parse(comp_to_loop)

    loop_to_comp = loop_comprehension(
        "def h(xs: list[int]) -> list[int]:\n"
        "    out = []\n"
        "    for x in xs:\n"
        "        if x > 0:\n"
        "            out.append(x + 1)\n"
        "    return out\n"
    )
    assert loop_to_comp is not None
    assert "return [x + 1 for x in xs if x > 0]" in loop_to_comp
    ast.parse(loop_to_comp)

    sum_comp = loop_comprehension(
        "def total(xs: list[int]) -> int:\n"
        "    acc = 0\n"
        "    for x in xs:\n"
        "        acc += x\n"
        "    return acc\n"
    )
    assert sum_comp is not None
    assert "sum(" in sum_comp
    ast.parse(sum_comp)

    inlined = inline_block("def q(x: int) -> int:\n    y = x + 1\n    return y * 2\n")
    assert inlined is not None
    assert "return (x + 1) * 2" in inlined
    ast.parse(inlined)

    normalized = normalize_expr(
        "def n(x: int) -> bool:\n    y = 1 + 2\n    return not (x == y)\n"
    )
    assert normalized is not None
    assert "y = 3" in normalized
    assert "return x != y" in normalized
    ast.parse(normalized)

    positives = generate_positive_mutations(source)
    strategies = {strategy for strategy, _ in positives}
    assert "rename_alpha" in strategies
    assert "loop_comprehension" in strategies
    assert "inline_block" in strategies
    for _, mutated in positives:
        ast.parse(mutated)


def test_negative_mutations_minimal_and_syntax_valid() -> None:
    source = (
        "def f(items: list[int], x: int) -> int:\n"
        "    items.append(x)\n"
        "    total = len(items) + x - 1\n"
        "    if x < 3 and x != 0:\n"
        "        total += 2\n"
        "    out = 0\n"
        "    for i in range(x):\n"
        "        out += total\n"
        "    return out - total\n"
    )
    mutations = dict(generate_negative_mutations(source))
    expected = {
        "invert_condition",
        "mutate_arithmetic",
        "mutate_logic",
        "off_by_one_range",
        "delete_side_effect",
        "swap_non_commutative",
    }
    assert expected <= set(mutations)
    for mutated in mutations.values():
        ast.parse(mutated)
        assert mutated.strip() != source.strip()
    assert "x <= 3" in mutations["invert_condition"]
    assert "x < 3 or x != 0" in mutations["mutate_logic"]
    assert "range(x - 1)" in mutations["off_by_one_range"]
    assert "items.append(x)" not in mutations["delete_side_effect"]

    assert mutate_arithmetic("def f(x):\n    return x + 1\n") is not None
    assert mutate_logic("def f(x, y):\n    return x and y\n") is not None
    assert swap_non_commutative("def f(x, y):\n    return x - y\n") is not None
    assert mutate_off_by_one_range("def f(n):\n    return range(n)\n") is not None
    assert mutate_off_by_one_range("def f(x):\n    return x\n") is None


def test_degradation_r3_to_r0_preserves_identity_and_syntax() -> None:
    source = (
        "def score(values: list[int], bonus: int = 0) -> int:\n"
        "    total = len(values) + bonus\n"
        "    if total > 10:\n"
        "        total = sum(sorted(values)[:3]) + total\n"
        "    return total\n"
    )
    series = degradation_series(source)
    assert tuple(sorted(series)) == tuple(sorted(RESOLUTION_LEVELS))
    assert series[3] == source
    for level in RESOLUTION_LEVELS:
        variant = series[level]
        ast.parse(variant)
        tree = ast.parse(variant)
        func = tree.body[0]
        assert isinstance(func, ast.FunctionDef)
        assert func.name == "score"
    assert ": list[int]" in series[3]
    assert ": list[int]" not in series[2]
    assert "-> int" not in series[2]
    assert "getattr" in series[1]
    assert "__import__('builtins')" in series[1]
    assert "__dyn_builtins" in series[0]
    assert "__import__('builtins')" in series[0]
    assert degrade_source(source, 2) == series[2]
    # Identite de fonction stable dans toutes les variantes degradees.
    assert [
        ast.parse(series[level]).body[0].name for level in RESOLUTION_LEVELS
    ] == ["score"] * 4


def test_cost_templates_categories_and_syntax() -> None:
    pairs = generate_cost_pairs(20)
    assert len(pairs) == 20
    polarities = [pair.polarity for pair in pairs]
    assert polarities.count("already_optimal") == 8
    assert polarities.count("improvable") == 12
    assert set(p.template for p in pairs) <= set(COST_TEMPLATES)
    for pair in pairs:
        ast.parse(pair.left_source)
        ast.parse(pair.right_source)
        assert pair.left_name == pair.right_name
        assert pair.right_source.strip() != pair.left_source.strip()
    already = render_cost_pair(ALREADY_OPTIMAL_TEMPLATES[0], 7)
    assert already.polarity == "already_optimal"
    assert "solve_already_optimal_constant_007" in already.reference_source
    assert already.reference_source.count("def ") == 1
    cost_pair = render_cost_pair("membership_lookup", 2)
    assert "set(range(n))" in cost_pair.reference_source
    assert "list(range(n))" in cost_pair.candidate_source
