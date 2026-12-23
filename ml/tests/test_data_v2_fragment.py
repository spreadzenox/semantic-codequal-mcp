from __future__ import annotations

import ast

import pytest

from sci_data.mutators import MutatorError
from sci_data_v2.fragment_extractor import (
    LineByteIndex,
    closed_syncmers,
    cyclomatic_complexity,
    degradation_chain,
    extract_fragments,
    extract_functions,
    extract_source,
    opcode_distance,
    strobemers,
    structural_signature,
)


def test_functions_metadata_and_exact_utf8_byte_spans() -> None:
    source = (
        "def host(xs: list[int]) -> int:\n"
        '    """Docstring avec café ☕ et caractères UTF-8."""\n'
        "    total: int = 0\n"
        "    for x in xs:\n"
        "        if x > 3:\n"
        "            total += x * 2\n"
        "        else:\n"
        "            total -= 1\n"
        "    result = total + len(xs)\n"
        "    return result\n"
        "\n"
        "class Box:\n"
        "    def __init__(self, value: int) -> None:\n"
        "        super().__init__()\n"
        "        self.value = value\n"
    )
    extracted = extract_source(source, file_path="sample.py")
    functions = extracted["functions"]
    assert len(functions) == 2
    host, init = functions
    assert host["name"] == "host"
    assert host["loop_depth"] == 1
    assert host["complexity"] == cyclomatic_complexity(ast.parse(source).body[0]) == 3
    assert host["is_oo_boilerplate"] is False
    assert "len" in host["external_calls"]
    assert host["line_count"] == 10
    assert host["byte_length"] == len(host["source"].encode("utf-8"))
    assert host["start_line"] == 1
    assert host["end_line"] == 10
    assert init["qualname"] == "Box.__init__"
    assert init["is_oo_boilerplate"] is True
    assert init["has_annotations"] is True
    raw = source.encode("utf-8")
    for item in functions + extracted["fragments"]:
        span = raw[item["start_byte"] : item["end_byte"]].decode("utf-8")
        assert span == item["source"]
    # Un fragment apres la ligne unicode doit avoir un offset octet > offset caractere.
    after_unicode = [frag for frag in extracted["fragments"] if frag["start_line"] >= 9]
    assert after_unicode
    line9_char_offset = source.index("    result = total")
    line9_byte_offset = len(source[:line9_char_offset].encode("utf-8"))
    assert line9_byte_offset > line9_char_offset
    assert any(frag["start_byte"] >= line9_byte_offset for frag in after_unicode)


def test_intra_fragments_lengths_liveness_and_factorizability() -> None:
    body_lines = [f"    v{i:02d} = v{i - 1:02d} + {i}\n" for i in range(1, 63)]
    source = (
        "def long_chain(v0: int) -> int:\n"
        "    total = v0\n"
        + "".join(body_lines)
        + "    return v62\n"
        + "\n"
        + "def with_control(xs: list[int]) -> int:\n"
        + "    acc = 0\n"
        + "    for x in xs:\n"
        + "        if x > 2:\n"
        + "            acc += x\n"
        + "            break\n"
        + "    return acc\n"
    )
    fragments = extract_fragments(source, max_fragments_per_function=700)
    assert fragments
    raw = source.encode("utf-8")
    for frag in fragments:
        assert raw[frag.start_byte : frag.end_byte].decode("utf-8") == frag.source
        assert 1 <= frag.statement_count <= 60
        assert frag.start_line >= 1 and frag.end_line >= frag.start_line
    contiguous = [
        frag
        for frag in fragments
        if frag.kind in {"contiguous_statements", "quasi_contiguous"}
        and frag.parent_name == "long_chain"
    ]
    assert contiguous
    counts = {frag.statement_count for frag in contiguous}
    assert {2, 3, 4, 5, 6, 8, 12, 16, 24, 32, 48, 60} <= counts
    assert all(frag.statement_count >= 2 for frag in contiguous)
    # Liveness exacte sur un bloc branch_body: lit x, modifie acc, acc vivant apres.
    branch_blocks = [
        frag
        for frag in fragments
        if frag.parent_name == "with_control" and frag.kind == "branch_body"
    ]
    assert branch_blocks
    block = max(branch_blocks, key=lambda frag: frag.statement_count)
    assert "x" in block.live_in
    assert "acc" in block.modified
    assert "acc" in block.live_out
    assert block.factorizable is False
    assert "break_or_continue" in block.factor_reasons


