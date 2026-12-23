"""``full-fp32`` embedding features with the exact formulas of the Rust runtime.

Rust (read-only) is the contract:

* ``sci-ml::ModelBundle::project_checked``: ``p = L2(W_proj @ L2(v) + b_proj)`` in f32, a
  window whose input or projection has a norm ``<= 1e-12`` is absent;
* ``sci-core::ml::features::local_features``: ``pair[0:128] = |x - y|`` and
  ``pair[128:256] = x * y`` of the f32-normalized f64 means ``x``, ``y`` of the projected
  windows of the two sides, ``pair[256:264] = sci-ml::maxsim::maxsim_v2`` (unweighted),
  modalities 0 (embeddings) and 1 (MaxSim); sides are swapped when Rust reverses them;
* ``sci-core::ml::build_cost_features_with_embeddings``: ``pooled[128:256]`` is the f64
  mean of the projected windows cast to f32 (no renormalization), and
  ``context[6] = valid[6] = 1`` (``embeddings_present``) whenever a window exists;
* ``sci-ml::EmbeddingStore``: one 768D vector per exact UTF-8 text (BLAKE3 digest), or,
  for a text without its own vector, the windows ``text[b[s]:b[e]]`` of the header's
  ``token_boundaries`` (width 128, stride 96: ``models_v2.windows``).

Texts of at most ``FULL_MAX_TOKENS`` tokens are encoded whole (one CLS vector, the vector
``EmbeddingStore::get`` and G3 look up); longer texts fall back to 128-token windows.
Training, calibration, audit, test and the OSS store all follow that single rule.
``pair.mean/std[0:264]`` stay 0 / 1 in ``features.json``: Rust's ``(x - mean) / std``
leaves the block invariant and no normalizer depends on ``project.onnx``.
"""

import json
import math
import operator
import os
import struct
from pathlib import Path

EMBED_DIM = 768
PROJECTED = 128
PAIR_BLOCK = 264
WIDTH = 128
STRIDE = 3 * WIDTH // 4
# CodeRankEmbed: max_trained_positions 2048, minus [CLS] and [SEP].
FULL_MAX_TOKENS = 2046
FORMAT = "sci-embeddings/1"
EPS = 1e-12
_F32 = struct.Struct("<f")


def dot(a, b):
    """Correctly rounded f64 dot product (``math.sumprod`` is Python >= 3.12 only and the
    L4 image runs 3.11): the same value on the host and in the worker."""
    return math.fsum(map(operator.mul, a, b))


def f32(x):
    """Round a Python float to the nearest IEEE binary32 (Rust ``as f32``)."""
    return _F32.unpack(_F32.pack(x))[0]


# ---- Rust numerics (pure Python: identical on the host and in the L4 worker) ---------


def project(vectors, weight, bias):
    """Encoder windows (768 floats each) -> unit projections, absent windows dropped.

    ``weight`` is the flat row-major [128 x 768] ``project_weight`` of the bundle."""
    rows = [weight[r * EMBED_DIM : (r + 1) * EMBED_DIM] for r in range(PROJECTED)]
    out = []
    for v in vectors:
        v = [f32(x) for x in v]
        norm = f32(math.sqrt(math.fsum(x * x for x in v)))
        if not (math.isfinite(norm) and norm > EPS):
            continue
        unit = [f32(x / norm) for x in v]
        raw = [f32(dot(row, unit) + b) for row, b in zip(rows, bias, strict=True)]
        rnorm = f32(math.sqrt(math.fsum(x * x for x in raw)))
        if not (math.isfinite(rnorm) and rnorm > EPS):
            continue
        out.append([f32(x / rnorm) for x in raw])
    return out


