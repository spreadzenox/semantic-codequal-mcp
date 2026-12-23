"""Streaming F2/2 extraction through the prebuilt Rust example. No cargo, no network.

Reads the Parquet Zstd shards and Zstd blob packs written by ``sci_data_v2`` under
``<root>/{dup_v2,perf_v2}`` in batches of 128 rows, sends one JSONL request per row
to a long-lived ``extract_features`` process and returns exactly the ABI v2 vectors:
``pair[328]``, ``modalities[8]``, ``span[16]`` per view for ``dup_v2`` and
``site[32]`` rows (with their ``site_spans`` in blob coordinates), ``context[8]`` plus
an optional loop/call/allocation graph for ``perf_v2``. R0 views, critically missing
views and opaque dominants are emitted with every value at zero and ``valid = 0``.
Nothing is imputed.
"""

import ast
import hashlib
import io
import os
import selectors
import sqlite3
import subprocess
import tempfile
import warnings
from collections import OrderedDict, defaultdict
from contextlib import closing, suppress
from pathlib import Path

from . import abi_v2 as abi


def _parse(source):
    """``ast.parse`` without the SyntaxWarnings of the corpus' invalid escapes."""
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", SyntaxWarning)
        return ast.parse(source)


ROOT = Path(__file__).resolve().parents[2]
EXTRACTORS = (
    "target/release/examples/extract_features",
    "target/debug/examples/extract_features",
)
SCI = ("target/release/sci",)
GRAPH_STREAM = (
    "target/release/examples/graph_stream",
    "target/debug/examples/graph_stream",
)
HOST_RAM_BYTES = 2 * 2**30
BATCH = 128
PACK_MAX_BYTES = 256 * 2**20
SCOPES = (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef, ast.Lambda, ast.GeneratorExp)

# Facts removed by sci_data_v2.schema.build_resolution_views and the F2/2 columns
# they feed. A fact outside this table masks the whole view (fail closed).
REMOVED = {
    "types_annotations": ("types", ()),
    "appels_builtins_dynamiques": (
        "dispatch",
        "effects",
        ("external_jaccard", "external_conflict"),
    ),
}


SITE_SPAN_KEYS = ("site_id", "start_byte", "end_byte", "start_line", "end_line", "call_path_key")


class BridgeError(ValueError):
    """One row could not be extracted. The caller decides whether to drop it."""


def find_binary(candidates=EXTRACTORS, override=None, env="SCI_EXTRACT_FEATURES"):
    for path in [override, os.environ.get(env) if env else None]:
        if path:
            path = Path(path)
            abi.require(path.is_file() and os.access(path, os.X_OK), f"binary {path}")
            return path
    for rel in candidates:
        path = ROOT / rel
        if path.is_file() and os.access(path, os.X_OK):
            return path
    raise FileNotFoundError(f"no prebuilt binary among {candidates}")


_DIGESTS = {}


def binary_sha256(path):
    """SHA-256 of an executable's bytes, memoized on (path, size, mtime_ns)."""
    path = Path(path).resolve()
    st = path.stat()
    key = (str(path), st.st_size, st.st_mtime_ns)
    if key not in _DIGESTS:
        h = hashlib.sha256()
        with open(path, "rb") as fh:
            for block in iter(lambda: fh.read(1 << 20), b""):
                h.update(block)
        _DIGESTS[key] = h.hexdigest()
    return _DIGESTS[key]


def toolchain_digests(extractor=None, graph_stream=None, sci=None):
    """{name: sha256} of the Rust binaries whose outputs the feature caches hold.

    ``extract_features`` is required (an explicit path that is not an executable fails);
    ``graph_stream`` only counts when it is compiled; ``sci`` only when passed."""
    out = dict(extract_features=binary_sha256(find_binary(override=extractor)))
    with suppress(FileNotFoundError):
        out["graph_stream"] = binary_sha256(
            find_binary(GRAPH_STREAM, graph_stream, "SCI_GRAPH_STREAM")
        )
    if sci is not None:
        out["sci"] = binary_sha256(sci)
    return out


