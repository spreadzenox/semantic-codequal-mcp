"""Rebuild into this directory. The manifest is issued only after full replay."""
import argparse
import collections
import gzip
import json
import subprocess
from pathlib import Path

from coverage_builder import coverage, exclusions, sha
from pairs import negatives, positives, routing

ROOT = Path(__file__).resolve().parent
IMAGE = 'python@sha256:b47659d21a60135f52f162f9a9234784dcef99bdbaf6cd57c8486bfd0eddb29d'
FLAGS = ('--network none --read-only --cap-drop ALL --security-opt no-new-privileges '
         '--pids-limit 128 --memory 2g --cpus 2 --tmpfs /tmp:size=256m')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('registry', type=Path)
    excluded, registry = exclusions(parser.parse_args().registry)
    files = {}
    payload = bytearray()
    for name, generate, strata in [
        ('coverage_10k', lambda: coverage(excluded), ['size', 'repo', 'idiom']),
        ('negatives_100k', negatives, ['category', 'template']),
        ('positives', positives, ['template']),
        ('router_20k', routing, ['label', 'template']),
    ]:
        path = ROOT / (name + '.jsonl.gz')
        counts = {key: collections.Counter() for key in strata}
        with gzip.GzipFile(path, 'wb', mtime=0) as out:
            for i, row in enumerate(generate(), 1):
                line = (json.dumps(row, separators=(',', ':'), allow_nan=False) + '\n').encode()
                out.write(line)
                if 'left' in row:
                    payload.extend(line)
                for key in strata:
                    counts[key][row[key]] += 1
        files[path.name] = dict(count=i, sha256=sha(path.read_bytes()), **counts)
        print(path.name, i, flush=True)
    program = (ROOT / 'oracle.py').read_bytes()
    command = ['docker', 'run', '--rm', '-i', '--label', 'bench=v3_proof', *FLAGS.split(),
               IMAGE, 'python', '-IB', '-c', program.decode()]
    result = json.loads(subprocess.check_output(command, input=payload, timeout=300))
    manifest = dict(files=files, exclusions=registry, oracle=dict(
        image=IMAGE, flags=FLAGS, sha256=sha(program), **result))
    (ROOT / 'oracle_manifest.json').write_text(json.dumps(manifest, indent=2, sort_keys=True) + '\n')


if __name__ == '__main__':
    main()
