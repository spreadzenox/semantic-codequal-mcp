#!/usr/bin/env python3
"""Every figure shown to a reader, once, with where it was read: writes numbers.json.

    python3 site-next/numbers.py

Numbers are written the English way here; the French form is derived.
"""
import json
import pathlib
import re

NEW = "bench/v4/rivals/results/unseen.md, 241 rewrites in 19 repositories nobody had looked at"
NEAR = "bench/v4/rivals/results/unseen.md, the 11 repositories of these 19 where every tool was asked"
CLEAN = "bench/v4/rivals/results/clean.md, the same 19 repositories"
SEARCH = "bench/v4/rivals/results/rewrites.md, 683 rewrites of the search bench"
CALLS = "bench/v4/results/contract.json, 20 repositories per language"
AGAIN = "bench/v4/train_rewrite.py, the 695 rewrites never learnt from"
TOLD = "bench/v4/results/chances-and-proofs.json, 140 alerts of `check` on repositories kept closed until then"
FIX = "bench/v4/repair/results-5-4.0.1.json, 30 repositories never seen, version 4.0.1"
SHARE = "bench/v5/shares/RESULTS.md, two readers, 22 repositories and 20 histories"
AUDIT = "bench/v5/audit/FLOOR.md, the fifth draw: 120 lines of 81 repositories, two readers"
LIVE = "bench/v4/run_codex.py and codex_report.py"


def contract():
    """The share of calls with a known target, and of standard calls described, per language."""
    found = {}
    path = pathlib.Path(__file__).resolve().parent.parent / "bench/v4/results/contract.json"
    for name, halves in json.loads(path.read_text())["languages"].items():
        key = {"C#": "csharp", "C++": "cpp"}.get(name, name.lower())
        count = lambda what: sum(halves[half][what] for half in ("dev", "sealed"))
        found[f"calls.{key}"] = (f"{100 * count('calls, exact target') / count('calls'):.1f} %", CALLS)
        found[f"std.{key}"] = (f"{100 * count('standard calls described') / count('standard calls'):.0f} %", CALLS)
    return found


FIGURES = {
    "version": ("5.0.0", "Cargo.toml"),
    "size.binary": ("106 MB", "release build, Linux x86-64"), "size.archive": ("58 MB", "release files"),
    "find.long.sci": ("325", SEARCH), "find.long.n": ("342", SEARCH), "find.short.sci": ("302", SEARCH), "find.short.n": ("341", SEARCH),
    "find.long.semble": ("265", SEARCH), "find.short.semble": ("202", SEARCH), "find.long.jscpd": ("238", SEARCH), "find.short.jscpd": ("149", SEARCH),
    "find.words.long.sci": ("322", SEARCH), "find.words.short.sci": ("300", SEARCH), "find.words.long.semble": ("258", SEARCH), "find.words.short.semble": ("194", SEARCH),
    "new.n": ("241", NEW), "new.first.sci": ("222", NEW), "new.five.sci": ("233", NEW), "new.first.semble": ("102", NEW), "new.five.semble": ("195", NEW),
    "new.first.cbm": ("68", NEW), "new.five.cbm": ("110", NEW),
    "new.words.first.sci": ("201", NEW), "new.words.five.sci": ("232", NEW), "new.words.first.semble": ("99", NEW), "new.words.five.semble": ("167", NEW),
    "new.words.first.cbm": ("55", NEW), "new.words.five.cbm": ("115", NEW),
    "near.n": ("143", NEAR), "near.first.sci": ("131", NEAR), "near.five.sci": ("138", NEAR), "near.first.jscpd": ("109", NEAR), "near.five.jscpd": ("115", NEAR),
    "near.first.semble": ("60", NEAR), "near.five.semble": ("113", NEAR), "near.first.cbm": ("42", NEAR), "near.five.cbm": ("63", NEAR),
    "find.pct": ("92 %", NEW),
    "again.before": ("0.21", AGAIN), "again.now": ("0.73", AGAIN), "audit.n": ("120", AUDIT), "audit.codex": ("76 %", AUDIT), "audit.sonnet": ("77 %", AUDIT), "audit.kept": ("92", AUDIT), "audit.sorted": ("91 %", AUDIT), "share.reuse": ("72 %", SHARE), "share.long": ("81 %", SHARE), "share.short": ("57 %", SHARE), "told.45": ("46 %", TOLD), "told.55": ("54 %", TOLD),
    "pair.model": ("0.863", "bench/v4/train_pair.py, repositories held out"), "pair.rules": ("0.705", "same"), "pair.unseen": ("0.858", "same, language held out"),
    "calls.typescript.all": ("76.3 %", "examples/resolve_bench.rs, the first ten repositories"),
    **contract(),
    "dup.sci": ("54 %", CLEAN), "dup.cbm": ("58 %", CLEAN), "dup.pmd": ("46 %", CLEAN), "dup.jscpd": ("13 %", CLEAN),
    "dup.told.sci": ("251", CLEAN), "dup.told.cbm": ("145", CLEAN), "dup.told.pmd": ("301", CLEAN), "dup.told.jscpd": ("971", CLEAN),
    "dup.found.sci": ("140", CLEAN), "dup.found.cbm": ("78", CLEAN), "dup.found.pmd": ("120", CLEAN), "dup.found.jscpd": ("122", CLEAN),
    "libs.top5": ("76 %", "crates/sci-libs/examples/eval.rs"), "libs.packages": ("1,855", "packs and crates/sci-libs/examples/packages.rs"),
    "meaning.size": ("8.7 MB", "crates/sci-meaning/src"),
    "slow.useful": ("one in four", "blind reading, 18 alerts of the last round"),
    "hook.time": ("0.15 s", "sci hook, index warm, this repository"),
    "broken.false": ("32", "crates/sci-engine/examples/broken.rs, versions in a row kept in the history of public repositories, all told counted wrong, 12 languages"),
    "broken.files": ("89,883", "crates/sci-engine/examples/broken.rs, versions in a row kept in the history of public repositories, all told counted wrong, 12 languages"),
    "fix.passed": ("195", FIX), "fix.covered": ("207", FIX), "fix.pct": ("94 %", FIX),
    "live.none": ("56 of 62", LIVE), "live.sci": ("61 of 62", LIVE),
}
WORDS = {"one in four": "sur quatre"}


def french(text):
    if text in WORDS:
        return WORDS[text]
    text = re.sub(r"(\d),(\d{3})", "\\1\u202f\\2", text)
    text = re.sub(r"(\d)\.(\d+)(?!\.)(?<!\d\.\d\.\d)", r"\1,\2", text) if text.count(".") == 1 else text
    return text.replace(" of ", " sur ").replace(" MB", "\u00a0Mo").replace(" %", "\u00a0%").replace(" s", "\u00a0s") if " sur " not in text else text


def main():
    out = {key: {"en": value, "fr": french(value), "source": source} for key, (value, source) in FIGURES.items()}
    path = pathlib.Path(__file__).with_name("numbers.json")
    path.write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n")
    print(len(out), "figures")


if __name__ == "__main__":
    main()
