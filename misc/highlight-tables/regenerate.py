#!/usr/bin/env python3

import argparse
import filecmp
import hashlib
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

import codegen as C

ROOT = Path(__file__).resolve().parents[2]
PARSE_TABLES = Path(__file__).with_name("parse_tables.py")
EMIT_TABLES = Path(__file__).with_name("emit_tables.py")
DEFAULT_OUT = ROOT / "src/render/html/element/highlight_tables.rs"


def archive_sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as archive:
        for chunk in iter(lambda: archive.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def download_archive(path):
    with urllib.request.urlopen(C.UPSTREAM_ARCHIVE_URL) as response, open(path, "wb") as output:
        output.write(response.read())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    with tempfile.TemporaryDirectory() as temporary_dir:
        temporary = Path(temporary_dir)
        archive = args.archive
        if archive is None:
            archive = temporary / "upstream.tar.gz"
            download_archive(archive)
        digest = archive_sha256(archive)
        if digest != C.UPSTREAM_ARCHIVE_SHA256:
            raise SystemExit(
                f"upstream archive sha256 mismatch: got {digest}, expected {C.UPSTREAM_ARCHIVE_SHA256}"
            )

        extracted = temporary / "extracted"
        extracted.mkdir()
        with tarfile.open(archive) as tar:
            tar.extractall(extracted, filter="data")
        upstream = extracted / f"Text_Highlighter-{C.UPSTREAM_COMMIT}" / "Highlighter"
        tables = temporary / "tables"
        for language in C.LANGS:
            subprocess.run(
                [sys.executable, str(PARSE_TABLES), language, str(upstream / f"{language}.php"), str(tables)],
                check=True,
                stdout=subprocess.DEVNULL,
            )

        generated = temporary / "highlight_tables.rs" if args.check else args.out
        subprocess.run(
            [sys.executable, str(EMIT_TABLES), "--tables-dir", str(tables), "--out", str(generated)],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        if args.check:
            if not filecmp.cmp(generated, args.out, shallow=False):
                raise SystemExit(f"{args.out} is not current; run misc/highlight-tables/regenerate.py")
            print(f"{args.out} is current")
        else:
            print(f"wrote {args.out}")


if __name__ == "__main__":
    main()
