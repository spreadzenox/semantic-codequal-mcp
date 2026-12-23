"""Rendu déterministe des paires de duplication et de leurs négatifs."""

from __future__ import annotations

import ast
import copy
from typing import Any

from .seedkit import (
    FRAGMENT_KINDS,
    StableRng,
    clone_input,
    find_all_spans,
    pick_names,
    stable_digest,
    stable_int,
)

SUBTYPE_NAMES: tuple[str, ...] = (
    "type1_renamed",
    "type2_expression_rewrite",
    "type3_inserted_logging",
    "type4_algorithm_alternative",
)

BUG_CYCLES: dict[str, tuple[str, ...]] = {
    "weighted_sum": ("off_by_one", "operator_inverted", "wrong_accumulator", "truncation"),
    "grouped_tally": ("off_by_one", "operator_inverted", "wrong_accumulator", "alias_bug"),
    "window_scan": ("off_by_one", "operator_inverted", "wrong_accumulator", "truncation"),
    "lookup_rank": ("off_by_one", "operator_inverted", "wrong_accumulator", "truncation"),
}

BUG_PUBLIC_NAMES: dict[str, str] = {
    "off_by_one": "off_by_one",
    "operator_inverted": "operator_inverted",
    "wrong_accumulator": "wrong_acc_init",
    "alias_bug": "alias_bug",
    "truncation": "truncation",
}

ALL_ROLES: tuple[str, ...] = (
    "log",
    "req",
    "rk",
    "values",
    "weights",
    "labels",
    "queries",
    "threshold",
    "width",
    "unit",
    "total",
    "count",
    "item",
    "weight",
    "index",
    "key",
    "bucket",
    "entries",
    "acc",
    "q",
    "val",
    "v2",
    "summary",
    "prefix",
    "pairs",
    "counts",
    "ordered",
    "rows",
    "guard_acc",
    "guard_item",
    "sample",
    "n_items",
    "preview",
    "low",
    "high",
    "mean_local",
    "xv",
    "wv",
    "lab",
    "start",
    "pos",
    "c",
    "fallback",
    "key2",
    "pair_x",
    "pair_w",
    "helper_name",
    "left",
)


def _fields(mod: Any) -> dict[str, str]:
    return dict(mod.FIELDS)


def _names(rng: StableRng) -> dict[str, str]:
    return pick_names(rng, ALL_ROLES)


def _fragment_block(
    names: dict[str, str],
    frag_kind: str,
    *,
    modulus: int,
    guard_width: int,
) -> list[str]:
    values = names["values"]
    log = names["log"]
    guard_acc = names["guard_acc"]
    guard_item = names["guard_item"]
    sample = names["sample"]
    limit_expr = f"min({guard_width}, len({values}))"
    if frag_kind == FRAGMENT_KINDS[0]:
        return [
            f"    {guard_acc} = 0",
            f"    for {guard_item} in {values}[: {limit_expr}]:",
            f"        {guard_acc} = ({guard_acc} * 31 + int({guard_item})) % {modulus}",
            f'    {log}.append(f"garde:{{{guard_acc}}}")',
        ]
    if frag_kind == FRAGMENT_KINDS[1]:
        return [
            f"    {guard_acc} = 0",
            f"    for {guard_item} in {values}[: {limit_expr}]:",
            f"        {guard_acc} = (int({guard_item}) + {guard_acc} * 31) % {modulus}",
            f'    {log}.append("garde:" + str({guard_acc}))',
        ]
    if frag_kind == FRAGMENT_KINDS[2]:
        return [
            f'    {log}.append("garde:debut")',
            f"    if len({values}) < 0:",
            '        raise ValueError("etat impossible")',
            f"    {guard_acc} = 0",
            f"    for {guard_item} in {values}[: {limit_expr}]:",
            f"        {guard_acc} = ({guard_acc} * 31 + int({guard_item})) % {modulus}",
            f'    {log}.append(f"garde:{{{guard_acc}}}")',
        ]
    return [
        f"    {guard_acc} = 0",
        f"    {sample} = {values}[: {limit_expr}]",
        f"    for {guard_item} in {sample}:",
        f"        {guard_acc} = ({guard_acc} * 31 + int({guard_item})) % {modulus}",
        f"    if {guard_acc} < 0:",
        '        raise ValueError("garde negative")',
        f'    {log}.append(f"garde:{{{guard_acc}}}")',
    ]


def _header(
    mod: Any,
    spec: dict[str, Any],
    names: dict[str, str],
    rng: StableRng,
    variant: str,
) -> list[str]:
    fields = _fields(mod)
    kind = spec["kind"]
    if kind == "weighted_sum":
        required = [
            fields["values"],
            fields["weights"],
            fields["threshold"],
            fields["scale"],
        ]
    elif kind == "grouped_tally":
        required = [fields["labels"], fields["values"], fields["threshold"]]
    elif kind == "window_scan":
        required = [fields["values"], fields["width"]]
    else:
        required = [fields["values"], fields["queries"], fields["threshold"]]
    ordered = rng.shuffled(required)
    req = names["req"]
    rk = names["rk"]
    log = names["log"]
    description = str(spec["description"])
    lines = [
        "def solve(data):",
        f'    """{mod.DOMAIN}: {description} — {variant}."""',
        f"    {log}: list[str] = []",
        f"    {req} = ({', '.join(repr(item) for item in ordered)},)",
        f"    for {rk} in {req}:",
        f"        if {rk} not in data:",
        f'            raise ValueError(f"champ requis manquant: {{{rk}}}")',
    ]
    return lines


