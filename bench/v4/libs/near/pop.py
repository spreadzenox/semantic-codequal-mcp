"""Popular questions that are not of the evaluation nor close to one of it: to teach and to choose the order. -> popular.pkl"""
import pickle, re, math
from collections import defaultdict
FAM = {'javascript': 'typescript', 'cpp': 'c'}
words = lambda t: frozenset(re.findall(r'\w+', t.lower())) - {'a', 'the', 'to', 'how', 'in', 'of', 'do', 'i', 'is', 'an', 'and', 'can', 'for', 'what', 'way', 'with', 'from', 'there'}
D = pickle.load(open('/v/lr/data2.pkl', 'rb')); never = [l.rstrip('\n').split('\t') for l in open('/v/lr/never.tsv')]; real = {int(i) for i, l, t in never}
index = defaultdict(list)
for i, l, t in never:
    w = words(t)
    for x in w: index[FAM.get(l, l), x].append(w)
out = []; close = 0
for q in D['questions']:
    if not q['test'] or q['id'] in real or not q['links']: continue
    w = words(q['title']); f = FAM.get(q['lang'], q['lang'])
    if max((len(w & o) / len(w | o) for x in w for o in index.get((f, x), ())), default=0) >= .6: close += 1; continue
    out.append(q['id'])
pickle.dump(set(out), open('/v/lr/popular.pkl', 'wb')); print(len(out), 'popular,', close, 'too close to the evaluation')
