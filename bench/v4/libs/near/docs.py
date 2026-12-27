"""The vectors of the functions, by a teacher, again. docs.py <name>"""
import sys, numpy as np, torch, torch.nn.functional as F
from transformers import AutoModel, AutoTokenizer
from data import *
P = f'/v/lr/t/{sys.argv[1]}'; D = load(); tok = AutoTokenizer.from_pretrained(P, padding_side='left'); net = AutoModel.from_pretrained(P, torch_dtype=torch.bfloat16, attn_implementation='sdpa').cuda().eval(); EOS = tok.convert_tokens_to_ids('<|endoftext|>')
ids = tok([doc(e)[:320] for e in D['entries']], truncation=True, max_length=111, add_special_tokens=False)['input_ids']; o = np.argsort([-len(i) for i in ids], kind='stable'); V = np.zeros((len(ids), 1024), 'f2')
with torch.inference_mode():
    for a in range(0, len(o), 256):
        j = o[a:a + 256]; L = len(ids[j[0]]) + 1; x = torch.full((len(j), L), EOS); m = torch.zeros(len(j), L, dtype=torch.long)
        for r, k in enumerate(j): n = len(ids[k]); x[r, L - n - 1:L - 1] = torch.tensor(ids[k]); m[r, L - n - 1:] = 1
        V[j] = F.normalize(net(input_ids=x.cuda(), attention_mask=m.cuda()).last_hidden_state[:, -1].float(), dim=1).half().cpu().numpy()
old = np.load(P + '-docs.npy').astype('f4'); c = (old * V).sum(1) / np.linalg.norm(old, axis=1); has = np.array([bool(e['asked']) for e in D['entries']]); print('same as before', c[~has].mean(), 'where the other ways to ask are left out', c[has].mean()); np.save(P + '-docs.npy', V)
