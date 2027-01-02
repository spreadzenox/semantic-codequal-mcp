# What Python itself says of these files, and the names that nothing sets. Reads them, runs nothing.
import ast, builtins, os, symtable, sys

ALWAYS = set(dir(builtins)) | {"__file__", "__path__", "__builtins__", "__annotations__", "__class__", "WindowsError"}


def tables(table):
    yield table
    for child in table.get_children():
        yield from tables(child)


def missing(text, path):
    top = symtable.symtable(text, path, "exec")
    every = list(tables(top))
    known = ALWAYS | set(dir(sys.modules["__main__"]))
    known |= {s.get_name() for s in top.get_symbols() if s.is_assigned() or s.is_imported() or s.is_namespace()}
    known |= {s.get_name() for t in every for s in t.get_symbols() if s.is_declared_global() and s.is_assigned()}
    return {s.get_name() for t in every for s in t.get_symbols() if s.is_referenced() and (s.is_global() or t is top) and s.get_name() not in known}


def own(node):
    for child in ast.iter_child_nodes(node):
        if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef, ast.Lambda, ast.ListComp, ast.SetComp, ast.DictComp, ast.GeneratorExp)):
            continue
        yield child
        yield from own(child)


def early(function):
    inside = list(own(function))
    names = [n for n in inside if isinstance(n, ast.Name)]
    a = function.args
    given = {x.arg for x in a.posonlyargs + a.args + a.kwonlyargs + [a.vararg, a.kwarg] if x}
    given |= {name for n in inside if isinstance(n, (ast.Global, ast.Nonlocal)) for name in n.names}
    loops = [n for n in inside if isinstance(n, (ast.For, ast.AsyncFor, ast.While))]
    # Read there at the first turn already, not only when something else was set.
    waits = [n for n in inside if isinstance(n, (ast.If, ast.IfExp, ast.Try, ast.While, ast.BoolOp))]
    # `x = f(x)` reads first, whatever the order of its words.
    ends = {id(t): (n.end_lineno, n.end_col_offset) for n in inside if isinstance(n, ast.Assign) for whole in n.targets for t in ast.walk(whole)}
    for name in {n.id for n in names if isinstance(n.ctx, ast.Store)} - given:
        sets = [ends.get(id(n), (n.lineno, n.col_offset)) for n in names if n.id == name and isinstance(n.ctx, ast.Store)]
        reads = [(n.lineno, n.col_offset) for n in names if n.id == name and isinstance(n.ctx, ast.Load)]
        if not reads or min(reads) > min(sets):
            continue
        line = min(reads)[0]
        around = [l for l in loops if l.lineno < line <= l.end_lineno and any(l.lineno <= s[0] <= l.end_lineno for s in sets)]
        if not any(l.lineno <= w.lineno <= line <= w.end_lineno for l in around for w in waits):
            yield name


def given(path):
    """What another file can import from this one; None when nobody knows."""
    try:
        with open(path, "rb") as file:
            top = symtable.symtable(file.read(), path, "exec")
    except (OSError, SyntaxError, ValueError):
        return None
    names = {s.get_name() for s in top.get_symbols()}
    with open(path, "rb") as file:
        star = any(isinstance(n, ast.ImportFrom) and n.names[0].name == "*" for n in ast.walk(ast.parse(file.read())))
    return None if star or "__getattr__" in names else names


def absent(tree, path):
    """`from .b import load`, where the project has b.py and b.py has no `load`."""
    here = os.path.dirname(os.path.abspath(path))
    for node in ast.walk(tree):
        if not isinstance(node, ast.ImportFrom) or not node.module or node.names[0].name == "*":
            continue
        parts = node.module.split(".")
        starts = [here]
        if node.level:
            for _ in range(node.level - 1):
                starts = [os.path.dirname(starts[0])]
        else:
            starts += [os.getcwd(), os.path.join(os.getcwd(), "src")]
        for start in starts:
            whole = os.path.join(start, *parts)
            file = next((f for f in (whole + ".py", os.path.join(whole, "__init__.py")) if os.path.isfile(f)), None)
            if file:
                names = given(file)
                for alias in node.names if names is not None else []:
                    beside = file.endswith("__init__.py") and any(f.split(".")[0] == alias.name for f in os.listdir(whole))
                    if alias.name not in names and not beside:
                        yield f"cannot import name '{alias.name}' from '{node.module}'"
                break


for path in sys.argv[1:]:
    with open(path, "rb") as file:
        text = file.read()
    try:
        tree = compile(text, path, "exec", ast.PyCF_ONLY_AST, True)
        compile(text, path, "exec", 0, True)
    except (SyntaxError, ValueError) as error:
        print("error:", getattr(error, "msg", error))
        continue
    if any(isinstance(n, ast.ImportFrom) and n.names[0].name == "*" for n in ast.walk(tree)):
        said = set()
    else:
        said = {f"name '{name}' is not defined" for name in missing(text, path)}
    for function in ast.walk(tree):
        if isinstance(function, (ast.FunctionDef, ast.AsyncFunctionDef)):
            said |= {f"'{name}' is read before it is set in {function.name}" for name in early(function)}
    said |= set(absent(tree, path))
    for line in sorted(said):
        print("error:", line)
