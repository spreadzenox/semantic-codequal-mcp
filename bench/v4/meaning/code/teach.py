"""Vectors of the teacher for /v/texts.pkl"""
import pickle, time, sys, numpy as np, torch, os
from transformers import AutoModel, AutoTokenizer
from sentence_transformers import SentenceTransformer
X, Q = pickle.load(open('/v/texts.pkl', 'rb'))
m = SentenceTransformer('nomic-ai/CodeRankEmbed', trust_remote_code=True, model_kwargs={'torch_dtype': torch.float16}); net = m[0].auto_model.cuda().eval(); tok = AutoTokenizer.from_pretrained('nomic-ai/CodeRankEmbed')
import torch.nn.functional as F
A = type(net.encoder.layers[0].attn); old = A.forward
def fast(s, x, attention_mask=None, **k):
    B, L, _ = x.shape; qkv = s.rotary_emb(s.Wqkv(x).view(B, L, 3, s.num_heads, s.head_dim), seqlen_offset=0); q, k_, v = [qkv[:, :, i].transpose(1, 2) for i in range(3)]
    return s.out_proj(F.scaled_dot_product_attention(q, k_, v, attn_mask=attention_mask).transpose(1, 2).reshape(B, L, -1))
assert not net.encoder.layers[0].attn.rotary_head_dim
def run(texts, most, budget=48000):
    enc = tok(texts, truncation=True, max_length=most)['input_ids']; order = sorted(range(len(enc)), key=lambda i: len(enc[i])); out = np.zeros((len(enc), 768), 'f2'); b = []; keep = []
    def go(b):
        L = len(enc[b[-1]]); ids = np.zeros((len(b), L), 'i8')
        for j, i in enumerate(b): ids[j, :len(enc[i])] = enc[i]
        n = torch.tensor([len(enc[i]) for i in b]).cuda(); keep.append((b, F.normalize(net(torch.tensor(ids).cuda(), attention_mask=(torch.arange(L).cuda()[None] < n[:, None]).long())[0][:, 0].float(), dim=1).half()))
    with torch.no_grad():
        for i in order:
            if b and (len(b) + 1) * len(enc[i]) > budget: go(b); b = []
            b.append(i)
        go(b)
    for b, v in keep: out[b] = v.cpu().numpy()
    return out
S = X[:3000]; r0 = run(S, 400); A.forward = fast; t = time.time(); r1 = run(S, 400); print('same as before', (r0 * r1).sum(1).astype('f4').min(), 'fast', 3000 / (time.time() - t), 'texts/s')
for name, texts, p, most in (('teach-q', Q, 'Represent this query for searching relevant code: ', 160), ('teach-x', X, '', 320)):
    out = []; t = time.time()
    for a in range(0, len(texts), 100000):
        out.append(run([p + s[:1600] for s in texts[a:a + 100000]], most)); print(name, a, f'{time.time()-t:.0f} s', flush=True)
        if a % 300000 == 200000: np.save(f'/v/{name}.part.npy', np.concatenate(out))
    np.save(f'/v/{name}.npy', np.concatenate(out))
