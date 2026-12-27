"""How the table and the reader of sci-meaning were taught (about 5 $ of GPU, volume `meaning-v4`).

    modal run run.py --gpu a10g --cmd "train.py --name x"      one script of code/ next to the volume /v; tells its cost

In order: pick.py (repositories), harvest.py (fetch.sh, meaning_corpus of sci-engine), prep1.py (functions kept),
teach.py (CodeRankEmbed on all of them), prep2.py (terms, twins), gen.py with run_llm.py (questions written by an open
model), prep3.py, revocab.py, then
    train.py --quick 1 --fields 1 --name table
    train.py --quick 1 --fields 1 --name final --start /v/out/table.pt --reader 1 --rq 8 --cand 24 --dlen 160 --lre 1e-3
code/export.py and ../pack_meaning.py write the two files of crates/sci-meaning/src.
"""
import modal, time
app = modal.App("t")
vol = modal.Volume.from_name("meaning-v4")
hf = modal.Volume.from_name("hf-cache-v4", create_if_missing=True)
image = modal.Image.debian_slim(python_version="3.12").pip_install(
    "torch==2.7.1", "transformers==4.53.2", "sentence-transformers==5.0.0", "einops", "numpy", "scipy", "zstandard", "orjson").add_local_dir("code", "/code")
kw = dict(image=image, volumes={"/v": vol, "/root/.cache/huggingface": hf}, timeout=3 * 3600, max_containers=3)
def work(cmd):
    import subprocess, sys
    t = time.time()
    p = subprocess.Popen(cmd if cmd.startswith("pip") else "cd /code && PYTHONUNBUFFERED=1 python " + cmd, shell=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    for l in p.stdout: print(l, end="", flush=True)
    vol.commit(); print(f"### {cmd[:80]} | exit {p.wait()} | {time.time()-t:.0f} s", flush=True)
    return time.time() - t
@app.function(cpu=8, memory=24000, **kw)
def cpu(cmd): return work(cmd)
@app.function(gpu="T4", cpu=4, memory=16000, **kw)
def t4(cmd): return work(cmd)
@app.function(gpu="A10G", cpu=4, memory=24000, **kw)
def a10g(cmd): return work(cmd)
@app.function(gpu="L4", cpu=4, memory=24000, **kw)
def l4(cmd): return work(cmd)
PRICE = dict(cpu=8 * .0473 + 24 * .008, t4=.54 + 4 * .0473 + 16 * .008, a10g=.99 + 4 * .0473 + 24 * .008, l4=.74 + 4 * .0473 + 24 * .008)
@app.local_entrypoint()
def main(cmd: str, gpu: str = "cpu"):
    f = dict(cpu=cpu, t4=t4, a10g=a10g, l4=l4)[gpu]
    s = sum(f.map([c.strip() for c in cmd.split(";;")]))
    line = f"{time.strftime('%F %T')} {gpu} {s:.0f}s ${s/3600*PRICE[gpu]:.3f} {cmd[:150]}"
    print(line); open("costs.txt", "a").write(line + "\n")
