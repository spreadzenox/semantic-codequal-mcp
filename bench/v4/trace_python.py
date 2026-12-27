"""What a test suite really calls, against what the resolver answers.

    trace_python.py record  OUT.json ROOT -- pytest tests -q      (inside the container)
    trace_python.py names   ANSWERS.jsonl > NAMES.txt
    trace_python.py describe NAMES.txt OUT.json                   (inside the container)
    trace_python.py judge   ANSWERS.jsonl TRACE.json DESCRIBED.json ROOT [--show KIND N]

ANSWERS.jsonl comes from `resolve_bench --dump`. `record` listens to the CALL event of
sys.monitoring: the interpreter hands over the object about to be called, before any
wrapper runs, with the exact position of the call. Needs Python 3.12 or later.
"""

import ast
import builtins
import collections
import collections.abc
import dis
import functools
import importlib
import json
import os
import random
import runpy
import sys
import types

ENOUGH = 3000  # events per call position, after which it is no longer listened to


# --- Describing a called object ---------------------------------------------------------

ROOT = ""
_classes: dict = {}


def _abstract():
    import contextlib
    import io
    import numbers
    import typing

    out = [getattr(collections.abc, n) for n in collections.abc.__all__]
    out += [io.IOBase, io.RawIOBase, io.BufferedIOBase, io.TextIOBase, os.PathLike]
    out += [numbers.Number, contextlib.AbstractContextManager, contextlib.AbstractAsyncContextManager]
    out += [typing.SupportsInt, typing.SupportsFloat, typing.SupportsIndex, typing.SupportsAbs]
    return out


def file_of(path):
    if path.startswith("<"):
        return None
    path = os.path.realpath(path)
    return path[len(ROOT) + 1 :] if ROOT and path.startswith(ROOT + os.sep) else None


def clean(qualname):
    return qualname.replace(".<locals>", "")


def class_name(cls):
    """`file:Class` for the classes of the project, `module.Class` for the others."""
    known = _classes.get(cls)
    if known is None:
        module = sys.modules.get(getattr(cls, "__module__", None) or "")
        file = file_of(getattr(module, "__file__", None) or "/")
        name = clean(type.__getattribute__(cls, "__qualname__"))
        known = f"{file}:{name}" if file else f"{cls.__module__}.{name}"
        _classes[cls] = known
    return known


_views: dict = {}


def view(cls):
    """A class, its ancestors, and the abstract classes it passes for."""
    known = _views.get(cls)
    if known is None:
        known = [class_name(c) for c in type.__getattribute__(cls, "__mro__")]
        for abc in ABSTRACT:
            try:
                if issubclass(cls, abc) and class_name(abc) not in known:
                    known.append(class_name(abc))
            except Exception:
                pass
        if "_io._IOBase" in known:
            known = known + ["typing.IO", "typing.TextIO", "typing.BinaryIO"]
        _views[cls] = known
    return known


