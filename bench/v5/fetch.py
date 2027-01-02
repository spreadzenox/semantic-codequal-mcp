"""fetch.py <list.json> <folder>: the text files of each repository at its pinned commit, no history.

Images, archives, minified bundles and files over 1 MB stay out. Prints counts only, never a name.
"""
import io, json, os, subprocess, sys, tarfile, time
from pathlib import Path

rows, out = json.load(open(sys.argv[1])), Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)
bad = {'.png', '.jpg', '.jpeg', '.gif', '.webp', '.ico', '.pdf', '.zip', '.gz', '.jar', '.so', '.dll', '.dylib', '.exe', '.bin', '.woff', '.woff2', '.ttf', '.otf', '.mp3', '.mp4', '.wav', '.onnx', '.pt', '.wasm', '.a', '.o', '.db', '.sqlite', '.svg', '.map'}
done = failed = 0
for r in rows:
    d = out / r['repo'].replace('/', '__')
    if d.exists(): done += 1; continue
    for wait in (0, 10, 60):
        time.sleep(wait)
        p = subprocess.run(['curl', '-sSfL', '--max-time', '180', '--max-filesize', '200000000', f"https://codeload.github.com/{r['repo']}/tar.gz/{r['commit']}"], capture_output=True)
        if p.returncode == 0: break
    else: failed += 1; continue
    tmp = out / ('.' + d.name); tmp.mkdir(exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(p.stdout)) as t:
        for m in t:
            q = Path(*Path(m.name).parts[1:])
            if not m.isfile() or m.size > 1_000_000 or q.suffix.lower() in bad or '.min.' in q.name or '..' in q.parts or q.is_absolute(): continue
            data = t.extractfile(m).read()
            if b'\0' in data[:4000]: continue
            f = tmp / q; f.parent.mkdir(parents=True, exist_ok=True); f.write_bytes(data)
    os.rename(tmp, d); done += 1
print(done, 'there,', failed, 'failed')
