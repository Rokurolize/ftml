#!/usr/bin/env python3
"""Diff conformance/refcorrNNN suites between wikidot-php-reference and FTML."""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_PHP_REPO = Path("/home/roku/src/Rokurolize/wikidot-php-reference")
CASE_SCHEMA = "wikijump_syntax_differential.syntax_case.v1"
REFCORR_DIR_RE = re.compile(r"^conformance/(refcorr(\d+))$")
BIBCITE_ID_RE = re.compile(r'id="bibcite-(\d+)-[0-9a-f-]+"')


def normalize_html(html: str) -> str:
    """Normalize benign inter-tag whitespace and random bibcite IDs."""
    s = html.replace("\r\n", "\n").strip()
    s = BIBCITE_ID_RE.sub(r'id="bibcite-\1-ID"', s)
    s = re.sub(r">\s+<", "><", s)
    s = re.sub(r"\n+(</(?:li|td|th|div|p|ul|ol|blockquote)>)", r"\1", s)
    s = re.sub(r"(<(?:li|td|th|div|p|ul|ol|blockquote)[^>]*>)\n+", r"\1", s)
    s = re.sub(r"<br />\n", "<br />", s)
    s = re.sub(r"\n<(ul|ol|p|div|table|blockquote)\b", r"<\1", s)
    s = re.sub(r"</(ul|ol|p|div|table|blockquote)>\n", r"</\1>", s)
    return s


def git_show(repo: Path, ref: str, rel_path: str) -> str:
    return subprocess.check_output(
        ["git", "-C", str(repo), "show", f"{ref}:{rel_path}"],
        text=True,
        stderr=subprocess.PIPE,
    )


def discover_modern_suites(repo: Path, ref: str) -> list[str]:
    out = subprocess.check_output(
        ["git", "-C", str(repo), "ls-tree", "-r", "--name-only", ref, "conformance"],
        text=True,
    )
    has_cases: set[str] = set()
    has_expected: set[str] = set()
    for line in out.splitlines():
        parts = line.split("/")
        if len(parts) == 3 and parts[0] == "conformance":
            suite, fname = parts[1], parts[2]
            if REFCORR_DIR_RE.match(f"conformance/{suite}"):
                if fname == "cases.jsonl":
                    has_cases.add(suite)
                elif fname == "expected.json":
                    has_expected.add(suite)
    suites = has_cases & has_expected
    return sorted(suites, key=lambda name: int(name.removeprefix("refcorr")))


def load_suite(repo: Path, ref: str, suite: str) -> tuple[list[dict], dict[str, str]]:
    cases_raw = git_show(repo, ref, f"conformance/{suite}/cases.jsonl")
    expected_raw = git_show(repo, ref, f"conformance/{suite}/expected.json")
    cases = [json.loads(line) for line in cases_raw.splitlines() if line.strip()]
    exp_obj = json.loads(expected_raw)
    expected: dict[str, str] = {}
    if isinstance(exp_obj, dict):
        for cid, val in exp_obj.items():
            if isinstance(val, dict):
                expected[cid] = (
                    val.get("html")
                    or val.get("expected_html")
                    or val.get("live_html")
                    or val.get("output")
                    or ""
                )
            elif isinstance(val, str):
                expected[cid] = val
    return cases, expected


def build_env() -> dict[str, str]:
    env = os.environ.copy()
    cargo_bin = str(Path.home() / ".cargo" / "bin")
    if cargo_bin not in env.get("PATH", "").split(os.pathsep):
        env["PATH"] = f"{cargo_bin}{os.pathsep}{env.get('PATH', '')}"
    env["OFFLINE_LOCK"] = "1"
    env["WIKIDOT_LIVE_DISABLED"] = "1"
    if not env.get("RUSTC_WRAPPER") and shutil.which("sccache", path=env["PATH"]):
        env["RUSTC_WRAPPER"] = "sccache"
        env.setdefault("CARGO_INCREMENTAL", "0")
    if "-fuse-ld=" not in env.get("RUSTFLAGS", ""):
        if shutil.which("mold", path=env["PATH"]):
            env["RUSTFLAGS"] = (env.get("RUSTFLAGS", "") + " -C link-arg=-fuse-ld=mold").strip()
        elif shutil.which("ld.lld", path=env["PATH"]) and shutil.which("clang", path=env["PATH"]):
            env["RUSTFLAGS"] = (env.get("RUSTFLAGS", "") + " -C link-arg=-fuse-ld=lld").strip()
    return env


