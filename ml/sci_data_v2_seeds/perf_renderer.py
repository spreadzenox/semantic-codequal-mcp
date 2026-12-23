"""Rendu déterministe des paires de performance CPU/RAM par domaine."""

from __future__ import annotations

import ast
from typing import Any

from .seedkit import StableRng, find_span, pick_names, stable_digest, stable_int

PERF_ROLES: tuple[str, ...] = (
    "values",
    "labels",
    "queries",
    "threshold",
    "width",
    "total",
    "count",
    "item",
    "label",
    "q",
    "val",
    "v2",
    "key",
    "mod",
    "seen",
    "need",
    "residue",
    "ordered",
    "prefix",
    "start",
    "acc",
    "pos",
    "window_total",
    "queue",
    "out",
    "sep",
    "lookup",
    "hits",
    "squares",
    "square",
    "mapped",
    "found",
    "results",
    "c",
    "left",
    "pair_sum",
    "single",
    "pairs",
    "prev_residue",
    "pair_residue",
    "rec",
    "k_idx",
    "a",
    "b",
    "cur",
    "prev",
    "n",
    "target",
    "base",
    "rate",
    "scale",
    "k",
    "modulus",
)

PAIR_PATTERNS: tuple[str, ...] = (
    "membership_list_vs_set",
    "string_concat_vs_join",
    "pop_front_vs_deque",
    "nested_pair_vs_hash",
    "naive_recurrence_vs_iterative",
    "manual_sort_vs_builtin",
    "triple_nested_vs_residue_pairs",
    "materialize_sum_vs_stream",
    "materialize_any_vs_shortcircuit",
    "linear_scan_vs_bisect",
    "window_scan_vs_prefix",
)

OPTIMAL_PATTERNS: tuple[str, ...] = (
    "optimal_constant_formula",
    "optimal_linear_scan",
    "optimal_sort_topk",
    "optimal_bisect_index",
)

PAIR_CLASSES: dict[str, dict[str, str]] = {
    "membership_list_vs_set": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
    "string_concat_vs_join": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
    "pop_front_vs_deque": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
    "nested_pair_vs_hash": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
    "naive_recurrence_vs_iterative": {"suboptimal": "O(2^n)", "optimal": "O(n)"},
    "manual_sort_vs_builtin": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
    "triple_nested_vs_residue_pairs": {"suboptimal": "O(n^3)", "optimal": "O(n^2)"},
    "materialize_sum_vs_stream": {"suboptimal": "O(n)", "optimal": "O(n)"},
    "materialize_any_vs_shortcircuit": {"suboptimal": "O(n)", "optimal": "O(n)"},
    "linear_scan_vs_bisect": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
    "window_scan_vs_prefix": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
}

OPTIMAL_CLASSES: dict[str, dict[str, str]] = {
    "optimal_constant_formula": {"suboptimal": "O(1)", "optimal": "O(1)"},
    "optimal_linear_scan": {"suboptimal": "O(n)", "optimal": "O(n)"},
    "optimal_sort_topk": {"suboptimal": "O(n log n)", "optimal": "O(n log n)"},
    "optimal_bisect_index": {"suboptimal": "O(log n)", "optimal": "O(log n)"},
}

MEMORY_CLASSES: dict[str, dict[str, str]] = {
    "materialize_sum_vs_stream": {"suboptimal": "O(n)", "optimal": "O(1)"},
    "materialize_any_vs_shortcircuit": {"suboptimal": "O(n)", "optimal": "O(1)"},
}


class _SrcBuilder:
    def __init__(self, doc: str, imports: list[str]) -> None:
        self.lines: list[str] = [f'"""{doc}"""']
        self.lines.extend(imports)
        self.lines.append("def solve(data):")
        self.body_start = len(self.lines)

    def add(self, *lines: str) -> None:
        self.lines.extend(lines)

    def snippet(self, start_line: int, end_line: int) -> str:
        """Extrait les lignes de corps [start_line, end_line) (0-based dans le corps)."""

        start = self.body_start + start_line
        end = self.body_start + end_line
        return "\n".join(self.lines[start:end])

    def finish(self) -> str:
        source = "\n".join(self.lines) + "\n"
        ast.parse(source)
        return source