def cache_namespace(digests):
    """Short stable tag of a set of binary digests, part of every feature cache key."""
    text = ",".join(f"{k}={v}" for k, v in sorted(digests.items()))
    return hashlib.sha256(text.encode()).hexdigest()[:16]


def parse_line(line):
    """Validate one ``extract_features`` JSONL answer against the closed F2/2 shapes."""
    row = abi.loads(line)
    expected = [
        "abi",
        "version",
        "reversed",
        "pair",
        "modalities",
        "span",
        "site",
        "context",
        "site_spans",
    ]
    # W5D extractors add the static runtime ``opaque_dominant`` rule (sci-cost + no
    # admissible site); older binaries omit it and ``perf_record`` falls back.
    runtime = ["sci_cost_opaque", "opaque_dominant"]
    abi.keys(row, expected + runtime * ("opaque_dominant" in row))
    abi.require(all(type(row.get(k, False)) is bool for k in runtime), "opaque_dominant")
    abi.require(row["abi"] == 2 and row["version"] == "F2/2", "Rust ABI")
    abi.require(type(row["reversed"]) is bool, "reversed")

    def vector(x, n):
        return type(x) is list and len(x) == n and all(v is None or abi.number(v) for v in x)

    for name in ("pair", "span", "context"):
        abi.require(vector(row[name], abi.DIMENSIONS[name]), name)
    abi.require(
        vector(row["modalities"], 8) and all(v in (0, 1) for v in row["modalities"]), "modalities"
    )
    abi.require(type(row["site"]) is list and all(vector(s, 32) for s in row["site"]), "site")
    spans = row["site_spans"]
    abi.require(type(spans) is list and len(spans) == len(row["site"]), "site_spans")
    for span in spans:
        abi.keys(span, SITE_SPAN_KEYS)
        ints = [span[k] for k in ("start_byte", "end_byte", "start_line", "end_line")]
        abi.require(all(type(v) is int and v >= 0 for v in ints), "site span")
        abi.require(ints[0] <= ints[1] and 1 <= ints[2] <= ints[3], "site span order")
        abi.require(type(span["site_id"]) is str and span["site_id"], "site_id")
        abi.require(type(span["call_path_key"]) is str, "call_path_key")
    abi.require(len({s["site_id"] for s in spans}) == len(spans), "duplicate site_id")
    return row


def absolute_site_spans(spans, raw, offset):
    """Site spans of an extracted function (source starts at ``offset`` in the blob)
    moved to blob bytes and 1-based blob lines."""
    lines = raw[:offset].count(b"\n")
    return [
        dict(
            s,
            start_byte=offset + s["start_byte"],
            end_byte=offset + s["end_byte"],
            start_line=lines + s["start_line"],
            end_line=lines + s["end_line"],
        )
        for s in spans
    ]


def encode(name, values, features=None, *, masked=False):
    """Nullable row to (x, valid). ``masked`` is the R0 / opaque rule: zeros, valid 0."""
    n = abi.DIMENSIONS[name]
    abi.require(len(values) == n, name)
    if masked:
        return [0.0] * n, [0] * n
    if features is not None:
        return abi.normalize(features, name, values)
    return [0.0 if v is None else float(v) for v in values], [int(v is not None) for v in values]


def _drop(names, markers):
    return {i for i, k in enumerate(names) if any(m in k for m in markers)}


def view_masks(view):
    """Indices to null for a dup view, or None when the whole view is null."""
    if view["r"] == 0 or view["critical_missing"]:
        return None
    pair, span, mods = set(), set(), set()
    for fact in view["removed"]:
        if fact not in REMOVED:
            return None
        *markers, span_names = REMOVED[fact]
        pair |= _drop(abi.NAMES["pair"], markers)
        span |= {abi.NAMES["span"].index(k) for k in span_names}
        mods |= {i for i, k in enumerate(abi.ORDERS["modalities"]) if k in markers}
    return pair, span, mods


