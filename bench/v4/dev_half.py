"""dev_half.py <directory>: fetches the repositories of corpus.json that anyone may read while building."""
import json
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import corpus

rows = [(lang, r) for lang, some in json.loads(Path(__file__).with_name("corpus.json").read_text()).items() for r in some if r["split"] == "dev"]
with ThreadPoolExecutor(6) as pool:
    print(sum(pool.map(lambda x: corpus.fetch_one(Path(sys.argv[1]), *x), rows)), "repositories")
