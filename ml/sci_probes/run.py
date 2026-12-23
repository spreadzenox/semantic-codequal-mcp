# SPDX-License-Identifier: MIT OR Apache-2.0
"""Run the Docker probe suite and derive the pinned verdict manifest.

Usage (from ``ml/``)::

    uv run python -m sci_probes.run two-pass --out ../crates/sci-probes/data/verdicts.json
    uv run python -m sci_probes.run pass --dir /tmp/sci_probes_dev
    uv run python -m sci_probes.run derive --observations OBS.json --out verdicts.json

Every timeout, harness crash, runtime mismatch, malformed line or missing case
is recorded as a missing observation, which makes every dependent cell
``Unverified``.
"""

from __future__ import annotations

import argparse
import hashlib
import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from collections.abc import Iterable
from pathlib import Path
from typing import Any

from . import catalog as cat
from . import reference as ref
from .canonical import (
    CanonicalError,
    ascii_printable,
    dumps,
    loads_strict,
    sha256_hex,
    short_outcome,
    validate_outcome,
)

CONTAINER_PREFIX = "sci_probes_"
MAX_COUNTEREXAMPLE = 240


# --------------------------------------------------------------------- inputs
def input_files(root: Path = cat.ROOT) -> list[Path]:
    files = [
        p
        for p in root.rglob("*")
        if p.is_file() and "__pycache__" not in p.parts and p.suffix != ".pyc"
    ]
    return sorted(files, key=lambda p: p.relative_to(root).as_posix())


def inputs_sha256(root: Path = cat.ROOT) -> str:
    """SHA-256 over sorted (relative path, length, content) of every probe input.

    Covers profiles and image digests (images.lock), harness templates, case
    vectors, oracles and this runner.
    """
    h = hashlib.sha256()
    for path in input_files(root):
        data = path.read_bytes()
        rel = path.relative_to(root).as_posix().encode("utf-8")
        h.update(rel + b"\0" + str(len(data)).encode("ascii") + b"\0" + data)
    return h.hexdigest()


# --------------------------------------------------------------------- docker
def build_input_dir(catalog: cat.Catalog, profile: str, dest: Path) -> list[cat.Case]:
    dest.mkdir(parents=True)
    dest.chmod(0o755)
    spec = catalog.profiles[profile]
    for rel in spec["files"]:
        target = dest / Path(rel).name
        shutil.copyfile(cat.HARNESS_DIR / rel, target)
        target.chmod(0o644)
    cases = [c for c in catalog.cases if profile in c.profiles]
    lines = ["\t".join([c.id, c.op, *c.harness_tokens]) for c in cases]
    tsv = dest / "cases.tsv"
    tsv.write_text("\n".join(lines) + "\n", encoding="ascii")
    tsv.chmod(0o644)
    return cases


def docker_command(catalog: cat.Catalog, profile: str, in_dir: Path, name: str) -> list[str]:
    lock = catalog.lock
    spec = catalog.profiles[profile]
    image = catalog.images[spec["image"]]
    cmd = ["docker", "run", *lock["docker_run"]]
    if spec["compiled"]:
        cmd += lock["compiled_extra"]
    cmd += ["--name", name, "-v", f"{in_dir}:/in:ro"]
    for item in [*lock["env"], *spec["env"]]:
        cmd += ["-e", item]
    cmd += [cat.image_ref(image), "sh", "-c", spec["command"]]
    return cmd


def parse_output(
    text: str, expected_ids: list[str]
) -> tuple[dict[str, Any] | None, dict[str, Any]]:
    meta = None
    cases: dict[str, Any] = {}
    wanted = set(expected_ids)
    for line in text.splitlines():
        if not line:
            continue
        key, sep, body = line.partition("\t")
        if not sep:
            continue
        try:
            payload = loads_strict(body)
        except (CanonicalError, ValueError):
            continue
        if key == "#meta":
            meta = payload
            continue
        if key not in wanted or key in cases:
            cases.pop(key, None)
            wanted.discard(key)
            continue
        for field in ("message", "type"):
            if isinstance(payload, dict) and isinstance(payload.get(field), str):
                payload[field] = ascii_printable(payload[field])
        try:
            validate_outcome(payload)
        except CanonicalError:
            continue
        cases[key] = payload
    return meta, cases