def _names(rng: StableRng) -> dict[str, str]:
    return pick_names(
        rng,
        PERF_ROLES,
        used={
            "data",
            "solve",
            "str",
            "int",
            "len",
            "list",
            "set",
            "sorted",
            "range",
            "sum",
            "min",
            "max",
            "zip",
            "enumerate",
            "deque",
            "bisect_right",
            "bisect_left",
        },
    )


def _pair_sources(
    pattern: str,
    mod: Any,
    sub_names: dict[str, str],
    opt_names: dict[str, str],
    *,
    tag: str,
    sep: str,
) -> tuple[str, str, str, str]:
    """Retourne (sub_source, opt_source, hotspot_sub, hotspot_kind)."""

    fields = dict(mod.FIELDS)
    vf = fields["values"]
    qf = fields["queries"]
    lf = fields["labels"]
    kf = fields["modulus"]
    termf = fields["term"]

    if pattern == "membership_list_vs_set":
        s = _SrcBuilder(f"Recherche d'appartenance dans une collection — {tag}.", [])
        sv = sub_names["values"]
        sq = sub_names["queries"]
        sh = sub_names["hits"]
        sqv = sub_names["q"]
        s.add(
            f"    {sv} = list(data[{vf!r}])",
            f"    {sq} = list(data[{qf!r}])",
            f"    {sh} = 0",
        )
        hs = len(s.lines) - s.body_start
        s.add(
            f"    for {sqv} in {sq}:",
            f"        if {sqv} in {sv}:",
            f"            {sh} += 1",
        )
        he = len(s.lines) - s.body_start
        s.add(f"    return {sh}")
        sub_src = s.finish()
        hotspot = s.snippet(hs, he)

        o = _SrcBuilder(f"Recherche d'appartenance via ensemble — {tag}.", [])
        ov = opt_names["values"]
        oq = opt_names["queries"]
        oh = opt_names["hits"]
        ol = opt_names["lookup"]
        oqv = opt_names["q"]
        o.add(
            f"    {ov} = list(data[{vf!r}])",
            f"    {oq} = list(data[{qf!r}])",
            f"    {ol} = set({ov})",
            f"    {oh} = 0",
            f"    for {oqv} in {oq}:",
            f"        if {oqv} in {ol}:",
            f"            {oh} += 1",
            f"    return {oh}",
        )
        return sub_src, o.finish(), hotspot, "membership_in_list"

    if pattern == "string_concat_vs_join":
        s = _SrcBuilder(f"Concaténation incrémentale d'étiquettes — {tag}.", [])
        sl = sub_names["labels"]
        so = sub_names["out"]
        ssep = sub_names["sep"]
        slab = sub_names["label"]
        s.add(
            f"    {sl} = [str(x) for x in data[{lf!r}]]",
            f"    {ssep} = {sep!r}",
            f'    {so} = ""',
        )
        hs = len(s.lines) - s.body_start
        s.add(
            f"    for {slab} in {sl}:",
            f"        {so} = {so} + {slab} + {ssep}",
        )
        he = len(s.lines) - s.body_start
        s.add(
            f"    if {so}:",
            f"        {so} = {so}[:-len({ssep})]",
            f"    return {so}",
        )
        sub_src = s.finish()
        hotspot = s.snippet(hs, he)

        o = _SrcBuilder(f"Concaténation par jointure — {tag}.", [])
        ol = opt_names["labels"]
        os = opt_names["sep"]
        o.add(
            f"    {ol} = [str(x) for x in data[{lf!r}]]",
            f"    {os} = {sep!r}",
            f"    return {os}.join({ol})",
        )
        return sub_src, o.finish(), hotspot, "string_concat_loop"

    if pattern == "pop_front_vs_deque":
        s = _SrcBuilder(f"File d'attente avec pop(0) — {tag}.", [])
        sv = sub_names["values"]
        sq = sub_names["queue"]
        st = sub_names["total"]
        s.add(
            f"    {sq} = list(data[{vf!r}])",
            f"    {st} = 0",
        )
        hs = len(s.lines) - s.body_start
        s.add(
            f"    while {sq}:",
            f"        {st} = ({st} + {sq}[0]) % 1000003",
            f"        {sq} = {sq}[1:]",
        )
        he = len(s.lines) - s.body_start
        s.add(f"    return {st}")
        sub_src = s.finish()
        hotspot = s.snippet(hs, he)

        o = _SrcBuilder(f"File d'attente via deque — {tag}.", ["from collections import deque"])
        ov = opt_names["values"]
        oq = opt_names["queue"]
        ot = opt_names["total"]
        o.add(
            f"    {oq} = deque(data[{vf!r}])",
            f"    {ot} = 0",
            f"    while {oq}:",
            f"        {ot} = ({ot} + {oq}.popleft()) % 1000003",
            f"    return {ot}",
        )
        return sub_src, o.finish(), hotspot, "pop_front_list_shift"

    if pattern == "nested_pair_vs_hash":
        s = _SrcBuilder(f"Comptage de paires par double boucle — {tag}.", [])
        sv = sub_names["values"]
        sm = sub_names["mod"]
        st = sub_names["total"]
        si = sub_names["start"]
        sj = sub_names["v2"]
        sl = sub_names["left"]
        s.add(
            f"    {sv} = [int(x) for x in data[{vf!r}]]",
            f"    {sm} = max(2, int(data[{kf!r}]))",
            f"    {st} = 0",
        )
        hs = len(s.lines) - s.body_start
        s.add(
            f"    for {si} in range(len({sv})):",
            f"        {sl} = {sv}[{si}]",
            f"        for {sj} in range({si} + 1, len({sv})):",
            f"            if ({sl} + {sv}[{sj}]) % {sm} == 0:",
            f"                {st} += 1",
        )
        he = len(s.lines) - s.body_start
        s.add(f"    return {st}")
        sub_src = s.finish()
        hotspot = s.snippet(hs, he)

        o = _SrcBuilder(f"Comptage de paires par table de résidus — {tag}.", [])
        ov = opt_names["values"]
        om = opt_names["mod"]
        ot = opt_names["total"]
        oseen = opt_names["seen"]
        oval = opt_names["val"]
        ores = opt_names["residue"]
        oneed = opt_names["need"]
        o.add(
            f"    {ov} = [int(x) for x in data[{vf!r}]]",
            f"    {om} = max(2, int(data[{kf!r}]))",
            f"    {oseen} = {{}}",
            f"    {ot} = 0",
            f"    for {oval} in {ov}:",
            f"        {ores} = {oval} % {om}",
            f"        {oneed} = (-{ores}) % {om}",
            f"        {ot} += {oseen}.get({oneed}, 0)",
            f"        {oseen}[{ores}] = {oseen}.get({ores}, 0) + 1",
            f"    return {ot}",
        )
        return sub_src, o.finish(), hotspot, "nested_loop_o_n2"

    if pattern == "naive_recurrence_vs_iterative":
        s = _SrcBuilder(f"Récurrence naïve sans mémoïsation — {tag}.", [])
        sn = sub_names["n"]
        srec = sub_names["rec"]
        sk = sub_names["k_idx"]
        smod = sub_names["modulus"]
        s.add(
            f"    {sn} = max(0, int(data[{termf!r}]))",
            f"    {smod} = 1000000007",
        )
        hs = len(s.lines) - s.body_start
        s.add(
            f"    def {srec}({sk}):",
            f"        if {sk} <= 1:",
            "            return 1",
            f"        return ({srec}({sk} - 1) + {srec}({sk} - 2)) % {smod}",
        )
        he = len(s.lines) - s.body_start
        s.add(f"    return {srec}({sn})")
        sub_src = s.finish()
        hotspot = s.snippet(hs, he)

        o = _SrcBuilder(f"Récurrence évaluée itérativement — {tag}.", [])
        on = opt_names["n"]
        oa = opt_names["a"]
        ob = opt_names["b"]
        omod = opt_names["modulus"]
        o.add(
            f"    {on} = max(0, int(data[{termf!r}]))",
            f"    {omod} = 1000000007",
            f"    if {on} <= 1:",
            "        return 1",
            f"    {oa}, {ob} = 1, 1",
            f"    for {opt_names['k_idx']} in range(2, {on} + 1):",
            f"        {oa}, {ob} = {ob}, ({oa} + {ob}) % {omod}",
            f"    return {ob}",
        )
        return sub_src, o.finish(), hotspot, "naive_fibonacci_no_memo"

    if pattern == "manual_sort_vs_builtin":
        s = _SrcBuilder(f"Tri par insertion manuel — {tag}.", [])
        sv = sub_names["values"]
        so = sub_names["ordered"]
        si = sub_names["start"]
        sk = sub_names["k_idx"]
        sj = sub_names["pos"]
        s.add(f"    {so} = [int(x) for x in data[{vf!r}]]")
        hs = len(s.lines) - s.body_start
        s.add(
            f"    for {si} in range(1, len({so})):",
            f"        {sk} = {so}[{si}]",
            f"        {sj} = {si} - 1",
            f"        while {sj} >= 0 and {so}[{sj}] > {sk}:",
            f"            {so}[{sj} + 1] = {so}[{sj}]",
            f"            {sj} -= 1",
            f"        {so}[{sj} + 1] = {sk}",
        )
        he = len(s.lines) - s.body_start
        s.add(f"    return {so}")
        sub_src = s.finish()
        hotspot = s.snippet(hs, he)

        o = _SrcBuilder(f"Tri natif C — {tag}.", [])
        oo = opt_names["ordered"]
        o.add(
            f"    {oo} = sorted(int(x) for x in data[{vf!r}])",
            f"    return {oo}",
        )
        return sub_src, o.finish(), hotspot, "sort_in_loop"

    if pattern == "triple_nested_vs_residue_pairs":
        s = _SrcBuilder(f"Triplets comptés par triple boucle — {tag}.", [])
        sv = sub_names["values"]
        sm = sub_names["mod"]
        st = sub_names["total"]
        si = sub_names["start"]
        sj = sub_names["v2"]
        sk = sub_names["k_idx"]
        sl = sub_names["left"]
        sp = sub_names["pair_sum"]
        s.add(
            f"    {sv} = [int(x) for x in data[{vf!r}]][:88]",
            f"    {sm} = max(2, int(data[{kf!r}]))",
            f"    {st} = 0",
        )
        hs = len(s.lines) - s.body_start
        s.add(
            f"    for {si} in range(len({sv})):",
            f"        {sl} = {sv}[{si}]",
            f"        for {sj} in range({si} + 1, len({sv})):",
            f"            {sp} = {sl} + {sv}[{sj}]",
            f"            for {sk} in range({sj} + 1, len({sv})):",
            f"                if ({sp} + {sv}[{sk}]) % {sm} == 0:",
            f"                    {st} += 1",
        )
        he = len(s.lines) - s.body_start
        s.add(f"    return {st}")
        sub_src = s.finish()
        hotspot = s.snippet(hs, he)

        o = _SrcBuilder(f"Triplets comptés par résidus de paires — {tag}.", [])
        ov = opt_names["values"]
        om = opt_names["mod"]
        ot = opt_names["total"]
        osingle = opt_names["single"]
        opairs = opt_names["pairs"]
        oval = opt_names["val"]
        ores = opt_names["residue"]
        oprev = opt_names["prev_residue"]
        opair = opt_names["pair_residue"]
        ocount = opt_names["count"]
        o.add(
            f"    {ov} = [int(x) for x in data[{vf!r}]][:88]",
            f"    {om} = max(2, int(data[{kf!r}]))",
            f"    {osingle} = {{}}",
            f"    {opairs} = {{}}",
            f"    {ot} = 0",
            f"    for {oval} in {ov}:",
            f"        {ores} = {oval} % {om}",
            f"        {ot} += {opairs}.get((-{ores}) % {om}, 0)",
            f"        for {oprev}, {ocount} in {osingle}.items():",
            f"            {opair} = ({oprev} + {ores}) % {om}",
            f"            {opairs}[{opair}] = {opairs}.get({opair}, 0) + {ocount}",
            f"        {osingle}[{ores}] = {osingle}.get({ores}, 0) + 1",
            f"    return {ot}",
        )
        return sub_src, o.finish(), hotspot, "nested_loop_o_n3"

    if pattern == "materialize_sum_vs_stream":
        s = _SrcBuilder(f"Matérialisation d'une liste de carrés — {tag}.", [])
        sv = sub_names["values"]
        sq = sub_names["squares"]
        st = sub_names["total"]
        sval = sub_names["val"]
        ssq = sub_names["square"]
        s.add(f"    {sv} = [int(x) for x in data[{vf!r}]]")
        hs = len(s.lines) - s.body_start
        s.add(f"    {sq} = [{sval} * {sval} + 7 for {sval} in {sv}]")
        he = len(s.lines) - s.body_start
        s.add(
            f"    {st} = 0",
            f"    for {ssq} in {sq}:",
            f"        {st} = ({st} + {ssq}) % 1000003",
            f"    return {st}",
        )
        sub_src = s.finish()
        hotspot = s.snippet(hs, he)

        o = _SrcBuilder(f"Somme en flux sans liste intermédiaire — {tag}.", [])
        ov = opt_names["values"]
        ot = opt_names["total"]
        oval = opt_names["val"]
        o.add(
            f"    {ov} = [int(x) for x in data[{vf!r}]]",
            f"    {ot} = 0",
            f"    for {oval} in {ov}:",
            f"        {ot} = ({ot} + {oval} * {oval} + 7) % 1000003",
            f"    return {ot}",
        )
        return sub_src, o.finish(), hotspot, "materialization_sum_generator"

    if pattern == "materialize_any_vs_shortcircuit":
        s = _SrcBuilder(f"Matérialisation avant any() — {tag}.", [])
        sv = sub_names["values"]
        smap = sub_names["mapped"]
        sf = sub_names["found"]
        sval = sub_names["val"]
        sit = sub_names["item"]
        s.add(f"    {sv} = [int(x) for x in data[{vf!r}]]")
        hs = len(s.lines) - s.body_start
        s.add(f"    {smap} = [{sval} * 13 - 5 for {sval} in {sv}]")
        he = len(s.lines) - s.body_start
        s.add(
            f"    {sf} = False",
            f"    for {sit} in {smap}:",
            f"        if {sit} % 17 == 0:",
            f"            {sf} = True",
            "            break",
            f"    return {sf}",
        )
        sub_src = s.finish()
        hotspot = s.snippet(hs, he)

        o = _SrcBuilder(f"Court-circuit paresseux — {tag}.", [])
        ov = opt_names["values"]
        oval = opt_names["val"]
        o.add(
            f"    {ov} = [int(x) for x in data[{vf!r}]]",
            f"    for {oval} in {ov}:",
            f"        if ({oval} * 13 - 5) % 17 == 0:",
            "            return True",
            "    return False",
        )
        return sub_src, o.finish(), hotspot, "materialization_any_all_generator"

    if pattern == "linear_scan_vs_bisect":
        s = _SrcBuilder(f"Comptage linéaire par requête — {tag}.", [])
        sv = sub_names["values"]
        sq = sub_names["queries"]
        sres = sub_names["results"]
        sqv = sub_names["q"]
        sc = sub_names["c"]
        sv2 = sub_names["v2"]
        s.add(
            f"    {sv} = [int(x) for x in data[{vf!r}]]",
            f"    {sq} = [int(x) for x in data[{qf!r}]]",
            f"    {sres} = []",
        )
        hs = len(s.lines) - s.body_start
        s.add(
            f"    for {sqv} in {sq}:",
            f"        {sc} = 0",
            f"        for {sv2} in {sv}:",
            f"            if {sv2} <= {sqv}:",
            f"                {sc} += 1",
            f"        {sres}.append({sc})",
        )
        he = len(s.lines) - s.body_start
        s.add(f"    return {sres}")
        sub_src = s.finish()
        hotspot = s.snippet(hs, he)

        o = _SrcBuilder(
            f"Tri unique puis recherche binaire — {tag}.",
            ["from bisect import bisect_right"],
        )
        ov = opt_names["values"]
        oq = opt_names["queries"]
        oo = opt_names["ordered"]
        oqv = opt_names["q"]
        o.add(
            f"    {ov} = [int(x) for x in data[{vf!r}]]",
            f"    {oq} = [int(x) for x in data[{qf!r}]]",
            f"    {oo} = sorted({ov})",
            f"    return [bisect_right({oo}, {oqv}) for {oqv} in {oq}]",
        )
        return sub_src, o.finish(), hotspot, "n_plus_one_lookup"

    if pattern == "window_scan_vs_prefix":
        s = _SrcBuilder(f"Fenêtres glissantes recalculées — {tag}.", [])
        sv = sub_names["values"]
        sw = sub_names["width"]
        st = sub_names["total"]
        sstart = sub_names["start"]
        sacc = sub_names["acc"]
        spos = sub_names["pos"]
        s.add(
            f"    {sv} = [int(x) for x in data[{vf!r}]]",
            f"    {sw} = max(1, len({sv}) // 4)",
            f"    {st} = 0",
        )
        hs = len(s.lines) - s.body_start
        s.add(
            f"    for {sstart} in range(len({sv}) - {sw} + 1):",
            f"        {sacc} = 0",
            f"        for {spos} in range({sstart}, {sstart} + {sw}):",
            f"            {sacc} += {sv}[{spos}]",
            f"        {st} += {sacc}",
        )
        he = len(s.lines) - s.body_start
        s.add(f"    return {st}")
        sub_src = s.finish()
        hotspot = s.snippet(hs, he)

        o = _SrcBuilder(f"Fenêtres glissantes par préfixes — {tag}.", [])
        ov = opt_names["values"]
        ow = opt_names["width"]
        opre = opt_names["prefix"]
        ostart = opt_names["start"]
        oval = opt_names["val"]
        o.add(
            f"    {ov} = [int(x) for x in data[{vf!r}]]",
            f"    {ow} = max(1, len({ov}) // 4)",
            f"    {opre} = [0]",
            f"    for {oval} in {ov}:",
            f"        {opre}.append({opre}[-1] + {oval})",
            "    return sum(",
            f"        {opre}[{ostart} + {ow}] - {opre}[{ostart}]",
            f"        for {ostart} in range(len({ov}) - {ow} + 1)",
            "    )",
        )
        return sub_src, o.finish(), hotspot, "repeated_slice_copy"

    raise ValueError(f"patron de performance inconnu: {pattern}")