def describe(f, receiver=None, has_receiver=False, depth=0):
    if isinstance(f, types.MethodType):
        return describe(f.__func__, f.__self__, True, depth)
    kind = type(f)
    if isinstance(f, type):
        d = {"k": "class", "n": class_name(f), "m": view(f), "ctor": []}
        for name in ("__init__", "__new__"):
            for c in type.__getattribute__(f, "__mro__"):
                if name in c.__dict__:
                    ctor = c.__dict__[name]
                    ctor = ctor.__func__ if isinstance(ctor, staticmethod) else ctor
                    if isinstance(ctor, types.FunctionType):
                        inner = describe(ctor, depth=depth + 1)
                        inner["owner"] = class_name(c)
                        d["ctor"].append(inner)
                    else:
                        d["ctor"].append({"k": "builtin", "n": f"{class_name(c)}.{name}"})
                    break
        call = type(f).__dict__.get("__call__")
        if type(f) is not type and isinstance(call, types.FunctionType):
            d["meta"] = describe(call, depth=depth + 1)
        return d
    if kind is types.FunctionType:
        code = f.__code__
        d = {
            "k": "function",
            "n": f"{f.__module__}.{clean(f.__qualname__)}",
            "q": clean(code.co_qualname),
            "f": file_of(code.co_filename),
            "l": code.co_firstlineno,
        }
        if depth < 4:
            inner = [f.__wrapped__] if hasattr(f, "__wrapped__") else []
            for cell in f.__closure__ or ():
                try:
                    if callable(cell.cell_contents) and not isinstance(cell.cell_contents, type):
                        inner.append(cell.cell_contents)
                except ValueError:
                    pass
            if inner:
                d["w"] = [describe(i, depth=depth + 1) for i in inner[:4]]
        name = f.__name__
    elif kind is functools.partial:
        return {"k": "partial", "n": "functools.partial", "w": [describe(f.func, depth=depth + 1)] if depth < 4 else []}
    elif isinstance(f, types.BuiltinFunctionType) or kind in (
        types.MethodDescriptorType,
        types.WrapperDescriptorType,
        types.MethodWrapperType,
        types.ClassMethodDescriptorType,
    ):
        name = f.__name__
        owner = getattr(f, "__objclass__", None)
        bound = getattr(f, "__self__", None)
        if bound is not None and not isinstance(bound, types.ModuleType):
            receiver, has_receiver = bound, True
        elif owner is None:
            receiver, has_receiver = None, False
        if owner is not None:
            full = f"{class_name(owner)}.{name}"
        elif has_receiver:
            full = f"?.{name}"
        else:
            module = getattr(f, "__module__", None) or getattr(bound, "__name__", "builtins")
            full = f"{module}.{name}"
        d = {"k": "builtin", "n": full}
    elif getattr(f, "__origin__", None) is not None and isinstance(f.__origin__, type):
        return describe(f.__origin__, depth=depth + 1)
    else:
        d = {"k": "instance", "n": class_name(kind)}
        call = getattr(kind, "__call__", None)
        if call is not None and depth < 4:
            d["call"] = describe(call, f, True, depth + 1)
        wrapped = getattr(f, "__wrapped__", None) if depth < 4 else None
        if isinstance(wrapped, types.FunctionType):
            d["w"] = [describe(wrapped, depth=depth + 1)]
        return d
    if has_receiver:
        cls = receiver if isinstance(receiver, type) else type(receiver)
        mro = type.__getattribute__(cls, "__mro__")
        definer = next((c for c in mro if name in c.__dict__), None)
        if definer is None and cls is receiver:
            cls = type(receiver)
            mro = cls.__mro__
            definer = next((c for c in mro if name in c.__dict__), None)
        if definer is not None:
            d["m"] = view(cls)
            if d["n"].startswith("?."):
                d["n"] = f"{class_name(definer)}.{name}"
    if d["n"].startswith("?."):
        d["n"] = f"{class_name(type(receiver))}.{name}"
    return d


ABSTRACT: list = []


# --- Recording --------------------------------------------------------------------------


def record(out, root, command):
    global ROOT, ABSTRACT
    ROOT = os.path.realpath(root)
    ABSTRACT = _abstract()
    mon = sys.monitoring
    tool = mon.PROFILER_ID
    counts = collections.Counter()
    codes: dict = {}
    seen: dict = {}  # (code, offset) -> {key: description}
    keep: dict = {}
    inside: dict = {}

    def key(f, receiver, has):
        # Same function on the same class: same description.
        if isinstance(f, types.MethodType):
            receiver, has, f = f.__self__, True, f.__func__
        bound = getattr(f, "__self__", None) if not isinstance(f, type) else None
        if isinstance(f, types.BuiltinFunctionType) and not isinstance(bound, types.ModuleType):
            cls = bound if isinstance(bound, type) else type(bound)
            return (f.__name__, cls)
        cls = (receiver if isinstance(receiver, type) else type(receiver)) if has else None
        if isinstance(f, types.FunctionType):
            return (f.__code__, f.__qualname__, cls)
        try:
            hash(f)
        except Exception:
            return (type(f), cls)
        if isinstance(f, (type, types.MethodDescriptorType, types.WrapperDescriptorType)):
            return (f, cls)
        return (type(f), id(f))

    busy = set()

    def on_call(code, offset, f, arg0):
        # By identity: hashing a large code object costs as much as running it.
        ours = inside.get(id(code))
        if ours is None:
            ours = inside[id(code)] = file_of(code.co_filename) or ""
            codes[id(code)] = code
        if not ours:
            return mon.DISABLE
        at = (id(code), offset)
        counts[at] += 1
        if counts[at] > ENOUGH:
            return mon.DISABLE
        import threading

        me = threading.get_ident()
        if me in busy:
            return None
        busy.add(me)
        try:
            has = arg0 is not mon.MISSING
            k = key(f, arg0, has)
            slot = seen.setdefault(at, {})
            if k not in slot and len(slot) < 40:
                keep[id(f)] = f
                slot[k] = describe(f, arg0 if has else None, has)
        except Exception as e:  # a proxy that refuses to be looked at
            seen.setdefault(at, {})[("?", type(e))] = {"k": "?", "n": repr(e)[:80]}
        finally:
            busy.discard(me)
        return None

    mon.use_tool_id(tool, "sci-oracle")
    mon.register_callback(tool, mon.events.CALL, on_call)
    mon.set_events(tool, mon.events.CALL)
    sys.argv = command
    sys.path.insert(0, os.getcwd())
    try:
        if command[0].endswith(".py"):
            runpy.run_path(command[0], run_name="__main__")
        else:
            runpy.run_module(command[0], run_name="__main__", alter_sys=True)
    except SystemExit as e:
        print("exit", e.code, file=sys.stderr)
    finally:
        mon.set_events(tool, 0)
        mon.free_tool_id(tool)
        calls = collections.defaultdict(list)
        for (code, offset), slot in seen.items():
            calls[codes[code]].append((offset, slot))
        rows: dict = {}
        for code, list_ in calls.items():
            where = {i.offset: i.positions for i in dis.get_instructions(code) if i.positions}
            first: dict = {}
            for offset in sorted(where):
                # `__exit__` and decorators are called at the position of an expression that
                # is itself a call: the call that is written comes first.
                ins = where[offset]
                span = (ins.lineno, ins.col_offset, ins.end_lineno, ins.end_col_offset)
                if code.co_code[offset] in CALLS:
                    first.setdefault(span, offset)
            for offset, slot in list_:
                ins = where.get(offset)
                if ins is None or ins.lineno is None:
                    continue
                span = (ins.lineno, ins.col_offset, ins.end_lineno, ins.end_col_offset)
                if first.get(span, offset) != offset:
                    continue
                row = rows.setdefault(f"{file_of(code.co_filename)}:{':'.join(map(str, span))}", [])
                for d in slot.values():
                    if d not in row:
                        row.append(d)
        with open(out, "w") as f:
            json.dump(rows, f)
        print(f"{len(rows)} call positions", file=sys.stderr)


