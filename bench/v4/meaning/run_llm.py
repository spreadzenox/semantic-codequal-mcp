"""modal run run_llm.py --cmd "gen.py ..." : same as run.py with vllm"""
import modal, time
app = modal.App("t2")
vol = modal.Volume.from_name("meaning-v4"); hf = modal.Volume.from_name("hf-cache-v4", create_if_missing=True)
image = modal.Image.debian_slim(python_version="3.12").pip_install("vllm==0.36.0", "numpy", "orjson").add_local_dir("code", "/code")
@app.function(image=image, gpu="A10G", cpu=4, memory=24000, volumes={"/v": vol, "/root/.cache/huggingface": hf}, timeout=2 * 3600, max_containers=1)
def go(cmd):
    import subprocess
    t = time.time(); p = subprocess.Popen("cd /code && PYTHONUNBUFFERED=1 python " + cmd, shell=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    for l in p.stdout: print(l, end="", flush=True)
    vol.commit(); hf.commit(); print(f"### exit {p.wait()} {time.time()-t:.0f} s"); return time.time() - t
@app.local_entrypoint()
def main(cmd: str):
    s = go.remote(cmd); line = f"{time.strftime('%F %T')} a10g {s:.0f}s ${s/3600*1.371:.3f} {cmd[:150]}"; print(line); open("costs.txt", "a").write(line + "\n")