def test_fragment_with_return_is_not_factorizable() -> None:
    source = (
        "def early(xs: list[int]) -> int:\n"
        "    total = 0\n"
        "    for x in xs:\n"
        "        if x < 0:\n"
        "            return total\n"
        "        total += x\n"
        "    y = total\n"
        "    z = y + 1\n"
        "    return z\n"
    )
    fragments = extract_fragments(source)
    blocks = [
        frag for frag in fragments if frag.parent_name == "early" and frag.kind == "branch_body"
    ]
    assert blocks
    assert all("return_or_yield" in frag.factor_reasons for frag in blocks)
    assert all(frag.factorizable is False for frag in blocks)


def test_syncmers_strobemers_wl_and_canonical_hashes() -> None:
    left = "def alpha(xs):\n    return [x * 2 for x in xs if x > 0]\n"
    right = "def beta(items):\n    return [item * 7 for item in items if item > 3]\n"
    other = (
        "def gamma(n):\n"
        "    total = 0\n"
        "    while n > 0:\n"
        "        total += n\n"
        "        n -= 1\n"
        "    return total\n"
    )
    l_fn = extract_functions(left, include_fragments=False)[0].to_dict()
    r_fn = extract_functions(right, include_fragments=False)[0].to_dict()
    o_fn = extract_functions(other, include_fragments=False)[0].to_dict()
    assert l_fn["opcodes"] == r_fn["opcodes"]
    assert l_fn["n1_hash"] == r_fn["n1_hash"]
    assert l_fn["n2_hash"] == r_fn["n2_hash"]
    assert l_fn["wl_root_hash"] == r_fn["wl_root_hash"]
    assert l_fn["wl_fingerprint"] == r_fn["wl_fingerprint"]
    assert l_fn["opcodes"] != o_fn["opcodes"]
    assert l_fn["n1_hash"] != o_fn["n1_hash"]
    assert opcode_distance(l_fn["opcodes"], r_fn["opcodes"]) == 0.0
    assert opcode_distance(l_fn["opcodes"], o_fn["opcodes"]) > 0.0

    tokens = list(l_fn["opcodes"])
    sync_a = closed_syncmers(tokens, k=4, w=8)
    sync_b = closed_syncmers(tokens, k=4, w=8)
    assert sync_a == sync_b
    assert isinstance(sync_a, tuple)
    assert len(sync_a) <= len(tokens)
    strobes = strobemers(tokens, k=3, length=4, length2=4)
    assert set(strobes) == {"minstrobes", "randstrobes"}
    assert len(strobes["minstrobes"]) == len(strobes["randstrobes"])
    assert strobes["minstrobes"] == strobemers(tokens, k=3, length=4, length2=4)["minstrobes"]
    # Sensibilite a une insertion Type-3 (opcode supplementaire).
    mutated = tokens[:4] + ["PASS"] + tokens[4:]
    assert (
        closed_syncmers(mutated, k=4, w=8) != sync_a
        or strobemers(mutated, k=3, length=4, length2=4) != strobes
    )
    with pytest.raises(ValueError):
        closed_syncmers(tokens, k=0)
    with pytest.raises(ValueError):
        closed_syncmers(tokens, k=2, w=1)
    with pytest.raises(ValueError):
        strobemers(tokens, k=0)
    sig = structural_signature(ast.parse(left).body[0])
    assert sig["opcode_count"] == len(sig["opcodes"])
    assert sig["wl"]["root_hash"] == l_fn["wl_root_hash"]
    # LineByteIndex exact sur source multi-octets.
    text = "a = 'é'\nb = 1\n"
    index = LineByteIndex(text.encode("utf-8"))
    assert index.byte_offset(1, 0) == 0
    assert index.byte_offset(2, 0) == len("a = 'é'\n".encode())


def test_degradation_chain_r3_to_r0_preserves_semantics() -> None:
    source = (
        "def measure(value: int) -> int:\n"
        "    items: list[int] = [value, value + 1]\n"
        "    return len(items) + max(items)\n"
    )
    chain = degradation_chain(source)
    assert set(chain) == {3, 2, 1, 0}
    assert chain[3]["has_annotations"] is True
    assert chain[3]["uses_dynamic_builtins"] is False
    assert chain[2]["has_annotations"] is False
    assert chain[1]["uses_dynamic_builtins"] is True
    assert chain[0]["uses_dynamic_builtins"] is True
    assert chain[0]["source"] != chain[1]["source"]
    for level in (3, 2, 1, 0):
        snippet = chain[level]["source"]
        assert "def measure" in snippet
        namespace: dict[str, object] = {}
        exec(compile(snippet, f"<r{level}>", "exec"), namespace)
        assert namespace["measure"](3) == 6  # type: ignore[operator]
    with pytest.raises(MutatorError):
        degradation_chain(source, levels=(9,))