CALLS = {dis.opmap[n] for n in ("CALL", "CALL_KW", "CALL_FUNCTION_EX", "LOAD_SUPER_ATTR") if n in dis.opmap}


# --- Library names ----------------------------------------------------------------------


def names(answers):
    out = set()
    for line in open(answers):
        a = json.loads(line)
        for t in a["targets"] + ([a["likely"]] if a["likely"] else []):
            if t["library"]:
                out.add(t["name"])
    print("\n".join(sorted(out)))


def lookup(name):
    parts = name.split(".")
    for cut in range(len(parts), 0, -1):
        try:
            value = importlib.import_module(".".join(parts[:cut]))
        except BaseException:
            continue
        owner = None
        for part in parts[cut:]:
            owner = value
            if isinstance(value, type):
                for c in value.__mro__:
                    if part in c.__dict__:
                        value = c.__dict__[part]
                        break
                else:
                    value = getattr(value, part)
            else:
                value = getattr(value, part)
            if isinstance(value, (staticmethod, classmethod)):
                value = value.__func__
        return owner, value
    raise ImportError(name)


def describe_all(names_file, out):
    global ABSTRACT
    ABSTRACT = _abstract()
    found = {}
    for name in open(names_file).read().split():
        try:
            owner, value = lookup(name)
            d = describe(value)
            origin = getattr(owner, "__origin__", owner)
            if isinstance(origin, type):
                d["owner"] = class_name(origin)
            found[name] = d
        except BaseException as e:
            found[name] = {"k": "?", "n": repr(e)[:100]}
    json.dump(found, open(out, "w"))


# --- Judging ----------------------------------------------------------------------------


class Files:
    """Line of the `def` for a line of code: decorators come first."""

    def __init__(self, root):
        self.root, self.known, self.shapes = root, {}, {}

    def protocol(self, t):
        """Is it declared by a protocol: a shape, that other classes have without saying so?"""
        if t["library"]:
            return t["name"].startswith("wsgiref.types.") or t["name"].startswith("typing.Supports")
        self.line(t["file"], 0)
        return t["kind"] == "function" and t["path"].rsplit(".", 1)[0] in self.shapes.get(t["file"], ())

    def line(self, file, line):
        if file not in self.known:
            table = {}
            try:
                tree = ast.parse(open(os.path.join(self.root, file), "rb").read())
                self.shapes[file] = {
                    n.name
                    for n in ast.walk(tree)
                    if isinstance(n, ast.ClassDef) and any("Protocol" in ast.unparse(b) for b in n.bases)
                }
                for n in ast.walk(tree):
                    if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                        first = min([n.lineno] + [d.lineno for d in n.decorator_list])
                        for at in range(first, n.lineno + 1):
                            table[at] = n.lineno
            except (OSError, SyntaxError):
                pass
            self.known[file] = table
        return self.known[file].get(line, line)


