#!/usr/bin/env python3
"""Fetch and verify the model files and native build dependencies."""

import hashlib
import platform
import shutil
import subprocess
import sys
import tempfile
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / ".assets"
ORT_VERSION = "1.31.0"
PROTOC_VERSION = "33.5"
NATIVE_ASSETS = {
    ("Linux", "x86_64"): (
        "linux-x64",
        "linux-x86_64",
        "24e58fb231d50306ee28491f33a170301e99540f7e29ca461e0e80fd1239f8d1",
        "f1eaf29c22dae30e003834dfa72476bb344216dbc4d6b6ad7bf56bf771ebe75a",
    ),
    ("Darwin", "arm64"): (
        "osx-arm64",
        "osx-aarch_64",
        "7084c6482e3bb416a33fe2162ba566711773b842e6953bf6cb181647b9ef57c0",
        "af472f2134f487fea0aece3a81d6b02be3134c3460d7adc18ebf72e2d039dd38",
    ),
}


def checksum(path):
    sha256 = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            sha256.update(block)
    return sha256.hexdigest()


def fetch(path, url, sha256):
    if path.is_file() and checksum(path) == sha256:
        print(f"Verified {path.name}", flush=True)
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as download:
        temporary = Path(download.name)
    try:
        print(f"Fetching {path.name}", flush=True)
        subprocess.run(
            ["curl", "-fsSL", "--retry", "3", "--output", str(temporary), url],
            check=True,
        )
        if checksum(temporary) != sha256:
            raise ValueError(f"SHA-256 mismatch for {url}")
        temporary.replace(path)
    finally:
        temporary.unlink(missing_ok=True)


def setup_native(ort_platform, protoc_platform, protoc_hash, ort_hash):
    archives = ASSETS / "archives"
    protoc = f"protoc-{PROTOC_VERSION}-{protoc_platform}.zip"
    fetch(
        archives / protoc,
        f"https://github.com/protocolbuffers/protobuf/releases/download/v{PROTOC_VERSION}/{protoc}",
        protoc_hash,
    )
    with zipfile.ZipFile(archives / protoc) as archive:
        archive.extractall(ASSETS / "protoc")
    (ASSETS / "protoc/bin/protoc").chmod(0o755)

    ort = f"onnxruntime-{ort_platform}-static_lib-{ORT_VERSION}"
    if ort_platform == "linux-x64":
        ort += "-glibc2_24"
    archive_path = archives / f"{ort}.zip"
    fetch(
        archive_path,
        f"https://github.com/csukuangfj/onnxruntime-libs/releases/download/v{ORT_VERSION}/{ort}.zip",
        ort_hash,
    )
    library = ASSETS / "onnxruntime/libonnxruntime.a"
    library.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive_path) as archive:
        with archive.open(f"{ort}/lib/libonnxruntime.a") as source, library.open("wb") as dest:
            shutil.copyfileobj(source, dest)


def main():
    host = (platform.system(), platform.machine())
    if host not in NATIVE_ASSETS:
        sys.exit("Build with native Python on Linux x86-64 or Apple Silicon macOS.")

    assets = []
    for line in (ROOT / "scripts/models.tsv").read_text().splitlines():
        if line and not line.startswith("#"):
            local, repository, revision, remote, digest = line.split()
            url = f"https://huggingface.co/{repository}/resolve/{revision}/{remote}?download=true"
            assets.append((ASSETS / local, url, digest))

    with ThreadPoolExecutor(max_workers=4) as pool:
        jobs = [pool.submit(setup_native, *NATIVE_ASSETS[host])]
        jobs.extend(pool.submit(fetch, *asset) for asset in assets)
        for job in jobs:
            job.result()


if __name__ == "__main__":
    main()
