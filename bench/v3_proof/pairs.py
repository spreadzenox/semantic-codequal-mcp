"""Generate pairs under the contracts in README.md. K is always a live operand."""


def function(body):
    return 'def check(x):\n    ' + body.replace('\n', '\n    ') + '\n'


def adversarial(k):
    # category, template, witness argument, left body, right body
    yield 'boundary', 'empty', [], 'return sum(x, K)', 'return sum(x) + (K if x else 0)'
    yield 'boundary', 'zero', 0, 'return K if x >= 0 else x', 'return K if x > 0 else x'
    yield 'boundary', 'inclusive', k, 'return x < K', 'return x <= K'
    yield 'boundary', 'range', k, 'return len(range(K, x))', 'return len(range(K, x + 1))'
    yield 'boundary', 'slice', [k], 'return x[:len(x) % K]', 'return x[:len(x) % K - 1]'

    yield 'sign', 'floor', -7, 'return x // 2 + K', 'return int(x / 2) + K'
    yield 'sign', 'modulo', -1, 'return x % K', 'return -(abs(x) % K)'
    yield 'sign', 'absolute', -k, 'return abs(x) * K', 'return x * K'
    yield 'sign', 'negate', 1, 'return -x // K', 'return -(x // K)'
    yield 'sign', 'zero_sign', -0.0, 'return x * K', 'return (x + 0.0) * K'

    yield 'float', 'nan', 'NaN', 'return x <= K', 'return not (x > K)'
    yield 'float', 'signed', 0.0, 'return x / K', 'return -x / K'
    yield 'float', 'associate', 1e30, 'return (x - x) + K', 'return x + (-x + K)'
    yield 'float', 'round', 1e30, 'return (x + K) - x', 'return K + (x - x)'
    yield 'float', 'maximum', 'NaN', 'return max(x, K)', 'return max(K, x)'

    yield 'alias', 'augment', [], 'x += [K]\nreturn len(x)', 'x = x + [K]\nreturn len(x)'
    yield 'alias', 'shared', [], 'y = x\ny.append(K)\nreturn x', 'y = x.copy()\ny.append(K)\nreturn x'
    yield 'alias', 'rows', 2, 'a = [[]] * x\na[0].append(K)\nreturn a', 'a = [[] for _ in range(x)]\na[0].append(K)\nreturn a'
    yield 'alias', 'nested', [[]], 'y = x[:]\ny[0].append(K)', 'y = [r[:] for r in x]\ny[0].append(K)'
    yield 'alias', 'mapping', {}, 'x.setdefault(K, []).append(1)', 'x.get(K, []).append(1)'

    yield 'exception', 'divide', 0, 'return K // x', 'return K // (x or 1)'
    yield 'exception', 'index', [], 'return x[K]', 'return x[K:K + 1]'
    yield 'exception', 'key', {}, 'return x[K]', 'return x.get(K)'
    yield 'exception', 'short', 0, 'return x and K / x', 'return K / x and x'
    yield 'exception', 'precedence', [], 'return x[K] + K // len(x)', 'return K // len(x) + x[K]'

    yield 'order', 'predicate', [1], 'return [f(v + K) for v in x if p(v + K)]', 'return [v for v in map(f, [t + K for t in x]) if p(v)]'
    yield 'order', 'leak', [1], 'v = K\nfor v in x:\n    pass\nreturn v', 'v = K\n[v for v in x]\nreturn v'
    yield 'order', 'arguments', 1, 'return f(x) + g(K)', 'return g(K) + f(x)'
    yield 'order', 'early', [1, 2], 'return any(p(v + K) for v in x)', 'return any([p(v + K) for v in x])'
    yield 'order', 'stages', [1, 2], 'return [g(f(v + K)) for v in x]', 'return list(map(g, [f(v + K) for v in x]))'

    yield 'mutation', 'remove', [1, 2], 'for v in x:\n    if v <= K:\n        x.remove(v)', 'for v in x[:]:\n    if v <= K:\n        x.remove(v)'
    yield 'mutation', 'append', [1], 'for v in x:\n    if v == 1:\n        x.append(K)\nreturn v', 'for v in x[:]:\n    if v == 1:\n        x.append(K)\nreturn v'
    yield 'mutation', 'closure', [1, 2], 'a = [lambda: v + K for v in x]\nreturn a[0]()', 'a = [lambda v=v: v + K for v in x]\nreturn a[0]()'
    yield 'mutation', 'partial', [1, 2], 'for i, v in enumerate(x):\n    x[i] = sum(x) + K', 'x[:] = [sum(x) + K for v in x]'
    yield 'mutation', 'pop', [1, 2], 'for v in x:\n    if v <= K:\n        x.pop()', 'for v in x[:]:\n    if v <= K:\n        x.pop()'

    yield 'opaque', 'print', 1, 'print(x + K)', 'print(x - K)'
    yield 'opaque', 'stream', 'a', 'stream.write(x + str(K))', 'stream.write(str(K) + x)'
    yield 'opaque', 'callback', 0, 'f(x + K)', 'g(x + K)'
    yield 'opaque', 'merge', 1, 'return f(x + K) + f(x + K)', 'return 2 * f(x + K)'
    yield 'opaque', 'reorder', 1, 'f(K)\nf(x)', 'f(x)\nf(K)'


