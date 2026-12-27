"""How each tool is called and read. One function per tool and setting; nothing else knows them.

A finding is {"members": [[path, first line, last line], ...], "score": x, "kind": k}:
two or more places that the tool says are the same code.
"""

import csv
import io
import json
import re

CPD = dict(python="python", typescript="typescript", javascript="ecmascript", go="go", rust="rust", c="cpp", cpp="cpp",
           csharp="cs", ruby="ruby", php="php")
JSCPD_ALL = "--ignore-identifiers --ignore-literals --ignore-annotations --max-gap-lines 2 --similarity 0.7".split()
VERSIONS = {
    "jscpd": "5.4.4 (17 December 2026)", "PMD CPD": "7.30.0 (27 November 2026)", "dupehound": "0.1.2 (21 June 2026)",
    "fossil": "0.1.8 (9 April 2026)", "codebase-memory": "0.13.0 (9 December 2026)", "semble": "0.9.2 (15 December 2026)",
    "semgrep": "1.190.0 (17 December 2026)",
}


def plain(path):
    """The path inside the repository, whatever folder the run gave to the tool."""
    return re.sub(r"^(\./|.*/tree/|.*/trees/(dev/|fresh/)?\w+/[^/]+/)", "", path)


def environment(tools, out):
    """What the tools need, whatever the place they run in."""
    return dict(
        JAVA_HOME=f"{tools}/jre/current", PATH=f"{tools}/jre/current/bin:/usr/bin:/bin", HOME=out, TMPDIR=out,
        JSCPD_CACHE_DIR=f"{out}/jscpd-cache", NO_COLOR="1", CI="1",
        CBM_CACHE_DIR=f"{out}/cbm", XDG_RUNTIME_DIR=out, CBM_ALLOWED_ROOT="/",
        HF_HUB_OFFLINE="1", HF_HUB_DISABLE_TELEMETRY="1", SEMBLE_CACHE_LOCATION=f"{out}/semble",
        SEMBLE_MODEL_NAME=f"{tools}/cache/blink-code-16M-int8", SEMBLE_SPARSE_MODEL_NAME=f"{tools}/cache/shimmer",
        SEMGREP_SEND_METRICS="off", SEMGREP_ENABLE_VERSION_CHECK="0", LANG="C.UTF-8",
    )


# --- duplicates of a repository -------------------------------------------------------------

def jscpd(tools, tree, out, lang, *options):
    return f"""{tools}/jscpd/jscpd --silent --reporters json --max-size 5mb -o {out} {' '.join(options)} {tree} > /dev/null"""


def jscpd_model(tools, out):
    return (f"export JSCPD_CACHE_DIR=${{SHARED:-{out}}}/jscpd-cache && mkdir -p $JSCPD_CACHE_DIR && "
            f"ln -sfn {tools}/cache/jscpd/models $JSCPD_CACHE_DIR/models")


def jscpd_semantic(tools, tree, out, lang, *options):
    return f"{jscpd_model(tools, out)} && " + jscpd(tools, tree, out, lang, "--semantic --kind semantic", *options)


def read_jscpd(out):
    found = []
    for d in json.loads((out / "jscpd-report.json").read_text())["duplicates"]:
        sides = [[plain(d[s]["name"]), d[s]["startLoc"]["line"], d[s]["endLoc"]["line"]] for s in ("firstFile", "secondFile")]
        found.append(dict(members=sides, score=d.get("similarity") or 1.0, kind=d.get("method") or d["kind"]))
    return found


def cpd(tools, tree, out, lang, *options):
    return (f"{tools}/pmd/pmd-bin-7.30.0/bin/pmd cpd --language {CPD[lang]} --format csv_with_linecount_per_file "
            f"--no-fail-on-violation --no-fail-on-error {' '.join(options)} --dir {tree} > {out}/cpd.csv")


def read_cpd(out):
    found = []
    for row in csv.reader(io.StringIO((out / "cpd.csv").read_text())):
        if row and row[0].isdigit():
            sides = [[plain(row[i + 2]), int(row[i]), int(row[i]) + int(row[i + 1]) - 1] for i in range(2, len(row) - 2, 3)]
            found.append(dict(members=sides, score=1.0, kind="tokens"))
    return found


def dupehound(tools, tree, out, lang, *options):
    return f"cd {tree} && {tools}/dupehound/dupehound scan --json --all --no-default-excludes {' '.join(options)} . > {out}/dupehound.json"


def read_dupehound(out):
    return [
        dict(members=[[plain(m["file"]), m["start_line"], m["end_line"]] for m in c["members"]], score=c["similarity"], kind="functions")
        for c in json.loads((out / "dupehound.json").read_text())["clusters"]
    ]


def fossil(tools, tree, out, lang, *options):
    return f"cd {tree} && {tools}/fossil/fossil-mcp clones -q --format json {' '.join(options)} -o {out}/fossil.json ."