def _extract_lines(
    mod: Any, spec: dict[str, Any], names: dict[str, str], rng: StableRng
) -> list[str]:
    fields = _fields(mod)
    kind = spec["kind"]
    log = names["log"]
    values = names["values"]
    lines: list[str] = []
    if kind == "weighted_sum":
        weights = names["weights"]
        cut = names["threshold"]
        unit = names["unit"]
        n_items = names["n_items"]
        low = names["low"]
        high = names["high"]
        preview = names["preview"]
        lines.extend(
            [
                f"    {values} = [int(v) for v in data[{fields['values']!r}]]",
                f"    {weights} = [int(v) for v in data[{fields['weights']!r}]]",
                f"    {cut} = int(data[{fields['threshold']!r}])",
                f"    {unit} = max(1, int(data[{fields['scale']!r}]))",
                f"    {n_items} = len({values})",
                f"    if {n_items} == 0:",
                '        return {"total": 0, "count": 0}',
                f"    {low} = min({values})",
                f"    {high} = max({values})",
                f"    {preview} = sorted({values}[: min(10, {n_items})])",
                f'    {log}.append(f"plage:{{{low}}}:{{{high}}}:{{{preview}[0]}}")',
            ]
        )
    elif kind == "grouped_tally":
        labels = names["labels"]
        cut = names["threshold"]
        n_items = names["n_items"]
        low = names["low"]
        high = names["high"]
        lines.extend(
            [
                f"    {labels} = [str(v) for v in data[{fields['labels']!r}]]",
                f"    {values} = [int(v) for v in data[{fields['values']!r}]]",
                f"    {cut} = int(data[{fields['threshold']!r}])",
                f"    {n_items} = min(len({labels}), len({values}))",
                f"    if {n_items} == 0:",
                "        return {}",
                f"    {low} = min({values})",
                f"    {high} = max({values})",
                f'    {log}.append(f"groupes:{{{n_items}}}:{{{low}}}:{{{high}}}")',
            ]
        )
    elif kind == "window_scan":
        width = names["width"]
        n_items = names["n_items"]
        total = names["total"]
        lines.extend(
            [
                f"    {values} = [int(v) for v in data[{fields['values']!r}]]",
                f"    {width} = int(data[{fields['width']!r}])",
                f"    {n_items} = len({values})",
                f"    {total} = 0",
                f"    if {n_items} == 0:",
                f"        return {total}",
                f'    {log}.append(f"fenetre:{{{width}}}:{{{n_items}}}")',
            ]
        )
    else:
        queries = names["queries"]
        cut = names["threshold"]
        n_items = names["n_items"]
        low = names["low"]
        high = names["high"]
        lines.extend(
            [
                f"    {values} = [int(v) for v in data[{fields['values']!r}]]",
                f"    {queries} = [int(v) for v in data[{fields['queries']!r}]]",
                f"    {cut} = int(data[{fields['threshold']!r}])",
                f"    {n_items} = len({values})",
                f"    if {n_items} == 0:",
                '        return {"total": 0, "counts": []}',
                f"    {low} = min({values})",
                f"    {high} = max({values})",
                f'    {log}.append(f"recherche:{{{low}}}:{{{high}}}")',
            ]
        )
    style = rng.randrange(0, 3)
    if style == 1 and kind != "window_scan":
        mean_local = names["mean_local"]
        sample = names["sample"]
        sample_len = f"min(24, {names['n_items']})"
        lines.extend(
            [
                f"    {sample} = {values}[: {sample_len}]",
                f"    {mean_local} = sum({sample}) // max(1, len({sample}))",
                f'    {log}.append(f"moyenne:{{{mean_local}}}")',
            ]
        )
    elif style == 2 and kind != "window_scan":
        preview = names["preview"]
        lines.extend(
            [
                f"    {preview} = {values}[: min(6, len({values}))]",
                f'    {log}.append(f"apercu:{{{preview}}}")',
            ]
        )
    return lines


def _empty_return(kind: str) -> list[str]:
    if kind == "weighted_sum":
        return ['    return {"total": 0, "count": 0}']
    if kind == "grouped_tally":
        return ["    return {}"]
    if kind == "window_scan":
        return ["    return 0"]
    return ['    return {"total": 0, "counts": []}']