def dup_view(rust, view, features=None):
    masks = view_masks(view)
    if masks is None:
        pair, pair_valid = encode("pair", rust["pair"], masked=True)
        span, span_valid = encode("span", rust["span"], masked=True)
        return dict(
            r=view["r"],
            pair=pair,
            pair_valid=pair_valid,
            modalities=[0] * 8,
            span=span,
            span_valid=span_valid,
            masked=True,
        )
    drop_pair, drop_span, drop_mods = masks
    raw_pair = [None if i in drop_pair else v for i, v in enumerate(rust["pair"])]
    raw_span = [None if i in drop_span else v for i, v in enumerate(rust["span"])]
    pair, pair_valid = encode("pair", raw_pair, features)
    span, span_valid = encode("span", raw_span, features)
    mods = [0 if i in drop_mods else int(v) for i, v in enumerate(rust["modalities"])]
    return dict(
        r=view["r"],
        pair=pair,
        pair_valid=pair_valid,
        modalities=mods,
        span=span,
        span_valid=span_valid,
        masked=False,
    )


def perf_record(rust, opaque, features=None):
    """Opaque dominant on either axis nulls every site and the context."""
    dominant = any(opaque)
    sites = [encode("site", s, features, masked=dominant) for s in rust["site"]]
    context = encode("context", rust["context"], features, masked=dominant)
    return dict(site=sites, context=context, masked=dominant)


def function_ids(source, starts):
    """Match tree-sitter pre-order scope ids: module is 0, scopes numbered in source order."""
    lines = _offsets(source.encode())
    try:
        tree = _parse(source)
    except SyntaxError as exc:
        raise BridgeError("unparsable source") from exc

    def offset(node):
        return lines[node.lineno - 1] + node.col_offset

    scopes = sorted({offset(n) for n in ast.walk(tree) if isinstance(n, SCOPES)})
    defs = {}
    for node in ast.walk(tree):
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            defs[offset(node)] = offset(node)
            for deco in node.decorator_list[:1]:
                defs[offset(deco) - 1] = offset(node)
    ids = []
    for start in starts:
        key = defs.get(start)
        if key is None:
            raise BridgeError("function start does not match a definition")
        ids.append(scopes.index(key) + 1)
    return ids


class BlobStore:
    """Verified reads of loose blobs and Zstd packs, LRU bounded in host memory."""

    def __init__(self, root, cache_bytes=256 * 2**20):
        self.root = Path(root).resolve()
        uri = (self.root / "index.sqlite").as_uri() + "?mode=ro"
        self.db = sqlite3.connect(uri, uri=True)
        cache = os.getenv("SCI_V2_SOURCE_CACHE")
        self.sources = (
            sqlite3.connect(Path(cache).resolve().as_uri() + "?mode=ro", uri=True)
            if cache
            else None
        )
        self.cache = OrderedDict()
        self.cache_bytes = cache_bytes
        self.used = 0

    def close(self):
        if self.sources:
            self.sources.close()
        self.db.close()

    def _inside(self, relative):
        path = (self.root / relative).resolve()
        abi.require(path.is_relative_to(self.root) and path.is_file(), "blob path")
        return path

    def _pack(self, relative):
        if relative in self.cache:
            self.cache.move_to_end(relative)
            return self.cache[relative]
        import zstandard

        blobs = {}
        size = 0
        with (
            self._inside(relative).open("rb") as fh,
            io.BufferedReader(zstandard.ZstdDecompressor().stream_reader(fh)) as stream,
        ):
            while header := stream.readline(100):
                key, n = header.decode("ascii").split()
                n = int(n)
                size += n
                abi.require(n >= 0 and size <= PACK_MAX_BYTES, "pack size")
                body = stream.read(n)
                abi.require(len(body) == n, "truncated blob")
                blobs[key] = body
        while self.cache and self.used + size > self.cache_bytes:
            _, old = self.cache.popitem(last=False)
            self.used -= sum(map(len, old.values()))
        self.cache[relative] = blobs
        self.used += size
        return blobs

    def get(self, digest):
        abi.sha(digest)
        if self.sources:
            hit = self.sources.execute("select body from sources where sha=?", (digest,)).fetchone()
            if hit:
                abi.require(hashlib.sha256(hit[0]).hexdigest() == digest, "blob integrity")
                return hit[0]
        loose = self.root / "blobs/sha256" / digest[:2] / digest
        if loose.is_file():
            body = self._inside(loose.relative_to(self.root)).read_bytes()
        else:
            row = self.db.execute("select pack from blobs where sha=?", (digest,)).fetchone()
            abi.require(row is not None, "missing blob")
            body = self._pack(row[0]).get(digest)
            abi.require(body is not None, "missing blob")
        abi.require(hashlib.sha256(body).hexdigest() == digest, "blob integrity")
        return body


