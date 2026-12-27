import pickle, re, sys, numpy as np
FAM = {'javascript': 'typescript', 'cpp': 'c'}
SAY = {'python': 'Python', 'javascript': 'JavaScript', 'typescript': 'TypeScript', 'go': 'Go', 'rust': 'Rust', 'c': 'C', 'cpp': 'C++', 'csharp': 'C#', 'ruby': 'Ruby', 'php': 'PHP'}
def load(path=None):
    path = path or ('/v/lr/data.pkl' if 'T0' in sys.argv else '/v/lr/data2.pkl'); print(path)
    D = pickle.load(open(path, 'rb')); E = D['entries']
    D['lang'] = np.array([e['lang'] for e in E])
    D['span'] = {l: (int(np.where(D['lang'] == l)[0][0]), int(np.where(D['lang'] == l)[0][-1]) + 1) for l in set(D['lang'])}
    twins = {}
    for i, t in enumerate(D['twin']): twins.setdefault(t, []).append(i)
    D['same'] = [twins[t] for t in D['twin']]
    return D
def doc(e):
    s = e['signature'] or e['name']
    # `asked` is left out: these other ways to ask were written with Claude, and no model learns from them
    return f"[{SAY[e['lang']]}] {e['full']}\n{s[:140]}\n{e['about'][:300]}"
def full_labels(D, q, calls=True):
    """every function that answers, with those said in the same words"""
    out = set()
    for f in q['links'] + (q['calls'] if calls else []):
        for i in f: out.update(D['same'][i])
    return out
def report(D, qs, score, ns=(1, 5, 10, 50), show=True):
    """score(list of questions of one language, (from, to)) -> matrix"""
    import collections
    by = collections.defaultdict(list)
    for q in qs: by[q['lang']].append(q)
    hit = {}
    for l, some in by.items():
        a, b = D['span'][FAM.get(l, l)]
        S = score(some, (a, b))
        for q, s in zip(some, S):
            y = np.zeros(b - a, bool); y[[i - a for i in full_labels(D, q, False)]] = True
            # one answer for functions said in the same words
            o = np.argsort(-s, kind='stable')[:400]; seen = set(); k = 0; at = 999
            for i in o:
                t = D['twin'][a + i]
                if t in seen: continue
                seen.add(t); k += 1
                if y[i]: at = k; break
            hit[q['id']] = at
    line = lambda some: ' '.join(f"top{n} {np.mean([hit[q['id']] <= n for q in some]):.3f}" for n in ns)
    if show:
        print(f"  all n={len(qs)} {line(qs)}")
        for l in sorted(by): print(f"  {l:10} n={len(by[l])} {line(by[l])}")
        ag = [q for q in qs if q['agreed']]
        if ag: print(f"  agreed n={len(ag)} {line(ag)}", flush=True)
    return hit
