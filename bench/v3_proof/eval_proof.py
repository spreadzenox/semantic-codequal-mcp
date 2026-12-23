"""Audit the sealed corpus or score a complete JSONL prediction stream."""
import argparse
import ast
import collections
import gzip
import hashlib
import json
import math
import random
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SETS = {
    'c': ('coverage_10k.jsonl.gz', 10000, 5, ('repo', 'idiom', 'size')),
    'n': ('negatives_100k.jsonl.gz', 100000, 6, ('category', 'template')),
    'p': ('positives.jsonl.gz', 2000, 4, ('template',)),
    'r': ('router_20k.jsonl.gz', 20000, 5, ('template', 'label')),
}
CATEGORIES = 'boundary sign float alias exception order mutation opaque'.split()
MODES = ('v2', '+lift', '+world', 'combined')


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def rows(group):
    with gzip.open(ROOT / SETS[group][0], 'rt', encoding='utf8') as stream:
        for line in stream:
            yield json.loads(line)


def check_seal():
    manifest = json.loads((ROOT / 'oracle_manifest.json').read_text())
    for name, count, _, _ in SETS.values():
        entry = manifest['files'][name]
        require(entry['count'] == count and digest(ROOT / name) == entry['sha256'], name)
    require(manifest['oracle']['sha256'] == digest(ROOT / 'oracle.py'), 'oracle digest')
    return manifest


def canonical(row):
    # Discard names of the entry points, formatting, comments and direction.
    def key(source):
        tree = ast.parse(source)
        require(len(tree.body) == 1 and isinstance(tree.body[0], ast.FunctionDef), 'bad function')
        tree.body[0].name = 'check'
        return hashlib.sha256(ast.dump(tree).encode()).digest()

    return tuple(sorted([key(row['left']), key(row['right'])]))


def verify():
    manifest = check_seal()
    functions, pairs = set(), set()
    for group, (name, count, width, strata) in SETS.items():
        entry = manifest['files'][name]
        counters = {field: collections.Counter() for field in strata}
        comparisons = different = total = 0
        for i, row in enumerate(rows(group)):
            require(row['id'] == f'{group}{i:0{width}}', 'unexpected id')
            total += 1
            for field in strata:
                counters[field][row[field]] += 1
            if group == 'c':
                require(row['component_id'] and row['source'] not in functions, 'duplicate coverage')
                functions.add(row['source'])
                continue
            key = canonical(row)
            require(key not in pairs, 'duplicate pair ' + row['id'])
            pairs.add(key)
            require(row['inputs'] and all(len(args) == 1 for args in row['inputs']), 'bad inputs')
            comparisons += len(row['inputs'])
            if group == 'n' or (group == 'r' and not row['equivalent']):
                different += len(row['inputs'])
        require(total == count, 'wrong count ' + name)
        for field in strata:
            require(counters[field] == entry[field], 'wrong breakdown ' + field)
        if group == 'n':
            require(counters['category'] == dict.fromkeys(CATEGORIES, 12500), 'unbalanced negatives')
        if group == 'r':
            require(counters['label'] == dict(Now=10000, Later=5000, SkipAdvisory=5000), 'labels')
        if group != 'c':
            oracle = manifest['oracle']
            require(oracle['templates'][group] == counters['template'], 'oracle templates')
            stats = oracle['stats'][group]
            require(stats['pairs'] == count and stats['comparisons'] == comparisons
                    and stats.get('different', 0) == different
                    and stats.get('equal', 0) == comparisons - different, 'oracle mismatch')
    return {name: count for name, count, _, _ in SETS.values()}


def bootstrap(groups):
    # Reuse each component resample across all modes, including the denominator.
    data = [groups[key] for key in sorted(groups)]
    rng = random.Random(138)
    samples = [[] for _ in MODES]
    for _ in range(2000):
        totals = list(map(sum, zip(*rng.choices(data, k=len(data)))))
        for values, numerator in zip(samples, totals[1:]):
            values.append(numerator / totals[0])
    return [[s[49], s[1949]] for s in map(sorted, samples)]


