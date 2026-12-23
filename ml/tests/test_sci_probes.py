# SPDX-License-Identifier: MIT OR Apache-2.0
"""Offline tests for the behavioral probe runner (no Docker required)."""

from __future__ import annotations

import math
import re
import shutil
from pathlib import Path

import pytest

from sci_probes import catalog as cat
from sci_probes import reference as ref
from sci_probes import run
from sci_probes.canonical import (
    CanonicalError,
    bits_f64,
    dumps,
    f64_bits,
    is_canonical,
    is_sha256_hex,
    loads_strict,
    sha256_hex,
    v_bool,
    v_f64,
    v_int,
    v_list,
    v_str,
    validate_outcome,
    validate_value,
)

ML_DIR = Path(__file__).resolve().parents[1]
REPO = ML_DIR.parent
VERDICTS = REPO / "crates" / "sci-probes" / "data" / "verdicts.json"
MANIFEST_RS = REPO / "crates" / "sci-probes" / "src" / "manifest.rs"
SCI_NORM_LAWS = REPO / "crates" / "sci-norm" / "src" / "laws.rs"
PROFILES = ["go", "javascript", "python", "rust-debug", "rust-release", "typescript"]


@pytest.fixture(scope="module")
def catalog() -> cat.Catalog:
    return cat.load_catalog()


def pinned_digest() -> str:
    text = MANIFEST_RS.read_text()
    body = text.split("const PIN: [u8; 32] = [", 1)[1].split("];", 1)[0]
    return "".join(f"{int(b, 16):02x}" for b in re.findall(r"0x([0-9a-f]{2})", body))


# ------------------------------------------------------------------ canonical
def test_canonical_serialization_is_sorted_compact_ascii():
    assert dumps({"b": ["x", 1], "a": {"d": None, "c": "é"}}) == (
        b'{"a":{"c":"\\u00e9","d":null},"b":["x",1]}'
    )
    assert is_canonical(b'{"a":1,"b":[]}')
    assert not is_canonical(b'{"b":1,"a":2}')
    assert not is_canonical(b'{"a": 1}')
    assert not is_canonical(b'{"a":1}\n')


@pytest.mark.parametrize("bad", [1.0, [0.5], {"a": float("nan")}, {"a": {"b": 1e3}}])
def test_canonical_rejects_floats(bad):
    with pytest.raises(CanonicalError):
        dumps(bad)


@pytest.mark.parametrize(
    "text", ['{"a":1,"a":2}', '{"a":1.0}', '{"a":NaN}', '{"a":Infinity}', "[1e5]"]
)
def test_strict_loader_rejects_duplicates_and_floats(text):
    with pytest.raises(CanonicalError):
        loads_strict(text)


def test_float_bits_roundtrip_and_nan_canonicalization():
    for x in [0.0, -0.0, 1.5, -math.inf, 5e-324, 0.1 + 0.2]:
        assert f64_bits(bits_f64(f64_bits(x))) == f64_bits(x)
    assert f64_bits(-0.0) == "8000000000000000"
    assert f64_bits(float("nan")) == f64_bits(-float("nan")) == "7ff8000000000000"
    with pytest.raises(CanonicalError):
        bits_f64("3ff")


def test_value_and_outcome_schemas():
    validate_value(v_list(v_int(-3), v_f64(0.5), v_bool(True), v_str("é"), ["undefined"]))
    for bad in [["int", "03"], ["int", "1.5"], ["f64", "zz"], ["bool", "yes"], ["str", "abc"]]:
        with pytest.raises(CanonicalError):
            validate_value(bad)
    validate_outcome({"kind": "panic", "message": "boom", "trace": ["a"]})
    for bad in [
        {"kind": "value", "trace": []},
        {"kind": "exception", "trace": [], "type": "E", "extra": "x"},
        {"kind": "value", "trace": [1], "value": ["unit"]},
        {"kind": "teleport", "trace": []},
    ]:
        with pytest.raises(CanonicalError):
            validate_outcome(bad)


