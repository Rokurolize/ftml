#!/usr/bin/env python3
import argparse
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def load_manifest():
    return json.loads((ROOT / "scripts/verification-checks.json").read_text())


def read_paths(path):
    data = Path(path).read_bytes()
    separator = b"\0" if b"\0" in data else b"\n"
    return [part.decode().rstrip("\r") for part in data.split(separator) if part]


INFRASTRUCTURE = {
    "scripts/verification-checks.json",
    "scripts/select_verification_checks.py",
    "scripts/run_selected_verification.py",
    "scripts/select_verification_checks_test.py",
}


def select(paths):
    checks = []
    proofs = []
    infrastructure = any(path in INFRASTRUCTURE for path in paths)
    manifest = load_manifest()
    formal_directories = [directory for check in manifest["checks"] for directory in check["formalDirs"]]
    shared = any(
        path.startswith("verification/render/") and not any(path.startswith(directory) for directory in formal_directories)
        for path in paths
    )
    for check in manifest["checks"]:
        normal = infrastructure or any(path in check["paths"] for path in paths)
        proof = any(any(path.startswith(directory) for directory in check["formalDirs"]) for path in paths)
        proof = proof or check.get("skill") in paths
        proof = proof or shared
        if normal or proof:
            checks.append(check["id"])
        if proof:
            proofs.append(check["id"])
    return {"checks": checks, "proofs": proofs}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--paths-file", required=True)
    args = parser.parse_args()
    print(json.dumps(select(read_paths(args.paths_file)), separators=(",", ":")))


if __name__ == "__main__":
    main()
