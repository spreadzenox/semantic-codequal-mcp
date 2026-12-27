"""Table + small encoder of the question + reader of the best candidates. All of it small enough for one CPU core."""
import math, torch, torch.nn as nn, torch.nn.functional as F
def fake(x, bits):
    if not bits: return x
    if bits == 1: y = x.detach(); return x + (torch.where(y >= 0, 1., -1.) * y.abs().mean(1, keepdim=True) - x).detach()
    m = (1 << (bits - 1)) - 1; k = x.detach().abs().amax(1, keepdim=True).clamp(min=1e-9) / m
    return x + ((x / k).round() * k - x).detach()
class Layer(nn.Module):
    def __init__(s, h, heads, ff, drop):
        super().__init__(); s.h = heads; s.n1 = nn.LayerNorm(h); s.n2 = nn.LayerNorm(h); s.qkv = nn.Linear(h, 3 * h); s.o = nn.Linear(h, h); s.a = nn.Linear(h, ff); s.b = nn.Linear(ff, h); s.p = drop
    def forward(s, x, mask):
        B, L, H = x.shape; q, k, v = s.qkv(s.n1(x)).view(B, L, 3, s.h, H // s.h).permute(2, 0, 3, 1, 4)
        y = F.scaled_dot_product_attention(q, k, v, attn_mask=mask[:, None, None]).transpose(1, 2).reshape(B, L, H)
        x = x + F.dropout(s.o(y), s.p, s.training); return x + F.dropout(s.b(F.gelu(s.a(s.n2(x)))), s.p, s.training)
class Net(nn.Module):
    def __init__(s, E, h=256, layers=3, heads=4, ff=512, bits=4, qlen=160, rd=96, reader=0, conv=1, w=1., tau=.05, drop=.1, idf=None, adapter=0, twotables=0, fields=0):
        super().__init__(); s.tokdrop = 0.; s.e = nn.Parameter(E); d = E.shape[1]; s.bits, s.qlen = bits, qlen
        s.w = nn.Parameter(torch.tensor([w, w])); s.lt = nn.Parameter(torch.tensor(tau).log()); s.layers = layers
        if layers:
            s.inp = nn.Linear(d, h); s.pos = nn.Parameter(torch.randn(qlen, h) * .01); s.kind = nn.Parameter(torch.zeros(2, h)); s.enc = nn.ModuleList(Layer(h, heads, ff, drop) for _ in range(layers)); s.ln = nn.LayerNorm(h)
            s.gate = nn.Linear(h, 1); s.out = nn.Linear(h, d); s.bias = nn.Linear(h, d)
            for l in (s.gate, s.out, s.bias): nn.init.zeros_(l.weight); nn.init.zeros_(l.bias)
        s.reader = reader
        s.ad = nn.Parameter(torch.zeros(2, d, d)) if adapter else None; s.e2 = nn.Parameter(E.clone()) if twotables else None; s.alpha = nn.Parameter(torch.tensor([1., 1., 1., .01, .01])) if fields else None
        if reader:
            hq = rd; s.rd = rd
            s.qp = nn.Linear(hq, rd); s.dp = nn.Linear(d, rd); s.dn0 = nn.LayerNorm(rd)
            s.dw = nn.ModuleList(nn.Conv1d(rd, rd, 7, padding=3, groups=rd) for _ in range(conv)); s.p1 = nn.ModuleList(nn.Linear(rd, 2 * rd) for _ in range(conv)); s.p2 = nn.ModuleList(nn.Linear(rd, rd) for _ in range(conv)); s.dn = nn.ModuleList(nn.LayerNorm(rd) for _ in range(conv))
            s.imp = nn.Linear(hq, 1); s.dimp = nn.Linear(rd, 1); s.qg = nn.Linear(hq, rd); s.dg = nn.Linear(rd, rd); s.att = nn.Linear(rd, 1); s.qatt = nn.Linear(hq, 1)
            s.ker = nn.Linear(3, 24); s.fin = nn.Sequential(nn.Linear(24 + 4, 48), nn.GELU(), nn.Linear(48, 1)); nn.init.zeros_(s.fin[2].weight); nn.init.zeros_(s.fin[2].bias)
            if not layers: s.kindq = nn.Parameter(torch.zeros(2, d))
    def table(s): return fake(s.e, s.bits)
    def pool(s, T, bag, raw=False):
        w = bag[1] * (torch.rand_like(bag[1]) >= s.tokdrop) if s.training and s.tokdrop else bag[1]
        v = F.embedding_bag(bag[0], T, bag[2][:-1], per_sample_weights=w, mode='sum')
        return v if raw else F.normalize(fake(v, 4 if s.bits else 0), dim=1, eps=1e-6)
    def fields(s, T, bags):
        v = sum(a * s.pool(T, b, raw=True) for a, b in zip(s.alpha, bags) if b is not None); return F.normalize(fake(v, 4 if s.bits else 0), dim=1, eps=1e-6)
    def question(s, T, bag, seq, kind):
        """vector of the question; its pieces read in context"""
        if s.e2 is not None and kind == 0: T = fake(s.e2, s.bits)
        base = s.pool(T, bag, raw=True)
        if s.ad is not None: base = base + base @ s.ad[kind]
        if not s.layers:
            if not s.reader: return F.normalize(fake(base, 4 if s.bits else 0), dim=1, eps=1e-6), None, None
            ids, mask = seq; ids, mask = ids[:, :s.qlen], mask[:, :s.qlen]; return F.normalize(fake(base, 4 if s.bits else 0), dim=1, eps=1e-6), (T[ids] / T.detach().norm(dim=1).mean() + s.kindq[kind]) * mask[..., None], mask
        ids, mask = seq; ids, mask = ids[:, :s.qlen], mask[:, :s.qlen]
        t = T[ids]; x = s.inp(t / T.detach().norm(dim=1).mean()) + s.pos[:ids.shape[1]] + s.kind[kind]
        for l in s.enc: x = l(x, mask)
        x = s.ln(x) * mask[..., None]; scale = T.detach().norm(dim=1).mean()
        add = ((t * s.gate(x)) + s.out(x) * scale).sum(1) / mask.sum(1, keepdim=True).clamp(min=1).sqrt() + (s.bias(x).sum(1) / mask.sum(1, keepdim=True).clamp(min=1)) * scale
        return F.normalize(base + add, dim=1, eps=1e-6), x, mask
    def read(s, T, qx, qmask, ids, mask, feats):
        """correction of the score, and likeness of the two texts read; ids: questions x candidates x pieces"""
        B, C, L = ids.shape; ids = ids.view(B * C, L); mask = mask.view(B * C, L); sc = T.detach().norm(dim=1).mean(); M = mask[..., None]
        def enc(d, M):
            d = s.dn0(d) * M
            for w, a, b, n in zip(s.dw, s.p1, s.p2, s.dn): u, g = a(w(d.transpose(1, 2)).transpose(1, 2)).chunk(2, 2); d = n(d + b(u * torch.sigmoid(g))) * M
            return d
        d = enc(s.dp(T[ids] / sc), M); qx = enc(s.dp(qx) if s.dp.in_features == qx.shape[2] else qx, qmask[..., None])
        q = F.normalize(s.qp(qx), dim=2); dn = F.normalize(d, dim=2).view(B, C, L, -1); sim = torch.einsum('bqh,bclh->bcql', q, dn)
        di = F.logsigmoid(s.dimp(d)).view(B, C, 1, L).masked_fill(~mask.view(B, C, 1, L), -1e4)
        k = torch.stack([(sim + di * .02).amax(3), torch.logsumexp(sim.float() * 20 + di, 3) / 20, torch.logsumexp(sim.float() * 5 + di, 3) / 5], 3)
        k = F.gelu(s.ker(k)); g = torch.softmax(s.imp(qx).squeeze(2).float().masked_fill(~qmask, -1e4), 1)[:, None, :, None]
        qa = torch.softmax(s.qatt(qx).squeeze(2).float().masked_fill(~qmask, -1e4), 1)[..., None]; da = torch.softmax(s.att(d).squeeze(2).float().masked_fill(~mask, -1e4), 1)[..., None]
        one = F.normalize((s.qg(qx) * qa).sum(1).float(), dim=1); two = F.normalize((s.dg(d) * da).sum(1).float(), dim=1).view(B, C, -1); like = (one[:, None] * two).sum(2)
        return s.fin(torch.cat([(k * g).sum(2).float(), feats, like[..., None]], 2)).squeeze(2).float(), like
def pad(flat, off, k, most):
    """rows k of a flat list of pieces, padded: ids, mask"""
    l = (off[k + 1] - off[k]).clamp(max=most); L = max(int(l.max()), 1); at = torch.arange(L, device=k.device)[None]; mask = at < l[:, None]
    return torch.where(mask, flat[(off[k][:, None] + at).clamp(max=len(flat) - 1)].long(), 0), mask
