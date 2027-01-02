"""A Git history read without checking anything out. Reading only: nothing is ever written to it or to its remote."""
import os
import re
import subprocess

from .source import language

# What sci leaves out too: other people's code and the output of tools.
FOREIGN = frozenset("""node_modules bower_components vendor vendored third_party third-party 3rdparty external externals deps
    site-packages .venv venv dist build out target bin obj __pycache__ .git .next .nuxt Pods Carthage coverage
    .agents .agent .claude .codex .cursor .gemini .opencode .windsurf""".split())
MANIFEST = re.compile(r"^(package\.json|[jt]sconfig.*\.json|go\.mod|Cargo\.toml|Gemfile|.*\.csproj|.*\.props)$")
TEST = re.compile(r"(^|/)(tests?|__tests__|spec|specs|e2e|testdata|fixtures|[a-z]*Tests?)/|(^|/)(test_|conftest)[^/]*$|[._-](test|spec)s?\.[a-z]+$|Tests?\.(java|kt|swift|cs|php)$|_test\.\w+$")


class Repo:
    def __init__(self, folder, skip=()):
        self.folder = os.path.abspath(folder)
        self.skip = frozenset(skip)
        self.batch = None

    def git(self, *args, **kw):
        env = dict(os.environ, GIT_NO_LAZY_FETCH="1")
        return subprocess.run(["git", "-C", self.folder, *args], stdout=subprocess.PIPE, check=True, env=env, **kw).stdout

    def wanted(self, path):
        parts = path.split("/")
        if self.skip.intersection(parts[:-1]) or path in self.skip or FOREIGN.intersection(parts[:-1]) or ".." in parts:
            return False
        return language(path) is not None or MANIFEST.match(parts[-1]) is not None

    def commits(self, last=None):
        """The main line, oldest first: `(id, date, subject, [(path, blob or None)])`. A merge counts as one commit."""
        data = self.git("log", "--first-parent", "-m", "--reverse", "--root", "--raw", "--no-renames", "--no-abbrev", "-z",
                        "--format=%x01%H%x02%cI%x02%s", last or "HEAD")
        out = []
        for part in data.decode("utf-8", "surrogateescape").split("\x01")[1:]:
            head, _, rest = part.partition("\0")
            commit, date, subject = head.split("\x02")
            fields = iter(rest.lstrip("\n").split("\0"))
            changed = []
            for meta in fields:
                meta = meta.strip("\n")
                if not meta.startswith(":"):
                    continue
                path = next(fields)
                _, mode, _, blob, _ = meta.split()
                if self.wanted(path):
                    changed.append((path, blob if mode in ("100644", "100755") else None))
            out.append((commit, date, subject, changed))
        return out

    def fetch(self, commits):
        """Bring the missing blobs of a partial clone, in batches; the only step that needs the network."""
        ids = sorted({b for *_, changed in commits for _, b in changed if b})
        have = self.git("cat-file", "--batch-check", input="\n".join(ids).encode()).decode().splitlines()
        missing = [x.split()[0] for x in have if x.endswith(" missing")]
        for i in range(0, len(missing), 1500):
            subprocess.run(["git", "-C", self.folder, "-c", "fetch.negotiationAlgorithm=noop", "fetch", "-q", "origin", "--no-tags",
                            "--no-write-fetch-head", "--recurse-submodules=no", "--filter=blob:none", "--stdin"],
                           input="\n".join(missing[i:i + 1500]).encode(), check=True)
        return len(missing)

    def blob(self, oid):
        if self.batch is None:
            self.batch = subprocess.Popen(["git", "-C", self.folder, "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                          env=dict(os.environ, GIT_NO_LAZY_FETCH="1"))
        self.batch.stdin.write(oid.encode() + b"\n")
        self.batch.stdin.flush()
        head = self.batch.stdout.readline().split()
        if len(head) != 3:
            raise SystemExit(f"blob {oid} is not here: run once with --fetch")
        data = self.batch.stdout.read(int(head[2]))
        self.batch.stdout.read(1)
        return data


def is_test(path):
    return TEST.search(path) is not None
