"""``export-encoder``: the pinned CodeRankEmbed encoder as an on-device ONNX graph (depth 2).

    python -m sci_ml_jobs_v2.export_encoder --out ../models/encoder [--check store.jsonl]

The graph maps ``input_ids`` / ``attention_mask`` (``[CLS] ids [SEP]``, int64, dynamic batch
and length) to the L2-normalized CLS state (768 floats): the vector ``campaign_v2.embed_worker``
stores for every text (``pooling = cls``). ``encoder.json`` records the pinned revision, the
SHA-256 of the source weights and tokenizer (the digests ``calibration.json`` pins) and the
windowing rule of ``embed_v2`` (whole text up to ``FULL_MAX_TOKENS`` tokens, 128-token
windows with stride 96 beyond).

``--check`` re-encodes texts of a ``sci-embeddings/1`` store with ONNX Runtime on the CPU and
reports the cosine against the stored (GPU, FP16) vectors.

Runs on the CPU with ``torch``, ``transformers``, ``onnx`` and ``onnxruntime`` (not part of
the campaign image: MIT / Apache-2.0 / BSD wheels, installed in a separate environment).
"""

import argparse
import hashlib
import json
import time
from pathlib import Path

from . import embed_v2
from . import models_v2 as models

# ``prod_adapters.CODERANK`` / ``CODERANK_REVISION`` (not imported: that module needs the
# campaign environment); ``tests/test_ml_jobs_v2_w6c.py`` keeps the two in step.
CHECKPOINT = "nomic-ai/CodeRankEmbed"
REVISION = "3c4b60807d71f79b43f3c4363786d9493691f8b1"
OPSET = 17
FILES = ("model.onnx", "tokenizer.json", "encoder.json")


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for block in iter(lambda: fh.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def wrapper(encoder):
    import torch
    from torch.nn.functional import normalize

    class Cls(torch.nn.Module):
        def __init__(self):
            super().__init__()
            self.encoder = encoder

        def forward(self, input_ids, attention_mask):
            h = self.encoder(input_ids=input_ids, attention_mask=attention_mask)
            return normalize(h.last_hidden_state[:, 0].float(), dim=-1)

    return Cls().eval()


def export(out, checkpoint=CHECKPOINT, revision=REVISION):
    import torch
    from huggingface_hub import hf_hub_download

    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    tokenizer, encoder = models.frozen_encoder(checkpoint, revision, trust_remote_code=True)
    model = wrapper(encoder.float())
    # Trace at the longest input so every position-dependent buffer covers all lengths.
    length = embed_v2.FULL_MAX_TOKENS + 2
    ids = torch.full((2, length), tokenizer.pad_token_id or 0, dtype=torch.long)
    ids[:, 0] = tokenizer.cls_token_id
    ids[0, length - 1] = tokenizer.sep_token_id
    ids[1, 9] = tokenizer.sep_token_id
    mask = torch.ones((2, length), dtype=torch.long)
    mask[1, 10:] = 0
    torch.onnx.export(
        model,
        (ids, mask),
        str(out / "model.onnx"),
        input_names=["input_ids", "attention_mask"],
        output_names=["embedding"],
        dynamic_axes={
            "input_ids": {0: "batch", 1: "tokens"},
            "attention_mask": {0: "batch", 1: "tokens"},
            "embedding": {0: "batch"},
        },
        opset_version=OPSET,
        do_constant_folding=True,
        dynamo=False,
    )
    weights = hf_hub_download(checkpoint, "model.safetensors", revision=revision)
    source = hf_hub_download(checkpoint, "tokenizer.json", revision=revision)
    (out / "tokenizer.json").write_bytes(Path(source).read_bytes())
    meta = dict(
        format="sci-encoder/1",
        checkpoint=checkpoint,
        revision=revision,
        license="mit",
        encoder_sha256=sha256_file(weights),
        tokenizer_sha256=sha256_file(source),
        model_sha256=sha256_file(out / "model.onnx"),
        dim=embed_v2.EMBED_DIM,
        pooling="cls",
        full_max_tokens=embed_v2.FULL_MAX_TOKENS,
        width=embed_v2.WIDTH,
        stride=embed_v2.STRIDE,
        cls_token_id=tokenizer.cls_token_id,
        sep_token_id=tokenizer.sep_token_id,
        pad_token_id=tokenizer.pad_token_id or 0,
        opset=OPSET,
    )
    (out / "encoder.json").write_text(json.dumps(meta, indent=1, sort_keys=True) + "\n")
    return tokenizer, model, meta


def session(path, threads=0):
    import onnxruntime as ort

    opts = ort.SessionOptions()
    if threads:
        opts.intra_op_num_threads = threads
    return ort.InferenceSession(str(path), opts, providers=["CPUExecutionProvider"])


def pieces(tokenizer, text):
    """Token id lists of one text under the ``embed_v2`` rule, special tokens included."""
    tokens = tokenizer.encode(text, add_special_tokens=False)
    if 0 < len(tokens) <= embed_v2.FULL_MAX_TOKENS:
        parts = [tokens]
    else:
        parts = [ids for ids, _ in models.windows(tokens, embed_v2.WIDTH)]
    return [tokenizer.build_inputs_with_special_tokens(ids) for ids in parts]


def run(sess, ids):
    import numpy as np

    x = np.asarray([ids], dtype=np.int64)
    return sess.run(None, {"input_ids": x, "attention_mask": np.ones_like(x)})[0][0]


def check(out, store, limit, tokenizer=None, model=None):
    """Cosine of the ONNX vectors against the store (and against torch when given)."""
    import numpy as np
    from transformers import AutoTokenizer

    out = Path(out)
    meta = json.loads((out / "encoder.json").read_text())
    tokenizer = tokenizer or AutoTokenizer.from_pretrained(
        meta["checkpoint"], revision=meta["revision"], trust_remote_code=True
    )
    sess = session(out / "model.onnx")
    texts = json.loads(Path(store["texts"]).read_text()) if store.get("texts") else []
    vectors = {}
    with open(store["path"]) as fh:
        header = json.loads(next(fh))
        assert header["encoder_sha256"] == meta["encoder_sha256"], "another encoder"
        for line in fh:
            rec = json.loads(line)
            vectors[rec["digest"]] = rec["embedding"]
    rows, seconds, tokens = [], 0.0, 0
    for text in texts:
        digest = embed_v2.blake3_hex(text)
        parts = pieces(tokenizer, text)
        if digest not in vectors or len(parts) != 1:
            continue
        begin = time.perf_counter()
        got = run(sess, parts[0])
        seconds += time.perf_counter() - begin
        tokens += len(parts[0])
        want = np.asarray(vectors[digest], dtype=np.float32)
        cosine = float(got @ want / (np.linalg.norm(got) * np.linalg.norm(want)))
        row = dict(tokens=len(parts[0]), cosine=cosine)
        if model is not None:
            import torch

            with torch.no_grad():
                x = torch.tensor([parts[0]])
                ref = model(x, torch.ones_like(x))[0].numpy()
            row["torch_cosine"] = float(got @ ref)
        rows.append(row)
        if len(rows) >= limit:
            break
    cos = sorted(r["cosine"] for r in rows)
    report = dict(
        texts=len(rows),
        min_cosine=cos[0] if cos else None,
        median_cosine=cos[len(cos) // 2] if cos else None,
        min_torch_cosine=min(
            (r["torch_cosine"] for r in rows if "torch_cosine" in r), default=None
        ),
        seconds=seconds,
        tokens=tokens,
        tokens_per_second=tokens / seconds if seconds else None,
        max_tokens=max((r["tokens"] for r in rows), default=0),
    )
    return report


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", required=True)
    parser.add_argument("--check", help="sci-embeddings/1 store to compare against")
    parser.add_argument("--texts", help="JSON list of texts whose vectors are in the store")
    parser.add_argument("--limit", type=int, default=64)
    parser.add_argument("--skip-export", action="store_true")
    args = parser.parse_args(argv)
    tokenizer = model = None
    if not args.skip_export:
        tokenizer, model, meta = export(args.out)
        print(json.dumps(meta, sort_keys=True))
    if args.check:
        report = check(
            args.out, dict(path=args.check, texts=args.texts), args.limit, tokenizer, model
        )
        print(json.dumps(report, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