def _k1_core(
    names: dict[str, str],
    subtype: int,
    bug: str | None,
) -> tuple[list[str], list[str]]:
    values = names["values"]
    weights = names["weights"]
    cut = names["threshold"]
    unit = names["unit"]
    total = names["total"]
    count = names["count"]
    xv = names["xv"]
    wv = names["wv"]
    log = names["log"]
    if bug is not None:
        cond = ">" if bug == "off_by_one" else ">="
        if bug == "operator_inverted":
            expr = f"{xv} + {wv}"
        elif bug == "truncation":
            expr = f"({xv} * {wv}) // ({unit} + 1)"
        else:
            expr = f"({xv} * {wv}) // {unit}"
        init = "1" if bug == "wrong_accumulator" else "0"
        comp = [
            f"    {total} = {init}",
            f"    {count} = 0",
            f"    for {xv}, {wv} in zip({values}, {weights}):",
            f"        if {xv} {cond} {cut}:",
            f"            {total} += {expr}",
            f"            {count} += 1",
        ]
        return comp, [f'    return {{"total": {total}, "count": {count}}}']
    if subtype == 0:
        comp = [
            f"    {total} = 0",
            f"    {count} = 0",
            f"    for {xv}, {wv} in zip({values}, {weights}):",
            f"        if {xv} >= {cut}:",
            f"            {total} += ({xv} * {wv}) // {unit}",
            f"            {count} += 1",
        ]
    elif subtype == 1:
        pairs = names["pairs"]
        pair_x = names["pair_x"]
        pair_w = names["pair_w"]
        comp = [
            f"    {pairs} = [({pair_x}, {pair_w}) for {pair_x}, {pair_w} in "
            f"zip({values}, {weights}) if {pair_x} >= {cut}]",
            f"    {total} = sum(({pair_x} * {pair_w}) // {unit} for {pair_x}, {pair_w} in {pairs})",
            f"    {count} = len({pairs})",
        ]
    elif subtype == 2:
        comp = [
            f"    {total} = 0",
            f"    {count} = 0",
            f'    {log}.append("phase:ponderation")',
            f"    for {xv}, {wv} in zip({values}, {weights}):",
            f"        if {xv} >= {cut}:",
            f"            if {wv} < 0:",
            '                raise ValueError("poids negatif")',
            f'            {log}.append(f"retenu:{{{xv}}}")',
            f"            {total} += ({xv} * {wv}) // {unit}",
            f"            {count} += 1",
        ]
    else:
        helper = names["helper_name"]
        pairs = names["pairs"]
        pair_x = names["pair_x"]
        pair_w = names["pair_w"]
        comp = [
            f"    def {helper}({xv}, {wv}):",
            f"        return ({xv} * {wv}) // {unit}",
            f"    {pairs} = [({pair_x}, {pair_w}) for {pair_x}, {pair_w} in "
            f"zip({values}, {weights}) if {pair_x} >= {cut}]",
            f"    {total} = sum({helper}({pair_x}, {pair_w}) for {pair_x}, {pair_w} in {pairs})",
            f"    {count} = len({pairs})",
        ]
    return comp, [f'    return {{"total": {total}, "count": {count}}}']


def _k2_core(
    names: dict[str, str],
    subtype: int,
    bug: str | None,
    key_width: int,
) -> tuple[list[str], list[str]]:
    labels = names["labels"]
    values = names["values"]
    cut = names["threshold"]
    buckets = names["bucket"]
    entries = names["entries"]
    summary = names["summary"]
    lab = names["lab"]
    val = names["val"]
    key = names["key"]
    log = names["log"]
    if bug == "alias_bug":
        fallback = names["fallback"]
        bucket = names["bucket"] + "_cell"
        comp = [
            f"    {buckets} = {{}}",
            f"    {fallback} = []",
            f"    for {lab}, {val} in zip({labels}, {values}):",
            f"        if {val} > {cut}:",
            f"            {key} = str({lab})[:{key_width}]",
            f"            {bucket} = {buckets}.get({key}, {fallback})",
            f"            {bucket}.append({val})",
            f"            {buckets}[{key}] = {bucket}",
            f"    {summary} = {{}}",
            f"    for {names['key2']}, {entries} in sorted({buckets}.items()):",
            f"        {summary}[{names['key2']}] = [sum({entries}), len({entries})]",
        ]
        return comp, [f"    return {summary}"]
    if bug is not None:
        cond = ">=" if bug == "off_by_one" else ">"
        append_expr = f"{val} * 2" if bug == "operator_inverted" else val
        init = "[1]" if bug == "wrong_accumulator" else "[]"
        comp = [
            f"    {buckets} = {{}}",
            f"    for {lab}, {val} in zip({labels}, {values}):",
            f"        if {val} {cond} {cut}:",
            f"            {key} = str({lab})[:{key_width}]",
            f"            if {key} not in {buckets}:",
            f"                {buckets}[{key}] = {init}",
            f"            {buckets}[{key}].append({append_expr})",
            f"    {summary} = {{}}",
            f"    for {names['key2']}, {entries} in sorted({buckets}.items()):",
            f"        {summary}[{names['key2']}] = [sum({entries}), len({entries})]",
        ]
        return comp, [f"    return {summary}"]
    if subtype == 0:
        comp = [
            f"    {buckets} = {{}}",
            f"    for {lab}, {val} in zip({labels}, {values}):",
            f"        if {val} > {cut}:",
            f"            {key} = str({lab})[:{key_width}]",
            f"            if {key} not in {buckets}:",
            f"                {buckets}[{key}] = []",
            f"            {buckets}[{key}].append({val})",
            f"    {summary} = {{}}",
            f"    for {names['key2']}, {entries} in sorted({buckets}.items()):",
            f"        {summary}[{names['key2']}] = [sum({entries}), len({entries})]",
        ]
    elif subtype == 1:
        rows = names["rows"]
        key2 = names["key2"]
        comp = [
            f"    {rows} = [(str({lab})[:{key_width}], {val}) for {lab}, {val} in "
            f"zip({labels}, {values}) if {val} > {cut}]",
            f"    {buckets} = {{}}",
            f"    for {key2}, {val} in {rows}:",
            f"        {buckets}.setdefault({key2}, []).append({val})",
            f"    {summary} = {{}}",
            f"    for {key2}, {entries} in sorted({buckets}.items()):",
            f"        {summary}[{key2}] = [sum({entries}), len({entries})]",
        ]
    elif subtype == 2:
        comp = [
            f"    {buckets} = {{}}",
            f'    {log}.append("phase:groupes")',
            f"    for {lab}, {val} in zip({labels}, {values}):",
            f"        if {val} > {cut}:",
            f"            {key} = str({lab})[:{key_width}]",
            f"            if not {key}:",
            '                raise ValueError("cle vide")',
            f'            {log}.append(f"groupe:{{{key}}}")',
            f"            if {key} not in {buckets}:",
            f"                {buckets}[{key}] = []",
            f"            {buckets}[{key}].append({val})",
            f"    {summary} = {{}}",
            f"    for {names['key2']}, {entries} in sorted({buckets}.items()):",
            f"        {summary}[{names['key2']}] = [sum({entries}), len({entries})]",
        ]
    else:
        key2 = names["key2"]
        comp = [
            f"    {buckets} = {{}}",
            f"    for {lab}, {val} in zip({labels}, {values}):",
            f"        if {val} > {cut}:",
            f"            {key} = str({lab})[:{key_width}]",
            f"            prev_sum, prev_cnt = {buckets}.get({key}, (0, 0))",
            f"            {buckets}[{key}] = (prev_sum + {val}, prev_cnt + 1)",
            f"    {summary} = {{}}",
            f"    for {key2}, {entries} in sorted({buckets}.items()):",
            f"        {summary}[{key2}] = [{entries}[0], {entries}[1]]",
        ]
    return comp, [f"    return {summary}"]