def ensure_ftml_binary(profile: str, explicit_bin: Path | None, env: dict[str, str]) -> Path:
    if explicit_bin is not None:
        return explicit_bin
    target_dir = Path(env.get("CARGO_TARGET_DIR") or (ROOT / "target"))
    profile_dir = "debug" if profile == "dev" else profile
    bin_path = target_dir / profile_dir / "examples" / "render_html_jsonl"
    cmd = ["cargo", "build", "--example", "render_html_jsonl"]
    if profile != "dev":
        cmd.extend(["--profile", profile])
    subprocess.run(cmd, cwd=ROOT, env=env, check=True, stdout=sys.stderr)
    return bin_path


def run_ftml(bin_path: Path, cases: list[dict], env: dict[str, str]) -> dict[str, str]:
    payload = "\n".join(
        json.dumps(
            {
                "schema": CASE_SCHEMA,
                "case_id": c["id"],
                "source": c["source"],
                "title": c["id"],
                "layout": "wikidot",
            },
            ensure_ascii=False,
        )
        for c in cases
    ) + "\n"
    proc = subprocess.run(
        [str(bin_path), "--html-only"],
        input=payload,
        text=True,
        capture_output=True,
        env=env,
        check=True,
    )
    out: dict[str, str] = {}
    for line in proc.stdout.split("\n"):
        if not line.strip():
            continue
        row = json.loads(line)
        out[row["case_id"]] = row.get("html", "")
    return out


def run_php_live(repo: Path, ref: str, cases: list[dict], env: dict[str, str]) -> dict[str, str]:
    head = subprocess.check_output(
        ["git", "-C", str(repo), "rev-parse", "HEAD"], text=True
    ).strip()
    target = subprocess.check_output(
        ["git", "-C", str(repo), "rev-parse", ref], text=True
    ).strip()
    payload = "\n".join(json.dumps(c, ensure_ascii=False) for c in cases) + "\n"
    if head == target:
        batch_php = repo / "harness" / "batch.php"
        proc = subprocess.run(
            ["php", str(batch_php), "render"],
            input=payload,
            text=True,
            capture_output=True,
            env=env,
            check=True,
        )
    else:
        with tempfile.TemporaryDirectory(prefix="refcorr_php_") as tmp:
            archive = subprocess.Popen(
                ["git", "-C", str(repo), "archive", target], stdout=subprocess.PIPE
            )
            subprocess.run(["tar", "-x", "-C", tmp], stdin=archive.stdout, check=True)
            assert archive.stdout is not None
            archive.stdout.close()
            if archive.wait() != 0:
                raise RuntimeError("git archive failed")
            proc = subprocess.run(
                ["php", f"{tmp}/harness/batch.php", "render"],
                input=payload,
                text=True,
                capture_output=True,
                env=env,
                check=True,
            )
    out: dict[str, str] = {}
    for line in proc.stdout.split("\n"):
        if not line.strip():
            continue
        row = json.loads(line)
        out[row["id"]] = row.get("output", "")
    return out


def rust_escape(s: str) -> str:
    return json.dumps(s, ensure_ascii=False)


