#!/usr/bin/env python3
"""Diff conformance/refcorrNNN suites between wikidot-php-reference and FTML."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_PHP_REPO = Path("/home/roku/src/Rokurolize/wikidot-php-reference")
_CANONICAL_HEAVY_BUILD = Path("~/.local/state/orchestrator/tools/heavy-build.sh").expanduser()
_LEGACY_HEAVY_BUILD = Path("~/.local/state/wikijump/muse-bhl/tools/heavy-build.sh").expanduser()
HEAVY_BUILD = _CANONICAL_HEAVY_BUILD if _CANONICAL_HEAVY_BUILD.is_file() else _LEGACY_HEAVY_BUILD
CASE_SCHEMA = "wikijump_syntax_differential.syntax_case.v1"
DEFAULT_MIN_MODERN_SUITE = 124
REFCORR_DIR_RE = re.compile(r"^conformance/(refcorr(\d+))$")
BIBCITE_ID_RE = re.compile(r'id="bibcite-(\d+)-(?:[0-9a-f-]+|SEED)"')
# Live Wikidot captures embed a random per-page numeric seed in bibcite IDs
# (id="bibcite-<seed>-<item>-<hash>"); the reference emits the unseeded form
# (id="bibcite-<item>-<hash>"), which BIBCITE_ID_RE then collapses.
BIBCITE_SEED_ID_RE = re.compile(r'id="bibcite-\d+-(\d+)-[0-9a-f]+"')
# Footnote, footnoteref, bibitem, and equation IDs likewise carry the seed in
# live captures (<name>-<seed>-<item>), while the reference and FTML emit
# either <name>-SEED-<item> or the unseeded <name>-<item>.
SEED_REF_ID_RE = re.compile(
    r'\b(footnoteref|footnote|bibitem|equation)-(?:SEED|\d+)-(\d+)\b'
)
HTML_IFRAME_SLUG_RE = re.compile(r'src="/syntax-differential/html/')
HTML_IFRAME_HASH_RAND_RE = re.compile(
    r'src="(?:/[^"/]+)?/html/([0-9a-f]{40})-\d+"'
)
LOCAL_FILES_PAGE_SLUG_RE = re.compile(r'src="/local--files/[^"/]*/')
HEADING_TOC_ID_RE = re.compile(r'(<h[1-6])\s+id="toc\d+"')
GALLERY_BOX_ID_RE = re.compile(r"gallery-box-\d+")
CDN_JS_RE = re.compile(
    r'https?://[a-z0-9.-]+\.cloudfront\.net/v--[0-9a-f]+(/common--javascript/)'
)
TABVIEW_ID_RE = re.compile(r'id="wiki-tabview-[0-9a-f]+"')
TABVIEW_JS_SRC_RE = re.compile(
    r'<script\b[^>]*src="[^"]*tabview-min\.js"[^>]*></script>'
)
TABVIEW_INIT_SCRIPT_RE = re.compile(
    r"<script\b[^>]*>\s*//<!\[CDATA\[\s*OZONE\.dom\.onDomReady\(.*?YAHOO\.widget\.TabView.*?//\]\]>\s*</script>",
    re.DOTALL,
)
PRINTUSER_HREF_RE = re.compile(
    r'href="https?://www\.wikidot\.com(/user:info/[^"]+)"'
)
PRINTUSER_UID_RE = re.compile(r"WIKIDOT\.page\.listeners\.userInfo\(\d+\)")
EMPTY_INCLUDE_EDIT_LINK_RE = re.compile(
    r'(<p>Included page &quot;&quot; does not exist \(<a href=")//edit/true(">create it now</a>\)</p>)'
)
NEWPAGE_CLASS_RE = re.compile(r'(<a\b[^>]*?)\s+class="newpage"')
TARGET_HREF_ORDER_RE = re.compile(r'<a target="_blank" href="([^"]*)">')
HR_SELF_CLOSING_RE = re.compile(r"<hr\s*/>")
IMG_SELF_CLOSING_RE = re.compile(r"(<img\b[^>]*?)\s*/>")
INTERTAG_WHITESPACE_RE = re.compile(r">\s+<")
CLOSING_TAG_NEWLINE_RE = re.compile(
    r"\n+(</(?:li|td|th|div|p|ul|ol|blockquote)>)"
)
OPEN_TAG_NEWLINE_RE = re.compile(
    r"(<(?:li|td|th|div|p|ul|ol|blockquote)[^>]*>)\n+"
)
BLOCK_OPEN_NEWLINE_RE = re.compile(
    r"\n+(<(?:ul|ol|p|div|table|blockquote|hr|h[1-6])\b)"
)
BLOCK_CLOSE_NEWLINE_RE = re.compile(
    r"(</(?:ul|ol|p|div|table|blockquote|h[1-6])>|<hr>)\n+"
)
# Wikidot/Text_Wiki appends a sequential placeholder token counter (#\ufffd<n>\ufffd)
# inside obfuscated wiki-email spans; counter values vary by preceding token count.
WIKI_EMAIL_PROBE_COUNTER_RE = re.compile(
    '(<span class="wiki-email">[^<#]+)#\ufffd\\d+\ufffd(</span>)'
)
# Existing-page link title fixtures from wikidot-php-reference/harness/ozone-stubs.php
# ($GLOBALS['REF_PAGE_TITLES']).
REF_PAGE_TITLES: dict[str, str] = {
    "muse-probe-r2link-free-exists": "probe exists",
    "muse-probe-r2link-free-exists2": "probe exists2",
    "muse-probe-agy-hunt-title-target": 'Hunt\'s "Title" & <Test>',
}
# Static include fixture bodies from wikidot-php-reference/harness/pages.php
# (ref_page_map()) paired with the link-title fixtures above.
REF_INCLUDE_PAGES: dict[str, str] = {
    "muse-probe-r2link-free-exists": "FREELINK TARGET ONE",
    "muse-probe-r2link-free-exists2": "FREELINK TARGET TWO",
    "muse-probe-agy-hunt-title-target": "Title target",
    "wpr-p7r32-02": "[[gallery]]",
}


def normalize_html(
    html: str,
    *,
    normalize_email_probe_counter: bool = True,
    normalize_user_ids: bool = True,
) -> str:
    """Normalize non-structural harness/format differences for parity diffing."""
    s = html.replace("\r\n", "\n").strip()
    if "bibcite-" in s:
        s = BIBCITE_SEED_ID_RE.sub(r'id="bibcite-\1-ID"', s)
        s = BIBCITE_ID_RE.sub(r'id="bibcite-\1-ID"', s)
    if "footnote" in s or "bibitem-" in s or "equation-" in s:
        s = SEED_REF_ID_RE.sub(r'\1-\2', s)
    if 'src="' in s:
        s = HTML_IFRAME_SLUG_RE.sub('src="/html/', s)
        s = HTML_IFRAME_HASH_RAND_RE.sub(r'src="/html/\1-RAND"', s)
        s = LOCAL_FILES_PAGE_SLUG_RE.sub('src="/local--files/PAGE/', s)
    if 'id="toc' in s:
        s = HEADING_TOC_ID_RE.sub(r'\1', s)
    if "gallery-box-" in s:
        s = GALLERY_BOX_ID_RE.sub("gallery-box-ID", s)
    if ".cloudfront.net/" in s:
        s = CDN_JS_RE.sub(r"\1", s)
    if "tabview" in s or "TabView" in s:
        s = TABVIEW_ID_RE.sub('id="wiki-tabview-ID"', s)
        s = TABVIEW_JS_SRC_RE.sub("", s)
        s = TABVIEW_INIT_SCRIPT_RE.sub("", s)
    if "/user:info/" in s:
        s = PRINTUSER_HREF_RE.sub(r'href="\1"', s)
    if normalize_user_ids and "userInfo(" in s:
        s = PRINTUSER_UID_RE.sub("WIKIDOT.page.listeners.userInfo(0)", s)
    if "newpage" in s:
        s = NEWPAGE_CLASS_RE.sub(r"\1", s)
    if "Included page" in s:
        # Saved Wikidot emits a protocol-relative edit link for an empty include
        # target; replay keeps that create link same-origin.
        s = EMPTY_INCLUDE_EDIT_LINK_RE.sub(r"\1/edit/true\2", s)
    if 'target="_blank"' in s:
        s = TARGET_HREF_ORDER_RE.sub(r'<a href="\1" target="_blank">', s)
    s = s.replace("&#39;", "'")
    if "<hr" in s:
        s = HR_SELF_CLOSING_RE.sub("<hr>", s)
    if "<img" in s:
        s = IMG_SELF_CLOSING_RE.sub(r"\1>", s)
    s = INTERTAG_WHITESPACE_RE.sub("><", s)
    s = CLOSING_TAG_NEWLINE_RE.sub(r"\1", s)
    s = OPEN_TAG_NEWLINE_RE.sub(r"\1", s)
    s = s.replace("<br />\n", "<br />")
    s = BLOCK_OPEN_NEWLINE_RE.sub(r"\1", s)
    s = BLOCK_CLOSE_NEWLINE_RE.sub(r"\1", s)
    if normalize_email_probe_counter and "wiki-email" in s:
        s = WIKI_EMAIL_PROBE_COUNTER_RE.sub("\\1#\ufffdN\ufffd\\2", s)
    return s.strip()


def _git_rev_parse(repo: Path, ref: str) -> str | None:
    try:
        out = subprocess.check_output(
            ["git", "-C", str(repo), "rev-parse", "--verify", f"{ref}^{{commit}}"],
            text=True,
            stderr=subprocess.PIPE,
        )
    except (OSError, subprocess.CalledProcessError):
        return None
    stripped = out.strip()
    if not stripped:
        return None
    return stripped.splitlines()[0].strip()


def _resolve_head_and_target(
    repo: Path, ref: str
) -> tuple[str | None, str | None]:
    return _git_rev_parse(repo, "HEAD"), _git_rev_parse(repo, ref)


def _read_from_disk(
    repo: Path, head: str | None, target: str | None
) -> bool:
    if head is not None and target is not None and head == target:
        return True
    return (head is None or target is None) and (repo / "conformance").is_dir()


def namespaced_case_id(suite: str, cid: str) -> str:
    return f"{suite}::{cid}"


def _case_identifier(case: dict) -> str:
    for key in ("namespaced_id", "case_id", "id"):
        value = case.get(key)
        if isinstance(value, str) and value:
            return value
    return ""


def _case_bare_id(case: dict) -> str:
    cid = case.get("_cid")
    if isinstance(cid, str) and cid:
        return cid
    raw_id = case.get("id")
    if isinstance(raw_id, str) and raw_id:
        return raw_id
    ident = _case_identifier(case)
    return ident.split("::", 1)[1] if "::" in ident else ident


def _enrich_case(suite: str, case: dict) -> dict:
    enriched = dict(case)
    cid = str(case.get("id", ""))
    enriched["id"] = cid
    enriched["_suite"] = suite
    enriched["_cid"] = cid
    enriched["namespaced_id"] = namespaced_case_id(suite, cid)
    return enriched


def _discover_suites_on_disk(repo: Path, min_suite: int) -> list[str]:
    base = repo / "conformance"
    if not base.is_dir():
        return []
    suites: list[str] = []
    for entry in base.iterdir():
        if not entry.is_dir():
            continue
        match = REFCORR_DIR_RE.match(f"conformance/{entry.name}")
        if not match:
            continue
        if not (entry / "cases.jsonl").is_file():
            continue
        if not (entry / "expected.json").is_file():
            continue
        if int(match.group(2)) >= min_suite:
            suites.append(entry.name)
    return sorted(suites, key=lambda name: int(name.removeprefix("refcorr")))


def discover_modern_suites(
    repo: Path,
    ref: str,
    min_suite: int = DEFAULT_MIN_MODERN_SUITE,
) -> list[str]:
    if (repo / "conformance").is_dir():
        head, target = _resolve_head_and_target(repo, ref)
        if _read_from_disk(repo, head, target):
            return _discover_suites_on_disk(repo, min_suite)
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
    filtered = [
        name for name in suites if int(name.removeprefix("refcorr")) >= min_suite
    ]
    return sorted(filtered, key=lambda name: int(name.removeprefix("refcorr")))


def _parse_cases(cases_raw: str) -> list[dict]:
    return [json.loads(line) for line in cases_raw.splitlines() if line.strip()]


def _parse_expected(expected_raw: str) -> dict[str, str]:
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
    return expected


def _suite_from_texts(
    cases_raw: str, expected_raw: str, suite: str
) -> tuple[list[dict], dict[str, str]]:
    cases = [_enrich_case(suite, case) for case in _parse_cases(cases_raw)]
    return cases, _parse_expected(expected_raw)


def _read_objects_cat_file(
    repo: Path,
    ref: str,
    rel_paths: list[str],
    target_sha: str | None = None,
    allow_missing: bool = False,
) -> dict[str, str]:
    sha = target_sha or _git_rev_parse(repo, ref)
    if sha is None:
        raise RuntimeError(f"cannot resolve ref {ref!r} in {repo}")
    objects = [f"{sha}:{rel_path}" for rel_path in rel_paths]
    payload = ("\n".join(objects) + "\n").encode("utf-8") if objects else b""
    proc = subprocess.run(
        ["git", "-C", str(repo), "cat-file", "--batch"],
        input=payload,
        capture_output=True,
    )
    returncode = proc.returncode if isinstance(proc.returncode, int) else 0
    if returncode != 0:
        stderr = proc.stderr
        detail = stderr.decode("utf-8", "replace") if isinstance(stderr, bytes) else str(stderr or "")
        raise RuntimeError(f"git cat-file --batch failed for {ref}: {detail.strip()}")
    data = proc.stdout if isinstance(proc.stdout, bytes) else str(proc.stdout or "").encode("utf-8")
    parsed: dict[str, str] = {}
    pos = 0
    for rel_path in rel_paths:
        newline = data.find(b"\n", pos)
        if newline < 0:
            raise RuntimeError(f"git cat-file --batch truncated output at {rel_path}")
        header = data[pos:newline].decode("utf-8", "replace").strip()
        pos = newline + 1
        if " missing" in header:
            if allow_missing:
                continue
            raise RuntimeError(f"object missing at {ref}: {rel_path}")
        parts = header.split()
        if len(parts) < 3:
            raise RuntimeError(f"unexpected git cat-file --batch header for {rel_path}: {header!r}")
        try:
            size = int(parts[2])
        except ValueError as error:
            raise RuntimeError(
                f"unexpected git cat-file --batch header for {rel_path}: {header!r}"
            ) from error
        body = data[pos : pos + size]
        pos += size
        if pos < len(data) and data[pos : pos + 1] == b"\n":
            pos += 1
        parsed[rel_path] = body.decode("utf-8")
    return parsed


def _load_all_suites_internal(
    repo: Path,
    ref: str,
    suites: list[str],
    want_overrides: bool,
    want_expected: bool = True,
) -> tuple[dict[str, tuple[list[dict], dict[str, str]]], dict[str, str]]:
    head, target = _resolve_head_and_target(repo, ref)
    result: dict[str, tuple[list[dict], dict[str, str]]] = {}
    overrides_rel = "conformance/superseded_overrides.json"
    if _read_from_disk(repo, head, target):
        for suite in suites:
            base = repo / "conformance" / suite
            cases_raw = (base / "cases.jsonl").read_text(encoding="utf-8")
            if want_expected:
                expected_raw = (base / "expected.json").read_text(encoding="utf-8")
                result[suite] = _suite_from_texts(cases_raw, expected_raw, suite)
            else:
                cases = [
                    _enrich_case(suite, case) for case in _parse_cases(cases_raw)
                ]
                result[suite] = (cases, {})
        overrides: dict[str, str] = {}
        if want_overrides:
            disk_overrides = repo / "conformance" / "superseded_overrides.json"
            if disk_overrides.is_file():
                overrides = _parse_superseded_overrides_text(
                    disk_overrides.read_text(encoding="utf-8")
                )
        return result, overrides
    rel_paths: list[str] = []
    for suite in suites:
        rel_paths.append(f"conformance/{suite}/cases.jsonl")
        if want_expected:
            rel_paths.append(f"conformance/{suite}/expected.json")
    if want_overrides:
        rel_paths.append(overrides_rel)
    objects = _read_objects_cat_file(
        repo, ref, rel_paths, target_sha=target, allow_missing=want_overrides
    )
    for suite in suites:
        if want_expected:
            result[suite] = _suite_from_texts(
                objects[f"conformance/{suite}/cases.jsonl"],
                objects[f"conformance/{suite}/expected.json"],
                suite,
            )
        else:
            cases = [
                _enrich_case(suite, case)
                for case in _parse_cases(
                    objects[f"conformance/{suite}/cases.jsonl"]
                )
            ]
            result[suite] = (cases, {})
    parsed_overrides: dict[str, str] = {}
    if want_overrides and overrides_rel in objects:
        parsed_overrides = _parse_superseded_overrides_text(objects[overrides_rel])
    return result, parsed_overrides


def load_all_suites(
    repo: Path, ref: str, suites: list[str], want_expected: bool = True
) -> dict[str, tuple[list[dict], dict[str, str]]]:
    return _load_all_suites_internal(
        repo, ref, suites, want_overrides=False, want_expected=want_expected
    )[0]


def load_all_suites_with_overrides(
    repo: Path, ref: str, suites: list[str]
) -> tuple[dict[str, tuple[list[dict], dict[str, str]]], dict[str, str]]:
    return _load_all_suites_internal(repo, ref, suites, want_overrides=True)


def load_suite(repo: Path, ref: str, suite: str) -> tuple[list[dict], dict[str, str]]:
    cases, expected = load_all_suites(repo, ref, [suite])[suite]
    plain_cases = [
        {key: value for key, value in case.items() if key not in {"_suite", "_cid", "namespaced_id"}}
        for case in cases
    ]
    return plain_cases, expected


def _html_from_override_value(value) -> str | None:
    if isinstance(value, str):
        return value
    if isinstance(value, dict):
        for key in ("html", "expected_html", "live_html", "output"):
            html = value.get(key)
            if isinstance(html, str):
                return html
    return None


def _normalize_override_key(key: str, suite_hint: str | None) -> str:
    if "::" in key:
        return key
    if suite_hint:
        return namespaced_case_id(suite_hint, key)
    if "/" in key:
        head, tail = key.split("/", 1)
        if re.fullmatch(r"refcorr\d+", head):
            return f"{head}::{tail}"
    return key


def _collect_overrides(node, out: dict[str, str], suite_hint: str | None = None) -> None:
    if isinstance(node, list):
        for item in node:
            if not isinstance(item, dict):
                continue
            html = _html_from_override_value(item)
            raw_id = item.get("case_id") or item.get("id") or item.get("cid")
            suite = item.get("suite") if isinstance(item.get("suite"), str) else suite_hint
            if html is not None and isinstance(raw_id, str) and raw_id:
                out[_normalize_override_key(raw_id, suite)] = html
            else:
                _collect_overrides(item, out, suite_hint=suite_hint)
        return
    if not isinstance(node, dict):
        return
    for key, value in node.items():
        if key in {"overrides", "superseded", "supersedes", "cases"} and isinstance(
            value, (dict, list)
        ):
            _collect_overrides(value, out, suite_hint=suite_hint)
            continue
        html = _html_from_override_value(value)
        if html is not None:
            out[_normalize_override_key(str(key), suite_hint)] = html
            continue
        if isinstance(value, dict):
            nested_hint = str(key) if re.fullmatch(r"refcorr\d+", str(key)) else suite_hint
            _collect_overrides(value, out, suite_hint=nested_hint)
        elif isinstance(value, list):
            nested_hint = str(key) if re.fullmatch(r"refcorr\d+", str(key)) else suite_hint
            _collect_overrides(value, out, suite_hint=nested_hint)


def _parse_superseded_overrides_text(text: str) -> dict[str, str]:
    if not text.strip():
        return {}
    parsed = json.loads(text)
    overrides: dict[str, str] = {}
    _collect_overrides(parsed, overrides)
    return overrides


def load_superseded_overrides(repo: Path, ref: str | None = None) -> dict[str, str]:
    rel_path = "conformance/superseded_overrides.json"
    path = repo / rel_path
    if path.is_file():
        return _parse_superseded_overrides_text(path.read_text(encoding="utf-8"))
    if ref is None:
        return {}
    head, target = _resolve_head_and_target(repo, ref)
    if target is None or head == target:
        return {}
    try:
        objects = _read_objects_cat_file(
            repo, ref, [rel_path], target_sha=target, allow_missing=True
        )
    except RuntimeError:
        return {}
    if rel_path not in objects:
        return {}
    return _parse_superseded_overrides_text(objects[rel_path])


def apply_superseded_overrides(
    suite_data: dict[str, tuple[list[dict], dict[str, str]]],
    overrides: dict[str, str],
) -> int:
    applied = 0
    if not overrides:
        return 0
    for suite, (_cases, expected) in suite_data.items():
        for cid in list(expected):
            namespaced = namespaced_case_id(suite, cid)
            if namespaced in overrides:
                expected[cid] = overrides[namespaced]
                applied += 1
            elif cid in overrides:
                expected[cid] = overrides[cid]
                applied += 1
            elif f"{suite}/{cid}" in overrides:
                expected[cid] = overrides[f"{suite}/{cid}"]
                applied += 1
    return applied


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


def _heavy_build_prefix() -> list[str]:
    return [str(HEAVY_BUILD)] if HEAVY_BUILD.is_file() else []


def ensure_ftml_binary(profile: str, explicit_bin: Path | None, env: dict[str, str]) -> Path:
    if explicit_bin is not None:
        return explicit_bin
    target_dir = Path(env.get("CARGO_TARGET_DIR") or (ROOT / "target"))
    profile_dir = "debug" if profile == "dev" else profile
    bin_path = target_dir / profile_dir / "examples" / "render_html_jsonl"
    cmd = [*_heavy_build_prefix(), "cargo", "build", "--example", "render_html_jsonl"]
    if profile != "dev":
        cmd.extend(["--profile", profile])
    subprocess.run(cmd, cwd=ROOT, env=env, check=True, stdout=sys.stderr)
    return bin_path


def _ftml_payload_case(case: dict) -> dict:
    source = case["source"]
    payload: dict = {
        "schema": CASE_SCHEMA,
        "case_id": _case_identifier(case),
        "source": source,
        "title": _case_bare_id(case),
        "layout": "wikidot",
        "existing_pages": sorted(REF_PAGE_TITLES),
        "page_titles": REF_PAGE_TITLES,
    }
    if "[[include" in source.lower():
        payload["include_pages"] = REF_INCLUDE_PAGES
    page = case.get("page")
    if isinstance(page, str):
        payload["page_context"] = {
            "site": "syntax-differential",
            "page": page,
        }
    if "files" in case or "[[gallery" in source.lower() or "include_pages" in payload:
        payload["files"] = case.get("files", [])
    if "users" in case:
        payload["users"] = case["users"]
    tags = case.get("tags")
    if isinstance(tags, list):
        payload["tags"] = tags
    return payload


def run_ftml(bin_path: Path, cases: list[dict], env: dict[str, str]) -> dict[str, str]:
    payload = "\n".join(
        json.dumps(_ftml_payload_case(c), ensure_ascii=False)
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
        case_id = row.get("case_id")
        if case_id is not None:
            out[case_id] = row.get("html") or ""
    return out


def _php_payload_case(case: dict) -> dict:
    payload: dict = {"id": _case_identifier(case), "source": case.get("source", "")}
    for key in ("page", "tags", "users", "files"):
        if key in case:
            payload[key] = case[key]
    return payload


def _parse_php_rows(stdout: str) -> dict[str, str]:
    out: dict[str, str] = {}
    for line in stdout.split("\n"):
        if not line.strip():
            continue
        row = json.loads(line)
        row_id = row.get("id")
        if row_id is not None:
            out[row_id] = row.get("output") or ""
    return out


def _run_php_batch_once(
    repo: Path,
    ref: str,
    cases: list[dict],
    env: dict[str, str],
    target_sha: str | None = None,
) -> dict[str, str]:
    head, target = _resolve_head_and_target(repo, ref)
    if target_sha is not None:
        target = target_sha
    payload = "\n".join(json.dumps(_php_payload_case(c), ensure_ascii=False) for c in cases) + "\n"
    php = ["php", "-d", "pcov.enabled=0"]
    batch_php = repo / "harness" / "batch.php"
    if _read_from_disk(repo, head, target) and batch_php.is_file():
        proc = subprocess.run(
            [*php, str(batch_php), "render"],
            input=payload,
            text=True,
            capture_output=True,
            env=env,
            check=True,
        )
        return _parse_php_rows(proc.stdout)
    if target is not None:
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
                [*php, f"{tmp}/harness/batch.php", "render"],
                input=payload,
                text=True,
                capture_output=True,
                env=env,
                check=True,
            )
        return _parse_php_rows(proc.stdout)
    if batch_php.is_file():
        proc = subprocess.run(
            [*php, str(batch_php), "render"],
            input=payload,
            text=True,
            capture_output=True,
            env=env,
            check=True,
        )
        return _parse_php_rows(proc.stdout)
    raise RuntimeError(f"cannot resolve ref {ref!r} in {repo} and no harness/batch.php on disk")


def run_php_live(repo: Path, ref: str, cases: list[dict], env: dict[str, str]) -> dict[str, str]:
    return _run_php_batch_once(repo, ref, cases, env)


def _php_sha(repo: Path, ref: str, target_sha: str | None = None) -> str:
    sha = target_sha or _git_rev_parse(repo, ref)
    if sha:
        return sha
    batch_php = repo / "harness" / "batch.php"
    if batch_php.is_file():
        return hashlib.sha256(batch_php.read_bytes()).hexdigest()
    return hashlib.sha256(ref.encode("utf-8")).hexdigest()


def php_oracle_cache_path(php_sha: str) -> Path:
    override = os.environ.get("FTML_PHP_ORACLE_CACHE_DIR")
    if override:
        return Path(override).expanduser() / f"{php_sha}.json"
    return Path.home() / ".cache" / "ftml-php-oracle" / f"{php_sha}.json"


def _load_php_oracle_cache(cache_path: Path) -> dict[str, str]:
    if not cache_path.is_file():
        return {}
    try:
        data = json.loads(cache_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return {}
    if not isinstance(data, dict):
        return {}
    nested = data.get("results") if isinstance(data.get("results"), dict) else None
    if nested is None and isinstance(data.get("outputs"), dict):
        nested = data["outputs"]
    if nested is not None:
        return {str(key): value for key, value in nested.items() if isinstance(value, str)}
    return {str(key): value for key, value in data.items() if isinstance(value, str)}


def _save_php_oracle_cache(cache_path: Path, data: dict[str, str]) -> None:
    cache_path.parent.mkdir(parents=True, exist_ok=True)
    tmp_path = cache_path.with_name(f".{cache_path.name}.tmp")
    tmp_path.write_text(
        json.dumps(data, ensure_ascii=False, sort_keys=True) + "\n", encoding="utf-8"
    )
    tmp_path.replace(cache_path)


def run_php_oracle(
    repo: Path, ref: str, cases: list[dict], env: dict[str, str]
) -> dict[str, str]:
    target = _git_rev_parse(repo, ref)
    php_sha = _php_sha(repo, ref, target_sha=target)
    cache_path = php_oracle_cache_path(php_sha)
    cached = _load_php_oracle_cache(cache_path)
    keys = {}
    for case in cases:
        ident = _case_identifier(case)
        if "users" in case or "files" in case:
            context = {k: case[k] for k in ("users", "files") if k in case}
            directory = json.dumps(context, sort_keys=True).encode()
            keys[ident] = f"{ident}:users:{hashlib.sha256(directory).hexdigest()}"
        else:
            keys[ident] = ident
    missing = [c for c in cases if keys[_case_identifier(c)] not in cached]
    if missing:
        fresh = _run_php_batch_once(repo, ref, missing, env, target_sha=target)
        cached.update({keys[ident]: value for ident, value in fresh.items()})
        _save_php_oracle_cache(cache_path, cached)
    return {ident: cached.get(key, "") for ident, key in keys.items()}


def rust_escape(s: str) -> str:
    return json.dumps(s, ensure_ascii=False)


def emit_rust_test(suite: str, cases: list[dict], ftml_out: dict[str, str]) -> str:
    lines = [
        "#[test]",
        f"fn wikidot_{suite}_parity() {{",
        "    let cases: &[(&str, &str, &str)] = &[",
    ]
    for c in cases:
        cid = _case_bare_id(c)
        ident = _case_identifier(c)
        html = ftml_out.get(ident, ftml_out.get(cid, ""))
        lines.append(
            f"        ({rust_escape(cid)}, {rust_escape(c['source'])}, {rust_escape(html)}),"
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
    parser.add_argument(
        "--all-modern",
        action="store_true",
        help=f"Run modern conformance/refcorr* suites (>= {DEFAULT_MIN_MODERN_SUITE}, or --min-suite N)",
    )
    parser.add_argument(
        "--all-suites",
        action="store_true",
        help="Run all numeric conformance/refcorr* suites including legacy (< 124)",
    )
    parser.add_argument(
        "--min-suite",
        type=int,
        default=DEFAULT_MIN_MODERN_SUITE,
        help=f"Minimum numeric suite ID for --all-modern (default: {DEFAULT_MIN_MODERN_SUITE})",
    )
    parser.add_argument("--php-repo", type=Path, default=DEFAULT_PHP_REPO)
    parser.add_argument("--ref", default="origin/main", help="Git ref in wikidot-php-reference")
    parser.add_argument("--php-live", action="store_true", help="Alias for --oracle live-php")
    parser.add_argument(
        "--oracle",
        choices=["expected", "live-php"],
        default=None,
        help="Oracle to diff FTML against (default: expected)",
    )
    parser.add_argument(
        "--profile",
        choices=["probe", "dev"],
        default=None,
        help="Cargo profile for render_html_jsonl (default: dev for --suite, probe for --all-modern)",
    )
    parser.add_argument("--ftml-bin", type=Path, default=None, help="Prebuilt render_html_jsonl binary")
    parser.add_argument(
        "--strict",
        "--exact",
        dest="strict",
        action="store_true",
        help="Require raw byte-exact HTML match",
    )
    parser.add_argument(
        "--keep-email-counter",
        action="store_true",
        help="Keep wiki-email probe token counter sentinels (#\\ufffdN\\ufffd) unnormalized",
    )
    parser.add_argument("--only-diffs", action="store_true", help="Print only mismatching cases")
    parser.add_argument("--emit-rust", action="store_true", help="Emit Rust table-driven test snippet")
    args = parser.parse_args(argv)

    oracle = args.oracle or ("live-php" if args.php_live else "expected")
    profile = args.profile or ("probe" if (args.all_modern or args.all_suites) else "dev")

    suites: list[str] = []
    seen: set[str] = set()
    requested = list(args.suite)
    if args.all_suites:
        requested.extend(discover_modern_suites(args.php_repo, args.ref, min_suite=0))
    elif args.all_modern:
        requested.extend(discover_modern_suites(args.php_repo, args.ref, min_suite=args.min_suite))
    for suite in requested:
        if suite not in seen:
            seen.add(suite)
            suites.append(suite)
    if not suites:
        parser.error("pass at least one --suite, --all-modern, or --all-suites")

    env = build_env()
    t0 = time.monotonic()
    ftml_bin = ensure_ftml_binary(profile, args.ftml_bin, env)
    build_ms = (time.monotonic() - t0) * 1000.0

    if oracle == "expected":
        suite_data, overrides = load_all_suites_with_overrides(
            args.php_repo, args.ref, suites
        )
        applied = apply_superseded_overrides(suite_data, overrides)
        if applied:
            print(f"Applied {applied} superseded override(s)", file=sys.stderr)
    else:
        suite_data = load_all_suites(
            args.php_repo, args.ref, suites, want_expected=False
        )

    all_cases: list[dict] = []
    expected_by_id: dict[str, str] = {}
    for suite in suites:
        cases, expected = suite_data[suite]
        all_cases.extend(cases)
        if oracle != "live-php":
            for case in cases:
                expected_by_id[_case_identifier(case)] = expected.get(
                    _case_bare_id(case), ""
                )

    total_cases = len(all_cases)
    t_run = time.monotonic()
    if oracle == "live-php" and all_cases:
        with ThreadPoolExecutor(max_workers=2) as pool:
            ftml_future = pool.submit(run_ftml, ftml_bin, all_cases, env)
            oracle_future = pool.submit(
                run_php_oracle, args.php_repo, args.ref, all_cases, env
            )
            ftml_out = ftml_future.result()
            oracle_out = oracle_future.result()
    elif all_cases:
        ftml_out = run_ftml(ftml_bin, all_cases, env)
        oracle_out = expected_by_id
    else:
        ftml_out = {}
        oracle_out = expected_by_id

    total_exact = total_norm = total_diff = 0
    for suite in suites:
        cases, _expected = suite_data[suite]
        s_exact = s_norm = s_diff = 0
        for case in cases:
            ident = _case_identifier(case)
            exp = oracle_out.get(ident, "")
            act = ftml_out.get(ident, "")
            exact = act == exp
            norm_email = not args.keep_email_counter
            norm_ids = "users" not in case
            norm = exact or (
                not args.strict
                and normalize_html(
                    act,
                    normalize_email_probe_counter=norm_email,
                    normalize_user_ids=norm_ids,
                )
                == normalize_html(
                    exp,
                    normalize_email_probe_counter=norm_email,
                    normalize_user_ids=norm_ids,
                )
            )
            if exact:
                s_exact += 1
            elif norm:
                s_norm += 1
            else:
                s_diff += 1
            if not args.only_diffs or not norm:
                tag = "EXACT" if exact else ("NORM" if norm else "DIFF")
                print(f"[{tag}] {suite}/{_case_bare_id(case)}")
                if tag == "DIFF":
                    print(f"  FTML: {act!r}")
                    print(f"  EXP : {exp!r}")
        total_exact += s_exact
        total_norm += s_norm
        total_diff += s_diff
        print(
            f"Suite {suite}: {s_exact + s_norm}/{len(cases)} match "
            f"(exact={s_exact}, norm={s_norm}, diff={s_diff})"
        )
        if args.emit_rust:
            print("\n" + emit_rust_test(suite, cases, ftml_out) + "\n")

    run_ms = (time.monotonic() - t_run) * 1000.0
    print(
        f"TOTAL: {total_exact + total_norm}/{total_cases} match "
        f"(exact={total_exact}, norm={total_norm}, diff={total_diff}, "
        f"build={build_ms:.0f}ms, run={run_ms:.0f}ms)"
    )
    return 1 if total_diff > 0 else 0


if __name__ == "__main__":
    sys.exit(main())