def _k3_core(
    names: dict[str, str],
    subtype: int,
    bug: str | None,
) -> tuple[list[str], list[str]]:
    values = names["values"]
    width = names["width"]
    total = names["total"]
    start = names["start"]
    acc = names["acc"]
    pos = names["pos"]
    val = names["val"]
    prefix = names["prefix"]
    log = names["log"]
    if bug is not None:
        if bug == "off_by_one":
            bound = f"len({values}) - {width}"
        else:
            bound = f"len({values}) - {width} + 1"
        init = "1" if bug == "wrong_accumulator" else "0"
        op = "-=" if bug == "operator_inverted" else "+="
        comp = [
            f"    {total} = {init}",
            f"    if 0 < {width} <= len({values}):",
            f"        for {start} in range({bound}):",
            f"            {acc} = 0",
            f"            for {pos} in range({start}, {start} + {width}):",
            f"                {acc} += {values}[{pos}]",
            f"            {total} {op} {acc}",
        ]
        ret = [f"    return {total} // 2"] if bug == "truncation" else [f"    return {total}"]
        return comp, ret
    if subtype == 0:
        comp = [
            f"    if 0 < {width} <= len({values}):",
            f"        for {start} in range(len({values}) - {width} + 1):",
            f"            {acc} = 0",
            f"            for {pos} in range({start}, {start} + {width}):",
            f"                {acc} += {values}[{pos}]",
            f"            {total} += {acc}",
        ]
    elif subtype == 1:
        comp = [
            f"    if 0 < {width} <= len({values}):",
            f"        {total} = sum(",
            f"            sum({values}[{start}:{start} + {width}])",
            f"            for {start} in range(len({values}) - {width} + 1)",
            "        )",
        ]
    elif subtype == 2:
        comp = [
            f"    if 0 < {width} <= len({values}):",
            f'        {log}.append(f"fenetre:{{{width}}}")',
            f"        for {start} in range(len({values}) - {width} + 1):",
            f"            {acc} = 0",
            f"            for {pos} in range({start}, {start} + {width}):",
            f"                if {pos} >= len({values}):",
            '                    raise ValueError("indice hors bornes")',
            f"                {acc} += {values}[{pos}]",
            f'            {log}.append(f"somme:{{{acc}}}")',
            f"            {total} += {acc}",
        ]
    else:
        comp = [
            f"    if 0 < {width} <= len({values}):",
            f"        {prefix} = [0]",
            f"        for {val} in {values}:",
            f"            {prefix}.append({prefix}[-1] + {val})",
            f"        for {start} in range(len({values}) - {width} + 1):",
            f"            {total} += {prefix}[{start} + {width}] - {prefix}[{start}]",
        ]
    return comp, [f"    return {total}"]


