"""semble_ask.py <tree> <questions.json> <answers.json>: the search of `semble search`, one process."""

import json
import sys
import time

from semble import SembleIndex

tree, questions, answers = sys.argv[1:]
start = time.monotonic()
index = SembleIndex.from_path(tree)
ready = time.monotonic() - start
out = []
for text in json.load(open(questions)):
    start = time.monotonic()
    found = index.search(text, top_k=20)
    out.append(dict(seconds=round(time.monotonic() - start, 4),
                    result=[[r.chunk.file_path, r.chunk.start_line, r.chunk.end_line, float(r.score)] for r in found]))
json.dump(dict(ready=round(ready, 3), answers=out), open(answers, "w"))
