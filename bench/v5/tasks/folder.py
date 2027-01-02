"""Lays a commit of a clone in a folder of its own, without its history."""
import os
import shutil
import subprocess
from pathlib import Path

NEVER = ["journal"]  # personal notes that an agent-written repository may carry: not laid, not even fetched
WHO = {f"GIT_{r}_{k}": v for r in ("AUTHOR", "COMMITTER") for k, v in (("NAME", "bench"), ("EMAIL", "bench@example.invalid"), ("DATE", "2026-01-01T00:00:00Z"))}


def git(at, *args, env=None):
    done = subprocess.run(["git", "-C", str(at), *args], capture_output=True, text=True, errors="replace", env={**os.environ, **(env or {})})
    if done.returncode:
        raise RuntimeError(f"git {' '.join(args[:3])}: {done.stderr.strip()[-400:]}")
    return done.stdout


def lay(clone, commit, to):
    """The files of `commit` in the folder `to`, which is emptied first."""
    clone, to = Path(clone).resolve(), Path(to).resolve()
    if to.exists():
        shutil.rmtree(to)
    to.mkdir(parents=True)
    kept = Path(git(clone, "rev-parse", "--absolute-git-dir").strip()) / "info/sparse-checkout"
    kept.parent.mkdir(exist_ok=True)
    kept.write_text("/*\n" + "".join(f"!{n}/\n" for n in NEVER))
    index = to.parent / f".{to.name}.index"
    try:
        # One batch of missing files for a partial clone, where `git archive` asks for them one by one.
        git(clone, "-c", "core.sparseCheckout=true", "-c", "core.sparseCheckoutCone=false", f"--work-tree={to}", "read-tree", "-m", "-u", commit, env={"GIT_INDEX_FILE": str(index)})
    finally:
        index.unlink(missing_ok=True)
        kept.unlink(missing_ok=True)
    for name in NEVER:
        assert not any(p.is_dir() for p in to.rglob(name)), name
    return to


def commit(folder, message="base"):
    """The folder as a repository of one more commit; what the project ignores stays out. Its id."""
    if not (Path(folder) / ".git").exists():
        git(folder, "init", "-q", "-b", "main")
        git(folder, "config", "user.name", "bench")
        git(folder, "config", "user.email", "bench@example.invalid")
        git(folder, "config", "gc.auto", "0")
    git(folder, "add", "-A")
    git(folder, "commit", "-qm", message, "--allow-empty", "--no-verify", env=WHO)
    return git(folder, "rev-parse", "HEAD").strip()