def negatives():
    i = 0
    for k in range(2, 2502):
        for category, template, arg, left, right in adversarial(k):
            # Replace only the K placeholder, preserving Python identifiers.
            yield dict(id=f'n{i:06}', category=category, template=template, inputs=[[arg]],
                       left=function(left.replace('K', str(k))), right=function(right.replace('K', str(k))))
            i += 1


def identities(k):
    transform = f'v * {k}'
    pred = f'v > {k}'
    mapping = f'y = []\nfor v in x:\n    y.append({transform})\nreturn y'
    filtering = f'y = []\nfor v in x:\n    if {pred}:\n        y.append(v)\nreturn y'
    yield 'map', mapping, f'return [{transform} for v in x]'
    yield 'map_builtin', mapping, f'return list(map(lambda v: {transform}, x))'
    yield 'filter', filtering, f'return [v for v in x if {pred}]'
    yield 'filter_builtin', filtering, f'return list(filter(lambda v: {pred}, x))'
    yield 'sum', f'y = 0\nfor v in x:\n    y += {transform}\nreturn y', f'return sum({transform} for v in x)'
    yield 'any', f'for v in x:\n    if {pred}:\n        return True\nreturn False', f'return any({pred} for v in x)'
    yield 'all', f'for v in x:\n    if not ({pred}):\n        return False\nreturn True', f'return all({pred} for v in x)'
    yield 'distribute', f'return (x + 1) * {k}', f'return x * {k} + {k}'
    yield 'rename', f'delta = x - {k}\nreturn delta * delta', f't = x - {k}\nreturn t * t'
    yield 'invert', f'if x < {k}:\n    return x\nreturn {k}', f'if x >= {k}:\n    return {k}\nreturn x'


def positives():
    for k in range(2, 202):
        for j, (name, left, right) in enumerate(identities(k)):
            args = [[], [-1], [0, k, k + 1], [k + 2, k + 1]] if j < 7 else [-7, 0, k, k + 1]
            yield dict(id=f'p{(k-2)*10+j:04}', template=name, inputs=[[x] for x in args],
                       left=function(left), right=function(right))


def routing():
    for i in range(5000):
        k = i + 3000
        # Mix straight-line expressions, sequence operations and opaque calls.
        # Constants occupy a separate range from the proof evaluation set.
        a = i % 17 + 2
        t = i % 5
        now_equal = [
            ('linear', f'return x + {k}', f'return {k} + x'),
            ('offset', f'return x - {k}', f'return x + (-{k})'),
            ('le', f'return x <= {k}', f'return not (x > {k})'),
            ('affine', f'return {a} * x - {k}', f'y = x * {a}\nreturn y - {k}'),
            ('cancel', f'return (x + {k}) - {a}', f'return (x - {a}) + {k}'),
        ][t]
        now_different = [
            ('cut', f'return x >= {k}', f'return x > {k}'),
            ('strict', f'return x <= {k}', f'return x < {k}'),
            ('shift', f'return x + {k}', f'return x + {k + a}'),
            ('scale', f'return {a} * x - {k}', f'return {a+1} * x - {k}'),
            ('reverse', f'return x - {k}', f'return x + {k}'),
        ][t]
        later = [
            ('total', True, f'return sum(v + {k} for v in x)',
             f's = 0\nfor v in x:\n    s += v + {k}\nreturn s'),
            ('select', True, f'return [v for v in x if v != {k}]',
             f'return list(filter(lambda v: v != {k}, x))'),
            ('exists', False, f'return any(v > {k} for v in x)', f'return any(v >= {k} for v in x)'),
            ('project', True, f'return [v - {k} for v in x]',
             f'y = []\nfor v in x:\n    y.append(v - {k})\nreturn y'),
            ('reduce', False, f'return sum(v * {k} for v in x)', f'return sum(v + {k} for v in x)'),
        ][t]
        skip = [
            ('external', f'g(x + {k})\ng(x + {k})', f'g(x + {k})'),
            ('write', f'print(x + {k})', f'print(x - {k})'),
            ('hooks', f'f(x)\ng({k})', f'g({k})\nf(x)'),
            ('log', f'stream.write(str(x + {k}))', f'stream.write(str(x))'),
            ('invoke', f'return g(x - {k})', f'return f(x - {k})'),
        ][t]
        name, equal, left, right = later
        rows = [
            ('Now', True, [0, k, -1], *now_equal),
            ('Now', False, [k], *now_different),
            ('Later', equal, [[], [-1, k], [1]] if equal else [[-1, k]], name, left, right),
            ('SkipAdvisory', False, [0], *skip),
        ]
        for j, (label, equal, args, template, left, right) in enumerate(rows):
            yield dict(id=f'r{i*4+j:05}', label=label, template=template, equivalent=equal,
                       inputs=[[x] for x in args], left=function(left), right=function(right))
