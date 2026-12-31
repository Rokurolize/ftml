#!/usr/bin/env python3
"""Bless one AST fixture by regenerating it with FTML and checking it against frozen PHP."""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_PHP_REPO = Path("/home/roku/src/Rokurolize/wikidot-php-reference")
_CANONICAL_HEAVY_BUILD = Path("~/.local/state/orchestrator/tools/heavy-build.sh").expanduser()
_LEGACY_HEAVY_BUILD = Path("~/.local/state/wikijump/muse-bhl/tools/heavy-build.sh").expanduser()
HEAVY_BUILD = _CANONICAL_HEAVY_BUILD if _CANONICAL_HEAVY_BUILD.is_file() else _LEGACY_HEAVY_BUILD

try:
    from scripts.refcorr_diff import normalize_html
except ImportError:
    try:
        from refcorr_diff import normalize_html
    except ImportError:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        from refcorr_diff import normalize_html


def _result_text(proc, attr: str) -> str:
    value = getattr(proc, attr, "")
    if isinstance(value, str):
        return value
    if isinstance(value, bytes):
        return value.decode("utf-8", "replace")
    return ""


def _result_returncode(proc) -> int:
    value = getattr(proc, "returncode", 0)
    return value if isinstance(value, int) else 0


def _heavy_build_prefix() -> list[str]:
    return [str(HEAVY_BUILD)] if HEAVY_BUILD.is_file() else []


def _loader_text(path: Path) -> str:
    text = path.read_bytes().decode("utf-8")
    if text.endswith("\n"):
        text = text[:-1]
    return text


def _is_relative_to(path: Path, parent: Path) -> bool:
    try:
        path.relative_to(parent)
    except ValueError:
        return False
    return True


def fixture_test_name(unit_dir: Path, root: Path = ROOT) -> str:
    resolved = unit_dir.resolve()
    test_root = (root / "test").resolve()
    if _is_relative_to(resolved, test_root):
        parts = resolved.relative_to(test_root).parts
        if len(parts) >= 2:
            return "/".join(parts[:2])
        if parts:
            return parts[0]
    parts = resolved.parts
    if len(parts) >= 2:
        return "/".join(parts[-2:])
    return resolved.name


def resolve_fixture(
    fixture_arg: str | Path, root: Path = ROOT
) -> tuple[list[Path], str]:
    raw = Path(fixture_arg).expanduser()
    if raw.is_absolute():
        candidates = [raw]
    else:
        candidates = [Path.cwd() / raw, root / raw, root / "test" / raw]
    chosen: Path | None = None
    for candidate in candidates:
        resolved = candidate.resolve()
        if resolved.exists():
            chosen = resolved
            break
    if chosen is None:
        chosen = candidates[-1].resolve()
    if chosen.is_file():
        chosen = chosen.parent
    test_root = (root / "test").resolve()
    inside_test = _is_relative_to(chosen, test_root)
    if inside_test:
        rel_parts = chosen.relative_to(test_root).parts
    else:
        rel_parts = chosen.parts
    if chosen.is_dir() and not (chosen / "input.ftml").is_file():
        if chosen == test_root:
            units: list[Path] = []
            for group in sorted((p for p in chosen.iterdir() if p.is_dir()), key=lambda p: p.name):
                for unit in sorted((p for p in group.iterdir() if p.is_dir()), key=lambda p: p.name):
                    if (unit / "input.ftml").is_file():
                        units.append(unit)
            return units, ""
        subunits = [
            entry
            for entry in sorted(chosen.iterdir(), key=lambda p: p.name)
            if entry.is_dir() and (entry / "input.ftml").is_file()
        ] if chosen.is_dir() else []
        if subunits:
            if inside_test and rel_parts:
                return subunits, f"{rel_parts[0]}/"
            return subunits, f"{chosen.name}/"
    if inside_test and len(rel_parts) == 1:
        return [chosen], f"{rel_parts[0]}/"
    if inside_test and len(rel_parts) >= 2:
        return [chosen], "/".join(rel_parts[:2])
    if not inside_test and len(rel_parts) >= 2:
        return [chosen], "/".join(rel_parts[-2:])
    if rel_parts:
        return [chosen], f"{rel_parts[0]}/"
    return [chosen], ""