def prefetch_sources(root, dataset, split, cache=None):
    """Copy the blobs of one split into ``SCI_V2_SOURCE_CACHE``, one Zstd pack at a time.

    An accelerator only: rows are read in shard order, so their blobs hit random packs
    and the LRU decompresses whole packs again and again. Callers run it inside the
    stage that may open ``split``. Returns the number of blobs added."""
    cache = cache or os.getenv("SCI_V2_SOURCE_CACHE")
    if not cache:
        return 0
    shas = set()
    for rows in iter_rows(root, dataset, split):
        for row in rows:
            for side in [row["left"], row["right"]] if dataset == "dup_v2" else [row]:
                shas.add(side["blob"])
    dst = sqlite3.connect(cache)
    try:
        dst.execute("create table if not exists sources(sha text primary key, body blob)")
        shas -= {sha for (sha,) in dst.execute("select sha from sources")}
        store = BlobStore(root, cache_bytes=0)
        try:
            packs = defaultdict(list)
            for sha in shas:
                row = store.db.execute("select pack from blobs where sha=?", (sha,)).fetchone()
                packs[row[0] if row else None].append(sha)
            for pack, items in sorted(packs.items(), key=lambda kv: str(kv[0])):
                blobs = store._pack(pack) if pack is not None else {}
                store.cache.clear()
                store.used = 0
                with dst:
                    for sha in items:
                        body = blobs[sha] if pack is not None else store.get(sha)
                        abi.require(hashlib.sha256(body).hexdigest() == sha, "blob integrity")
                        dst.execute("insert or ignore into sources values (?, ?)", (sha, body))
        finally:
            store.close()
    finally:
        dst.close()
    return len(shas)


def shard_digests(root, dataset):
    path = Path(root) / dataset / "manifest.json"
    if not path.is_file():
        return {}
    return {s["path"]: s["sha256"] for s in abi.loads(path.read_bytes()).get("shards", ())}


def iter_rows(root, dataset, split, *, batch_size=BATCH, keep=None, verify=True):
    """Yield lists of parsed payload rows, one bounded batch at a time."""
    import pyarrow.parquet as pq

    from sci_ml_jobs.manifest import sha256_file

    abi.require(dataset in ("dup_v2", "perf_v2"), "dataset")
    root = Path(root)
    folder = root / dataset / split
    abi.require(not folder.is_symlink() and not folder.parent.is_symlink(), "split path")
    digests = shard_digests(root, dataset) if verify else {}
    shards = sorted(folder.glob("shard-*.parquet"))
    abi.require(shards, f"shards {dataset}/{split}")
    for shard in shards:
        abi.require(not shard.is_symlink(), "shard")
        expected = digests.get(f"{dataset}/{split}/{shard.name}")
        abi.require(not digests or expected == sha256_file(shard), "shard digest")
        with pq.ParquetFile(shard) as file:
            for batch in file.iter_batches(batch_size=batch_size, columns=["split", "payload"]):
                abi.require(set(batch.column("split").to_pylist()) <= {split}, "mixed splits")
                rows = []
                for value in batch.column("payload").to_pylist():
                    row = abi.loads(value)
                    abi.require(row["split"] == split, "payload split")
                    if keep is None or keep(row):
                        rows.append(row)
                if rows:
                    yield rows


