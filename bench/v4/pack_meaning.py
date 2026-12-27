#!/usr/bin/env python3
"""A static embedding table (model2vec format) as the file sci-meaning reads.

    pack_meaning.py <model dir> <src of sci-meaning>

magic, rows, columns, weight of each part of a function (5 f32, `parts` of the
model); per row: hash of the piece (u64), then all scales (f32), then 4 bits a
number. Continuing pieces ("##x") are hashed with another seed.
A model that has a reader gives `reader.bin` too: `READER` in order, matrices as
a scale a row then 8 bits a number.
"""
import json
import sys

import numpy as np
from safetensors.numpy import load_file

START, CONTINUE = 0xCBF29CE484222325, 0x9E3779B97F4A7C15


LAYER = ["dw.{}.weight", "dw.{}.bias", "p1.{}.weight", "p1.{}.bias", "p2.{}.weight", "p2.{}.bias", "dn.{}.weight", "dn.{}.bias"]
READER = ["dp.weight", "dp.bias", "dn0.weight", "dn0.bias", *(n.format(i) for i in (0, 1) for n in LAYER)]
READER += [f"{n}.{x}" for n in "qp imp dimp qg dg qatt att ker fin.0 fin.2".split() for x in ("weight", "bias")]


def reader(model, length):
    yield np.array([length], dtype="<f4").tobytes()
    yield model["kindq"].astype("<f4").tobytes()
    for name in READER:
        x = model[name].squeeze(1) if model[name].ndim == 3 else model[name]
        if x.ndim == 1:
            yield x.astype("<f4").tobytes()
            continue
        scale = np.maximum(np.abs(x).max(1), 1e-9) / 127
        yield scale.astype("<f4").tobytes() + np.round(x / scale[:, None]).astype("i1").tobytes()


def piece_hash(piece):
    seed, text = (CONTINUE, piece[2:]) if piece.startswith("##") and len(piece) > 2 else (START, piece)
    for byte in text.encode():
        seed = ((seed ^ byte) * 0x100000001B3) % (1 << 64)
    return seed


def main(source, out):
    tokenizer = json.load(open(f"{source}/tokenizer.json"))
    special = {t["content"] for t in tokenizer["added_tokens"]}
    vocab = {p: i for p, i in tokenizer["model"]["vocab"].items() if p not in special}
    model = load_file(f"{source}/model.safetensors")
    table = model["embeddings"].astype("f4")
    pieces = sorted((piece_hash(p), i) for p, i in vocab.items())
    hashes = np.array([h for h, _ in pieces], dtype="<u8")
    assert len(np.unique(hashes)) == len(hashes)
    rows = table[[i for _, i in pieces]]
    scale = np.abs(rows).max(1) / 7
    scale[scale == 0] = 1
    small = np.round(rows / scale[:, None]).astype("i1")
    packed = (small[:, 0::2] & 15).astype("u1") | ((small[:, 1::2] & 15).astype("u1") << 4)
    with open(f"{out}/meaning.bin", "wb") as f:
        f.write(b"scimean2")
        f.write(np.array(rows.shape, dtype="<u4").tobytes())
        f.write(model["parts"].astype("<f4").tobytes())
        f.write(hashes.tobytes() + scale.astype("<f4").tobytes() + packed.tobytes())
    if "kindq" in model:
        length = np.linalg.norm(small * scale[:, None], axis=1).mean()
        with open(f"{out}/reader.bin", "wb") as f:
            f.writelines(reader(model, length))


main(*sys.argv[1:])