def snapshot_fixture_files(unit_dirs: list[Path]) -> dict[Path, bytes]:
    snapshot: dict[Path, bytes] = {}
    for unit_dir in unit_dirs:
        if not unit_dir.is_dir():
            continue
        for entry in sorted(unit_dir.iterdir(), key=lambda p: p.name):
            if entry.is_file():
                snapshot[entry] = entry.read_bytes()
    return snapshot


def restore_fixture_files(
    unit_dirs: list[Path], snapshot: dict[Path, bytes]
) -> None:
    for unit_dir in unit_dirs:
        if not unit_dir.is_dir():
            continue
        for entry in list(unit_dir.iterdir()):
            if entry.is_file() and entry not in snapshot:
                entry.unlink()
    for path, data in snapshot.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)


def run_php_batch(
    php_repo: Path, cases: list[tuple[str, str]], env: dict[str, str]
) -> dict[str, str]:
    batch_php = php_repo / "harness" / "batch.php"
    if not batch_php.is_file():
        raise FileNotFoundError(f"frozen PHP harness not found: {batch_php}")
    payload = "".join(
        json.dumps({"id": case_id, "source": source}, ensure_ascii=False) + "\n"
        for case_id, source in cases
    )
    proc = subprocess.run(
        ["php", str(batch_php), "render"],
        input=payload,
        text=True,
        capture_output=True,
        env=env,
    )
    if _result_returncode(proc) != 0:
        detail = _result_text(proc, "stderr").strip() or _result_text(proc, "stdout").strip()
        raise RuntimeError(f"frozen PHP harness failed: {detail}")
    out: dict[str, str] = {}
    for line in _result_text(proc, "stdout").splitlines():
        if not line.strip():
            continue
        row = json.loads(line)
        row_id = row.get("id")
        if row_id is None:
            continue
        if row.get("error"):
            raise RuntimeError(f"frozen PHP render failed for {row_id}: {row['error']}")
        out[str(row_id)] = row.get("output") or ""
    return out


def _short_repr(text: str, limit: int = 2000) -> str:
    rendered = repr(text)
    if len(rendered) <= limit:
        return rendered
    return rendered[:limit] + "..."


def verify_against_php(
    unit_dirs: list[Path],
    php_repo: Path,
    env: dict[str, str],
    strict: bool = False,
    root: Path = ROOT,
) -> tuple[bool, list[str]]:
    cases: list[tuple[str, str]] = []
    for unit_dir in unit_dirs:
        cases.append(
            (fixture_test_name(unit_dir, root=root), _loader_text(unit_dir / "input.ftml"))
        )
    php_out = run_php_batch(php_repo, cases, env)
    ok = True
    messages: list[str] = []
    for case_id, _source in cases:
        unit_dir = next(
            unit for unit in unit_dirs if fixture_test_name(unit, root=root) == case_id
        )
        wikidot_path = unit_dir / "wikidot.html"
        if not wikidot_path.is_file():
            ok = False
            messages.append(f"{case_id}: wikidot.html is missing after the update run")
            continue
        blessed = _loader_text(wikidot_path)
        expected = php_out.get(case_id, "")
        if strict:
            matches = blessed == expected
        else:
            matches = blessed == expected or normalize_html(blessed) == normalize_html(expected)
        if not matches:
            ok = False
            messages.append(
                f"{case_id}: wikidot.html does not match frozen PHP\n"
                f"  blessed: {_short_repr(blessed)}\n"
                f"  php:     {_short_repr(expected)}"
            )
    return ok, messages