# ------------------------------------------------------------------ manifest pin
def test_verdicts_manifest_matches_pin_and_is_canonical():
    data = VERDICTS.read_bytes()
    assert sha256_hex(data) == pinned_digest()
    assert is_canonical(data)
    assert data.isascii() and b"\n" not in data
    manifest = loads_strict(data)  # rejects floats and duplicate keys
    assert manifest["schema"] == 1
    assert is_sha256_hex(manifest["inputs_sha256"])
    for key, cell in manifest["cells"].items():
        assert cell["law"] == key
        assert is_sha256_hex(cell["observations_sha256"])
        assert isinstance(cell["cases"], int) and cell["cases"] >= 0
        if cell["verdict"] != "Unverified":
            assert cell["cases"] > 0, key
        if isinstance(cell["verdict"], dict):
            assert cell["verdict"]["Conditional"], key


def test_one_byte_tamper_changes_digest():
    data = bytearray(VERDICTS.read_bytes())
    for index in (0, len(data) // 2, len(data) - 1):
        tampered = bytearray(data)
        tampered[index] ^= 1
        assert sha256_hex(bytes(tampered)) != pinned_digest()


def test_manifest_inputs_digest_matches_current_probe_sources():
    manifest = loads_strict(VERDICTS.read_bytes())
    assert manifest["inputs_sha256"] == run.inputs_sha256()


def test_inputs_digest_covers_every_file(tmp_path):
    copy = tmp_path / "sci_probes"
    shutil.copytree(cat.ROOT, copy, ignore=shutil.ignore_patterns("__pycache__"))
    base = run.inputs_sha256(copy)
    assert base == run.inputs_sha256(cat.ROOT)
    target = copy / "cases" / "division.toml"
    target.write_bytes(target.read_bytes() + b"\n")
    assert run.inputs_sha256(copy) != base


# ------------------------------------------------------------------ images and profiles
def test_images_are_pinned_by_digest(catalog):
    assert set(catalog.images) == {"python", "node", "go", "rust"}
    for image in catalog.images.values():
        digest = image["digest"]
        assert digest.startswith("sha256:") and is_sha256_hex(digest[7:])
        assert cat.image_ref(image).endswith("@" + digest)
        assert ":" not in cat.image_ref(image).split("@")[0].rsplit("/", 1)[-1]
    assert catalog.images["python"]["version"].startswith("cpython-3.13")
    assert catalog.images["node"]["version"] == "node-22.23.3"


def test_profile_definitions(catalog):
    assert sorted(catalog.profiles) == PROFILES
    debug = catalog.profiles["rust-debug"]
    release = catalog.profiles["rust-release"]
    assert "overflow-checks=on" in debug["flags"] and "opt-level=0" in debug["flags"]
    assert "overflow-checks=off" in release["flags"] and "opt-level=3" in release["flags"]
    assert "-C overflow-checks=on" in debug["command"]
    assert "-C overflow-checks=off" in release["command"]
    assert catalog.profiles["typescript"]["model"] == catalog.profiles["javascript"]["model"]
    for name in PROFILES:
        flags = cat.profile_flags(catalog.lock, name)
        assert flags[0].startswith("image=") and "@sha256:" in flags[0]
        assert any(f.startswith("arch=") for f in flags)
        assert "word-bits=64" in flags and "locale=C.UTF-8" in flags
        for rel in catalog.profiles[name]["files"]:
            assert (cat.HARNESS_DIR / rel).is_file()


def test_docker_command_isolation(catalog, tmp_path):
    for name in PROFILES:
        cmd = run.docker_command(catalog, name, tmp_path, f"sci_probes_t_{name}")
        joined = " ".join(cmd)
        for flag in [
            "--rm",
            "--network none",
            "--read-only",
            "--cap-drop ALL",
            "--security-opt no-new-privileges",
            "--pids-limit 128",
            "--memory 2g",
            "--cpus 2",
            "--tmpfs /tmp:rw,size=256m",
        ]:
            assert flag in joined, (name, flag)
        mounts = [cmd[i + 1] for i, arg in enumerate(cmd) if arg == "-v"]
        assert mounts == [f"{tmp_path}:/in:ro"]
        assert "docker.sock" not in joined and str(REPO) not in joined
        image = [arg for arg in cmd if "@sha256:" in arg]
        assert len(image) == 1
        assert ("/work:rw,exec" in joined) == catalog.profiles[name]["compiled"]


def test_build_input_dir_contains_only_harness_and_cases(catalog, tmp_path):
    cases = run.build_input_dir(catalog, "go", tmp_path / "in")
    assert sorted(p.name for p in (tmp_path / "in").iterdir()) == ["cases.tsv", "go.mod", "main.go"]
    lines = (tmp_path / "in" / "cases.tsv").read_text("ascii").splitlines()
    assert len(lines) == len(cases) and all(line.count("\t") >= 1 for line in lines)
    assert not any(c.family in cat.SPECIAL_FAMILIES for c in cases)


# ------------------------------------------------------------------ catalog
def test_catalog_covers_all_families_and_profiles(catalog):
    families = {c.family for c in catalog.cases}
    assert set(cat.FAMILIES) <= families
    for case in catalog.cases:
        if case.family in cat.FAMILIES:
            assert sorted(case.profiles) == PROFILES
            assert set(case.tags) <= cat.OBLIGATIONS
        else:
            assert case.profiles == ("python",)
    for law in cat.LAWS:
        ops = {c.op for c in catalog.by_family(law.family)}
        assert set(law.ops) <= ops, law.name


def test_every_case_has_an_oracle_for_every_model(catalog):
    for case in catalog.cases:
        if case.family not in cat.FAMILIES:
            continue
        for model in ref.MODELS:
            out = ref.expected(case.family, model, case.op, case.args)
            assert out["kind"] in ("value", "exception", "panic", "unsupported", "unspecified")
            if out["kind"] == "value":
                validate_value(out["value"])


def test_loop_v3_table_mirrors_sci_norm(catalog):
    source = SCI_NORM_LAWS.read_text()
    consts = dict(re.findall(r'pub const (\w+): &str = "([^"]*)";', source))
    rows = cat.loop_v3_requirements()
    assert len(rows) == 41 and len({k for k, _ in rows}) == 41
    obligations = {v for k, v in consts.items() if k.startswith("OB_")}
    for key, required in rows:
        assert key.startswith(consts["OP_PREFIX"].split("op/")[0])
        assert set(required) <= obligations, key
        assert catalog.special[key] == required
    for name in ["ITER_NATIVE", "SEQ_MAP", "SEQ_FILTER", "SEQ_FOLD_ADD", "SEQ_ANY", "SEQ_ALL"]:
        assert consts[name] in dict(rows)
    for key in dict(rows):
        assert any(c.law == key for c in catalog.cases), f"no probe for {key}"


def test_norm_rules_cover_egraph_rule_ids(catalog):
    egraph = (REPO / "crates" / "sci-norm" / "src" / "egraph.rs").read_text()
    rule_ids = set(re.findall(r'"(n[34]\.egraph\.[a-z-]+)"', egraph)) - {"n3.egraph.fold-const"}
    keys = {k for k in catalog.special if k.startswith("python/norm/")}
    for rule in rule_ids:
        level, _, rest = rule.partition(".")
        assert f"python/norm/{level}/{rest}" in keys, rule
    for key in keys:
        if key.startswith("python/norm/n4/"):
            assert catalog.special[key] == ["pure-exact-int"]


# ------------------------------------------------------------------ reference oracles
@pytest.mark.parametrize(
    ("model", "op", "a", "b", "want"),
    [
        ("py", "quot", -7, 2, v_int(-4)),
        ("js", "quot", -7, 2, v_f64(-3.0)),
        ("go", "quot", -7, 2, v_int(-3)),
        ("rust-debug", "quot", -7, 2, v_int(-3)),
        ("js", "slash", -7, 2, v_f64(-3.5)),
        ("py", "slash", -7, 2, v_f64(-3.5)),
        ("go", "slash", -7, 2, v_int(-3)),
        ("py", "rem", -7, 2, v_int(1)),
        ("go", "rem", -7, 2, v_int(-1)),
        ("go", "quot", ref.I64_MIN, -1, v_int(ref.I64_MIN)),
        ("go", "rem", ref.I64_MIN, -1, v_int(0)),
        ("js", "quot", 7, 0, v_f64(math.inf)),
        ("js", "rem", 7, 0, v_f64(math.nan)),
    ],
)
def test_division_oracles(model, op, a, b, want):
    assert ref.expected("division", model, op, [a, b]) == ref.value(want)


def test_division_oracle_abrupt_outcomes():
    assert ref.expected("division", "py", "quot", [1, 0]) == ref.exception("ZeroDivisionError")
    assert ref.expected("division", "rust-release", "quot", [ref.I64_MIN, -1])["kind"] == "panic"
    assert ref.expected("division", "go", "quot", [1, 0])["message"].startswith("runtime error")


def test_integer_oracles():
    big = [ref.I64_MAX, 1]
    assert ref.expected("entiers", "py", "add", big) == ref.value(v_int(2**63))
    assert ref.expected("entiers", "go", "add", big) == ref.value(v_int(ref.I64_MIN))
    assert ref.expected("entiers", "rust-release", "add", big) == ref.value(v_int(ref.I64_MIN))
    assert ref.expected("entiers", "rust-debug", "add", big)["message"] == (
        "attempt to add with overflow"
    )
    assert ref.expected("entiers", "js", "add", [2**53, 1]) == ref.value(v_f64(2.0**53))
    assert ref.expected("entiers", "js", "shl", [1, 31]) == ref.value(v_f64(-(2.0**31)))
    assert ref.expected("entiers", "js", "shl", [1, 32]) == ref.value(v_f64(1.0))
    assert ref.expected("entiers", "go", "shl", [1, 64]) == ref.value(v_int(0))
    assert ref.expected("entiers", "rust-release", "shl", [1, 64]) == ref.value(v_int(1))
    assert ref.expected("entiers", "go", "parse", ["9223372036854775808"]) == ref.value(
        ["err", "range"]
    )
    assert ref.wrap(2**63, 64) == ref.I64_MIN and ref.wrap(2**31, 32) == -(2**31)
    assert ref.trunc_div(-7, 2) == -3 and ref.trunc_rem(-7, 2) == -1


def test_float_oracles():
    assert ref.round_half_even(2.5) == 2 and ref.round_half_even(3.5) == 4
    assert ref.round_half_up(-2.5) == -2.0 and f64_bits(ref.round_half_up(-0.4)) == f64_bits(-0.0)
    assert ref.round_half_away(-2.5) == -3.0 and ref.round_half_away(2.5) == 3.0
    assert ref.ieee_div(1.0, -0.0) == -math.inf and math.isnan(ref.ieee_div(0.0, 0.0))
    assert ref.shortest_digits(0.1 + 0.2) == ("30000000000000004", 0)
    assert ref.shortest_digits(1e-7) == ("1", -6)
    cases = {
        0.1 + 0.2: ("0.30000000000000004", "0.30000000000000004", "0.30000000000000004"),
        1.0: ("1", "1", "1"),
        1e21: ("1e+21", "1e+21", "1000000000000000000000"),
        1e20: ("100000000000000000000", "1e+20", "100000000000000000000"),
        1e-7: ("1e-7", "1e-07", "0.0000001"),
        1234567.0: ("1234567", "1.234567e+06", "1234567"),
        -0.0: ("0", "-0", "-0"),
        -math.inf: ("-Infinity", "-Inf", "-inf"),
        math.nan: ("NaN", "NaN", "NaN"),
    }
    for x, (js, go, rust) in cases.items():
        assert ref.js_number_to_string(x) == js, x
        assert ref.go_sprint_float(x) == go, x
        assert ref.rust_display_float(x) == rust, x
    assert ref.expected("flottants", "go", "ftoi", [math.nan]) == ref.UNSPECIFIED
    assert ref.expected("flottants", "rust-debug", "ftoi", [math.inf]) == ref.value(
        v_int(ref.I64_MAX)
    )


def test_string_and_absence_oracles():
    astral = "\U0001f600"
    assert ref.utf16_units(astral) == [0xD83D, 0xDE00]
    lens = {m: ref.expected("chaines", m, "len", [astral])["value"] for m in ref.MODELS}
    assert lens == {
        "py": v_int(1),
        "js": v_f64(2.0),
        "go": v_int(4),
        "rust-debug": v_int(4),
        "rust-release": v_int(4),
    }
    assert ref.simple_upper("straße") == "STRAßE"
    assert ref.expected("chaines", "rust-debug", "slice_prefix", ["é", 1])["kind"] == "panic"
    missing = {m: ref.expected("nul_et_indefini", m, "missing_key", []) for m in ref.MODELS}
    assert missing["py"] == ref.exception("KeyError")
    assert missing["js"] == ref.value(["undefined"])
    assert missing["go"] == ref.value(v_int(0))
    assert missing["rust-debug"] == ref.value(["option-none"])


def test_matches_semantics():
    obs = {"kind": "panic", "message": "byte index 1 is not a char boundary; x", "trace": []}
    assert ref.matches(ref.panic("byte index 1 is not a char boundary"), obs)
    assert not ref.matches(ref.panic("attempt"), obs)
    assert ref.matches(ref.UNSPECIFIED, obs)
    assert not ref.matches(ref.UNSPECIFIED, None)
    assert not ref.matches(ref.value(v_int(1), ("a",)), ref.value(v_int(1)))


# ------------------------------------------------------------------ derivation
def synthetic_observations(catalog: cat.Catalog) -> dict:
    """Observations equal to the reference oracles (unspecified -> fixed value)."""
    out = {}
    for profile in PROFILES:
        model = catalog.profiles[profile]["model"]
        cases = {}
        for case in catalog.cases:
            if profile not in case.profiles or case.family not in cat.FAMILIES:
                continue
            want = ref.expected(case.family, model, case.op, case.args)
            if want["kind"] == "unspecified":
                want = ref.value(["unit"])
            cases[case.id] = want
        meta = {"runtime": "synthetic", "word_bits": "64", "machine": "test"}
        out[profile] = {"cases": cases, "meta": meta, "status": "ok"}
    return out


def verdict_name(cell: dict) -> str:
    v = cell["verdict"]
    return "Conditional" if isinstance(v, dict) else v


def test_derivation_cross_language_compatibility(catalog):
    manifest = run.derive(catalog, synthetic_observations(catalog), "0" * 64)
    cells = manifest["cells"]
    dumps(manifest)  # float-free
    for profile in PROFILES:
        for family in cat.FAMILIES:
            assert verdict_name(cells[f"{profile}/{family}"]) == "Accepted", (profile, family)
    assert verdict_name(cells["cross/go-python/division"]) == "Rejected"
    assert verdict_name(cells["cross/javascript-typescript/division"]) == "Accepted"
    assert verdict_name(cells["cross/javascript-typescript/tri"]) == "Rejected"  # unspecified
    quot = cells["cross/go-python/division/op/quot"]["verdict"]
    assert "non-negative-operands" in quot["Conditional"]
    assert verdict_name(cells["cross/rust-debug-rust-release/entiers"]) == "Rejected"
    add = cells["cross/rust-debug-rust-release/entiers/op/add"]["verdict"]
    assert "no-overflow" in add["Conditional"]
    assert verdict_name(cells["cross/javascript-python/chaines/op/cp_count"]) == "Accepted"
    assert verdict_name(cells["go/egalite/op/eq_str_int"]) == "Unverified"
    # No python loop-v3/norm observations were supplied: those keys stay Unverified.
    assert verdict_name(cells["python/loop-v3/seq/map"]) == "Unverified"
    assert set(manifest["profiles"][0].split(";")[0].split("=")) == {"go"}


def test_derivation_refutes_and_marks_missing_unverified(catalog):
    obs = synthetic_observations(catalog)
    obs["go"]["cases"]["division/quot-neg-pos"] = ref.value(v_int(-4))
    del obs["python"]["cases"]["chaines/len-astral"]
    obs["rust-debug"] = {"cases": {}, "meta": None, "status": "timeout"}
    cells = run.derive(catalog, obs, "0" * 64)["cells"]
    go_div = cells["go/division"]
    assert go_div["verdict"] == "Rejected" and "quot-neg-pos" in go_div["counterexample"]
    assert cells["python/chaines"]["verdict"] == "Unverified"
    assert cells["python/chaines"]["cases"] == 0
    assert cells["cross/javascript-python/chaines"]["verdict"] == "Unverified"
    for family in cat.FAMILIES:
        assert cells[f"rust-debug/{family}"]["verdict"] == "Unverified"
        assert cells[f"cross/go-rust-debug/{family}"]["verdict"] == "Unverified"


def test_conditioned_requires_tags_and_an_in_domain_witness():
    a = cat.Case("f", "f/a", "op", (), tags=())
    b = cat.Case("f", "f/b", "op", (), tags=("no-nan",))
    c = cat.Case("f", "f/c", "op", (), tags=("no-nan", "finite"))
    assert run.Builder.conditioned([(a, True), (b, True)])[0] == "Accepted"
    assert run.Builder.conditioned([(a, True), (b, False)])[0] == ["no-nan"]
    assert run.Builder.conditioned([(a, True), (b, False), (c, False)])[0] == ["finite", "no-nan"]
    assert run.Builder.conditioned([(a, False), (b, True)])[0] == "Rejected"
    assert run.Builder.conditioned([(b, False), (c, True)])[0] == "Rejected"


def test_special_predicates_and_parse_output(catalog):
    case = next(c for c in catalog.cases if c.id == "loop_v3/map-basic")
    left = ["list", v_str("value"), v_list(v_int(3)), v_list(v_str("f:1"))]
    ok = ref.value(v_list(left, left))
    bad = ref.value(v_list(left, ["list", v_str("value"), v_list(), v_list()]))
    assert cat.special_predicate(case, ok) and not cat.special_predicate(case, bad)
    text = "\n".join(
        [
            '#meta\t{"machine":"x","runtime":"r","word_bits":"64"}',
            'a\t{"kind":"value","trace":[],"value":["int","1"]}',
            'b\t{"kind":"value","trace":[],"value":["f64",1.5]}',
            "c\tnot json",
            'd\t{"kind":"value","trace":[],"value":["int","1"]}',
            'd\t{"kind":"value","trace":[],"value":["int","2"]}',
            'z\t{"kind":"value","trace":[],"value":["int","1"]}',
        ]
    )
    meta, cases = run.parse_output(text, ["a", "b", "c", "d"])
    assert meta["runtime"] == "r"
    assert sorted(cases) == ["a"]


def test_committed_manifest_reflects_the_catalog(catalog):
    cells = loads_strict(VERDICTS.read_bytes())["cells"]
    expected = {f"{p}/{f}" for p in PROFILES for f in cat.FAMILIES}
    expected |= {
        f"{cat.cross_key_name(a, b)}/{f}" for a, b in cat.pairs(PROFILES) for f in cat.FAMILIES
    }
    expected |= set(catalog.special)
    assert expected <= set(cells)
    counts = {name: 0 for name in ("Accepted", "Conditional", "Rejected", "Unverified")}
    for cell in cells.values():
        counts[verdict_name(cell)] += 1
    assert all(counts[k] > 0 for k in ("Accepted", "Conditional", "Rejected"))