def _optimal_source(
    pattern: str,
    mod: Any,
    names: dict[str, str],
    *,
    tag: str,
) -> tuple[str, str, str]:
    fields = dict(mod.FIELDS)
    vf = fields["values"]
    qf = fields["queries"]
    tf = fields["threshold"]
    rf = fields["rate"]
    sf = fields["scale"]
    kf = fields["top_k"]
    rankedf = fields["ranked"]

    if pattern == "optimal_constant_formula":
        b = _SrcBuilder(f"Formule fermée en temps constant — {tag}.", [])
        base = names["base"]
        rate = names["rate"]
        scale = names["scale"]
        b.add(
            f"    {base} = int(data[{tf!r}])",
            f"    {rate} = int(data[{rf!r}])",
            f"    {scale} = max(1, int(data[{sf!r}]))",
        )
        hs = len(b.lines) - b.body_start
        b.add(f"    return ({base} * (1000 + {rate})) // {scale} + (1000 - {rate})")
        he = len(b.lines) - b.body_start
        src = b.finish()
        return src, b.snippet(hs, he), "optimal_constant_arith"

    if pattern == "optimal_linear_scan":
        b = _SrcBuilder(f"Parcours linéaire unique déjà optimal — {tag}.", [])
        values = names["values"]
        cut = names["threshold"]
        scale = names["scale"]
        total = names["total"]
        val = names["val"]
        b.add(
            f"    {values} = [int(x) for x in data[{vf!r}]]",
            f"    {cut} = int(data[{tf!r}])",
            f"    {scale} = max(1, int(data[{sf!r}]))",
            f"    {total} = 0",
        )
        hs = len(b.lines) - b.body_start
        b.add(
            f"    for {val} in {values}:",
            f"        if {val} >= {cut}:",
            f"            {total} += {val} * {scale}",
        )
        he = len(b.lines) - b.body_start
        b.add(f"    return {total}")
        src = b.finish()
        return src, b.snippet(hs, he), "optimal_linear_scan"

    if pattern == "optimal_sort_topk":
        b = _SrcBuilder(f"Tri unique puis somme du top-k — {tag}.", [])
        values = names["values"]
        k = names["k"]
        ordered = names["ordered"]
        b.add(
            f"    {values} = [int(x) for x in data[{vf!r}]]",
            f"    {k} = max(0, min(int(data[{kf!r}]), len({values})))",
        )
        hs = len(b.lines) - b.body_start
        b.add(
            f"    {ordered} = sorted({values})",
            f"    return sum({ordered}[len({ordered}) - {k}:]) if {k} else 0",
        )
        he = len(b.lines) - b.body_start
        src = b.finish()
        return src, b.snippet(hs, he), "optimal_heap_topk"

    if pattern == "optimal_bisect_index":
        b = _SrcBuilder(
            f"Recherche binaire sur index trié — {tag}.",
            ["from bisect import bisect_right"],
        )
        ordered = names["ordered"]
        queries = names["queries"]
        target = names["target"]
        b.add(
            f"    {ordered} = data[{rankedf!r}]",
            f"    {queries} = data[{qf!r}]",
            f"    {target} = int({queries}[0]) if {queries} else 0",
        )
        hs = len(b.lines) - b.body_start
        b.add(f"    return bisect_right({ordered}, {target})")
        he = len(b.lines) - b.body_start
        src = b.finish()
        return src, b.snippet(hs, he), "optimal_bisect_search"

    raise ValueError(f"patron optimal inconnu: {pattern}")