def emit_rust_test(suite: str, cases: list[dict], ftml_out: dict[str, str]) -> str:
    lines = [
        "#[test]",
        f"fn wikidot_{suite}_parity() {{",
        "    let cases: &[(&str, &str, &str)] = &[",
    ]
    for c in cases:
        cid = c["id"]
        lines.append(
            f"        ({rust_escape(cid)}, {rust_escape(c['source'])}, {rust_escape(ftml_out.get(cid, ''))}),"
        )
    lines.extend(
        [
            "    ];",
            "    for (id, source, expected) in cases {",
            "        assert_eq!(render_wikidot(source), *expected, \"case {id}\");",
            "    }",
            "}",
        ]
    )
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--suite", action="append", default=[], help="Suite name (e.g. refcorr214)")
    parser.add_argument("--all-modern", action="store_true", help="Run all modern conformance/refcorr* suites")
    parser.add_argument("--php-repo", type=Path, default=DEFAULT_PHP_REPO)
    parser.add_argument("--ref", default="origin/main", help="Git ref in wikidot-php-reference")
    parser.add_argument("--php-live", action="store_true", help="Also verify against live PHP batch.php")
    parser.add_argument("--profile", default="probe", help="Cargo profile for render_html_jsonl (default: probe)")
    parser.add_argument("--ftml-bin", type=Path, default=None, help="Prebuilt render_html_jsonl binary")
    parser.add_argument("--strict", action="store_true", help="Require raw byte-exact HTML match")
    parser.add_argument("--only-diffs", action="store_true", help="Print only mismatching cases")
    parser.add_argument("--emit-rust", action="store_true", help="Emit Rust table-driven test snippet")
    args = parser.parse_args(argv)

    suites = list(args.suite)
    if args.all_modern:
        suites.extend(discover_modern_suites(args.php_repo, args.ref))
    if not suites:
        parser.error("pass at least one --suite or --all-modern")

    env = build_env()
    t0 = time.monotonic()
    ftml_bin = ensure_ftml_binary(args.profile, args.ftml_bin, env)
    build_ms = (time.monotonic() - t0) * 1000.0

    total_cases = total_exact = total_norm = total_diff = total_php_diff = 0
    t_run = time.monotonic()
    for suite in suites:
        cases, expected = load_suite(args.php_repo, args.ref, suite)
        ftml_out = run_ftml(ftml_bin, cases, env)
        php_out = run_php_live(args.php_repo, args.ref, cases, env) if args.php_live else None
        s_exact = s_norm = s_diff = s_php_diff = 0
        for c in cases:
            cid = c["id"]
            exp = expected.get(cid, "")
            act = ftml_out.get(cid, "")
            if php_out is not None and php_out.get(cid, "") != exp:
                s_php_diff += 1
            exact = act == exp
            norm = exact or (not args.strict and normalize_html(act) == normalize_html(exp))
            if exact:
                s_exact += 1
            elif norm:
                s_norm += 1
            else:
                s_diff += 1
            if not norm or not args.only_diffs:
                tag = "EXACT" if exact else ("NORM" if norm else "DIFF")
                if not args.only_diffs or tag == "DIFF":
                    print(f"[{tag}] {suite}/{cid}")
                    if tag == "DIFF":
                        print(f"  FTML: {act!r}")
                        print(f"  EXP : {exp!r}")
        total_cases += len(cases)
        total_exact += s_exact
        total_norm += s_norm
        total_diff += s_diff
        total_php_diff += s_php_diff
        php_note = f", php_live_diffs={s_php_diff}" if php_out is not None else ""
        print(
            f"Suite {suite}: {s_exact + s_norm}/{len(cases)} match "
            f"(exact={s_exact}, norm={s_norm}, diff={s_diff}{php_note})"
        )
        if args.emit_rust:
            print("\n" + emit_rust_test(suite, cases, ftml_out) + "\n")

    run_ms = (time.monotonic() - t_run) * 1000.0
    print(
        f"TOTAL: {total_exact + total_norm}/{total_cases} match "
        f"(exact={total_exact}, norm={total_norm}, diff={total_diff}, "
        f"build={build_ms:.0f}ms, run={run_ms:.0f}ms)"
    )
    return 1 if (total_diff > 0 or total_php_diff > 0) else 0


if __name__ == "__main__":
    sys.exit(main())