def maxsim_v2(a, b, wa=None, wb=None):
    """``sci_ml::maxsim::maxsim_v2(a, b, wa, wb)``: 8 f32 values or None. The runtime
    calls it without weights; weights only mirror the Rust contract's unit test."""
    if not a or not b:
        return None

    def mean(rows, weights):
        if weights is None:
            return math.fsum(s for s, _ in rows) / len(rows)
        if len(weights) != len(rows):
            return None
        total = mass = 0.0
        for (s, _), w in zip(rows, weights, strict=True):
            w = float(f32(w))
            if not math.isfinite(w) or w <= 0:
                return None
            total += s * w
            mass += w
        return total / mass

    def unit(rows):
        out = []
        for row in rows:
            norm = math.sqrt(math.fsum(x * x for x in row))
            if not (math.isfinite(norm) and norm > EPS):
                return None
            out.append([x / norm for x in row])
        return out

    a, b = unit(a), unit(b)
    if a is None or b is None:
        return None
    left = [(0.0, 0)] * len(a)
    right = [(0.0, 0)] * len(b)
    for i, x in enumerate(a):
        for j, y in enumerate(b):
            score = min(dot(x, y), 1.0)
            if score > left[i][0]:
                left[i] = (score, j)
            if score > right[j][0]:
                right[j] = (score, i)
    x, y = mean(left, wa), mean(right, wb)
    if x is None or y is None:
        return None
    scores = sorted([s for s, _ in left] + [s for s, _ in right])
    n = len(scores)
    mutual = sum(1 for i, (s, j) in enumerate(left) if s > 0 and right[j][1] == i)
    values = [
        x,
        y,
        min(x, y),
        max(x, y),
        0.0 if x + y == 0 else 2 * x * y / (x + y),
        scores[-(-n // 10) - 1],
        scores[-(-9 * n // 10) - 1],
        2 * mutual / n,
    ]
    return [f32(v) for v in values]


def _mean(p):
    return [f32(math.fsum(col) / len(p)) for col in zip(*p, strict=True)]


def unit_mean(p):
    """``features.rs::mean``: f64 mean cast to f32, then f32 L2 normalization."""
    m = _mean(p)
    norm = f32(math.sqrt(math.fsum(x * x for x in m)))
    if not (math.isfinite(norm) and norm > EPS):
        return None
    return [f32(x / norm) for x in m]


def pair_block(pa, pb):
    """(x[0:264], valid[0:264], modalities[0:2]) of two sides' projected windows,
    in Rust's (possibly reversed) order, or None when Rust leaves the block absent."""
    stats = maxsim_v2(pa, pb)
    if stats is None:
        return None
    x = [0.0] * PAIR_BLOCK
    valid = [0.0] * PAIR_BLOCK
    mods = [0.0, 1.0]
    x[256:264] = stats
    valid[256:264] = [1.0] * 8
    ma, mb = unit_mean(pa), unit_mean(pb)
    if ma is not None and mb is not None:
        x[0:128] = [f32(abs(u - v)) for u, v in zip(ma, mb, strict=True)]
        x[128:256] = [f32(u * v) for u, v in zip(ma, mb, strict=True)]
        valid[0:256] = [1.0] * 256
        mods[0] = 1.0
    return x, valid, mods


def pooled_chunks(p):
    """``pooled[128:256]`` of a function's projected windows, None when there is none."""
    return _mean(p) if p else None


# ---- packed windows --------------------------------------------------------------------

_HALF = struct.Struct("<768e")


def half_vector(raw):
    """One stored FP16 window (1 536 bytes) as 768 floats."""
    return list(_HALF.unpack(raw))


class Projector:
    """Memoized projections of packed windows under one frozen ``project`` layer.

    ``fetch(entry)`` returns the 768D windows of one packed side entry."""

    def __init__(self, fetch, weight, bias):
        self.fetch = fetch
        self.weight, self.bias = list(map(float, weight)), list(map(float, bias))
        self.cache = {}

    def __call__(self, entry):
        if not entry:
            return None
        key = (entry[0], entry[1])
        if key not in self.cache:
            self.cache[key] = project(self.fetch(entry), self.weight, self.bias) or None
        return self.cache[key]


def dup_blocks(index, reversed_flags, projector):
    """Per dup row: (x264, valid264, mods2) exactly as Rust serves them, or None."""
    out = []
    for entries, rev in zip(index, reversed_flags, strict=True):
        a, b = (projector(entries[0]), projector(entries[1])) if entries else (None, None)
        if a is None or b is None:
            out.append(None)
            continue
        out.append(pair_block(b, a) if rev else pair_block(a, b))
    return out


def perf_chunks(index, projector):
    """Per perf row: pooled[128:256] or None when no window exists."""
    return [pooled_chunks(projector(entries[0]) if entries else None) for entries in index]


def apply_dup_block(row, block):
    """Patch one packed dup row [x 328 | valid 328 | mods 8 | span 16 | span valid 16]."""
    if block is not None:
        x, valid, mods = block
        row[0:264] = x
        row[328 : 328 + 264] = valid
        row[656:658] = mods
    return row


def apply_chunks(ctx_row, chunks):
    """Patch one packed perf context row [context 8 | valid 8]: embeddings_present."""
    if chunks is not None:
        ctx_row[6] = 1.0
        ctx_row[8 + 6] = 1.0
    return ctx_row


# ---- tokenizer windows and store records ---------------------------------------------


def windows(n_tokens, width=WIDTH):
    """Token ranges of ``models_v2.windows`` (and of ``EmbeddingStore::windows``)."""
    ranges = []
    for start in range(0, n_tokens, 3 * width // 4):
        end = min(start + width, n_tokens)
        ranges.append((start, end))
        if end == n_tokens:
            break
    return ranges


def plan(n_tokens, full_max=FULL_MAX_TOKENS, width=WIDTH):
    """Token ranges encoded for one text: the whole text, or 128-token windows."""
    if 0 < n_tokens <= full_max:
        return [(0, n_tokens)]
    return windows(n_tokens, width)


def byte_boundaries(text, offsets):
    """UTF-8 byte boundaries ``[0, start(token 1), ..., start(token n-1), len]`` from the
    character ``offset_mapping`` of a fast tokenizer, or None when they are not strictly
    increasing character boundaries (Rust would refuse them)."""
    if not offsets:
        return None
    cum = [0]
    for ch in text:
        cum.append(cum[-1] + len(ch.encode()))
    out = [0] + [cum[s] for s, _ in offsets[1:]] + [cum[-1]]
    if any(a >= b for a, b in zip(out, out[1:], strict=False)):
        return None
    return out


def window_texts(text, boundaries, width=WIDTH):
    """The exact substrings Rust looks up for a text with ``token_boundaries``."""
    data = text.encode()
    n = len(boundaries) - 1
    return [data[boundaries[s] : boundaries[e]].decode() for s, e in windows(n, width)]


# ---- BLAKE3 (EmbeddingStore::text_digest) --------------------------------------------

_IV = (
    0x6A09E667,
    0xBB67AE85,
    0x3C6EF372,
    0xA54FF53A,
    0x510E527F,
    0x9B05688C,
    0x1F83D9AB,
    0x5BE0CD19,
)
_PERM = (2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)
_CHUNK_START, _CHUNK_END, _PARENT, _ROOT = 1, 2, 4, 8
_M = 0xFFFFFFFF


def _g(s, a, b, c, d, x, y):
    s[a] = (s[a] + s[b] + x) & _M
    v = s[d] ^ s[a]
    s[d] = ((v >> 16) | (v << 16)) & _M
    s[c] = (s[c] + s[d]) & _M
    v = s[b] ^ s[c]
    s[b] = ((v >> 12) | (v << 20)) & _M
    s[a] = (s[a] + s[b] + y) & _M
    v = s[d] ^ s[a]
    s[d] = ((v >> 8) | (v << 24)) & _M
    s[c] = (s[c] + s[d]) & _M
    v = s[b] ^ s[c]
    s[b] = ((v >> 7) | (v << 25)) & _M


def _compress(cv, block, counter, length, flags):
    m = list(block)
    s = [*cv, *_IV[:4], counter & _M, (counter >> 32) & _M, length, flags]
    for r in range(7):
        _g(s, 0, 4, 8, 12, m[0], m[1])
        _g(s, 1, 5, 9, 13, m[2], m[3])
        _g(s, 2, 6, 10, 14, m[4], m[5])
        _g(s, 3, 7, 11, 15, m[6], m[7])
        _g(s, 0, 5, 10, 15, m[8], m[9])
        _g(s, 1, 6, 11, 12, m[10], m[11])
        _g(s, 2, 7, 8, 13, m[12], m[13])
        _g(s, 3, 4, 9, 14, m[14], m[15])
        if r < 6:
            m = [m[i] for i in _PERM]
    return [s[i] ^ s[i + 8] for i in range(8)] + [s[i + 8] ^ cv[i] for i in range(8)]


def _words(block):
    block = block.ljust(64, b"\0")
    return [int.from_bytes(block[i : i + 4], "little") for i in range(0, 64, 4)]


def _chunk(data, counter):
    """(cv-input state, last block words, last block length, flags) of one 1 KiB chunk."""
    cv = list(_IV)
    blocks = [data[i : i + 64] for i in range(0, len(data), 64)] or [b""]
    for i, block in enumerate(blocks[:-1]):
        flags = _CHUNK_START if i == 0 else 0
        cv = _compress(cv, _words(block), counter, 64, flags)[:8]
    last = blocks[-1]
    flags = _CHUNK_END | (_CHUNK_START if len(blocks) == 1 else 0)
    return cv, _words(last), counter, len(last), flags


def blake3_py(data):
    """Pure-Python BLAKE3 (reference algorithm, 32-byte output). Slow but dependency
    free; ``blake3_hex`` prefers the permissive ``blake3`` wheel when it is installed."""
    chunks = [data[i : i + 1024] for i in range(0, len(data), 1024)] or [b""]
    if len(chunks) == 1:
        cv, block, counter, length, flags = _chunk(chunks[0], 0)
        out = _compress(cv, block, counter, length, flags | _ROOT)[:8]
        return b"".join(w.to_bytes(4, "little") for w in out)
    stack = []
    for index, chunk in enumerate(chunks):
        cv, block, counter, length, flags = _chunk(chunk, index)
        if index == len(chunks) - 1:
            node = (cv, block, counter, length, flags)
            # Merge with the stack from the right; the last merge is the root.
            while stack:
                left = stack.pop()
                right = _compress(*node)[:8]
                node = (list(_IV), left + right, 0, 64, _PARENT)
            out = _compress(*node[:4], node[4] | _ROOT)[:8]
            return b"".join(w.to_bytes(4, "little") for w in out)
        cv_out = _compress(cv, block, counter, length, flags)[:8]
        total = index + 1
        while total & 1 == 0:
            left = stack.pop()
            cv_out = _compress(list(_IV), left + cv_out, 0, 64, _PARENT)[:8]
            total >>= 1
        stack.append(cv_out)
    raise AssertionError("unreachable")


def blake3_hex(text):
    data = text.encode() if isinstance(text, str) else bytes(text)
    try:
        import blake3  # noqa: PLC0415  (CC0-1.0 OR Apache-2.0 wheel, optional)

        return blake3.blake3(data).hexdigest()
    except ImportError:
        return blake3_py(data).hex()


# ---- sci-embeddings/1 writer --------------------------------------------------------


def write_store(path, encoder_sha256, vectors, token_boundaries=None):
    """``{"format":"sci-embeddings/1",...}`` then one ``{"digest","embedding"}`` per text.

    ``vectors``: {exact text: 768 floats}. The first vector of a digest is kept (two
    windows with the same text are the same tokens), ``token_boundaries``: {text: [...]}
    for texts encoded as windows only."""
    import re

    if not re.fullmatch("[0-9a-f]{64}", encoder_sha256 or ""):
        raise ValueError("encoder_sha256")
    header = dict(format=FORMAT, encoder_sha256=encoder_sha256, dim=EMBED_DIM)
    bounds = {}
    for text, b in (token_boundaries or {}).items():
        n = len(text.encode())
        if not (len(b) > WIDTH + 1 and b[0] == 0 and b[-1] == n):
            raise ValueError("token_boundaries")
        if any(x >= y for x, y in zip(b, b[1:], strict=False)):
            raise ValueError("token_boundaries order")
        bounds[blake3_hex(text)] = list(map(int, b))
    if bounds:
        header["token_boundaries"] = dict(sorted(bounds.items()))
    seen = set()
    path = Path(path)
    tmp = path.with_name(path.name + ".tmp")
    with open(tmp, "w") as fh:
        fh.write(json.dumps(header, separators=(",", ":")) + "\n")
        for text, vector in vectors.items():
            digest = blake3_hex(text)
            if digest in seen:
                continue
            values = [f32(float(v)) for v in vector]
            if len(values) != EMBED_DIM or not all(math.isfinite(v) for v in values):
                raise ValueError("embedding")
            seen.add(digest)
            fh.write(json.dumps(dict(digest=digest, embedding=values)) + "\n")
    os.replace(tmp, path)
    return dict(path=str(path), vectors=len(seen), token_boundaries=len(bounds))