def _k4_core(
    names: dict[str, str],
    subtype: int,
    bug: str | None,
) -> tuple[list[str], list[str]]:
    values = names["values"]
    queries = names["queries"]
    cut = names["threshold"]
    ordered = names["ordered"]
    total = names["total"]
    counts = names["counts"]
    val = names["val"]
    v2 = names["v2"]
    q = names["q"]
    c = names["c"]
    log = names["log"]
    if bug is not None:
        count_cond = "<" if bug == "off_by_one" else "<="
        total_cond = ">" if bug == "operator_inverted" else ">="
        init = "1" if bug == "wrong_accumulator" else "0"
        append_expr = f"{c} // 2" if bug == "truncation" else c
        comp = [
            f"    {total} = {init}",
            f"    for {val} in {values}:",
            f"        if {val} {total_cond} {cut}:",
            f"            {total} += {val}",
            f"    {counts} = []",
            f"    for {q} in {queries}:",
            f"        {c} = 0",
            f"        for {v2} in {values}:",
            f"            if {v2} {count_cond} {q}:",
            f"                {c} += 1",
            f"        {counts}.append({append_expr})",
        ]
        return comp, [f'    return {{"total": {total}, "counts": {counts}}}']
    if subtype == 0:
        comp = [
            f"    {total} = 0",
            f"    for {val} in {values}:",
            f"        if {val} >= {cut}:",
            f"            {total} += {val}",
            f"    {counts} = []",
            f"    for {q} in {queries}:",
            f"        {c} = 0",
            f"        for {v2} in {values}:",
            f"            if {v2} <= {q}:",
            f"                {c} += 1",
            f"        {counts}.append({c})",
        ]
    elif subtype == 1:
        comp = [
            f"    {total} = sum({val} for {val} in {values} if {val} >= {cut})",
            f"    {counts} = [sum(1 for {v2} in {values} if {v2} <= {q}) for {q} in {queries}]",
        ]
    elif subtype == 2:
        comp = [
            f'    {log}.append("phase:total")',
            f"    {total} = 0",
            f"    for {val} in {values}:",
            f"        if {val} >= {cut}:",
            f"            if {val} == {cut}:",
            f'                {log}.append("seuil:egal")',
            f"            {total} += {val}",
            f'    {log}.append("phase:recherche")',
            f"    {counts} = []",
            f"    for {q} in {queries}:",
            f"        {c} = 0",
            f"        for {v2} in {values}:",
            f"            if {v2} <= {q}:",
            f"                {c} += 1",
            f"        {counts}.append({c})",
        ]
    else:
        comp = [
            "    from bisect import bisect_right",
            f"    {ordered} = sorted({values})",
            f"    {total} = sum({val} for {val} in {values} if {val} >= {cut})",
            f"    {counts} = [bisect_right({ordered}, {q}) for {q} in {queries}]",
        ]
    return comp, [f'    return {{"total": {total}, "counts": {counts}}}']


def _core(
    kind: str,
    names: dict[str, str],
    subtype: int,
    bug: str | None,
    key_width: int,
) -> tuple[list[str], list[str]]:
    if kind == "weighted_sum":
        return _k1_core(names, subtype, bug)
    if kind == "grouped_tally":
        return _k2_core(names, subtype, bug, key_width)
    if kind == "window_scan":
        return _k3_core(names, subtype, bug)
    return _k4_core(names, subtype, bug)


def _build_source(
    mod: Any,
    spec: dict[str, Any],
    *,
    rng: StableRng,
    side: str,
    subtype: int,
    frag_kind: str,
    bug: str | None,
    variant: str,
) -> tuple[str, str]:
    names = _names(rng)
    modulus = rng.choice((1000003, 1000033, 1000037, 1000099))
    guard_width = rng.randrange(6, 13)
    lines = _header(mod, spec, names, rng, f"{variant}-{side}")
    lines.extend(_extract_lines(mod, spec, names, rng))
    lines.append("    # préparation des contrôles d'intégrité")
    guard_lines = _fragment_block(names, frag_kind, modulus=modulus, guard_width=guard_width)
    lines.extend(guard_lines)
    lines.append("    # noyau de calcul du domaine")
    comp_lines, ret_lines = _core(
        str(spec["kind"]),
        names,
        subtype,
        bug,
        int(getattr(mod, "KEY_WIDTH", 3)),
    )
    lines.extend(comp_lines)
    lines.extend(guard_lines)
    lines.append("    # résultat synthétique du domaine")
    lines.extend(ret_lines)
    source = "\n".join(lines) + "\n"
    ast.parse(source)
    line_count = len(source.splitlines())
    if not 30 <= line_count <= 120:
        raise AssertionError(
            f"fonction hors bornes ({line_count} lignes) pour {mod.DOMAIN}/{spec['template_id']}"
        )
    block = "\n".join(guard_lines)
    return source, block


def _input_payload(mod: Any, seed: int, index: int, template_id: str) -> list[dict[str, Any]]:
    payload: list[dict[str, Any]] = []
    for size in (64, 128, 192):
        input_seed = stable_int("dup-input", mod.DOMAIN, template_id, seed, index, size)
        payload.append(mod.make_inputs(size, input_seed))
    return payload


def _make_base(mod: Any, seed: int, index: int, template_id: str) -> dict[str, Any]:
    base_seed = stable_int("witness-base", mod.DOMAIN, template_id, seed, index)
    return clone_input(mod.make_inputs(64, base_seed))