class Extractor:
    """One prebuilt ``extract_features`` process, one request in, one line out."""

    def __init__(self, binary=None, timeout=60):
        self.binary = Path(binary) if binary else find_binary()
        self.timeout = timeout
        self.proc = None
        self.sha256 = binary_sha256(self.binary)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def close(self):
        if self.proc:
            self.proc.stdin.close()
            try:
                self.proc.wait(5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
            self.proc = None

    def __call__(self, request):
        if self.proc is None or self.proc.poll() is not None:
            self.proc = subprocess.Popen(
                [self.binary],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
            )
        try:
            self.proc.stdin.write(abi.dumps(request) + b"\n")
            self.proc.stdin.flush()
        except BrokenPipeError as exc:
            self.close()
            raise BridgeError("extractor exited") from exc
        with selectors.DefaultSelector() as sel:
            sel.register(self.proc.stdout, selectors.EVENT_READ)
            if not sel.select(self.timeout):
                self.proc.kill()
                self.close()
                raise BridgeError("extractor timeout")
        line = self.proc.stdout.readline()
        if not line:
            # The example returns Err on the first invalid request and exits.
            self.close()
            raise BridgeError("extractor rejected the request")
        return parse_line(line)


def _offsets(data):
    lines = [0]
    for line in data.splitlines(keepends=True):
        lines.append(lines[-1] + len(line))
    return lines


def enclosing_function(raw, lo, hi):
    """Innermost definition holding a perf region, decorators included."""
    try:
        tree = _parse(raw)
    except (SyntaxError, ValueError) as exc:
        raise BridgeError("unparsable blob") from exc
    lines = _offsets(raw)
    if lo == 0 and hi == len(raw):
        # v2.1 whole-file examples include imports, a module docstring and
        # trailing whitespace. Only a unique top-level function is unambiguous.
        defs = [n for n in tree.body if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))]
        if len(defs) == 1:
            node = defs[0]
            return (
                lines[node.lineno - 1] + node.col_offset,
                lines[node.end_lineno - 1] + node.end_col_offset,
            )
    best = None
    for node in ast.walk(tree):
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            first = node.decorator_list[0] if node.decorator_list else node
            start = lines[first.lineno - 1] + first.col_offset - bool(node.decorator_list)
            end = lines[node.end_lineno - 1] + node.end_col_offset
            if start <= lo and hi <= end and (best is None or start > best[0]):
                best = (start, end)
    if best is None:
        raise BridgeError("region outside any function")
    return best


def _side(store, side):
    raw = store.get(side["blob"])
    lo, hi = side["region"]["start_byte"], side["region"]["end_byte"]
    if lo == 0 and hi == len(raw):
        start, end = lo, hi = enclosing_function(raw, lo, hi)
    elif "function" in side:
        start, end = side["function"]["start_byte"], side["function"]["end_byte"]
    else:
        start, end = enclosing_function(raw, lo, hi)
    abi.require(0 <= start <= lo < hi <= end <= len(raw), "span")
    try:
        code = raw[start:end].decode()
    except UnicodeDecodeError as exc:
        raise BridgeError("non UTF-8 function") from exc
    return (side["blob"], start, end), code, (lo - start, hi - start)


def import_prefix(raw, start):
    """Top-level ``import`` / ``from ... import`` statements of a blob before ``start``.

    A perf function lifted out of its module loses the imports that resolve its calls
    (``from bisect import bisect_right``): without them sci-cost sees an opaque call and
    the runtime ``opaque_dominant`` fires on a perfectly analyzable function. The prefix
    is the exact source of those statements, one per line, then a blank line."""
    try:
        tree = _parse(raw)
    except (SyntaxError, ValueError):
        return ""
    lines = _offsets(raw)
    parts = []
    for node in tree.body:
        if not isinstance(node, (ast.Import, ast.ImportFrom)):
            continue
        a = lines[node.lineno - 1] + node.col_offset
        b = lines[node.end_lineno - 1] + node.end_col_offset
        if b > start:
            break
        try:
            parts.append(raw[a:b].decode())
        except UnicodeDecodeError:
            continue
    return "".join(p + "\n" for p in parts) + "\n" if parts else ""


def unprefixed_site_spans(spans, prefix):
    """Site spans of a prefixed request moved back to the function's own source."""
    n, lines = len(prefix.encode()), prefix.count("\n")
    out = []
    for s in spans:
        abi.require(s["start_byte"] >= n, "site span inside the import prefix")
        out.append(
            dict(
                s,
                start_byte=s["start_byte"] - n,
                end_byte=s["end_byte"] - n,
                start_line=s["start_line"] - lines,
                end_line=s["end_line"] - lines,
            )
        )
    return out


