"""Standalone container program. Reads only generated pair JSON, never coverage."""
import collections
import contextlib
import copy
import hashlib
import io
import json
import platform
import struct
import sys


def observe(source, args):
    trace = []
    output = io.StringIO()

    def callback(name):
        def call(value):
            trace.append((name, value))
            return value > 0 if name == 'p' else value
        return call

    scope = {name: callback(name) for name in ('f', 'g', 'p')}
    scope['stream'] = output
    exec(compile(source, '<candidate>', 'exec'), scope)
    args = copy.deepcopy(args)
    if args == ['NaN']:
        args = [float('nan')]
    with contextlib.redirect_stdout(output):
        try:
            value = scope['check'](*args)
        except (ZeroDivisionError, KeyError, IndexError) as error:
            result = ('exception', type(error).__name__, error.args)
        else:
            if isinstance(value, float):
                value = struct.pack('>d', value).hex()
            result = ('return', type(value).__name__, value)
    return result, repr(args), output.getvalue(), trace


def main():
    stats = collections.defaultdict(collections.Counter)
    templates = collections.defaultdict(collections.Counter)
    transcript = hashlib.sha256()
    for line in sys.stdin.buffer:
        row = json.loads(line)
        group = row['id'][0]
        expected_equal = row['equivalent'] if group == 'r' else group == 'p'
        for args in row['inputs']:
            left, right = (observe(row[key], args) for key in ('left', 'right'))
            if (left == right) != expected_equal:
                raise ValueError((row['id'], row['template'], args, left, right))
            transcript.update(repr((row['id'], left, right)).encode())
            stats[group]['comparisons'] += 1
            stats[group]['equal' if expected_equal else 'different'] += 1
        stats[group]['pairs'] += 1
        templates[group][row['template']] += 1
    print(json.dumps(dict(stats=stats, templates=templates, transcript=transcript.hexdigest(),
                          python=platform.python_version(), machine=platform.machine())))


if __name__ == '__main__':
    main()
