"""What a teacher makes of many questions -> /v/lr/t/<name>-kd.npz. embed.py <name> <count>"""
import os, sys, io, random, re, time, pickle, numpy as np, torch, torch.nn.functional as F, zstandard
from transformers import AutoModel, AutoTokenizer
from data import *
name, count = sys.argv[1], int(sys.argv[2]); t0 = time.time(); rnd = random.Random(3)
D = load(); k = int(name[1]); test = (pickle.load(open('/v/lr/never.pkl', 'rb')) if os.path.exists('/v/lr/never.pkl') else set()) | {q['id'] for q in D['questions'] if q['test'] or q['id'] % 10 == 0 or (k < 3 and q['libs'] == 1 << k)}; near = set()
by = {}
for l in io.TextIOWrapper(zstandard.open('/v/lr/titles.txt.zst', 'rb'), 'utf8', errors='replace', newline='\n'):
    p = l.rstrip('\n').split('\t')
    if len(p) != 5 or int(p[0]) in test: continue
    i, lang, ok, score, title = int(p[0]), p[1], p[2] == '1', int(p[3]), p[4]
    if ok and 8 < len(title) < 160: by.setdefault(lang, []).append((i, lang, title))
w = {l: len(v) ** .6 for l, v in by.items()}; s = sum(w.values()); out = []
for l, v in by.items(): rnd.shuffle(v); out += v[:int(count * w[l] / s)]
HOW = re.compile(r"^(how (to|do (i|you|we)|can (i|you|we)|would (i|you)|should i)|what('s| is) the (best|easiest|fastest|proper|correct|right)? ?way to|is there (a|any) (way|function|method) to|best way to|(easy|simple|quick|elegant) way to)\s+", re.I)
qs = []
for i, l, t in out:
    if rnd.random() < .5:
        u = HOW.sub('', t).rstrip('?. ')
        if u != t and len(u) > 5: t = u[0].upper() + u[1:] if rnd.random() < .5 else u
    qs.append((l, t))
# what a documentation says is a way to ask too
for e in D['entries']:
    t = e['about'].split('. ')[0].strip()
    if 15 < len(t) < 200: qs.append((e['lang'], t))
qs = list(dict.fromkeys(qs)); print({l: len(v) for l, v in by.items()}, len(qs), 'to read', time.time() - t0, flush=True)
P = f'/v/lr/t/{name}'; tok = AutoTokenizer.from_pretrained(P, padding_side='left'); net = AutoModel.from_pretrained(P, torch_dtype=torch.bfloat16, attn_implementation='sdpa').cuda().eval(); EOS = tok.convert_tokens_to_ids('<|endoftext|>')
ts = [f"Instruct: Given a question about {SAY[l]}, find the library function that does it\nQuery:{t}" for l, t in qs]
ids = tok(ts, truncation=True, max_length=79, add_special_tokens=False)['input_ids']; o = np.argsort([-len(i) for i in ids], kind='stable'); V = np.zeros((len(ts), 256), 'f2'); print('tokens', time.time() - t0, flush=True)
with torch.inference_mode():
    for a in range(0, len(o), 1024):
        j = o[a:a + 1024]; L = len(ids[j[0]]) + 1; x = torch.full((len(j), L), EOS); m = torch.zeros(len(j), L, dtype=torch.long)
        for r, k in enumerate(j): n = len(ids[k]); x[r, L - n - 1:L - 1] = torch.tensor(ids[k]); m[r, L - n - 1:] = 1
        v = net(input_ids=x.cuda(), attention_mask=m.cuda()).last_hidden_state[:, -1, :256].float(); V[j] = F.normalize(v, dim=1).half().cpu().numpy()
np.savez(f'{P}-kd.npz', v=V); pickle.dump(qs, open(f'{P}-kd.pkl', 'wb')); print('done', V.shape, time.time() - t0)