def last(name):
    return name.rsplit(".", 1)[-1]


def bare(name):
    """`_io.open` is `io.open`, `_collections_abc.X` is `collections.abc.X`."""
    parts = name.split(".")
    return ".".join([p.lstrip("_") or p for p in parts[:-1]] + parts[-1:]).replace("collections_abc", "collections.abc")


PRIVATE = ("_typeshed.",)


def doubled(d):
    """A stand-in put there by the test: says nothing about the code."""
    return d["n"].startswith("unittest.mock.") or bool(d.get("f")) and any(p.startswith("test") for p in d["f"].split("/"))


def verdict(t, actual, files, described):
    """right | decorated | override | declared | wrong-…"""

    def same(d):
        if t["library"]:
            if d.get("f"):
                return False
            if bare(t["name"]) == bare(d["n"]):
                return True
            known = described.get(t["name"])
            return known is not None and known["k"] != "?" and known["k"] == d["k"] and known["n"] == d["n"]
        return bool(d.get("f")) and d["f"] == t["file"] and files.line(d["f"], d["l"]) == files.line(t["file"], t["line"])

    def through(d):
        return any(same(w) or through(w) for w in d.get("w", []))

    if t["library"] and doubled(actual):
        return "patched"
    if actual["k"] == "partial":
        inner = [verdict(t, w, files, described) for w in actual["w"]]
        return "right" if t["name"] == "functools.partial.__call__" else (inner or ["wrong-partial"])[0]
    if actual["k"] == "class":
        own = f"{t['file']}:{t['path']}" if not t["library"] else None
        if t["kind"] == "class":
            if own == actual["n"] or t["library"] and (bare(t["name"]) == bare(actual["n"]) or described.get(t["name"], {}).get("n") == actual["n"]):
                return "right"
            if own and actual["n"] == f"{t['file']}:{last(t['path'])}":
                return "right"  # made by a call to namedtuple: it does not know where it is
            wanted = own or described.get(t["name"], {}).get("n") or t["name"]
            return "override" if bare(wanted) in map(bare, actual["m"]) else "wrong-class"
        if last(t["name"]) in ("__init__", "__new__"):
            for c in actual["ctor"]:
                if same(c):
                    return "right"
                if through(c):
                    return "decorated"
            if t["library"]:
                owner = t["name"].rsplit(".", 1)[0]
                known = described.get(owner) or described.get(t["name"], {})
                names_ = {bare(owner), known.get("n"), known.get("owner")}
                if bare(actual["n"]) in names_ or actual["n"] in names_ or any(c["n"].rsplit(".", 1)[0] in names_ for c in actual["ctor"]):
                    return "right"
            if owner_of(t, described) in map(bare, actual["m"]):
                return "override"  # a class below, with a constructor of its own
            if files.protocol(t):
                return "declared"
            return "wrong-constructor"
        if t["kind"] == "library":
            known = described.get(t["name"], {})
            return "right" if bare(t["name"]) == bare(actual["n"]) or known.get("n") == actual["n"] else "wrong-library"
        if files.protocol(t):
            return "declared"
        if "meta" in actual and (same(actual["meta"]) or through(actual["meta"])):
            return "right"
        return "wrong-class-called"
    if same(actual) or inherited(t["name"], actual["n"]) or {t["name"], actual["n"]} == {"_thread.RLock", "threading.RLock"}:
        return "right"
    if through(actual):
        return "decorated"
    if actual["k"] == "instance":
        call = actual.get("call")
        if call and (same(call) or t["name"].endswith(".__call__") and last(call["n"]) == "__call__" and owner_of(t, described) in map(bare, call.get("m", []))):
            return "right"
        if bare(t["name"]).removesuffix(".__call__") == bare(actual["n"]):
            return "right"
        return "wrong-object-called"
    if files.protocol(t) and (last(t["name"]) in ("__call__", last(actual["n"]))):
        return "declared"
    if "m" in actual and last(t["name"]) == last(actual["n"]):
        if owner_of(t, described) in map(bare, actual["m"]):
            return "override"
        if t["name"].startswith(PRIVATE):
            return "declared"
    return "wrong-" + actual["k"]


def inherited(said, real):
    """The declarations leave out a method that only repeats the one of a parent."""
    parts = said.split("."), real.split(".")
    if any(len(p) != 3 or p[0] != "builtins" for p in parts) or parts[0][2] != parts[1][2]:
        return False
    up, down = (getattr(builtins, p[1], None) for p in parts)
    return isinstance(up, type) and isinstance(down, type) and issubclass(down, up)


