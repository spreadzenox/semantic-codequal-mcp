"""semgrep_ask.py <tree> <questions.json> <answers.json>: one rule per draft, one scan.

Semgrep has no rule for "two functions that do the same job", nor one that compares two places
of a repository: a rule describes code written in advance. The nearest thing it can express
is the draft itself taken as a pattern, its name replaced by a metavariable.
"""

import json
import re
import subprocess
import sys
import time
from pathlib import Path

tree, questions, answers = sys.argv[1:]
rules = []
drafts = json.load(open(questions))
for i, (lang, code) in enumerate(drafts):
    code = re.sub(r"^\s*<\?php", "", code).strip()
    code = re.sub(r"\b(def|function|func)(\s+(?:\([^)]*\)\s*)?)(?:self\.)?\w+", r"\1\2$NAME", code, count=1)
    rules.append(dict(id=f"d{i}", languages=[lang], message="same", severity="INFO", pattern=code))
json.dump(dict(rules=rules), open(answers + ".rules.json", "w"))
start = time.monotonic()
done = subprocess.run([sys.executable, str(Path(sys.executable).with_name("semgrep")), "scan", "--metrics=off",
                       "--disable-version-check", "--no-git-ignore", "--json", "--config", answers + ".rules.json", tree],
                      capture_output=True, text=True)
seconds = time.monotonic() - start
out = json.loads(done.stdout)
found = [[] for _ in drafts]
for r in out["results"]:
    found[int(r["check_id"].split(".")[-1][1:])].append([r["path"], r["start"]["line"], r["end"]["line"]])
print(len(out["errors"]), "errors", [e.get("message", "")[:120] for e in out["errors"][:3]], file=sys.stderr)
json.dump(dict(ready=0, errors=len({e.get("rule_id") for e in out["errors"]}), answers=[dict(seconds=round(seconds / max(1, len(drafts)), 4), result=f) for f in found]), open(answers, "w"))
