import numpy as np, torch
dev = "cuda" if torch.cuda.is_available() else "cpu"
class Bags:
    """texts as distinct pieces with the root of their count, on the GPU"""
    def __init__(s, ids, off):
        n = len(off) - 1; out_i, out_c, out_n = [], [], []
        for x in range(0, n, 40000):
            y = min(n, x + 40000); seg = torch.tensor(ids[off[x]:off[y]].astype('i8'), device=dev); doc = torch.repeat_interleave(torch.arange(y - x, device=dev), torch.tensor(np.diff(off[x:y + 1]), device=dev))
            u, c = torch.unique(doc * 100000 + seg, return_counts=True)
            out_i.append((u % 100000).int()); out_c.append(c.float().sqrt()); out_n.append(torch.bincount(u // 100000, minlength=y - x))
        s.i = torch.cat(out_i); s.c = torch.cat(out_c); s.o = torch.cat([torch.zeros(1, dtype=torch.long, device=dev), torch.cat(out_n).cumsum(0)]); s.n = n
    def range(s, x, y): return s.i[s.o[x]:s.o[y]], s.c[s.o[x]:s.o[y]], s.o[x:y + 1] - s.o[x]
    def pick(s, k):
        l = s.o[k + 1] - s.o[k]; o = torch.cat([torch.zeros(1, dtype=torch.long, device=dev), l.cumsum(0)]); at = torch.arange(o[-1], device=dev) - torch.repeat_interleave(o[:-1] - s.o[k], l)
        return s.i[at], s.c[at], o
def flat(tk, fields):
    fs = fields.split('+')
    if len(fs) == 1: return (tk[fs[0]], tk[fs[0] + '_o'])
    offs = [tk[f + '_o'] for f in fs]; ids = [tk[f] for f in fs]; n = len(offs[0]) - 1; L = sum(np.diff(o) for o in offs); o = np.concatenate([[0], np.cumsum(L)]); out = np.empty(o[-1], 'i4'); at = o[:-1].copy()
    for i, f in zip(ids, offs):
        l = np.diff(f); pos = np.repeat(at - f[:-1], l) + np.arange(f[0], f[-1]); out[pos] = i[f[0]:f[-1]]; at += l
    return (out, o)
def joined(tk, fields): return Bags(*flat(tk, fields))
