"""Build the high-quality offline model pack from the app's pinned catalog."""
from __future__ import annotations

import hashlib
import io
import re
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EXPECTED = {"FULL": ("CohereLabs", "cohere-transcribe-2.0", 5),
            "LARGE": ("Qwen", "Qwen3-ASR-1.7B", 8)}
TOTAL_BYTES = 9_001_337_022
PART_SIZE = 1800 * 1024 * 1024
PREFIX = "Dueting-High.tar."


def catalog():
    text = (ROOT / "native/speech/src/catalog.rs").read_text(encoding="utf-8")
    entries = {}
    sources = ["Dueting · high · v2.0.0-preview.1", "",
               "Unmodified original files. See LICENSE.txt (Apache-2.0)."]
    pattern = (r'Asset\s*\{\s*name:\s*"([^"]+)",\s*bytes:\s*(\d+),'
               r'\s*sha256:\s*"([a-f0-9]{64})",?\s*\}')
    for symbol, (owner, model, count) in EXPECTED.items():
        block = text.split(f"const {symbol}: Model = Model {{", 1)[1].split("};", 1)[0]
        if f'owner: "{owner}"' not in block or f'name: "{model}"' not in block:
            raise ValueError("Unexpected model in catalog")
        rev = re.search(r'revision:\s*"([0-9a-f]{40})"', block).group(1)
        url = f"https://huggingface.co/{owner}/{model}"
        sources += ["", f"{owner}/{model}", f"{url}/tree/{rev}"]
        rows = re.findall(pattern, block)
        if len(rows) != count or block.count("Asset {") != count:
            raise ValueError("Catalog format or file count changed")
        for name, size, digest in rows:
            if not re.fullmatch(r'(?:alignment_tokenizer/)?[A-Za-z0-9_-][A-Za-z0-9_.-]*', name):
                raise ValueError("Unsafe path")
            path = f"Models/{model}/{name}"
            entries[path] = (int(size), digest, f"{url}/resolve/{rev}/{name}")
    if len(entries) != 13 or sum(row[0] for row in entries.values()) != TOTAL_BYTES:
        raise ValueError("Wrong model set")
    return entries, ("\n".join(sources) + "\n").encode()


def hash_stream(fp):
    sha = hashlib.sha256()
    for chunk in iter(lambda: fp.read(2**20), b""):
        sha.update(chunk)
    return sha.hexdigest()


def download(url, target, size):
    # Neither the signed redirect URL nor any token goes into the log.
    subprocess.run(["curl", "-q", "-fsSL", "--proto", "=https", "--retry", "4",
                    "--retry-all-errors", "--connect-timeout", "20", "--max-filesize", str(max(1048576, size + 1)),
                    "--speed-time", "120", "--speed-limit", "1024",
                    "--output", str(target), url], check=True)


def add(archive, name, size, fp):
    item = tarfile.TarInfo(name)
    item.size, item.mode, item.mtime = size, 0o644, 0
    archive.addfile(item, fp)


def build(out, entries, sources, license_data, fetch=download):
    out.mkdir(exist_ok=False)
    sums = "".join(f"{digest}  {path}\n" for path, (_, digest, _) in entries.items()).encode()
    extra = {"Dueting-High.sha256": sums, "SOURCES.txt": sources, "LICENSE.txt": license_data}
    expected = {path: (size, digest) for path, (size, digest, _) in entries.items()}
    expected.update({path: (len(data), hashlib.sha256(data).hexdigest()) for path, data in extra.items()})
    # One temporary file at a time. Store the largest files first for low peak disk usage.
    with tempfile.TemporaryDirectory(dir=out.parent) as tmp, subprocess.Popen(
            ["split", "-a", "3", "--numeric-suffixes=1", "-b", str(PART_SIZE),
             "-", str(out / PREFIX)], stdin=subprocess.PIPE) as split:
        with split.stdin, tarfile.open(fileobj=split.stdin, mode="w|", format=tarfile.USTAR_FORMAT,
                                        bufsize=1024 * 1024) as archive:
            for path, data in extra.items():
                add(archive, path, len(data), io.BytesIO(data))
            for path, (size, digest, url) in sorted(entries.items(), key=lambda pair: -pair[1][0]):
                print("Fetching", path, size, flush=True)
                temp = Path(tmp) / "download"
                fetch(url, temp, size)
                with temp.open("rb") as fp:
                    if temp.stat().st_size != size or hash_stream(fp) != digest:
                        raise ValueError(f"Integrity check failed for {path}")
                    print("SHA-256 OK", path, flush=True)
                    fp.seek(0)
                    add(archive, path, size, fp)
                temp.unlink()
        if split.wait():
            raise RuntimeError("Could not split the archive")
    parts = sorted(out.glob(PREFIX + "*"))
    if len(parts) != 5 or any(not 0 < p.stat().st_size <= PART_SIZE for p in parts):
        raise ValueError("Unexpected part count or size")
    # Read back the exact concatenated release parts without unpacking 9 GB on disk.
    with subprocess.Popen(["cat", *parts], stdout=subprocess.PIPE) as cat:
        with tarfile.open(fileobj=cat.stdout, mode="r|", bufsize=1024 * 1024) as archive:
            for item in archive:
                if not item.isfile() or item.name not in expected:
                    raise ValueError("Unexpected archive entry")
                if (item.size, hash_stream(archive.extractfile(item))) != expected.pop(item.name):
                    raise ValueError(f"Bad archive entry {item.name}")
        cat.stdout.read()
        if cat.wait() or expected:
            raise ValueError("Incomplete archive")
    for name, data in extra.items():
        (out / name).write_bytes(data)
    with (out / "SHA256SUMS.txt").open("w", encoding="ascii") as checks:
        for part in parts:
            with part.open("rb") as fp:
                print(f"{hash_stream(fp)}  {part.name}", file=checks)
    print(f"Reassembled and verified {len(entries)} models/support files in {len(parts)} parts.")


if __name__ == "__main__":
    license_data = Path("/usr/share/common-licenses/Apache-2.0").read_bytes()
    if b"Apache License" not in license_data or b"END OF TERMS AND CONDITIONS" not in license_data:
        raise ValueError("Missing license")
    build(Path(sys.argv[1]), *catalog(), license_data)
