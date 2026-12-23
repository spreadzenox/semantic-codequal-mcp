"""The depth-2 encoder run by ONNX Runtime: tokens per second on this machine.

    python bench/depth_eval/encoder_other_runtime.py --encoder <models>/encoder --source <clone> [--threads 4] [--head 256]

Needs `onnxruntime`, `tokenizers` and `numpy`. It encodes the head window of every Python
function of the clone (at most `--head` tokens: 256, the head view of the index when this
comparison was made), one window per thread, and prints the throughput. Compare with
`vectors.seconds` of `index_time.py` on the same clone: this is how the choice of the runtime
sci embeds was checked, not a part of sci.
"""

from __future__ import annotations

import argparse
import ast
import json
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path


def functions(root):
    for path in sorted(root.rglob("*.py")):
        try:
            source = path.read_text()
            tree = ast.parse(source)
        except (OSError, SyntaxError, UnicodeDecodeError, ValueError):
            continue
        lines = source.splitlines(keepends=True)
        for node in ast.walk(tree):
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                first = min([node.lineno] + [d.lineno for d in node.decorator_list])
                yield "".join(lines[first - 1 : node.end_lineno])


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--encoder", required=True, type=Path)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--threads", type=int, default=4)
    parser.add_argument("--head", type=int, default=256)
    args = parser.parse_args(argv)
    import numpy
    import onnxruntime
    from tokenizers import Tokenizer

    meta = json.loads((args.encoder / "encoder.json").read_text())
    tokenizer = Tokenizer.from_file(str(args.encoder / "tokenizer.json"))
    tokenizer.no_truncation()
    tokenizer.no_padding()
    windows = []
    for text in functions(args.source):
        ids = tokenizer.encode(text, add_special_tokens=False).ids[: args.head]
        windows.append(numpy.array([[meta["cls_token_id"], *ids, meta["sep_token_id"]]], dtype=numpy.int64))
    windows.sort(key=lambda window: window.shape[1])
    options = onnxruntime.SessionOptions()
    options.intra_op_num_threads = 1
    options.inter_op_num_threads = 1
    session = onnxruntime.InferenceSession(str(args.encoder / "model.onnx"), options, providers=["CPUExecutionProvider"])
    names = [item.name for item in session.get_inputs()]

    def run(window):
        return session.run(None, {names[0]: window, names[1]: numpy.ones_like(window)})[0]

    run(windows[0])
    began = time.monotonic()
    with ThreadPoolExecutor(args.threads) as pool:
        list(pool.map(run, windows))
    seconds = time.monotonic() - began
    tokens = sum(window.shape[1] - 2 for window in windows)
    print(
        json.dumps(
            {
                "functions": len(windows),
                "tokens": tokens,
                "seconds": round(seconds, 1),
                "tokens_per_second": round(tokens / seconds),
            }
        )
    )


if __name__ == "__main__":
    main()
