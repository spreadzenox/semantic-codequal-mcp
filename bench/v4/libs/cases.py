#!/usr/bin/env python3
"""Questions whose answer is what a person called: no label is written by a model.

    cases.py <dev> <dump dir> <drafts.jsonl> <directory of asked.py> > cases.jsonl

- `comment`: the documentation comment a person wrote above a short function, and the library
  functions that function calls.
- `draft`: a request and a draft written by an open model that saw neither the original nor any
  library index, and the library functions the author of the original called.

- `asked`: the title of a question of Stack Overflow, the code its author had written, and the
  functions whose documentation the accepted answer, or one of the two best, links to.

`labels` are those functions; `common` are the ones so usual that nobody needs to be told of them
(called by more than one function in a hundred of the language), left out of questions and answers.
"""
import gzip
import json
import re
import sys
from html import unescape
from urllib.parse import unquote
from collections import Counter, defaultdict
from pathlib import Path

DEV, DUMP, DRAFTS, ASKED = map(Path, sys.argv[1:5])
NOT_PRODUCT = re.compile(r"(^|/)(tests?|specs?|__tests__|testing|e2e|examples?|samples?|demos?|docs?|vendor|third[_-]?party|external|extern|dist|build|node_modules|migrations|generated|fixtures?|benchmarks?|bench|mocks?)(/|$)|(^|/)(test_[^/]*|conftest\.py|setup\.py|[^/]*(_test|_spec|\.test|\.spec|Tests?|\.min|\.pb|\.g|\.designer)\.[^/]+)$", re.I)
SECTION = re.compile(r"^\s*(@\w+|:param|args:|arguments:|parameters|returns?:|raises:|>>>|```|# examples|examples?:|\\param|----)", re.I)


def comment(source, start, body, lang):
    """The first paragraph of what is said of the function, or nothing."""
    if lang == "python":
        m = re.match(r'[\s:]*[rRuU]?("""|\'\'\')(.*?)\1', source[body:body + 3000], re.S) if body else None
        lines = m[2].splitlines() if m else []
    else:
        lines = []
        for line in reversed(source[max(0, start - 4000):start].splitlines()):
            line = line.strip()
            if re.match(r"(@|#\[|\[|template)", line):
                continue
            if not (re.match(r"(//|#|\*|/\*|--)", line) or line.endswith("*/")):
                if line or lines:
                    break
                continue
            lines.insert(0, re.sub(r"^[/*#!\-<\s]+|[*/\s]+$", "", line))
    out = []
    for line in lines:
        if SECTION.match(line) or (not line.strip() and out):
            break
        out.append(re.sub(r"<[^>]*>|\{@\w+ ([^}]*)\}", r"\1", line.strip()))
    return " ".join(out).strip()