def request(store, sides, *, with_prefix=False):
    """Join distinct functions with a blank line, keep exact UTF-8 regions.

    A single side (perf_v2) keeps the module's top-level imports above the function
    (``import_prefix``); spans are shifted by the prefix bytes. ``with_prefix`` also
    returns that prefix, needed to move ``site_spans`` back to blob coordinates."""
    parts = [_side(store, s) for s in sides]
    prefix = ""
    if len(parts) == 1:
        (blob, start, _), _, _ = parts[0]
        prefix = import_prefix(store.get(blob), start)
    keys, codes, starts = [], [], []
    for key, code, _ in parts:
        if key not in keys:
            starts.append(len(prefix.encode()) + sum(len(c.encode()) + 2 for c in codes))
            keys.append(key)
            codes.append(code)
    source = prefix + "\n\n".join(codes) + "\n"
    ids = function_ids(source, starts)
    functions, spans = [], []
    for key, _, (lo, hi) in parts:
        i = keys.index(key)
        functions.append(ids[i])
        spans.append([starts[i] + lo, starts[i] + hi])
    if len(parts) == 1:
        functions *= 2
        spans *= 2
    req = dict(source=source, functions=functions, spans=spans)
    return (req, codes, prefix) if with_prefix else (req, codes)


def inspect_graph(sci, code, timeout=30):
    """Instruction PDG from ``sci inspect-semantic-ir``, grouped like the pilot worker."""
    return perf_graph(*inspect_ir(sci, code, timeout))


def inspect_ir(sci, code, timeout=30):
    """Raw (nodes, edges) of one function: [(id, opcode)], [(from, to, kind)]."""
    import json

    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "snippet.py"
        path.write_text(code)
        subprocess.run(["git", "init", "-q"], cwd=tmp, check=True)
        subprocess.run(["git", "add", path.name], cwd=tmp, check=True)
        query = dict(
            repo=".", target=dict(path=path.name, start_byte=0, end_byte=len(code.encode()))
        )
        out = subprocess.run(
            [sci, "--repo-root", tmp, "inspect-semantic-ir", "--input", "-", "--json"],
            input=abi.dumps(query),
            capture_output=True,
            timeout=timeout,
            check=True,
        )
    data = json.loads(out.stdout)["data"]
    return (
        [(v["id"], v["kind"]) for v in data["nodes"]],
        [(e["from"], e["to"], e["kind"]) for e in data["edges"]],
    )


def opcode_tokens(op):
    """Exact opcode tokens: ``py.load_global`` -> {py, load, global}."""
    return set(op.replace("_", ".").split("."))


def relation(op, rel):
    """Group by opcode segment: ``py.literal`` holds the substring ``iter`` but is no loop."""
    parts = op.split(".")
    if rel == "control" or {"iter", "aiter", "async_iter"} & set(parts):
        return "loop"
    if {"call", "call_opaque"} & set(parts):
        return "call"
    if {"comprehension", "generator_expression"} & set(parts) or parts[-2:-1] == ["literal"]:
        return "allocation"
    return "alias" if rel == "memory" else "effect"


def perf_graph(nodes, edges):
    ids = {key: i for i, (key, _) in enumerate(nodes)}
    kinds = [op for _, op in nodes]
    groups = {k: [] for k in ("loop", "call", "allocation", "alias", "effect")}
    for a, b, rel in edges:
        if a in ids and b in ids:
            groups[relation(kinds[ids[b]], rel)].append([ids[a], ids[b]])
    return dict(nodes=kinds, edges=groups)