def _hotspot_entry(
    *,
    side: str,
    source: str,
    snippet: str,
    kind: str,
    source_key: str,
) -> dict[str, Any]:
    span = find_span(source, snippet)
    entry: dict[str, Any] = {
        "side": side,
        "kind": kind,
        "span": span,
        "start_byte": span[0],
        "end_byte": span[1],
        "length_bytes": span[1] - span[0],
        "source_key": source_key,
    }
    if side == "suboptimal":
        entry["left_span"] = span
        entry["reference_span"] = span
    else:
        entry["left_span"] = span
        entry["right_span"] = span
    return entry


def render_perf_record(
    mod: Any,
    spec: dict[str, Any],
    *,
    seed: int,
    index: int,
    occurrence: int,
) -> dict[str, Any]:
    pattern = str(spec["pattern"])
    scenario_id = str(spec["scenario_id"])
    description = str(spec["description"])
    already_optimal = pattern in OPTIMAL_PATTERNS
    token = stable_digest("perf", mod.DOMAIN, scenario_id, pattern, seed, index)[:16]
    tag = f"{mod.DOMAIN}/{scenario_id}/v{seed}-{index}-{occurrence}"
    sep = StableRng("sep", mod.DOMAIN, scenario_id, seed).choice(("|", "-", ":", ";"))

    if already_optimal:
        names = _names(StableRng("perf-opt", mod.DOMAIN, scenario_id, seed, index))
        opt_src, hotspot_snippet, hotspot_kind = _optimal_source(pattern, mod, names, tag=tag)
        sub_src = opt_src
        classes = dict(OPTIMAL_CLASSES[pattern])
        cpu_or_ram = "cpu"
        memory_classes = None
        polarity = "positive"
        record_kind = "perf_already_optimal"
        label = "ALREADY_OPTIMAL"
    else:
        sub_names = _names(StableRng("perf-sub", mod.DOMAIN, scenario_id, seed, index))
        opt_names = _names(StableRng("perf-opt", mod.DOMAIN, scenario_id, seed, index))
        sub_src, opt_src, hotspot_snippet, hotspot_kind = _pair_sources(
            pattern,
            mod,
            sub_names,
            opt_names,
            tag=tag,
            sep=str(sep),
        )
        classes = dict(PAIR_CLASSES[pattern])
        cpu_or_ram = "ram" if pattern in MEMORY_CLASSES else "cpu"
        memory_classes = MEMORY_CLASSES.get(pattern)
        polarity = "positive"
        record_kind = "perf_pair"
        label = "SUBOPTIMAL_TO_OPTIMAL"

    hotspot_side = "optimal" if already_optimal else "suboptimal"
    hotspot_source_key = "candidate_source" if already_optimal else "reference_source"
    hotspot = _hotspot_entry(
        side=hotspot_side,
        source=opt_src if already_optimal else sub_src,
        snippet=hotspot_snippet,
        kind=hotspot_kind,
        source_key=hotspot_source_key,
    )
    sizes = [64, 128, 256, 512, 1024]
    input_specs = [
        {
            "size": size,
            "seed": stable_int("perf-input", mod.DOMAIN, scenario_id, seed, index, size),
        }
        for size in sizes
    ]
    first_input = mod.make_inputs(
        64, stable_int("perf-input", mod.DOMAIN, scenario_id, seed, index, 64)
    )
    family_id = f"perf:{mod.DOMAIN}:{scenario_id}:{'opt' if already_optimal else 'pair'}:{token}"
    record_template_id = (
        f"{mod.DOMAIN}.{scenario_id}.{'already_optimal' if already_optimal else 'pair'}.{token}"
    )
    metadata: dict[str, Any] = {
        "pattern": pattern,
        "scenario_id": scenario_id,
        "description": description,
        "hotspot_kind": hotspot_kind,
        "hotspot_side": hotspot_side,
        "expected_equivalence": True,
        "variant": tag,
        "reference_lines": len(sub_src.splitlines()),
        "candidate_lines": len(opt_src.splitlines()),
        "signature": "solve(data)",
    }
    if memory_classes is not None:
        metadata["memory_classes"] = memory_classes
        metadata["expected_ram_reduction_min"] = 0.30
    if not already_optimal:
        metadata["expected_cpu_gain_min"] = 2.0 if cpu_or_ram == "cpu" else None
    result: dict[str, Any] = {
        "dataset": "perf_v2",
        "record_kind": record_kind,
        "polarity": polarity,
        "label": label,
        "family_id": family_id,
        "domain": mod.DOMAIN,
        "template_id": record_template_id,
        "template": scenario_id,
        "base_template_id": scenario_id,
        "scenario_id": scenario_id,
        "pattern": pattern,
        "already_optimal": already_optimal,
        "cpu_or_ram": cpu_or_ram,
        "asymptotic_classes": classes,
        "suboptimal_class": classes["suboptimal"],
        "optimal_class": classes["optimal"],
        "sizes": sizes,
        "input_specs": input_specs,
        "inputs": [first_input],
        "make_inputs": {
            "domain": mod.DOMAIN,
            "seed": seed,
            "sizes": sizes,
            "scenario_id": scenario_id,
        },
        "left_name": "solve",
        "right_name": "solve",
        "reference_name": "solve",
        "candidate_name": "solve",
        "left_source": sub_src,
        "right_source": opt_src,
        "reference_source": sub_src,
        "candidate_source": opt_src,
        "hotspot_spans": [hotspot],
        "hotspot_span": hotspot,
        "metadata": metadata,
    }
    if memory_classes is not None:
        result["memory_classes"] = memory_classes
    return result
