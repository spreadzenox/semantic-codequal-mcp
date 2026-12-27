"""Questions as an agent asks them, written by an open model (Apache-2.0): a sentence for a function, then the function written again from the sentence alone."""
import pickle, random, sys, json, time, re
from vllm import LLM, SamplingParams
n, m, out = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
repos = pickle.load(open('/v/repos.pkl', 'rb')); rng = random.Random(5); by = {}
i = 0
for name, lang, R in repos:
    k = [j for j, r in enumerate(R) if 120 <= len(r['x']) <= 1600 and r['x'].count('\n') >= 2]; rng.shuffle(k)
    by.setdefault(lang, []).extend((i + j, r['x'], lang) for j, r in ((j, R[j]) for j in k[:60])); i += len(R)
T = []
for l, v in by.items(): rng.shuffle(v); T += v[:n // len(by)]
rng.shuffle(T); print(len(T), {l: len(v) for l, v in by.items()})
llm = LLM('ibm-granite/granite-4.1-3b', max_model_len=1536, gpu_memory_utilization=.92, dtype='bfloat16', enable_prefix_caching=True, max_num_seqs=384)
NAME = dict(cpp='C++', csharp='C#', c='C', php='PHP', typescript='TypeScript', javascript='JavaScript', go='Go', ruby='Ruby', rust='Rust', python='Python')
A = ["Say in one or two plain sentences what this {l} function does, for a colleague who cannot see it. Do not quote any identifier of the code. Start with a verb or with \"It\".",
     "Describe in one short sentence, in other words than the code uses, the job this {l} function does. No identifiers.",
     "What does this {l} function do? Answer in one or two sentences, inputs, result and special cases included, without naming the function or its variables."]
def chat(P, most, temp):
    o = llm.chat([[dict(role='user', content=p)] for p in P], SamplingParams(temperature=temp, top_p=.95, max_tokens=most), use_tqdm=False); return [x.outputs[0].text.strip() for x in o]
import numpy as np
def code(c): m = re.search(r'```[a-zA-Z+#]*\n(.*?)(```|$)', c, re.S); return (m.group(1) if m else c).strip()
rows = []; t = time.time(); most = float(sys.argv[4])
for u in range(0, len(T), 8000):
    P = T[u:u + 8000]; D = chat([rng.choice(A).format(l=NAME[l]) + f"\n\n```{l}\n{x}\n```" for _, x, l in P], 80, .7); k = int(len(P) * m / n)
    C = chat([f"Write one {NAME[P[j][2]]} function for this job. Choose your own names. Answer with the code of that function only, no comment, no explanation, no example.\n\n{D[j]}" for j in range(k)], 256, .8)
    rows += [dict(i=P[j][0], lang=P[j][2], d=D[j], c=code(C[j]) if j < k else None) for j in range(len(P))]; json.dump(rows, open(out, 'w')); print(len(rows), f'{time.time()-t:.0f} s', flush=True)
    if (time.time() - t) * (1 + 1 / (u // 8000 + 1)) > most: break
for r in rows[:12]: print(r['lang'], '|', r['d'], '|', repr((r['c'] or '')[:300]))
