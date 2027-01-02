"""recall.py <sci> <audits> <repositories> [--need 1|2]: what independent readers found, and what sci shows of it.

An audit is `<audits>/<owner__name>/audit-<reader>.jsonl`, one finding a line (see audit.md). A duplicate is
found when one answer of sci covers two of its places; a slow or unused place when an answer covers one.
"""
import argparse, collections, json, subprocess
from pathlib import Path

ov = lambda a, b: a['path'] == b['path'] and a['lines'][0] <= b['lines'][-1] and b['lines'][0] <= a['lines'][-1]
hits = lambda xs, ys: sum(any(ov(p, q) for q in ys) for p in xs)

def ask(sci, repo, *a):
    r = subprocess.run([sci, '--repo', str(repo), '--json', *a], capture_output=True, text=True, timeout=900)
    try: return json.loads(r.stdout)
    except ValueError: return {}

def groups(rows, need):
    """Findings of different readers about the same places, together."""
    up = list(range(len(rows)))
    def top(i):
        while up[i] != i: i = up[i]
        return i
    for i, (r, x) in enumerate(rows):
        for j in range(i):
            if rows[j][0] != r and hits(x, rows[j][1]) >= need: up[top(i)] = top(j)
    out = collections.defaultdict(list)
    for i, row in enumerate(rows): out[top(i)].append(row)
    return list(out.values())

def clean(places):
    return [dict(path=p['path'].removeprefix('./'), lines=[p['lines'][0], p['lines'][-1]]) for p in places if p.get('lines') and all(isinstance(n, int) for n in p['lines'])]

def main():
    p = argparse.ArgumentParser(); p.add_argument('sci'); p.add_argument('audits', type=Path); p.add_argument('repos', type=Path); p.add_argument('--need', type=int, default=1); p.add_argument('--only', default='')
    a = p.parse_args(); total = collections.Counter()
    for d in sorted(x for x in a.audits.iterdir() if (a.repos / x.name).is_dir() and a.only in x.name):
        rows = collections.defaultdict(list)
        for f in sorted(d.glob('audit-*.jsonl')):
            for l in f.open():
                if l.strip():
                    x = json.loads(l); q = clean(x['places'])
                    if q: rows[x['list']].append((f.stem, q))
        if not rows: continue
        repo = a.repos / d.name
        shown = [f['places'] for f in ask(a.sci, repo, 'duplicates', '--limit', '200').get('families', [])]
        every = [f['places'] for f in ask(a.sci, repo, 'duplicates', '--all', '--limit', '200').get('families', [])]
        slow = [[dict(path=f['path'], lines=f.get('lines') or [f.get('line', 0)])] for f in ask(a.sci, repo, 'slow').get('found', [])]
        line = [d.name[:34]]
        for kind, need, told in (('DUP', 2, shown), ('DUP all', 2, every), ('SLOW', 1, slow)):
            G = [g for g in groups(rows[kind.split()[0]], need) if len({r for r, _ in g}) >= a.need]
            n = sum(any(hits(x, t) >= min(need, len(x)) for _, x in g for t in told) for g in G)
            total[kind, 'found'] += n; total[kind, 'of'] += len(G); line.append(f'{kind} {n}/{len(G)}')
        total['told'] += len(shown); line.append(f'told {len(shown)}, slow {len(slow)}'); print(' | '.join(line), flush=True)
    for k in ('DUP', 'DUP all', 'SLOW'): print(k, total[k, 'found'], 'of', total[k, 'of'], f"= {total[k, 'found'] / max(1, total[k, 'of']):.0%}")

if __name__ == '__main__': main()
