"""Query shots (arXiv 2612.04768): the questions people asked for a function, grouped into a few vectors beside the one of its documentation.
Measured with the vectors of a teacher or of a student. shots.py <teacher name> <fold>"""
import sys, numpy as np, torch, torch.nn.functional as F, random
from data import *
name, k = sys.argv[1], int(sys.argv[2]); D = load(); T = f'/v/lr/t/{name}'
docs = F.normalize(torch.tensor(np.load(T + '-docs.npy')[:, :256]).float(), dim=1).cuda(); LV = F.normalize(torch.tensor(np.load(T + '-linked.npy')[:, :256]).float(), dim=1).cuda()
linked = [q for q in D['questions'] if q['links'] or q['test']]; where = {q['id']: i for i, q in enumerate(linked)}
def protos(train, most=4, near=.62, anchor=.5):
    by = {}
    for q in train:
        for f in q['links']:
            if len(f) <= 3:
                for i in f: by.setdefault(i, []).append(where[q['id']])
    own, vec, sup = [], [], []
    for i, w in by.items():
        v = LV[w[:400]]; left = torch.ones(len(v), dtype=torch.bool, device='cuda')
        for _ in range(most):
            if left.sum() == 0: break
            S = (v @ v.T > near) & left[None]; c = S.sum(1) * left; j = int(c.argmax()); m = S[j]; own.append(i); vec.append(F.normalize(anchor * docs[i] + (1 - anchor) * F.normalize(v[m].mean(0), dim=0), dim=0)); sup.append(int(m.sum())); left &= ~m
    return torch.tensor(own).cuda(), torch.stack(vec), torch.tensor(sup).cuda()
def scorer(P, tau=.05):
    def f(qs, s):
        v = LV[[where[q['id']] for q in qs]]; S = v @ docs[s[0]:s[1]].T
        if P is None: return S.cpu().numpy()
        own, vec, sup = P; m = (own >= s[0]) & (own < s[1]); C = v @ vec[m].T; out = S.clone(); o = (own[m] - s[0])[None].expand(len(qs), -1); return out.scatter_reduce(1, o, C, 'amax').cpu().numpy()
    return f
base = [q for q in D['questions'] if not q['test'] and q['links']]
if k < 3:
    train = [q for q in base if q['id'] % 10 and not q['mask'] >> k & 1]; dev = [q for q in base if q['libs'] == 1 << k and q['score'] >= 3]
    print('libraries never seen'); report(D, dev, scorer(None))
    P = protos(train); print(len(P[0]), 'groups'); print('with groups of questions about the others'); report(D, dev, scorer(P))
    dev = [q for q in base if q['id'] % 10 == 0 and not q['mask'] >> k & 1 and q['score'] >= 1]; print('questions never seen, libraries seen'); report(D, dev, scorer(None)); report(D, dev, scorer(P))
    for a in ((4, .7, .3), (8, .7, .5), (1, 0, .5)): print(a); report(D, dev, scorer(protos(train, *a)), show=True)
