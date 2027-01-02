#!/usr/bin/env python3
"""The measure of removals, tried on a project where the answer is known.

    python3 bench/v5/trim/test_measure.py

One removal is right, one breaks a test, one is announced and never made. Nothing
of others runs here: no container, the project is written below.
"""
import json, os, pathlib, subprocess, sys, tempfile

TMP = pathlib.Path(tempfile.mkdtemp())
os.environ["REPAIR_ENV"] = str(TMP / "env")
(TMP / "env").mkdir()
import measure as m  # noqa: E402

SHOP = "def used():\n    return 1\n\n\ndef idle():\n    return 2\n\n\ndef lost():\n    return 3\n"
# What it calls `lost` is not taken out when it is asked for alone.
SCI = """#!/usr/bin/env python3
import json, pathlib, sys
a = sys.argv
at = pathlib.Path(a[a.index("--repo") + 1], "shop.py")
only = [a[i + 1] for i, x in enumerate(a) if x == "--only"]
gone = [i for i in ("used", "idle", "lost") if not only or i in only and i != "lost"]
if "--apply" in a:
    parts = at.read_text().split("\\n\\n\\n")
    at.write_text("\\n\\n\\n".join(p for p in parts if not any(p.startswith("def " + g) for g in gone)))
if "--tests" in a:
    gone = []
print(json.dumps({"gone": [{"id": i, "name": i, "path": "shop.py", "line": 1, "kind": "function", "fell": False} for i in gone], "kept": [], "removes": 0, "files": 0, "diff": ""}))
"""


class Here(m.Box):
    """The same commands, in folders instead of a container."""

    def __init__(self, repo, conf):
        self.repo, self.conf, self.at = repo, conf, m.ENV / "w"
        self.res = m.ENV / "res" / repo
        self.res.mkdir(parents=True)
        subprocess.run(["cp", "-r", m.ENV / "work" / repo, self.at], check=True)

    def sh(self, script, log="prep", limit=600):
        for of, to in (("/variants/", f"{m.ENV}/var/{self.repo}/"), ("/src/", f"{m.ENV}/work/{self.repo}/"), ("cd /w", f"cd {self.at}")):
            script = script.replace(of, to)
        with open(self.res / f"{log}.log", "wb") as out:
            return subprocess.run(["sh", "-c", script], stdout=out, stderr=out).returncode

    def close(self):
        pass


def main():
    origin, sci, out = TMP / "origin", TMP / "sci", TMP / "out"
    origin.mkdir(), out.mkdir()
    (origin / "shop.py").write_text(SHOP)
    (origin / "test_shop.py").write_text("from shop import used\nassert used() == 1\n")
    git = ["git", "-C", origin, "-c", "user.name=a", "-c", "user.email=a@localhost"]
    for args in (["init", "-q"], ["add", "-A"], ["commit", "-qm", "a"]):
        subprocess.run([*git, *args], check=True)
    sci.write_text(SCI)
    sci.chmod(0o755)
    m.Box, m.setup_deps = Here, lambda *_: None
    m.CHECK = {}
    m.measure.REPOS["a__shop"] = {"lang": "none", "from": str(origin), "test": f"PYTHONDONTWRITEBYTECODE=1 {sys.executable} test_shop.py"}
    m.one(sci, out, "a__shop")
    said = json.loads((out / "a__shop.json").read_text())
    assert said["state"] == "judged", said
    assert said["right"] == ["idle"], said
    assert list(said["bad"]) == ["used"], said
    assert set(said["unmade"]) == {"lost"}, said
    print("ok: one right, one broken, one never made")


main()
# A page beside a program in Rust: `cargo test` passes whatever is taken out of it.
assert m.unread({"lang": "rust", "gone": [{"id": "a", "path": "src/a.rs"}, {"id": "b", "path": "docs/Panel.tsx"}]}) == {"b"}