def linked(url, text, lang):
    """The function a page of documentation is about."""
    url = unquote(unescape(url))
    # An archive holds the address of the page it kept.
    url = re.sub(r"^https?://(web\.archive\.org/web/[^/]*/)?(https?://)?", "", url)
    find = lambda pattern: re.search(pattern, url)
    if lang == "python":
        m = find(r"^docs\.python\.org/.*library/[\w.]+\.html#(?:module-)?([\w.]+)$")
        if m and "module-" not in url and not re.search(r"-|^(functions|tut)", m[1]):
            return m[1] if "." in m[1] else f"builtins.{m[1]}"
    elif lang in ("javascript", "typescript"):
        m = find(r"mozilla\.org/.*(?:Global_Objects|Web/API|Objets_globaux)/(\w+)/(\w+)/?$") or find(r"mozilla\.org/.*Global_Objects/([a-z]\w+)/?()$")
        if m:
            return f"{m[1]}.{m[2]}".strip(".")
        m = find(r"nodejs\.org/.*api/(\w+)\.html#\w+?_(\w+)_(\w+?)(?:_\w+)?$") and re.match(r"(?:\w+\.)?(\w+)\.(\w+)", text)
        if m:
            return f"{m[1]}.{m[2]}"
    elif lang == "go":
        m = find(r"^(?:golang\.org/pkg|pkg\.go\.dev|go\.dev/pkg|godoc\.org)/([\w/.\-]+?)/?(?:@[\w.]+)?#([\w.]+)$")
        if m:
            return m[1].replace("/", ".") + "." + m[2]
    elif lang == "rust":
        m = find(r"/(?:primitive|struct|enum|trait|union)\.(\w+)\.html#(?:ty)?method\.(\w+)$") or find(r"(\w+)/(?:fn|macro)\.(\w+)\.html$")
        if m:
            return f"{m[1]}.{m[2]}"
    elif lang in ("c", "cpp"):
        m = find(r"cppreference\.com/w/cpp/(?:container|string|utility|thread|filesystem|io|regex|chrono)/(\w+)/(\w+)(?:\.html)?$") or find(r"cplusplus\.com/(?:reference/)?\w+/(\w+)/(\w+)/?$")
        if m and m[1] != m[2] and not m[2].startswith("operator"):
            return f"{m[1].replace('basic_string_view', 'string_view').replace('basic_string', 'string')}.{m[2]}"
        m = find(r"cppreference\.com/w/c(?:pp)?/(?:\w+/)*(\w+)(?:\.html)?$") or find(r"cplusplus\.com/(?:reference/)?(?:\w+/)*(\w+)/?$") or find(r"/man/(?:\w+/)*\w+/(\w+)\.\w+(?:\.html)?$") or find(r"/man/[23]\w?/(\w+)$") or find(r"opengroup\.org/.*/functions/(\w+)\.html$") or find(r"gnu\.org/software/libc/.*#index-(\w+)$")
        return m and m[1]
    elif lang == "csharp":
        m = find(r"microsoft\.com/.*/(?:api|library)/(system\.[\w.\-]+?)(?:\(.*\))?(?:\.aspx)?(?:[?#].*)?$")
        name = m[1] if m else None
        if not name and "msdn" in url:
            m = re.match(r"(?:\w+\.)*[A-Z]\w+\.[A-Z]\w+(?=\(|\b)", text)
            name = m and m[0]
        return name and re.sub(r"(-\d+|`\d)", "", name)
    elif lang == "ruby":
        m = find(r"/([A-Z]\w+)\.html#method-[ic]-([\w\-]+)$")
        if m:
            return f"{m[1]}.{re.sub('-3F$', '?', re.sub('-21$', '!', m[2]))}"
    elif lang == "php":
        m = find(r"php\.net/(?:manual/\w+/)?(?:function\.)?([\w\-]+?)(?:\.php)?$")
        if m and "." not in m[1] and "/" not in m[1] and not re.match(r"(language|class|book|ref|control)", m[1]):
            return m[1].replace("-", "_")
        m = find(r"php\.net/manual/\w+/(\w+)\.(\w+)\.php$")
        if m and m[1] not in ("function", "language", "class", "book", "ref", "reserved", "types"):
            return f"{m[1]}.{m[2]}"
    return None


ENDS = {"python": "py", "javascript": "js", "typescript": "ts", "go": "go", "rust": "rs", "c": "c", "cpp": "cpp", "csharp": "cs", "ruby": "rb", "php": "php"}
AROUND = {
    "python": ("def f():\n", "    ", ""), "javascript": ("function f() {\n", "", "\n}"), "typescript": ("function f() {\n", "", "\n}"), "go": ("func f() {\n", "", "\n}"), "rust": ("fn f() {\n", "", "\n}"),
    "c": ("void f() {\n", "", "\n}"), "cpp": ("void f() {\n", "", "\n}"), "csharp": ("void f() {\n", "", "\n}"), "ruby": ("def f\n", "", "\nend"), "php": ("function f() {\n", "", "\n}"),
}
DEFINES = {"python": r"^\s*def ", "ruby": r"^\s*def ", "go": r"^func ", "rust": r"\bfn ", "php": r"function \w+", "javascript": r"function \w+", "typescript": r"function \w+"}
DOES = re.compile(r"^(how (to|do|can|would|should)|(what('s| is) )?(the |a |an )?(\w+ ){0,3}(way|method|function|command)\b.* (to|of|for) |is there (a|an|any)\b|(convert|get|find|check|remove|split|sort|read|write|create|parse|count|replace|merge|generate|extract|select|join|round|format|list|delete|copy|reverse|print|add|make|determin|calculat|compar|concatenat|filter|iterat|loop|trim|strip|flatten|group|sum|pars|check|test|convert|random|append|insert|download|send|call|execut|run|open|load|sav|encod|decod|pad|truncat|captur|measur|detect|initializ|return|pass|swap|shuffl|rotat|search|match|us)(e|ing|ting|s)?\b)", re.I)
NOT_DOES = re.compile(r"\b(error|exception|differen|why|vs\.?|versus|when should|what does|meaning|install|warning|fail|not work|doesn't|cannot|can't|undefined|unexpected|jquery|django|flask|react|angular|rails|laravel|pandas|numpy|matplotlib|wpf|winforms|asp\.net|entity framework|typeerror|debug|compile|version|git|docker|visual studio|npm|css|html)\b", re.I)
NAMES = {"csharp": r"c#|\.net|c sharp", "cpp": r"c\+\+(?:\d\d)?|stl", "javascript": r"javascript|js|node(?:\.?js)?|es6", "typescript": r"typescript|ts", "python": r"python ?[\d.]*", "go": r"go(?:lang)?", "rust": r"rust", "c": r"(?:ansi )?c", "ruby": r"ruby", "php": r"php"}


