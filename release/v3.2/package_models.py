#!/usr/bin/env python3
"""Package a model directory into the two release archives `sci models install` reads.

    python release/v3.2/package_models.py <model-dir> <out-dir>

`sci-models-depth1.tar.gz` holds `structural/` (a few MB). `sci-models-depth2.tar.gz`
holds `full/` and `encoder/` (about 500 MB). The archives are reproducible: sorted
entries, fixed owner and time. `MODELS-SHA256SUMS` and `MODELS.json` (names, digests,
audit state, licenses) are written next to them. The two archive digests are pinned in
`crates/sci-cli/src/models.rs` (`ARCHIVE_SHA256`): update them when the models change.
"""

from __future__ import annotations

import gzip
import hashlib
import json
import sys
import tarfile
from pathlib import Path

ARCHIVES = {
    "sci-models-depth1.tar.gz": ("structural",),
    "sci-models-depth2.tar.gz": ("full", "encoder"),
}
NOTICE = """The learned heads (structural/, full/) are part of semantic-code-intel and are
licensed MIT OR Apache-2.0.

encoder/ is an ONNX export of nomic-ai/CodeRankEmbed at the revision named in
encoder/encoder.json, with its tokenizer. CodeRankEmbed is distributed by Nomic AI under
the MIT license: https://huggingface.co/nomic-ai/CodeRankEmbed
"""


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def pack(source, parts, target):
    with open(target, "wb") as raw, gzip.GzipFile(fileobj=raw, mode="wb", mtime=0, compresslevel=6) as zipped:
        with tarfile.open(fileobj=zipped, mode="w", format=tarfile.GNU_FORMAT) as archive:
            notice = tarfile.TarInfo("NOTICE")
            data = NOTICE.encode()
            notice.size, notice.mode = len(data), 0o644
            import io

            archive.addfile(notice, io.BytesIO(data))
            for part in parts:
                for path in sorted((source / part).iterdir()):
                    if not path.is_file():
                        raise SystemExit(f"{path} is not a regular file")
                    info = tarfile.TarInfo(f"{part}/{path.name}")
                    info.size, info.mode = path.stat().st_size, 0o644
                    with open(path, "rb") as handle:
                        archive.addfile(info, handle)


def describe(source):
    out = {}
    for part in ("structural", "full"):
        manifest = json.loads((source / part / "manifest.json").read_text())
        calibration = json.loads((source / part / "calibration.json").read_text())
        (route_name, route), = calibration["routes"].items()
        out[part] = {
            "model_name": manifest["model_name"],
            "manifest_sha256": sha256(source / part / "manifest.json"),
            "route": route_name,
            "audit_passed": route["audit_passed"],
            "versus_baseline": route["audit"]["versus_baseline"],
            "encoder_sha256": calibration.get("encoder_sha256"),
            "license": "MIT OR Apache-2.0",
        }
    encoder = json.loads((source / "encoder" / "encoder.json").read_text())
    out["encoder"] = {k: encoder[k] for k in ("checkpoint", "revision", "encoder_sha256", "model_sha256", "license")}
    return out


def main(argv):
    if len(argv) != 3:
        raise SystemExit(__doc__)
    source, out = Path(argv[1]), Path(argv[2])
    out.mkdir(parents=True, exist_ok=True)
    described = describe(source)
    if not all(described[part]["audit_passed"] for part in ("structural", "full")):
        raise SystemExit("refusing to package a bundle whose audit did not pass")
    if described["full"]["encoder_sha256"] != described["encoder"]["encoder_sha256"]:
        raise SystemExit("full/ pins another encoder than encoder/")
    sums = []
    for name, parts in ARCHIVES.items():
        pack(source, parts, out / name)
        sums.append(f"{sha256(out / name)}  {name}")
        print(sums[-1], (out / name).stat().st_size)
    (out / "MODELS.json").write_text(json.dumps(described, indent=1, sort_keys=True) + "\n")
    sums.append(f"{sha256(out / 'MODELS.json')}  MODELS.json")
    (out / "MODELS-SHA256SUMS").write_text("\n".join(sums) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
