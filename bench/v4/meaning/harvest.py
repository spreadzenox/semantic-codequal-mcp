"""Fetch and read repositories, two at a time, languages in turn, until each has enough functions."""
import json, subprocess, os, collections, sys
from concurrent.futures import ThreadPoolExecutor
D = json.load(open('repos.json')); PER = int(sys.argv[1]); os.makedirs('corpus', exist_ok=True)
jobs = [D[l][i] for i in range(PER) for l in D if i < len(D[l])]; done = collections.Counter()
def go(r):
    out = f"corpus/{r['lang']}__{r['repo'].replace('/', '__')}.zst"
    if os.path.exists(out) or os.path.exists(out + '.no'): return
    p = subprocess.run(['./fetch.sh', r['repo'], r['branch'], r['lang'], out], stdin=subprocess.DEVNULL)
    if p.returncode or not os.path.exists(out): open(out + '.no', 'w').close()
    done[r['lang']] += 1
    if sum(done.values()) % 50 == 0: print(sum(done.values()), sum(e.stat().st_size for e in os.scandir('corpus')) >> 20, 'MB', flush=True)
with ThreadPoolExecutor(6) as ex: list(ex.map(go, jobs))
print('done', flush=True)
