"""Static extraction only. Never import or execute a sampled module."""
import ast
import hashlib
import itertools
import sqlite3
from collections import defaultdict
from pathlib import Path

STDLIB = Path('/usr/lib/python3.13')
REPOS = ('python/cpython', 'v3-proof/local-examples')


def sha(data):
    return hashlib.sha256(data).hexdigest()


def exclusions(registry):
    if Path(str(registry) + '-wal').exists():
        raise ValueError('use a checkpointed registry snapshot')
    db = sqlite3.connect(registry.resolve().as_uri() + '?mode=ro&immutable=1', uri=True)
    tokens = {x for x, in db.execute('SELECT token FROM component_tokens')}
    components = {x for x, in db.execute('SELECT component FROM components')}
    db.close()
    if not tokens or any('repo:' + name in tokens for name in REPOS):
        raise ValueError('empty registry or repository overlap')
    excluded = components | {x.partition(':')[2] for x in tokens}
    return excluded, dict(registry_sha256=sha(registry.read_bytes()), components=len(components),
                          tokens=len(tokens), repositories=list(REPOS))


def classify(node):
    nodes = tuple(ast.walk(node))
    for label, kinds in [
        ('stateful', (ast.Yield, ast.YieldFrom, ast.Await, ast.With, ast.Try, ast.Delete)),
        ('comprehension', (ast.ListComp, ast.DictComp, ast.SetComp, ast.GeneratorExp)),
        ('loop', (ast.For, ast.While, ast.AsyncFor)),
        ('branch', (ast.If, ast.Match, ast.IfExp)),
        ('opaque', (ast.Call,)),
        ('arithmetic', (ast.BinOp, ast.UnaryOp)),
    ]:
        if any(isinstance(n, kinds) for n in nodes):
            return label
    return 'helper'


def standard(excluded):
    bins = defaultdict(list)
    seen = set()
    for path in sorted(STDLIB.rglob('*.py')):
        relative = path.relative_to(STDLIB)
        if relative.parts[0] in {'test', 'encodings', 'ensurepip', 'sitecustomize.py',
                                  'tomllib', 'idlelib', 'venv', '_pydecimal.py', 'lib2to3'}:
            continue
        data = path.read_bytes()
        digest = sha(data)
        if digest in excluded:
            continue
        module = ast.parse(data)
        scopes = [module] + [n for n in module.body if isinstance(n, ast.ClassDef)]
        for scope in scopes:
            for node in scope.body:
                if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    continue
                source = ast.unparse(node) + '\n'
                if sha(source.encode()) in excluded:
                    continue
                # Ignore public name, decorators and documentation for duplicate detection.
                node.name = 'f'
                node.decorator_list = []
                if ast.get_docstring(node) is not None:
                    node.body.pop(0)
                key = sha(ast.dump(node).encode())
                if key in seen or key in excluded:
                    continue
                seen.add(key)
                n = node.end_lineno - node.lineno + 1
                size = 'short' if n <= 5 else 'medium' if n <= 20 else 'long'
                idiom = classify(node)
                bins[size, str(relative), idiom].append(
                    dict(repo=REPOS[0], module=str(relative), component_id=digest, line=node.lineno,
                         size=size, idiom=idiom, source=source))
    for size, quota in [('short', 3000), ('medium', 3500), ('long', 1500)]:
        groups = [sorted(rows, key=lambda x: sha(x['source'].encode()))
                  for k, rows in sorted(bins.items()) if k[0] == size]
        ordered = (r for group in itertools.zip_longest(*groups) for r in group if r)
        for _ in range(quota):
            yield next(ordered)


def local(excluded):
    for op, expr in enumerate(['x + K', 'x * K', 'x // K', 'x % K', 'abs(x - K)',
                               'max(x, K)', 'min(x, K)', '(x + K) // 2', 'x & K', 'x ** 2 - K']):
        for k in range(2, 22):
            value = expr.replace('K', str(k))
            pred = f'{value} > limit'
            for idiom, body in {
                'MAP': f'out = []\nfor x in values:\n    out.append({value})\nreturn out',
                'FILTER': f'out = []\nfor x in values:\n    if {pred}:\n        out.append(x)\nreturn out',
                'FOLD_ADD': f'total = 0\nfor x in values:\n    total += {value}\nreturn total',
                'ANY': f'for x in values:\n    if {pred}:\n        return True\nreturn False',
                'ALL': f'for x in values:\n    if not ({pred}):\n        return False\nreturn True',
                'comprehension': f'return [{value} for x in values if x > limit]',
                'branch': f'if x < 0:\n    return limit\nreturn {value}',
                'helper': f'return {value}',
                'stateful': f'for i, x in enumerate(values):\n    values[i] = {value}\nreturn values',
                'opaque': f'for x in values:\n    if x > limit:\n        emit({value})',
            }.items():
                args = {'branch': 'x, limit', 'helper': 'x', 'opaque': 'values, limit, emit',
                        'stateful': 'values', 'MAP': 'values', 'FOLD_ADD': 'values'}
                signature = args.get(idiom, 'values, limit')
                source = f'def {idiom.lower()}_samples({signature}):\n    ' + body.replace('\n', '\n    ') + '\n'
                module = f'{idiom}_{op}.py'
                component = sha((REPOS[1] + '/' + module).encode())
                if component in excluded or sha(source.encode()) in excluded:
                    raise ValueError('example overlaps registry')
                yield dict(repo=REPOS[1], module=module, component_id=component, source=source,
                           size='short' if source.count('\n') <= 5 else 'medium', idiom=idiom)


def coverage(excluded):
    rows = list(itertools.chain(standard(excluded), local(excluded)))
    for i, row in enumerate(rows):
        yield dict(id=f'c{i:05}', **row)
