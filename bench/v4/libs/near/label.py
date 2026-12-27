import subprocess, os, sys
D = os.path.expanduser('~/sci-libs')  # the directory `label` was built in
sh = lambda c: subprocess.run(c, shell=True, check=True)
sh(f'mkdir -p {D} /tmp/w && tar xf /v/lr/pack.tar -C {D} && ldd --version | head -1')
sh("cd /tmp/w && python -c \"import zstandard,sys; zstandard.ZstdDecompressor().copy_stream(open('/v/lr/so.jsonl.zst','rb'), open('all','wb'))\" && split -n l/64 all p. && rm all && ls p.* | wc -l")
sh(f"cd /tmp/w && ls p.* | xargs -P 8 -I X sh -c '{D}/label X > l.X 2>/dev/null || echo failed X' && cat l.p.* | wc && cat l.p.* > all.l")
import zstandard; zstandard.ZstdCompressor(level=6, threads=8).copy_stream(open('/tmp/w/all.l', 'rb'), open('/v/lr/labels.jsonl.zst', 'wb'))
