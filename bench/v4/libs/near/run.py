"""modal run run.py --gpu a10g --cmd "train.py --x 1" : one script of code/ next to the volume /v; tells its cost."""
import modal, time
app = modal.App("t")
vol = modal.Volume.from_name("meaning-v4")
hf = modal.Volume.from_name("hf-cache-v4", create_if_missing=True)
image = modal.Image.debian_slim(python_version="3.12").pip_install(
    "torch==2.7.1", "transformers==4.53.2", "sentence-transformers==5.0.0", "einops", "numpy", "scipy", "zstandard", "orjson", "pyarrow", "hf_transfer", "peft==0.16.0", "accelerate==1.8.1").env({"HF_HUB_ENABLE_HF_TRANSFER": "1"}).pip_install("lightgbm", "scikit-learn").apt_install("libgomp1", "zstd").add_local_dir("code", "/code")
bd = modal.Volume.from_name("bench-data").read_only()
kw = dict(image=image, volumes={"/v": vol, "/data": bd, "/root/.cache/huggingface": hf}, timeout=5400, max_containers=3)
def work(cmd):
    import subprocess, sys
    t = time.time()
    p = subprocess.Popen(cmd if cmd.startswith("pip") else "cd /code && PYTHONUNBUFFERED=1 python " + cmd, shell=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    for l in p.stdout: print(l, end="", flush=True)
    vol.commit(); print(f"### {cmd[:80]} | exit {p.wait()} | {time.time()-t:.0f} s", flush=True)
    return time.time() - t
@app.function(cpu=8, memory=24000, ephemeral_disk=524288, **kw)
def cpu(cmd): return work(cmd)
@app.function(gpu="T4", cpu=4, memory=16000, **kw)
def t4(cmd): return work(cmd)
@app.function(gpu="A10G", cpu=4, memory=24000, **kw)
def a10g(cmd): return work(cmd)
@app.function(gpu="L4", cpu=4, memory=24000, **kw)
def l4(cmd): return work(cmd)
@app.function(gpu="A100-40GB", cpu=4, memory=32000, **kw)
def a100(cmd): return work(cmd)
PRICE = dict(a100=2.10 + 4 * .0473 + 32 * .008, cpu=8 * .0473 + 24 * .008, t4=.54 + 4 * .0473 + 16 * .008, a10g=.99 + 4 * .0473 + 24 * .008, l4=.74 + 4 * .0473 + 24 * .008)
@app.local_entrypoint()
def main(cmd: str, gpu: str = "cpu"):
    f = dict(a100=a100, cpu=cpu, t4=t4, a10g=a10g, l4=l4)[gpu]
    s = sum(f.map([c.strip() for c in cmd.split(";;")]))
    line = f"{time.strftime('%F %T')} {gpu} {s:.0f}s ${s/3600*PRICE[gpu]:.3f} {cmd[:150]}"
    print(line); open("costs.txt", "a").write(line + "\n")
