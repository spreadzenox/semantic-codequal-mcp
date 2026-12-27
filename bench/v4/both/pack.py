#!/usr/bin/env python3
"""The reader of two functions, from its training to `crates/sci-meaning/src/both.bin`: 8 bits a weight.

    pack.py <student.pt> <student.json> <numbers.json> --out both.bin

`student.pt` comes from torch, and is read without it. `student.json`: the cut tokenizer. `numbers.json`: mean and
spread of the numbers of the trees the reader is also given.

File, little endian: `scibot1\\0`; then u32: width, layers, heads, inner width, pieces, merges, numbers; the 256 ids of the
bytes, u16, 65535 for one UTF-8 never uses; the merges, first to last, u16 left, right, result; then the tables. A table: one f32 scale per row, then its
i8. A vector: f32. Rotations: sine and cosine of one step, f64, for each pair of a head.
"""
import argparse
import io
import json
import pickle
import struct
import zipfile
from pathlib import Path

import numpy as np

TYPES = {"HalfStorage": np.float16, "FloatStorage": np.float32, "LongStorage": np.int64}


def weights(path):
    z = zipfile.ZipFile(path)
    root = next(n for n in z.namelist() if n.endswith("data.pkl"))[:-8]

    class Read(pickle.Unpickler):
        def find_class(self, module, name):
            if name in TYPES:
                return name
            if name == "_rebuild_tensor_v2":
                return lambda store, at, size, stride, *_: np.lib.stride_tricks.as_strided(store[at:], size, [s * store.itemsize for s in stride]).copy()
            if name == "OrderedDict":
                return dict
            raise ValueError(f"{module}.{name} has no place in a file of weights")

        def persistent_load(self, pid):
            return np.frombuffer(z.read(f"{root}data/{pid[2]}"), TYPES[pid[1]])

    return {k: v.astype(np.float32) for k, v in Read(io.BytesIO(z.read(root + "data.pkl"))).load().items()}


def visible():
    """The letters byte-level tokenizers write bytes with."""
    keep = [*range(33, 127), *range(161, 173), *range(174, 256)]
    out, more = {b: chr(b) for b in keep}, 0
    for b in range(256):
        if b not in out:
            out[b] = chr(256 + more)
            more += 1
    return out


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("weights", type=Path)
    p.add_argument("pieces", type=Path)
    p.add_argument("numbers", type=Path)
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    w, model = weights(a.weights), json.loads(json.loads(a.pieces.read_text())["tokenizer"])["model"]
    numbers = json.loads(a.numbers.read_text())
    ids = model["vocab"]
    merges = [m if isinstance(m, list) else m.split(" ") for m in model["merges"]]
    emb = w["enc.embeddings.tok_embeddings.weight"]
    width, layers = emb.shape[1], 1 + max(int(k.split(".")[2]) for k in w if k.startswith("enc.layers."))
    inner, heads = w["enc.layers.0.mlp.Wo.weight"].shape[1], width // 64
    out = bytearray(b"scibot1\0" + struct.pack("<7I", width, layers, heads, inner, len(emb), len(merges), len(numbers["mean"])))
    out += np.array([ids.get(c, 65535) for _, c in sorted(visible().items())], "<u2").tobytes()
    out += np.array([[ids[l], ids[r], ids[l + r]] for l, r in merges], "<u2").tobytes()

    def table(x):
        scale = np.maximum(np.abs(x).max(1), 1e-9) / 127
        out.extend(scale.astype("<f4").tobytes() + np.rint(x / scale[:, None]).astype(np.int8).tobytes())

    vector = lambda x: out.extend(np.asarray(x, "<f4").tobytes())
    half = width // heads // 2
    step = 160000.0 ** (-np.arange(half) / half)
    out += np.stack([np.sin(step), np.cos(step)], 1).astype("<f8").tobytes()
    table(emb)
    vector(w["enc.embeddings.norm.weight"])
    for i in range(layers):
        at = lambda n: w[f"enc.layers.{i}.{n}.weight"]
        vector(at("attn_norm") if i else np.ones(width))
        table(at("attn.Wqkv"))
        table(at("attn.Wo"))
        vector(at("mlp_norm"))
        table(at("mlp.Wi"))
        table(at("mlp.Wo"))
    for v in (w["enc.final_norm.weight"], w["norm.weight"], w["norm.bias"], w["out.weight"][0], w["out.bias"][:1], numbers["mean"], numbers["spread"]):
        vector(v)
    a.out.write_bytes(out)
    print(len(out), "bytes;", {k: v.shape for k, v in w.items() if "layers.0" in k or "layers" not in k})


if __name__ == "__main__":
    main()