def read_fossil(out):
    text = (out / "fossil.json").read_text()
    return [
        dict(members=[[plain(i["file"]), i["start_line"], i["end_line"]] for i in g["instances"]], score=g["similarity"], kind=g["clone_type"])
        for g in json.loads(text or "[]")
    ]


CBM_EDGES = ("MATCH (a)-[r:%s]->(b) RETURN a.file_path,a.start_line,a.end_line,b.file_path,b.start_line,b.end_line,r.%s LIMIT 100000")


def codebase_memory(tools, tree, out, lang, *options):
    call = f"{tools}/cbm/codebase-memory-mcp cli --quiet"
    asked = " && ".join(
        f"{call} query_graph --project p --max-output-tokens 100000000 --format json --query '{CBM_EDGES % pair}' > {out}/{pair[0]}.json"
        for pair in (("SIMILAR_TO", "jaccard"), ("SEMANTICALLY_RELATED", "score"))
    )
    return f"{call} index_repository --repo-path {tree} --name p > {out}/index.json && {asked}"


def read_codebase_memory(out):
    found = []
    for name, kind in (("SIMILAR_TO", "similar"), ("SEMANTICALLY_RELATED", "related")):
        for row in json.loads((out / f"{name}.json").read_text()).get("rows", []):
            a, i, j, b, k, m, score = row
            found.append(dict(members=[[plain(a), int(i), int(j)], [plain(b), int(k), int(m)]], score=float(score or 0), kind=kind))
    return found


def sci(tools, tree, out, lang, *options):
    return f"{tools}/sci/sci --repo {tree} --json duplicates --limit 200 {' '.join(options)} > {out}/sci.json"


def read_sci(out):
    return [
        dict(members=[[p["path"], *p["lines"]] for p in f["places"]], score=f["chance"], kind=f["kind"], count=f["count"])
        for f in json.loads((out / "sci.json").read_text())["families"]
    ]


# tool -> (command, reader, {name of the run: options})
SCANS = {
    "sci": (sci, read_sci, {"default": ()}),
    "jscpd": (jscpd, read_jscpd, {
        "default": (), "tokens-70": ("--min-tokens 70",), "tokens-100": ("--min-tokens 100",),
        **{f"all-{k}": (*JSCPD_ALL, f"--min-tokens {k}") for k in (30, 50, 70, 100)},
    }),
    "jscpd --semantic": (jscpd_semantic, read_jscpd, {"default": ()}),
    "PMD CPD": (cpd, read_cpd, {
        **{f"tokens-{k}": (f"--minimum-tokens {k}",) for k in (50, 75, 100)},
        **{f"renamed-{k}": (f"--minimum-tokens {k} --ignore-identifiers --ignore-literals --ignore-annotations",) for k in (50, 75, 100)},
    }),
    "dupehound": (dupehound, read_dupehound, {
        "default": (), "threshold-60": ("--threshold 0.6",), "threshold-90": ("--threshold 0.9",),
        "tokens-25": ("--min-tokens 25",), "tokens-70": ("--min-tokens 70",),
    }),
    "fossil": (fossil, read_fossil, {
        "default": (), "similarity-90": ("--similarity 0.9",), "similarity-95": ("--similarity 0.95",),
        "lines-10": ("--min-lines 10",), "copies": ("--types type1,type2",),
    }),
    "codebase-memory": (codebase_memory, read_codebase_memory, {"default": ()}),
}

# Settings read from one run: name -> (run, what is kept). The run alone is a setting too.
KEPT = {
    "jscpd": {
        **{f"exact+renamed-{k}": (f"all-{k}", lambda f: f["kind"] in ("exact", "renamed")) for k in (30, 50, 70, 100)},
        **{f"tokens+similarity-80-{k}": (f"all-{k}", lambda f: f["kind"] != "ast" or f["score"] >= 0.8) for k in (30, 50, 70, 100)},
        "similarity-70": ("all-50", lambda f: f["kind"] == "ast"),
        "similarity-80": ("all-50", lambda f: f["kind"] == "ast" and f["score"] >= 0.8),
        "similarity-90": ("all-50", lambda f: f["kind"] == "ast" and f["score"] >= 0.9),
    },
    "jscpd --semantic": {
        f"threshold-{int(t * 100)}": ("default", lambda f, t=t: f["score"] >= t) for t in (0.7, 0.75, 0.8, 0.85, 0.9)
    },
    "codebase-memory": {
        "similar": ("default", lambda f: f["kind"] == "similar"),
        "related": ("default", lambda f: f["kind"] == "related"),
        "related-90": ("default", lambda f: f["kind"] == "similar" or f["score"] >= 0.9),
    },
}

# More rows for a tool: what most people run, and its strict kinds, beside the setting that finds the most.
ALSO = {"jscpd, as shipped": ("jscpd", "default"), "jscpd, copies and renamed": ("jscpd", "exact+renamed-50")}


def program(row):
    return ALSO.get(row, (row,))[0]