def asked(q, lang):
    title = unescape(q["title"])
    if not DOES.match(title) or NOT_DOES.search(title):
        return None
    title = re.sub(rf"\s*[\[(]?\b(?:in|with|using|for|from) (?:{NAMES[lang]})(?![\w+#])[\])]?|^(?:{NAMES[lang]})\s*[:\-]\s*", "", title, flags=re.I).strip()
    found = [{linked(u, re.sub("<[^>]*>", "", t), lang) for u, t in re.findall(r'<a href="([^"]+)"[^>]*>(.*?)</a>', a["body"], re.S)} - {None} for a in q["answers"]]
    labels = set().union(*found)
    agreed = [l for l in labels if sum(l in f for f in found) > 1]
    blocks = [unescape(b) for b in re.findall(r"<pre[^>]*><code>(.*?)</code></pre>", q["body"], re.S)]
    code = max((b for b in blocks if 2 <= b.strip().count("\n") + 1 <= 40), key=len, default="")
    if code and not (lang in DEFINES and re.search(DEFINES[lang], code, re.M)):
        head, margin, tail = AROUND[lang]
        code = head + "\n".join(margin + l for l in code.rstrip().splitlines()) + tail
    if lang == "php" and code and "<?" not in code:
        code = "<?php\n" + code
    return dict(kind="asked", lang=lang, repo=min(labels, default=""), file=f"x.{ENDS[lang]}", function="", statements=0, request=title, code=code, labels=sorted(labels), common=[], agreed=sorted(agreed), id=q["id"]) if 0 < len(labels) < 7 else None


calls, owners = defaultdict(Counter), Counter()
rows = {}
for dump in sorted(DUMP.glob("dev-*.jsonl")):
    _, lang, repo = dump.stem.split("-", 2)
    for line in open(dump):
        r = json.loads(line)
        for f in r["functions"]:
            used = {c["path"] for c in f["calls"] if c["kind"] == "library" and re.search(r"\w$", c["path"])}
            used = {u for u in used if not re.search(r"#|JSX\.|\.__call__|^;", u)}
            owners[lang] += 1
            calls[lang].update(used)
            rows[repo, r["file"], f["path"]] = (lang, f, used)
common = {lang: {p for p, n in c.items() if n > owners[lang] / 100} for lang, c in calls.items()}

out = []
for (repo, file, path), (lang, f, used) in rows.items():
    if NOT_PRODUCT.search(file) or f["statements"] > 14 or f["declaration"] or not used - common[lang]:
        continue
    raw = (DEV / lang / repo / file).read_bytes()
    text = raw.decode("utf-8", "replace")
    at = lambda b: len(raw[:b].decode("utf-8", "replace"))
    said = comment(text, at(f["span"][0]), at(f["body"][0]) if f["body"] else 0, lang)
    if len(said.split()) < 4 or re.search(r"copyright|licen[cs]e|eslint|noinspection|TODO", said, re.I):
        continue
    out.append(dict(kind="comment", lang=lang, repo=repo, file=file, function=path, statements=f["statements"], request=said[:600], code="", labels=sorted(used - common[lang]), common=sorted(used & common[lang])))
for line in open(DRAFTS):
    d = json.loads(line)
    lang, f, used = rows.get((d["repo"], d["file"], d["function"]), (d["lang"], None, set()))
    if f:
        out.append(dict(kind="draft", lang=lang, repo=d["repo"], file=d["file"], function=d["function"], statements=f["statements"], request=d["request"], code=d["code"], labels=sorted(used - common[lang]), common=sorted(used & common[lang])))
# A question is asked in a project of the language, with what is installed there.
projects = defaultdict(list)
for repo, lang in sorted({(k[0], v[0]) for k, v in rows.items()}):
    projects[lang].append(repo)
seen = set()
TAGS = {"cpp": "c++", "csharp": "c#"}
for path in sorted(ASKED.glob("*.json.gz")):
    for q in json.load(gzip.open(path)):
        lang = next((l for l in ENDS if TAGS.get(l, l) in q["tags"]), None)
        r = lang and q["id"] not in seen and asked(q, lang)
        if r:
            seen.add(q["id"])
            r["project"] = projects[lang][q["id"] % len(projects[lang])]
            out.append(r)
for r in out:
    r.setdefault("project", r["repo"])
    print(json.dumps(r))
print(Counter((r["kind"], r["lang"], bool(r["labels"])) for r in out), {k: len(v) for k, v in common.items()}, file=sys.stderr)