def _witness_for(mod: Any, kind: str, bug: str, base: dict[str, Any]) -> dict[str, Any]:
    witness: dict[str, Any] = copy.deepcopy(base)
    fields = _fields(mod)
    vf = fields["values"]
    n = len(witness[vf])
    if kind == "weighted_sum":
        wf = fields["weights"]
        tf = fields["threshold"]
        sf = fields["scale"]
        unit = max(2, int(witness.get(sf, 2)))
        witness[sf] = unit
        witness[tf] = 1
        witness[vf] = [0] * n
        witness[wf] = [1] * n
        if bug == "off_by_one":
            witness[vf][0] = 1
            witness[wf][0] = 5
        elif bug == "operator_inverted":
            witness[vf][0] = 20
            witness[wf][0] = 10
        elif bug == "truncation":
            witness[vf][0] = unit * (unit + 1) + 1
            witness[wf][0] = 1
        return witness
    if kind == "grouped_tally":
        lf = fields["labels"]
        tf = fields["threshold"]
        witness[tf] = 5
        witness[vf] = [0] * n
        labels = [str(v) for v in witness[lf]]
        if len(labels) < 2:
            labels = ["AAAA-0", "BBBB-1"] * ((n + 1) // 2)
            labels = labels[:n]
        labels[0] = "AAAA-0"
        labels[1] = "BBBB-1"
        witness[lf] = labels
        if bug == "off_by_one":
            witness[vf][0] = 5
            witness[vf][1] = 5
        elif bug == "wrong_accumulator":
            witness[vf][0] = 7
        else:
            witness[vf][0] = 7
            witness[vf][1] = 11
        return witness
    if kind == "window_scan":
        wf = fields["width"]
        witness[wf] = 3
        witness[vf] = [1] * n
        return witness
    qf = fields["queries"]
    tf = fields["threshold"]
    queries = [int(v) for v in witness[qf]]
    if not queries:
        queries = [5]
    witness[qf] = queries
    if bug == "truncation":
        witness[tf] = 5
        witness[vf] = [5] * n
        queries[0] = 5
    elif bug == "operator_inverted":
        witness[tf] = 5
        witness[vf] = [1] * n
        witness[vf][0] = 5
    elif bug == "wrong_accumulator":
        witness[tf] = 5
        witness[vf] = [1] * n
    else:
        witness[tf] = 5
        witness[vf] = [1] * n
        witness[vf][0] = 5
        queries[0] = 5
    return witness


def _fragment_payload(
    left_src: str,
    right_src: str,
    left_block: str,
    right_block: str,
    token: str,
    frag_kind: str,
) -> tuple[list[dict[str, Any]], list[list[int]], list[list[int]]]:
    left_all = find_all_spans(left_src, left_block)
    right_all = find_all_spans(right_src, right_block)
    if len(left_all) < 2 or len(right_all) < 2:
        raise AssertionError(
            f"fragment intra-fonction non dupliqué: {token} ({len(left_all)}/{len(right_all)})"
        )
    left_span = left_all[0]
    right_span = right_all[0]
    fragment = {
        "fragment_id": f"frag:{token}",
        "kind": frag_kind,
        "left_span": left_span,
        "right_span": right_span,
        "start_byte": left_span[0],
        "end_byte": left_span[1],
        "left_start_byte": left_span[0],
        "left_end_byte": left_span[1],
        "right_start_byte": right_span[0],
        "right_end_byte": right_span[1],
        "left_spans": left_all,
        "right_spans": right_all,
        "intra_function_duplicate": True,
        "length_left_bytes": left_span[1] - left_span[0],
        "length_right_bytes": right_span[1] - right_span[0],
    }
    return [fragment], left_all, right_all


def _boilerplate_source(
    mod: Any,
    spec: dict[str, Any],
    *,
    rng: StableRng,
    side: str,
    variant: str,
    bug: str,
) -> str:
    fields = _fields(mod)
    vf = fields["values"]
    wf = fields["weights"]
    tf = fields["threshold"]
    sf = fields["scale"]
    tag = stable_digest("boilerplate", mod.DOMAIN, spec["template_id"], variant, side)[:6]
    class_base = f"BaseRecord_{tag}"
    class_child = f"DomainRecord_{tag}"
    desc = str(spec["description"])
    if side == "left":
        compute_line = (
            "        return sum((x * w) // self.unit for x, w in zip(self.items, self.weights) "
            "if x >= self.threshold)"
        )
        threshold_copy = "        self.threshold = threshold"
    elif bug == "boilerplate_accessor":
        compute_line = (
            "        return sum((x * w) // self.unit for x, w in zip(self.items, self.weights) "
            "if x >= self.unit)"
        )
        threshold_copy = "        self.threshold = threshold"
    elif bug == "boilerplate_wrapper_target":
        compute_line = (
            "        return sum((x + w) // self.unit for x, w in zip(self.items, self.weights) "
            "if x >= self.threshold)"
        )
        threshold_copy = "        self.threshold = threshold"
    else:
        compute_line = (
            "        return sum((x * w) // self.unit for x, w in zip(self.items, self.weights) "
            "if x >= self.threshold)"
        )
        threshold_copy = "        self.threshold = unit"
    compute_body = [compute_line]
    lines = [
        f'"""Négatif boilerplate {mod.DOMAIN}: {desc} ({variant})."""',
        f"class {class_base}:",
        f'    """Copie d\'attributs triviale — {tag}."""',
        "    def __init__(self, items, weights, threshold, unit):",
        "        self.items = items",
        "        self.weights = weights",
        "        self.threshold = threshold",
        "        self.unit = unit",
        "    def limit(self):",
        "        return self.threshold",
        f"class {class_child}({class_base}):",
        "    def __init__(self, items, weights, threshold, unit):",
        "        super().__init__(items, weights, threshold, unit)",
        "        self.items = items",
        "        self.weights = weights",
        threshold_copy,
        "        self.unit = unit",
        "    def snapshot_items(self):",
        "        return self.items",
        "    def snapshot_weights(self):",
        "        return self.weights",
        "    def compute(self):",
        *compute_body,
        "def solve(data):",
        f'    """Wrapper minimal {mod.DOMAIN} (variante {variant})."""',
        f"    record = {class_child}(",
        f"        list(data.get({vf!r}, [])),",
        f"        list(data.get({wf!r}, [])),",
        f"        int(data.get({tf!r}, 0)),",
        f"        max(1, int(data.get({sf!r}, 1))),",
        "    )",
        '    return {"total": record.compute(), "count": len(record.snapshot_items())}',
    ]
    source = "\n".join(lines) + "\n"
    ast.parse(source)
    return source


def render_positive_record(
    mod: Any,
    spec: dict[str, Any],
    *,
    seed: int,
    index: int,
    occurrence: int,
    subtype: int,
) -> dict[str, Any]:
    template_id = str(spec["template_id"])
    frag_kind = FRAGMENT_KINDS[subtype % len(FRAGMENT_KINDS)]
    variant = f"v{seed}-{index}-{occurrence}"
    token = stable_digest("pos", mod.DOMAIN, template_id, seed, index)[:16]
    left_rng = StableRng("dup-left", mod.DOMAIN, template_id, seed, index, "positive")
    right_rng = StableRng("dup-right", mod.DOMAIN, template_id, seed, index, "positive")
    if subtype != 0:
        left_rng = StableRng("dup-left-base", mod.DOMAIN, template_id, seed, index)
    left_src, left_block = _build_source(
        mod,
        spec,
        rng=left_rng,
        side="left",
        subtype=0,
        frag_kind=frag_kind,
        bug=None,
        variant=variant,
    )
    right_src, right_block = _build_source(
        mod,
        spec,
        rng=right_rng,
        side="right",
        subtype=subtype,
        frag_kind=frag_kind,
        bug=None,
        variant=variant,
    )
    fragments, _, _ = _fragment_payload(
        left_src, right_src, left_block, right_block, token, frag_kind
    )
    inputs = _input_payload(mod, seed, index, template_id)
    left_span = fragments[0]["left_span"]
    right_span = fragments[0]["right_span"]
    family_id = f"dup:{mod.DOMAIN}:{template_id}:positive:{token}"
    record_template_id = f"{mod.DOMAIN}.{template_id}.{SUBTYPE_NAMES[subtype]}.{token}"
    return {
        "dataset": "dup_v2",
        "record_kind": "positive_pair",
        "polarity": "positive",
        "label": "EQUIVALENT",
        "family_id": family_id,
        "domain": mod.DOMAIN,
        "template_id": record_template_id,
        "template": template_id,
        "base_template_id": template_id,
        "left_name": "solve",
        "right_name": "solve",
        "left_source": left_src,
        "right_source": right_src,
        "inputs": inputs,
        "input_specs": [
            {"size": 64, "seed": stable_int("dup-input", mod.DOMAIN, template_id, seed, index, 64)},
            {
                "size": 128,
                "seed": stable_int("dup-input", mod.DOMAIN, template_id, seed, index, 128),
            },
            {
                "size": 192,
                "seed": stable_int("dup-input", mod.DOMAIN, template_id, seed, index, 192),
            },
        ],
        "left_span": left_span,
        "right_span": right_span,
        "start_byte": left_span[0],
        "end_byte": left_span[1],
        "fragments": fragments,
        "hotspot_spans": [],
        "hotspot_span": None,
        "witness_input": None,
        "make_inputs": {
            "domain": mod.DOMAIN,
            "seed": seed,
            "sizes": [64, 128, 192],
            "template_id": template_id,
        },
        "metadata": {
            "variant_kind": SUBTYPE_NAMES[subtype],
            "fragment_kind": frag_kind,
            "negative_kind": None,
            "description": spec["description"],
            "intra_function_duplicate": True,
            "left_lines": len(left_src.splitlines()),
            "right_lines": len(right_src.splitlines()),
            "signature": "solve(data)",
        },
    }


def render_hard_negative_record(
    mod: Any,
    spec: dict[str, Any],
    *,
    seed: int,
    index: int,
    occurrence: int,
    bug: str,
) -> dict[str, Any]:
    template_id = str(spec["template_id"])
    kind = str(spec["kind"])
    frag_kind = FRAGMENT_KINDS[2]
    variant = f"hn-{seed}-{index}-{occurrence}-{bug}"
    token = stable_digest("neg", mod.DOMAIN, template_id, bug, seed, index)[:16]
    left_rng = StableRng("dup-hn-left", mod.DOMAIN, template_id, seed, index, bug)
    right_rng = StableRng("dup-hn-right", mod.DOMAIN, template_id, seed, index, bug)
    left_src, left_block = _build_source(
        mod,
        spec,
        rng=left_rng,
        side="left",
        subtype=0,
        frag_kind=frag_kind,
        bug=None,
        variant=variant,
    )
    right_src, right_block = _build_source(
        mod,
        spec,
        rng=right_rng,
        side="right",
        subtype=0,
        frag_kind=frag_kind,
        bug=bug,
        variant=variant,
    )
    fragments, _, _ = _fragment_payload(
        left_src, right_src, left_block, right_block, token, frag_kind
    )
    base = _make_base(mod, seed, index, template_id)
    witness = _witness_for(mod, kind, bug, base)
    left_span = fragments[0]["left_span"]
    right_span = fragments[0]["right_span"]
    family_id = f"dup:{mod.DOMAIN}:{template_id}:negative:{bug}:{token}"
    record_template_id = f"{mod.DOMAIN}.{template_id}.hard_negative.{bug}.{token}"
    public_bug = BUG_PUBLIC_NAMES[bug]
    return {
        "dataset": "dup_v2",
        "record_kind": "hard_negative",
        "polarity": "hard_negative",
        "label": "DIFFERENT",
        "family_id": family_id,
        "domain": mod.DOMAIN,
        "template_id": record_template_id,
        "template": template_id,
        "base_template_id": template_id,
        "left_name": "solve",
        "right_name": "solve",
        "left_source": left_src,
        "right_source": right_src,
        "inputs": [witness],
        "input_specs": [
            {"size": 64, "seed": stable_int("witness-base", mod.DOMAIN, template_id, seed, index)}
        ],
        "left_span": left_span,
        "right_span": right_span,
        "start_byte": left_span[0],
        "end_byte": left_span[1],
        "fragments": fragments,
        "hotspot_spans": [],
        "hotspot_span": None,
        "witness_input": witness,
        "make_inputs": {
            "domain": mod.DOMAIN,
            "seed": seed,
            "sizes": [64],
            "template_id": template_id,
        },
        "metadata": {
            "variant_kind": "hard_negative_single_line",
            "fragment_kind": frag_kind,
            "negative_kind": public_bug,
            "mutation": public_bug,
            "description": spec["description"],
            "intra_function_duplicate": True,
            "left_lines": len(left_src.splitlines()),
            "right_lines": len(right_src.splitlines()),
            "signature": "solve(data)",
        },
    }


def render_boilerplate_record(
    mod: Any,
    spec: dict[str, Any],
    *,
    seed: int,
    index: int,
    occurrence: int,
    variant_idx: int,
) -> dict[str, Any]:
    template_id = str(spec["template_id"])
    bugs = (
        "boilerplate_oo_init",
        "boilerplate_accessor",
        "boilerplate_wrapper_target",
    )
    bug = bugs[variant_idx % len(bugs)]
    token = stable_digest("boiler", mod.DOMAIN, template_id, bug, seed, index)[:16]
    variant = f"bp-{seed}-{index}-{occurrence}"
    left_rng = StableRng("bp-left", mod.DOMAIN, template_id, seed, index, bug)
    right_rng = StableRng("bp-right", mod.DOMAIN, template_id, seed, index, bug)
    left_src = _boilerplate_source(mod, spec, rng=left_rng, side="left", variant=variant, bug=bug)
    right_src = _boilerplate_source(
        mod, spec, rng=right_rng, side="right", variant=variant, bug=bug
    )
    base = _make_base(mod, seed, index, template_id)
    witness = copy.deepcopy(base)
    fields = _fields(mod)
    vf = fields["values"]
    wf = fields["weights"]
    tf = fields["threshold"]
    sf = fields["scale"]
    n = len(witness[vf])
    witness[sf] = 2
    witness[vf] = [100] + [4] * (n - 1)
    if bug == "boilerplate_wrapper_target":
        witness[tf] = 0
        witness[wf] = [3] + [1] * (n - 1)
    else:
        witness[tf] = 1000
        witness[wf] = [1] * n
    family_id = f"dup:{mod.DOMAIN}:{template_id}:boilerplate:{bug}:{token}"
    record_template_id = f"{mod.DOMAIN}.{template_id}.{bug}.{token}"
    return {
        "dataset": "dup_v2",
        "record_kind": "boilerplate_negative",
        "polarity": "boilerplate_negative",
        "label": "NON_FACTORABLE",
        "family_id": family_id,
        "domain": mod.DOMAIN,
        "template_id": record_template_id,
        "template": template_id,
        "base_template_id": template_id,
        "left_name": "solve",
        "right_name": "solve",
        "left_source": left_src,
        "right_source": right_src,
        "inputs": [witness],
        "input_specs": [
            {"size": 64, "seed": stable_int("witness-base", mod.DOMAIN, template_id, seed, index)}
        ],
        "left_span": None,
        "right_span": None,
        "start_byte": None,
        "end_byte": None,
        "fragments": [],
        "hotspot_spans": [],
        "hotspot_span": None,
        "witness_input": witness,
        "make_inputs": {
            "domain": mod.DOMAIN,
            "seed": seed,
            "sizes": [64],
            "template_id": template_id,
        },
        "metadata": {
            "variant_kind": bug,
            "fragment_kind": None,
            "negative_kind": bug,
            "description": spec["description"],
            "intra_function_duplicate": False,
            "left_lines": len(left_src.splitlines()),
            "right_lines": len(right_src.splitlines()),
            "signature": "solve(data)",
        },
    }


def render_dup_record(
    mod: Any,
    spec: dict[str, Any],
    *,
    seed: int,
    index: int,
    occurrence: int,
    slot: int,
) -> dict[str, Any]:
    """Dispatch déterministe entre positif, négatif dur et boilerplate."""

    cycle = slot % 12
    template_index = int(mod.DUP_FAMILIES.index(str(spec["template_id"])))
    if cycle < 4:
        subtype = (template_index + occurrence + slot) % 4
        return render_positive_record(
            mod,
            spec,
            seed=seed,
            index=index,
            occurrence=occurrence,
            subtype=subtype,
        )
    if cycle < 8:
        kind = str(spec["kind"])
        bugs = BUG_CYCLES[kind]
        bug = bugs[(occurrence + template_index + slot) % len(bugs)]
        return render_hard_negative_record(
            mod,
            spec,
            seed=seed,
            index=index,
            occurrence=occurrence,
            bug=bug,
        )
    return render_boilerplate_record(
        mod,
        spec,
        seed=seed,
        index=index,
        occurrence=occurrence,
        variant_idx=occurrence + template_index,
    )