def bless_ast_fixture(
    fixture_dir: str | Path,
    php_repo: Path = DEFAULT_PHP_REPO,
    strict: bool = False,
    test_filter: str | None = None,
    root: Path = ROOT,
) -> int:
    unit_dirs, fixture_filter = resolve_fixture(fixture_dir, root=root)
    if test_filter is not None:
        fixture_filter = test_filter
    invalid = [
        unit_dir
        for unit_dir in unit_dirs
        if not unit_dir.is_dir() or not (unit_dir / "input.ftml").is_file()
    ]
    if not unit_dirs or invalid:
        for unit_dir in invalid or unit_dirs:
            print(f"bless_ast_fixture: fixture has no input.ftml: {unit_dir}", file=sys.stderr)
        return 2
    env = os.environ.copy()
    env["FTML_UPDATE_TESTS"] = "1"
    if fixture_filter:
        env["FTML_ONLY_TESTS"] = fixture_filter
    else:
        env.pop("FTML_ONLY_TESTS", None)
    env["OFFLINE_LOCK"] = "1"
    env["WIKIDOT_LIVE_DISABLED"] = "1"
    env.pop("CARGO_TARGET_DIR", None)
    env.setdefault("CARGO_INCREMENTAL", "0")
    snapshot = snapshot_fixture_files(unit_dirs)
    for unit_dir in unit_dirs:
        wikidot_path = unit_dir / "wikidot.html"
        if not wikidot_path.exists():
            wikidot_path.write_bytes(b"")
    cmd = [
        *_heavy_build_prefix(),
        "cargo",
        "test",
        "--lib",
        "test::ast::ast",
        "--",
    ]
    if fixture_filter:
        cmd.append(fixture_filter)
    proc = subprocess.run(
        cmd, cwd=root, env=env, text=True, capture_output=True
    )
    combined = _result_text(proc, "stdout") + _result_text(proc, "stderr")
    if combined:
        sys.stderr.write(combined if combined.endswith("\n") else combined + "\n")
    returncode = _result_returncode(proc)
    update_marker = "FTML_UPDATE_TESTS" in combined or "UPDATE MODE" in combined
    if returncode != 0 and not update_marker:
        restore_fixture_files(unit_dirs, snapshot)
        print(
            "bless_ast_fixture: cargo update failed; restored the fixture without blessing",
            file=sys.stderr,
        )
        return 1
    try:
        ok, messages = verify_against_php(
            unit_dirs, php_repo, env, strict=strict, root=root
        )
    except Exception as error:
        restore_fixture_files(unit_dirs, snapshot)
        print(
            f"bless_ast_fixture: refusing to bless: {error}; restored the fixture",
            file=sys.stderr,
        )
        return 1
    if not ok:
        restore_fixture_files(unit_dirs, snapshot)
        for message in messages:
            print(message, file=sys.stderr)
        print(
            "bless_ast_fixture: refusing to bless on mismatch; restored the fixture",
            file=sys.stderr,
        )
        return 1
    label = fixture_filter or ", ".join(
        fixture_test_name(unit_dir, root=root) for unit_dir in unit_dirs
    )
    print(
        f"Blessed {label}: wikidot.html matches frozen PHP "
        f"({len(unit_dirs)} fixture(s))"
    )
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture_dir", help="AST fixture directory, e.g. test/code/basic")
    parser.add_argument("--php-repo", type=Path, default=DEFAULT_PHP_REPO)
    parser.add_argument(
        "--strict",
        "--exact",
        dest="strict",
        action="store_true",
        help="Require byte-exact wikidot.html match with frozen PHP",
    )
    parser.add_argument(
        "--filter",
        "--test-filter",
        dest="test_filter",
        default=None,
        help="Override the FTML_ONLY_TESTS filter derived from fixture_dir",
    )
    args = parser.parse_args(argv)
    return bless_ast_fixture(
        args.fixture_dir,
        php_repo=args.php_repo,
        strict=args.strict,
        test_filter=args.test_filter,
    )


if __name__ == "__main__":
    sys.exit(main())