def stream_features(
    root,
    dataset,
    split,
    *,
    extractor,
    store=None,
    sci=None,
    features=None,
    keep=None,
    batch_size=BATCH,
    with_row=False,
):
    """Yield batches of feature records. Rows the extractor rejects come back fully masked.

    ``with_row`` attaches the payload row (labels included) and the extracted codes for
    adapters that pack training data. Labels never enter the feature vectors.
    """
    abi.require(batch_size * 8 * 2**20 <= HOST_RAM_BYTES, "batch exceeds host RAM bound")
    own = store is None
    store = store or BlobStore(root)
    try:
        for rows in iter_rows(root, dataset, split, batch_size=batch_size, keep=keep):
            out = []
            for row in rows:
                base = dict(id=row["id"], component=row["component"], split=split, error=None)
                if with_row:
                    base["row"] = row
                sides = [row["left"], row["right"]] if dataset == "dup_v2" else [row]
                prefix = ""
                try:
                    req, codes, prefix = request(store, sides, with_prefix=True)
                    rust = extractor(req)
                except BridgeError as exc:
                    rust, codes = None, []
                    base["error"] = str(exc)
                if with_row:
                    base.update(rust=rust, codes=codes)
                if dataset == "dup_v2":
                    empty = dict(pair=[None] * 328, span=[None] * 16, modalities=[0] * 8)
                    views = [
                        dup_view(rust or empty, v if rust else dict(v, r=0), features)
                        for v in row["views"]
                    ]
                    out.append(dict(base, reversed=bool(rust and rust["reversed"]), views=views))
                else:
                    empty = dict(site=[], context=[None] * 8)
                    # Served rule: the runtime ``opaque_dominant`` of the extractor (sci-cost
                    # opacity, opaque or missing sites), never the ground-truth labels.
                    # Extractors before W5D lack it and keep the historical label mask.
                    if rust and "opaque_dominant" in rust:
                        opaque = [rust["opaque_dominant"]] * 2
                    else:
                        opaque = list(row["opaque"]) if rust else [True, True]
                    rec = perf_record(rust or empty, opaque, features)
                    rec["site_spans"] = []
                    if rust:
                        (blob, offset, _), _, _ = _side(store, row)
                        rec["site_spans"] = absolute_site_spans(
                            unprefixed_site_spans(rust["site_spans"], prefix),
                            store.get(blob),
                            offset,
                        )
                    graph = None
                    if sci and rust and not rec["masked"]:
                        graph = inspect_graph(sci, codes[0])
                    out.append(dict(base, opaque=row["opaque"], graph=graph, **rec))
            yield out
    finally:
        if own:
            store.close()


def def_span(raw, start, end):
    """Bytes of the ``function_definition`` (decorators excluded) of the function that
    ``_side`` extracted as ``raw[start:end]``: the span ``sci`` lowers and serves."""
    try:
        tree = _parse(raw)
    except (SyntaxError, ValueError):
        return start, end
    lines = _offsets(raw)
    for node in ast.walk(tree):
        if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            continue
        if lines[node.end_lineno - 1] + node.end_col_offset != end:
            continue
        s = lines[node.lineno - 1] + node.col_offset
        first = node.decorator_list[0] if node.decorator_list else node
        decorated = lines[first.lineno - 1] + first.col_offset - bool(node.decorator_list)
        if start in (s, decorated):
            return s, end
    return start, end


def embed_keys(store, dataset, row):
    """(key, blob, start, end) of the exact texts Rust embeds for one row.

    Dup: the requested regions (``compare-chunks`` projects ``requested_left/right``).
    Perf: the function definition ``estimate-resource-cost`` projects (no decorators)."""
    out = []
    if dataset == "dup_v2":
        for side in (row["left"], row["right"]):
            lo, hi = side["region"]["start_byte"], side["region"]["end_byte"]
            out.append((f"{side['blob']}:{lo}:{hi}", side["blob"], lo, hi))
        return out
    try:
        (blob, start, end), _, _ = _side(store, row)
    except BridgeError:
        return out
    start, end = def_span(store.get(blob), start, end)
    return [(f"{blob}:{start}:{end}", blob, start, end)]


def texts(root, dataset, split, *, keep=None):
    """Distinct function texts for the encoder: ((blob, start, end), code)."""
    with closing(BlobStore(root)) as store:
        for rows in iter_rows(root, dataset, split, keep=keep):
            for row in rows:
                for side in [row["left"], row["right"]] if dataset == "dup_v2" else [row]:
                    try:
                        key, code, _ = _side(store, side)
                    except BridgeError:
                        continue
                    yield key, code