def owner_of(t, described):
    if not t["library"]:
        return bare(f"{t['file']}:{t['path'].rsplit('.', 1)[0]}")
    known = described.get(t["name"], {})
    return bare(known.get("owner") or t["name"].rsplit(".", 1)[0])


GOOD = ("right", "decorated", "override", "declared")


def judge(answers, trace, described, root, show):
    trace, described = json.load(open(trace)), json.load(open(described))
    files = Files(root)
    table = collections.defaultdict(collections.Counter)
    samples = collections.defaultdict(list)
    total = met = 0
    for line in open(answers):
        a = json.loads(line)
        total += 1
        actual = trace.get(f"{a['path']}:{':'.join(map(str, a['span']))}")
        if not actual:
            continue
        actual = [d for d in actual if d["k"] != "?"]
        if not actual:
            continue
        met += 1
        targets = a["targets"]
        if not targets:
            group = "unknown " + a["why"]
            if a["likely"]:
                group, targets = "likely", [a["likely"]]
            else:
                table[group]["unknown"] += 1
                samples[group, "unknown"].append((a, actual))
                continue
        elif len(targets) > 1:
            group = "one-of"
        elif a["observed"]:
            group = "observed"
        elif targets[0]["library"]:
            group = "library"
        elif targets[0]["kind"] == "class" or last(targets[0]["name"]) in ("__init__", "__new__") and any(d["k"] == "class" for d in actual):
            group = "constructor"
        else:
            group = "repo function"
        found = []
        if not a["path"].startswith("test"):
            real = [d for d in actual if not doubled(d)]
            if not real:
                table["(replaced by a test double)"]["skipped"] += 1
                continue
            actual = real
        for d in actual:
            tries = [verdict(t, d, files, described) for t in targets]
            found.append(min(tries, key=lambda v: GOOD.index(v) if v in GOOD else 9))
        found = [v for v in found if v != "patched"]
        if not found:
            table["(replaced by a test double)"]["skipped"] += 1
            continue
        bad = [v for v in found if v not in GOOD]
        if bad and len(bad) < len(found):
            v = "partly"
        elif bad:
            v = bad[0]
        else:
            v = max(found, key=GOOD.index)
        table[group][v] += 1
        samples[group, v].append((a, actual))
    print(f"{met} of {total} calls ran")
    good = bad = 0
    for group, counts in sorted(table.items()):
        n = sum(counts.values())
        ok = sum(counts[g] for g in GOOD)
        if not group.startswith(("unknown", "(")) and group not in ("likely",):
            good, bad = good + ok, bad + n - ok
        share = "" if group.startswith(("unknown", "(")) else f"{100 * ok / n:6.2f} %"
        print(f"  {group:20} {n:6} {share:9} " + ", ".join(f"{k} {v}" for k, v in counts.most_common()))
    if good + bad:
        print(f"  {'ALL ANSWERS':20} {good + bad:6} {100 * good / (good + bad):6.2f} %")
    if show:
        kind, many = show
        random.seed(1)
        pool = [(g, v, s) for (g, v), ss in samples.items() if kind in (v, g) or kind == "wrong" and v.startswith(("wrong", "partly")) and g != "likely" or kind == f"{g}/{v}" for s in ss]
        for group, v, (a, actual) in random.sample(pool, min(many, len(pool))):
            text = open(os.path.join(root, a["path"]), "rb").read().split(b"\n")[a["span"][0] - 1].decode()
            said = " | ".join(f"{t['name']}@{t['file']}:{t['line']}" if not t["library"] else t["name"] for t in targets_of(a))
            real = " | ".join(sorted({f"{d['k']} {d['n']}" + (f"@{d['f']}:{d['l']}" if d.get("f") else "") for d in actual})[:3])
            print(f"[{group} {v}] {a['path']}:{a['span'][0]}:{a['span'][1]}  {text.strip()[:110]}\n      said {said or a['why']}\n      real {real}")
    return table


def targets_of(a):
    return a["targets"] or ([a["likely"]] if a["likely"] else [])


if __name__ == "__main__":
    what, *rest = sys.argv[1:]
    if what == "record":
        cut = rest.index("--")
        record(rest[0], rest[1], rest[cut + 1 :])
    elif what == "names":
        names(rest[0])
    elif what == "describe":
        describe_all(*rest)
    elif what == "judge":
        show = None
        if "--show" in rest:
            i = rest.index("--show")
            show, rest = (rest[i + 1], int(rest[i + 2])), rest[:i]
        judge(*rest, show)
    else:
        raise SystemExit(__doc__)
