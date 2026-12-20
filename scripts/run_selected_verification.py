#!/usr/bin/env python3
import argparse
import subprocess
import sys

from select_verification_checks import ROOT, load_manifest, read_paths, select


def run(label, command):
    print(f"=== verification {label}", flush=True)
    result = subprocess.run(command, cwd=ROOT, check=False)
    if result.returncode:
        print(f"verification {label} failed: exit {result.returncode}", file=sys.stderr)
    return result.returncode


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--paths-file", required=True)
    parser.add_argument("--print-selection", action="store_true")
    args = parser.parse_args()
    selection = select(read_paths(args.paths_file))
    print("verification checks: " + (",".join(selection["checks"]) or "(none)"))
    print("verification proofs: " + (",".join(selection["proofs"]) or "(none)"))
    if args.print_selection:
        return 0
    by_id = {check["id"]: check for check in load_manifest()["checks"]}
    failures = []
    for check_id in selection["checks"]:
        if run(check_id, ["bash", by_id[check_id]["script"]]):
            failures.append(check_id)
    for check_id in selection["proofs"]:
        for proof in by_id[check_id]["proofs"]:
            label = f"{check_id} {proof}"
            if run(label, ["bash", by_id[check_id]["script"], proof]):
                failures.append(label)
    if failures:
        print("verification checks failed: " + ", ".join(failures), file=sys.stderr)
        return 1
    print("verification checks: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