def run_profile(catalog: cat.Catalog, profile: str, pass_dir: Path, tag: str) -> dict[str, Any]:
    in_dir = pass_dir / profile / "in"
    cases = build_input_dir(catalog, profile, in_dir)
    name = f"{CONTAINER_PREFIX}{tag}_{profile}"
    timeout = catalog.profiles[profile]["timeout_s"]
    try:
        proc = subprocess.run(
            docker_command(catalog, profile, in_dir, name),
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        subprocess.run(["docker", "rm", "-f", name], capture_output=True, check=False)
        return {"cases": {}, "meta": None, "status": "timeout"}
    (pass_dir / profile / "stdout.txt").write_text(proc.stdout)
    (pass_dir / profile / "stderr.txt").write_text(proc.stderr)
    if proc.returncode != 0:
        return {"cases": {}, "meta": None, "status": f"exit-{proc.returncode}"}
    meta, observed = parse_output(proc.stdout, [c.id for c in cases])
    image = catalog.images[catalog.profiles[profile]["image"]]
    if meta is None or meta.get("runtime") != image["version"] or meta.get("word_bits") != "64":
        return {"cases": {}, "meta": meta, "status": "runtime-mismatch"}
    status = "ok" if len(observed) == len(cases) else "incomplete"
    return {"cases": observed, "meta": meta, "status": status}


def run_pass(catalog: cat.Catalog, pass_dir: Path, tag: str, log=print) -> dict[str, Any]:
    observations = {}
    for profile in sorted(catalog.profiles):
        result = run_profile(catalog, profile, pass_dir, tag)
        log(f"  [{tag}] {profile}: {result['status']} ({len(result['cases'])} cases)")
        observations[profile] = result
    return observations


# --------------------------------------------------------------------- verdicts
def _cx(text: str) -> str:
    text = ascii_printable(text)
    return text if len(text) <= MAX_COUNTEREXAMPLE else text[: MAX_COUNTEREXAMPLE - 3] + "..."


def _verdict_json(verdict: str | list[str]) -> Any:
    return {"Conditional": list(verdict)} if isinstance(verdict, list) else verdict


class Builder:
    def __init__(self, catalog: cat.Catalog, observations: dict[str, Any]):
        self.catalog = catalog
        self.obs = observations
        self.cells: dict[str, dict[str, Any]] = {}
        self.flags = {p: cat.profile_flags(catalog.lock, p) for p in catalog.profiles}

    # -- helpers
    def runtime(self, profile: str) -> str:
        meta = self.obs.get(profile, {}).get("meta")
        if meta and isinstance(meta.get("runtime"), str):
            return meta["runtime"]
        return self.catalog.images[self.catalog.profiles[profile]["image"]]["version"]

    def observed(self, profile: str, case: cat.Case) -> dict[str, Any] | None:
        return self.obs.get(profile, {}).get("cases", {}).get(case.id)

    def model(self, profile: str) -> str:
        return self.catalog.profiles[profile]["model"]

    def expected(self, profile: str, case: cat.Case) -> dict[str, Any]:
        return ref.expected(case.family, self.model(profile), case.op, case.args)

    def obs_digest(self, rows: Iterable[tuple[str, cat.Case]]) -> str:
        payload = [[p, c.id, self.observed(p, c)] for p, c in rows]
        return sha256_hex(dumps(sorted(payload, key=lambda r: (r[0], r[1]))))

    def add(
        self,
        key: str,
        *,
        language: str,
        runtime: str,
        flags: list[str],
        domain: str,
        verdict: str | list[str],
        cases: int,
        digest: str,
        counterexample: str | None,
    ) -> None:
        if key in self.cells:
            raise ValueError(f"duplicate cell {key}")
        if verdict != "Unverified" and cases <= 0:
            raise ValueError(f"{key}: decisive verdict without cases")
        self.cells[key] = {
            "cases": cases,
            "counterexample": None if counterexample is None else _cx(counterexample),
            "domain": domain,
            "flags": flags,
            "language": language,
            "law": key,
            "observations_sha256": digest,
            "runtime": runtime,
            "verdict": _verdict_json(verdict),
        }

    def profile_cell(self, profile: str, key: str, **kw: Any) -> None:
        self.add(
            key,
            language=self.catalog.profiles[profile]["language"],
            runtime=self.runtime(profile),
            flags=self.flags[profile],
            **kw,
        )

    # -- per-profile model cells
    def model_cell(self, profile: str, key: str, cases: list[cat.Case], domain: str) -> None:
        digest = self.obs_digest((profile, c) for c in cases)
        counted, verdict, cx = 0, "Accepted", None
        for case in cases:
            got = self.observed(profile, case)
            if got is None:
                verdict, cx = "Unverified", f"missing observation: {case.describe()}"
                break
            want = self.expected(profile, case)
            if want["kind"] == "unsupported" and got["kind"] == "unsupported":
                continue
            counted += 1
            if not ref.matches(want, got) and verdict == "Accepted":
                verdict = "Rejected"
                cx = (
                    f"{case.describe()} observed {short_outcome(got)}"
                    f" expected {short_outcome(want)}"
                )
        if verdict == "Unverified":
            counted = 0
        if verdict == "Accepted" and counted == 0:
            verdict, cx = (
                "Unverified",
                f"not expressible in {profile}: statically rejected or aborts",
            )
        self.profile_cell(
            profile,
            key,
            domain=domain,
            verdict=verdict,
            cases=counted,
            digest=digest,
            counterexample=cx,
        )

    # -- derived (tag-conditioned) verdicts
    @staticmethod
    def conditioned(
        results: list[tuple[cat.Case, bool]],
    ) -> tuple[str | list[str], cat.Case | None, str]:
        """Accepted, Conditional(obligations of failing tagged cases) or Rejected.

        Returns the verdict, the witness case and a note. Every failing case must
        carry at least one obligation tag; the remaining (in-domain) cases must
        be non-empty and all pass.
        """
        failing = [c for c, ok in results if not ok]
        if not failing:
            return "Accepted", None, ""
        untagged = [c for c in failing if not c.tags]
        if untagged:
            return "Rejected", untagged[0], ""
        obligations = sorted({t for c in failing for t in c.tags})
        if not [c for c, _ in results if not set(c.tags) & set(obligations)]:
            return "Rejected", failing[0], " (no probed vector satisfies the obligations)"
        return obligations, failing[0], ""

    def law_cell(self, profile: str, law: cat.Law, cases: list[cat.Case]) -> None:
        relevant = [c for c in cases if c.op in law.ops]
        key = f"{profile}/{law.family}/law/{law.name}"
        digest = self.obs_digest((profile, c) for c in relevant)
        results: list[tuple[cat.Case, bool]] = []
        details: dict[str, str] = {}
        for case in relevant:
            got = self.observed(profile, case)
            if got is None:
                self.profile_cell(
                    profile,
                    key,
                    domain=self.catalog.domains[law.family],
                    verdict="Unverified",
                    cases=0,
                    digest=digest,
                    counterexample=f"missing observation: {case.describe()}",
                )
                return
            ok = law.predicate(case, got)
            if ok is None:
                continue
            results.append((case, bool(ok)))
            details[case.id] = short_outcome(got)
        if not results:
            self.profile_cell(
                profile,
                key,
                domain=self.catalog.domains[law.family],
                verdict="Unverified",
                cases=0,
                digest=digest,
                counterexample=f"law not applicable or not expressible in {profile}",
            )
            return
        verdict, witness, note = self.conditioned(results)
        cx = None
        if witness is not None:
            prefix = "out-of-domain witness: " if isinstance(verdict, list) else ""
            cx = f"{prefix}{witness.describe()} observed {details[witness.id]}{note}"
        self.profile_cell(
            profile,
            key,
            domain=self.catalog.domains[law.family],
            verdict=verdict,
            cases=len(results),
            digest=digest,
            counterexample=cx,
        )

    # -- cross-language cells
    def cross_cell(
        self, a: str, b: str, key: str, cases: list[cat.Case], strict: bool, domain: str
    ) -> None:
        digest = self.obs_digest([(p, c) for c in cases for p in (a, b)])
        results: list[tuple[cat.Case, bool]] = []
        notes: dict[str, str] = {}
        missing = None
        for case in cases:
            oa, ob = self.observed(a, case), self.observed(b, case)
            if oa is None or ob is None:
                missing = case
                break
            if oa["kind"] == "unsupported" and ob["kind"] == "unsupported":
                continue
            ea, eb = self.expected(a, case), self.expected(b, case)
            specified = ea["kind"] != "unspecified" and eb["kind"] != "unspecified"
            agree = specified and cat.cross_outcome(oa) == cat.cross_outcome(ob)
            results.append((case, agree))
            reason = "" if specified else " (behavior unspecified by a language spec)"
            notes[case.id] = f"{a}={short_outcome(oa)} {b}={short_outcome(ob)}{reason}"
        flags = [f"profile={p}:sha256={sha256_hex(dumps(self.flags[p]))}" for p in (a, b)]
        common = {
            "language": "cross",
            "runtime": f"{a}={self.runtime(a)};{b}={self.runtime(b)}",
            "flags": flags,
            "domain": domain,
            "digest": digest,
        }
        if missing is not None:
            self.add(
                key,
                verdict="Unverified",
                cases=0,
                counterexample=f"missing observation: {missing.describe()}",
                **common,
            )
            return
        if not results:
            self.add(
                key,
                verdict="Unverified",
                cases=0,
                counterexample="no case expressible in both profiles",
                **common,
            )
            return
        failing = [c for c, ok in results if not ok]
        if strict:
            verdict = "Rejected" if failing else "Accepted"
            cx = f"{failing[0].describe()}: {notes[failing[0].id]}" if failing else None
        else:
            verdict, witness, note = self.conditioned(results)
            cx = None
            if witness is not None:
                prefix = "out-of-domain witness: " if isinstance(verdict, list) else ""
                cx = f"{prefix}{witness.describe()}: {notes[witness.id]}{note}"
        self.add(key, verdict=verdict, cases=len(results), counterexample=cx, **common)

    # -- python loop-v3 and norm keys
    def special_cell(self, key: str, obligations: list[str], cases: list[cat.Case]) -> None:
        profile = "python"
        digest = self.obs_digest((profile, c) for c in cases)
        domain = "native-builtin-values" if key.startswith("python/loop-v3/") else "pure-exact-ir"
        if not cases:
            self.profile_cell(
                profile,
                key,
                domain=domain,
                verdict="Unverified",
                cases=0,
                digest=digest,
                counterexample="no probe case for this key",
            )
            return
        results = []
        for case in cases:
            got = self.observed(profile, case)
            if got is None:
                self.profile_cell(
                    profile,
                    key,
                    domain=domain,
                    verdict="Unverified",
                    cases=0,
                    digest=digest,
                    counterexample=f"missing observation: {case.describe()}",
                )
                return
            results.append((case, cat.special_predicate(case, got), short_outcome(got)))
        bad_inside = [r for r in results if not r[1] and not r[0].tags]
        witnesses = [r for r in results if not r[1] and r[0].tags]
        inside_ok = [r for r in results if r[1] and not r[0].tags]
        if bad_inside:
            c, _, seen = bad_inside[0]
            verdict, cx = "Rejected", f"{c.describe()} observed {seen}"
        elif witnesses and not obligations:
            c, _, seen = witnesses[0]
            verdict, cx = "Rejected", f"{c.describe()} observed {seen}"
        elif not inside_ok:
            verdict, cx = "Unverified", "no in-domain probe passed"
        else:
            verdict = list(obligations) if obligations else "Accepted"
            cx = None
            if witnesses:
                c, _, seen = witnesses[0]
                cx = f"out-of-domain witness ({','.join(c.tags)}): {c.describe()} observed {seen}"
        self.profile_cell(
            profile,
            key,
            domain=domain,
            verdict=verdict,
            cases=len(results),
            digest=digest,
            counterexample=cx,
        )


def derive(
    catalog: cat.Catalog, observations: dict[str, Any], inputs_digest: str
) -> dict[str, Any]:
    b = Builder(catalog, observations)
    profiles = sorted(catalog.profiles)
    for family in cat.FAMILIES:
        fam_cases = catalog.by_family(family)
        domain = catalog.domains[family]
        ops = sorted({c.op for c in fam_cases})
        for profile in profiles:
            mine = [c for c in fam_cases if profile in c.profiles]
            b.model_cell(profile, f"{profile}/{family}", mine, domain)
            for op in ops:
                b.model_cell(
                    profile, f"{profile}/{family}/op/{op}", [c for c in mine if c.op == op], domain
                )
            for law in cat.LAWS:
                if law.family == family:
                    b.law_cell(profile, law, mine)
        for a, c in cat.pairs(profiles):
            base = cat.cross_key_name(a, c)
            b.cross_cell(a, c, f"{base}/{family}", fam_cases, True, domain)
            for op in ops:
                b.cross_cell(
                    a,
                    c,
                    f"{base}/{family}/op/{op}",
                    [x for x in fam_cases if x.op == op],
                    False,
                    domain,
                )
    for key, obligations in catalog.special.items():
        b.special_cell(key, obligations, [c for c in catalog.cases if c.law == key])
    descriptors = []
    for p in profiles:
        spec = catalog.profiles[p]
        descriptors.append(
            ";".join([f"{p}={spec['language']}", f"runtime={b.runtime(p)}", *b.flags[p]])
        )
    return {
        "cells": dict(sorted(b.cells.items())),
        "inputs_sha256": inputs_digest,
        "profiles": descriptors,
        "schema": 1,
    }


def verdict_counts(manifest: dict[str, Any]) -> Counter:
    counts: Counter = Counter()
    for cell in manifest["cells"].values():
        v = cell["verdict"]
        counts["Conditional" if isinstance(v, dict) else v] += 1
    return counts


# --------------------------------------------------------------------- CLI
def leftover_containers() -> list[str]:
    proc = subprocess.run(
        ["docker", "ps", "-a", "--filter", f"name={CONTAINER_PREFIX}", "--format", "{{.Names}}"],
        capture_output=True,
        text=True,
        check=True,
    )
    return [n for n in proc.stdout.split() if n.startswith(CONTAINER_PREFIX)]


def one_pass(catalog: cat.Catalog, digest: str, tag: str) -> tuple[Path, bytes, bytes]:
    pass_dir = Path(tempfile.mkdtemp(prefix=f"{CONTAINER_PREFIX}{tag}_", dir="/tmp"))
    print(f"{tag}: {pass_dir}")
    observations = run_pass(catalog, pass_dir, tag)
    obs_bytes = dumps(observations)
    manifest = dumps(derive(catalog, observations, digest))
    (pass_dir / "observations.json").write_bytes(obs_bytes)
    (pass_dir / "verdicts.json").write_bytes(manifest)
    return pass_dir, obs_bytes, manifest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="sci_probes.run")
    sub = parser.add_subparsers(dest="cmd", required=True)
    two = sub.add_parser("two-pass")
    two.add_argument("--out", type=Path, required=True)
    two.add_argument("--keep", action="store_true", help="keep pass directories")
    one = sub.add_parser("pass")
    one.add_argument("--tag", default="dev")
    der = sub.add_parser("derive")
    der.add_argument("--observations", type=Path, required=True)
    der.add_argument("--out", type=Path, required=True)
    args = parser.parse_args(argv)

    catalog = cat.load_catalog()
    digest = inputs_sha256()
    if args.cmd == "derive":
        observations = loads_strict(args.observations.read_bytes())
        args.out.write_bytes(dumps(derive(catalog, observations, digest)))
        return 0
    if args.cmd == "pass":
        pass_dir, _, manifest = one_pass(catalog, digest, args.tag)
        print(f"verdicts sha256 {sha256_hex(manifest)} in {pass_dir}")
        return 0

    dirs = []
    try:
        d1, obs1, man1 = one_pass(catalog, digest, "pass1")
        dirs.append(d1)
        d2, obs2, man2 = one_pass(catalog, digest, "pass2")
        dirs.append(d2)
        print(f"observations pass1 {sha256_hex(obs1)} pass2 {sha256_hex(obs2)}")
        print(f"verdicts     pass1 {sha256_hex(man1)} pass2 {sha256_hex(man2)}")
        if obs1 != obs2 or man1 != man2:
            print("ERROR: passes differ", file=sys.stderr)
            return 1
        manifest = loads_strict(man1)
        statuses = {p: r["status"] for p, r in loads_strict(obs1).items()}
        print(f"profile status: {statuses}")
        args.out.write_bytes(man1)
        print(f"inputs_sha256 {digest}")
        cells = len(manifest["cells"])
        print(f"verdicts.json sha256 {sha256_hex(man1)} ({len(man1)} bytes, {cells} cells)")
        print(f"verdicts: {dict(sorted(verdict_counts(manifest).items()))}")
    finally:
        if not args.keep:
            for d in dirs:
                shutil.rmtree(d, ignore_errors=True)
    left = leftover_containers()
    print(f"leftover probe containers: {left}")
    return 1 if left else 0


if __name__ == "__main__":
    raise SystemExit(main())
