#!/usr/bin/env python3

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CARGO_COMMAND = re.compile(r"\bcargo\s+(?:build|test|clippy|nextest|mutants|fuzz)\b")
WORKFLOW_INCREMENTAL = re.compile(r"(?m)^env:\s*(?:\n(?:  |\s{4,})[^\n]*)*?\n  CARGO_INCREMENTAL:\s*[\"']?0[\"']?\s*$")


def cargo_workflow_errors(text, path):
    if not CARGO_COMMAND.search(text):
        return []
    if not WORKFLOW_INCREMENTAL.search(text):
        return [f"{path}: one-shot cargo workflow commands must run with CARGO_INCREMENTAL=0"]
    return []


def shell_policy_errors(text, path):
    errors = []
    if re.search(r"\brm\s+(?:-[A-Za-z]*r[A-Za-z]*\s+)?(?:['\"]?)(?:\./)?target(?:/|\s|;|$)", text):
        errors.append(f"{path}: do not broad-delete the canonical target directory")
    for line_number, line in enumerate(text.splitlines(), 1):
        if "cargo clean" in line and "--dry-run" not in line:
            errors.append(f"{path}:{line_number}: cargo clean outside a dry run is not encoded as lease-aware cleanup")
    if 'CARGO_TARGET_DIR="$work/target"' in text:
        if not re.search(r"work=\"\$\(mktemp -d\)\"", text):
            errors.append(f"{path}: temporary candidate target must be owned by a mktemp work directory")
        if "trap " not in text or 'rm -rf "$work"' not in text:
            errors.append(f"{path}: temporary candidate target must be removed with its mktemp work directory")
    return errors


def check(root=ROOT):
    errors = []
    config_path = root / ".cargo/config.toml"
    config = config_path.read_text(encoding="utf-8")
    if not re.search(r"(?m)^target-dir\s*=\s*[\"']target[\"']\s*$", config):
        errors.append(".cargo/config.toml: canonical development target must be exactly target")
    for path in sorted((root / ".github/workflows").glob("*.yml")):
        errors.extend(cargo_workflow_errors(path.read_text(encoding="utf-8"), path.relative_to(root)))
    for directory in (root / "scripts", root / "verification"):
        for path in sorted(directory.rglob("*")):
            if path.is_file() and path.suffix in {".sh", ".py"} and path.name != "check_cargo_target_policy.py":
                errors.extend(shell_policy_errors(path.read_text(encoding="utf-8", errors="replace"), path.relative_to(root)))
    return errors


def main():
    errors = check()
    if not errors:
        print("cargo target policy: ok")
        return 0
    for error in errors:
        print(error, file=sys.stderr)
    print(f"cargo target policy: {len(errors)} violation(s)", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