def score(stream):
    check_seal()
    components = {row['id']: row['component_id'] for row in rows('c')}
    groups = collections.defaultdict(lambda: [0] * (1 + len(MODES)))
    local = collections.Counter()
    outcomes = {'p': collections.Counter(), 'n': collections.Counter()}
    seen = set()
    for line in stream:
        row = json.loads(line)
        key = row['id']
        require(isinstance(key, str) and key and key[0] in 'cnp' and key not in seen,
                'unexpected or repeated ID')
        group = key[0]
        _, count, width, _ = SETS[group]
        require(len(key) == width + 1 and key[1:].isascii() and key[1:].isdigit()
                and int(key[1:]) < count, 'bad ID ' + key)
        seen.add(key)
        if group != 'c':
            verdict = row['verdict']
            require(verdict in ('Equal', 'Different', 'Unknown'), 'bad verdict ' + key)
            require(group != 'n' or verdict != 'Equal', 'false proof ' + key)
            outcomes[group][verdict] += 1
            continue
        totals = groups[components[key]]
        totals[0] += 1
        for i, mode in enumerate(MODES, 1):
            evidence = row[mode]
            flags = [evidence[k] for k in ('all_outputs', 'replayed', 'closed')]
            regions = evidence['local_regions']
            require(all(type(v) is bool for v in flags) and type(regions) is int and regions >= 0,
                    'bad coverage evidence ' + key)
            totals[i] += all(flags)
            local[mode] += regions
    require(len(seen) == sum(SETS[g][1] for g in 'cnp'), 'incomplete analyzer outputs')
    coverage = {}
    for i, (mode, interval) in enumerate(zip(MODES, bootstrap(groups)), 1):
        passed = sum(g[i] for g in groups.values())
        coverage[mode] = dict(evaluable=passed, rate=passed / len(components), ci95=interval,
                              local_regions=local[mode], stretch=passed >= 7500)
    return dict(coverage=coverage, denominator=len(components), components=len(groups),
                false_proofs=0, negatives=outcomes['n'], positives=outcomes['p'],
                positive_recall=outcomes['p']['Equal'] / SETS['p'][1],
                positive_abstention=outcomes['p']['Unknown'] / SETS['p'][1],
                negative_abstention=outcomes['n']['Unknown'] / SETS['n'][1],
                passed=coverage['combined']['rate'] >= .65)


def score_router(stream):
    check_seal()
    gold = {row['id']: row for row in rows('r')}
    labels = ('Now', 'Later', 'SkipAdvisory')
    matrix = {name: dict.fromkeys(labels, 0) for name in labels}
    times = []
    provable = retained = correct = 0
    for line in stream:
        row = json.loads(line)
        case = gold.pop(row['id'])
        predicted, elapsed = row['label'], row['elapsed_ms']
        require(predicted in labels and type(elapsed) in (float, int)
                and 0 <= elapsed < math.inf, 'invalid router prediction')
        times.append(elapsed)
        matrix[case['label']][predicted] += 1
        correct += case['label'] == predicted
        if case['equivalent']:
            provable += 1
            retained += predicted != 'SkipAdvisory'
    require(not gold, 'incomplete router predictions')
    p95 = sorted(times)[math.ceil(.95 * len(times)) - 1]
    return dict(confusion=matrix, agreement=correct / len(times), provable_recall=retained / provable,
                warm_p95_ms=p95, enable=correct / len(times) >= .995 and p95 < 3 and retained == provable)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group()
    action.add_argument('--router', action='store_true')
    action.add_argument('--verify-corpus', action='store_true')
    parser.add_argument('predictions', nargs='?', type=argparse.FileType('r'), default=sys.stdin)
    args = parser.parse_args()
    try:
        if args.verify_corpus:
            result = verify()
        elif args.router:
            result = score_router(args.predictions)
        else:
            result = score(args.predictions)
    except (ValueError, KeyError, TypeError, OSError, SyntaxError, EOFError) as error:
        print('FAIL', error, file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2))
    return 0 if result.get('passed', True) else 1


if __name__ == '__main__':
    sys.exit(main())
