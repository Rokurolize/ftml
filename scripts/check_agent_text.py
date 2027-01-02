#!/usr/bin/env python3

import argparse
from collections import Counter
import json
import re
import subprocess
import sys
from pathlib import Path

MARKDOWN_EXTENSIONS = {".md", ".markdown"}
SOURCE_EXTENSIONS = {".rs", ".py", ".sh", ".bash", ".toml", ".yaml", ".yml", ".js", ".mjs", ".ts"}
DOCUMENTATION_ALLOWLIST = [
    re.compile(r"(?:^|/)ATTRIBUTION\.md$"),
    re.compile(r"(?:^|/)LICENSE(?:\.md)?$"),
    re.compile(r"(?:^|/)LICENSES/[^/]+\.md$"),
    re.compile(r"^\.claude/skills/[^/]+/SKILL\.md$"),
    re.compile(r"^\.github/pull_request_template\.md$"),
]
ATTRIBUTION_ZONES = [
    ("test/harvest-", "LICENSES/ATTRIBUTION-test-corpus.json", lambda path: True),
    ("tests/fixtures/", "tests/ATTRIBUTION.md", lambda path: bool(re.search(r"(?:^|/)(?:scp\d+|[^/]*-live-[^/]*|parity-gaps/)", path))),
    ("verification/", "verification/ATTRIBUTION.md", lambda path: "/evidence/" in path or path.endswith((".json", ".jsonl")) and not path.endswith(".schema.json")),
]


def parse_name_status(output):
    fields = [field for field in output.split("\0") if field]
    return [{"status": fields[index][0], "path": fields[index + 1]} for index in range(0, len(fields), 2)]


def parse_diff(diff):
    files = []
    current = None
    hunk = None
    new_line = 0
    for line in diff.split("\n"):
        if line.startswith("diff --git "):
            if current:
                files.append(current)
            current = {"path": "", "hunks": [], "removed": []}
            hunk = None
            continue
        if current is None:
            continue
        if line.startswith("+++ "):
            target = line[4:]
            current["path"] = "" if target == "/dev/null" else re.sub(r"^b/", "", target)
            continue
        match = re.match(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@", line)
        if match:
            new_line = int(match.group(1))
            hunk = []
            current["hunks"].append(hunk)
            continue
        if hunk is None or not line:
            continue
        marker = line[0]
        if marker in "+ ":
            hunk.append({"kind": "added" if marker == "+" else "context", "line": line[1:], "number": new_line})
            new_line += 1
        elif marker == "-":
            current["removed"].append(line[1:])
    if current:
        files.append(current)
    return [entry for entry in files if entry["path"] or entry["removed"]]


def markdown_structural(line):
    trimmed = line.strip()
    return (
        not trimmed
        or trimmed == "---"
        or trimmed.startswith(("#", ">", "|", "```", "~~~"))
        or re.match(r"^[-*+]\s+", trimmed)
        or re.match(r"^\d+[.)]\s+", trimmed)
        or re.match(r"^</?[A-Za-z][^>]*>\s*$", trimmed)
        or re.match(r"^[A-Za-z][A-Za-z0-9_-]*:\s+", trimmed)
        or line.startswith(("    ", "\t"))
    )


def markdown_plain_prose(line):
    return not markdown_structural(line)


def prose_wrap_violations(text, label):
    violations = []
    lines = text.split("\n")
    in_fence = False
    for index in range(len(lines) - 1):
        line = lines[index]
        if re.match(r"^(```|~~~)", line.strip()):
            in_fence = not in_fence
        if in_fence:
            continue
        if markdown_plain_prose(line) and markdown_plain_prose(lines[index + 1]):
            violations.append({"label": label, "line": index + 1, "message": "adjacent prose lines hard-wrap a paragraph; write the paragraph as one line"})
    return violations


def markdown_violations(file_entry):
    violations = []
    for hunk in file_entry["hunks"]:
        for index in range(len(hunk) - 1):
            current = hunk[index]
            following = hunk[index + 1]
            if current["kind"] == "added" and following["kind"] == "added" and markdown_plain_prose(current["line"]) and markdown_plain_prose(following["line"]):
                violations.append({"path": file_entry["path"], "line": following["number"], "message": "added prose is hard-wrapped across adjacent Markdown lines; write the paragraph as one line"})
    return violations


def full_line_comment(line, extension):
    trimmed = line.strip()
    if trimmed.startswith("#!"):
        return None
    if extension in {".rs", ".js", ".mjs", ".ts"} and trimmed.startswith("//"):
        if trimmed.startswith(("///", "//!")):
            return None
        return trimmed[2:].strip()
    if extension in {".py", ".sh", ".bash", ".toml", ".yaml", ".yml"} and trimmed.startswith("#"):
        return trimmed[1:].strip()
    if trimmed.startswith("/*") and trimmed.endswith("*/") and not trimmed.startswith("/**"):
        return trimmed[2:-2].strip()
    return None


def forbidden_comment_reason(body):
    if not body:
        return None
    if re.search(r"https?://", body) or re.search(r"\bRFC\s*\d+\b", body, re.I) or re.search(r"\b(?:issue|issues|pull|pulls)\s+#\d+\b", body, re.I):
        return None
    if re.match(r"^(?:copyright|license|licensed|spdx-license-identifier)\b", body, re.I):
        return None
    if re.fullmatch(r"(?:[-=*_#]{3,}\s*)+", body) or re.match(r"^[-=*_#]{2,}\s+.+\s+[-=*_#]{2,}$", body):
        return "section banner comments are not kept"
    if re.match(r"^(?:step|phase)\s+\d+\b", body, re.I):
        return "step or phase narration is not kept"
    if re.match(r"^(?:first|then|next|finally|now)\s+(?:we\s+)?(?:create|build|check|load|read|write|run|return|compute|resolve|render|parse|validate|insert|update|delete|fetch)\b", body, re.I):
        return "narration of the following code is not kept"
    if re.match(r"^(?:this|the)\s+(?:function|method|test|script|module|class|struct|enum|block|loop|query|check|helper)\s+(?:does|is|handles|checks|creates|returns|runs|loads|reads|writes)\b", body, re.I):
        return "comments must not restate what the code says"
    if re.match(r"^(?:let|const|var|fn|async\s+fn|function|if|for|while|match|return|import|use|pub|def|class)\b.*[;{}()]\s*$", body):
        return "commented-out code is deleted rather than preserved"
    if re.match(r"^[A-Za-z_$][\w.$[\]()]*\s*=\s*[^=].*;\s*$", body):
        return "commented-out code is deleted rather than preserved"
    return None


COVERAGE_DODGE_PATTERNS = [
    (re.compile(r"\blet\s+_\s*=\s*.*\.then\("), "do not rewrite an `if` into `let _ = (...).then(...)` to hide its false-branch coverage; write a real test or remove the redundant branch"),
    (re.compile(r"\.transpose\(\)\?\.map\(\|_\| \(\)\)"), "do not chain `.transpose()?.map(|_| ())` to hide an `if` false-branch counter; keep an idiomatic `if` and cover its false branch"),
    (re.compile(r"\.last_mut\(\)\.into_iter\(\)\.for_each\("), "do not rewrite `if let Some(...)` into `.last_mut().into_iter().for_each(...)` to hide branch coverage; use `if let Some(...)`"),
]


def coverage_dodge_violations(file_entry):
    if Path(file_entry["path"]).suffix != ".rs":
        return []
    violations = []
    for hunk in file_entry["hunks"]:
        for row in hunk:
            if row["kind"] != "added":
                continue
            stripped = row["line"].strip()
            if stripped.startswith("//"):
                continue
            for pattern, message in COVERAGE_DODGE_PATTERNS:
                if pattern.search(row["line"]):
                    violations.append({"path": file_entry["path"], "line": row["number"], "message": message})
    return violations


def comment_violations(file_entry):
    extension = Path(file_entry["path"]).suffix
    if extension not in SOURCE_EXTENSIONS:
        return []
    violations = []
    for hunk in file_entry["hunks"]:
        for row in hunk:
            if row["kind"] != "added":
                continue
            body = full_line_comment(row["line"], extension)
            reason = forbidden_comment_reason(body) if body is not None else None
            if reason:
                violations.append({"path": file_entry["path"], "line": row["number"], "message": reason})
    return violations


def bulk_wiki_violation(file_entry, removed_counts=None):
    added = [row["line"] for hunk in file_entry["hunks"] for row in hunk if row["kind"] == "added"]
    if removed_counts:
        remaining = Counter(removed_counts)
        net_added = []
        for line in added:
            key = line.lstrip()
            if remaining.get(key, 0) > 0:
                remaining[key] -= 1
            else:
                net_added.append(line)
        added = net_added
    byte_count = sum(len(line.encode("utf-8")) + 1 for line in added)
    markers = len(re.findall(r"\[\[(?:module|include|div|span|table|tabview|collapsible|html|iftags|ifcategory)\b", "\n".join(added), re.I))
    if byte_count > 20000 and markers >= 8:
        return [{"path": file_entry["path"], "line": 1, "message": "adds bulk Wikidot page-source-shaped content; use the shared corpus or cover the derived material in attribution instead"}]
    return []


def documentation_violation(row):
    if row["status"] not in {"A", "C"}:
        return []
    lower = row["path"].lower()
    is_markdown = Path(lower).suffix in MARKDOWN_EXTENSIONS
    is_adr = re.search(r"(?:^|/)(?:adr|adrs|architecture-decisions?)(?:/|$)", lower) or re.search(r"(?:^|/)adr-\d+", lower)
    if not is_markdown and not is_adr:
        return []
    if any(pattern.search(row["path"]) for pattern in DOCUMENTATION_ALLOWLIST) and not is_adr:
        return []
    return [{"path": row["path"], "line": 1, "message": "new architecture decision records and documentation files are not added; encode the rule in code, types, tests, or linting"}]


def attribution_violations(rows):
    changed = {row["path"] for row in rows}
    violations = []
    for row in rows:
        if row["status"] not in {"A", "C"}:
            continue
        for prefix, attribution, is_content in ATTRIBUTION_ZONES:
            if row["path"].startswith(prefix) and row["path"] != attribution and is_content(row["path"]) and attribution not in changed:
                violations.append({"path": row["path"], "line": 1, "message": f"new wiki-derived material in this area must be accompanied by an update to {attribution}"})
    return violations


def instruction_reference_violations(files, root):
    violations = []
    for file_entry in files:
        path = file_entry["path"]
        if Path(path).suffix not in MARKDOWN_EXTENSIONS or not (path == "AGENTS.md" or path.startswith(".claude/skills/")):
            continue
        for hunk in file_entry["hunks"]:
            for row in hunk:
                if row["kind"] != "added":
                    continue
                for reference in re.findall(r"`((?:docs|scripts|verification|src|tests|test|\.claude)/[^`\s]+)`", row["line"]):
                    candidate = reference.rstrip(".,);]")
                    if "*" in candidate or "<" in candidate or candidate.endswith("/"):
                        continue
                    if not (root / candidate).exists():
                        violations.append({"path": path, "line": row["number"], "message": f"instruction references missing repository path `{candidate}`"})
    return violations


def lint_change_set(rows, files, prose_inputs=(), root=None):
    if root is None:
        root = Path.cwd()
    violations = []
    removed_counts = Counter(line.lstrip() for entry in files for line in entry.get("removed", ()))
    for row in rows:
        violations.extend(documentation_violation(row))
    violations.extend(attribution_violations(rows))
    for file_entry in files:
        if not file_entry["path"]:
            continue
        if Path(file_entry["path"]).suffix in MARKDOWN_EXTENSIONS:
            violations.extend(markdown_violations(file_entry))
        violations.extend(comment_violations(file_entry))
        violations.extend(coverage_dodge_violations(file_entry))
        violations.extend(bulk_wiki_violation(file_entry, removed_counts))
    violations.extend(instruction_reference_violations([entry for entry in files if entry["path"]], root))
    for input_row in prose_inputs:
        violations.extend(prose_wrap_violations(input_row["text"], input_row["label"]))
    return violations


def git(args, cwd):
    return subprocess.check_output(["git", *args], cwd=cwd, text=True, errors="replace")


def untracked_inputs(cwd):
    output = git(["ls-files", "--others", "--exclude-standard", "-z"], cwd)
    rows = []
    files = []
    for path in [field for field in output.split("\0") if field]:
        rows.append({"status": "A", "path": path})
        disk_path = Path(cwd, path)
        try:
            if disk_path.stat().st_size > 1024 * 1024 or b"\0" in disk_path.read_bytes()[:8192]:
                continue
            lines = disk_path.read_text(encoding="utf-8").split("\n")
            if lines and lines[-1] == "":
                lines.pop()
            files.append({"path": path, "hunks": [[{"kind": "added", "line": line, "number": index + 1} for index, line in enumerate(lines)]]})
        except (OSError, UnicodeDecodeError):
            continue
    return rows, files


def commit_messages(base, head, cwd):
    output = git(["log", "--format=%B%x00", f"{base}..{head}"], cwd)
    return [{"label": f"commit message {index + 1}", "text": text.strip()} for index, text in enumerate(part for part in output.split("\0") if part.strip())]


def pull_request_body(event_path):
    if not event_path:
        return []
    event = json.loads(Path(event_path).read_text(encoding="utf-8"))
    body = (event.get("pull_request") or {}).get("body")
    return [{"label": "pull request body", "text": body}] if body else []


def prose_files(paths):
    return [{"label": f"prose input {path}", "text": Path(path).read_text(encoding="utf-8")} for path in paths]


def run(options):
    cwd = Path.cwd()
    name_status = git(["diff", "--no-renames", "--name-status", "-z", options.base, options.head], cwd)
    patch = git(["diff", "--no-renames", "--unified=3", options.base, options.head], cwd)
    if options.worktree:
        name_status += git(["diff", "--no-renames", "--name-status", "-z"], cwd)
        name_status += git(["diff", "--no-renames", "--name-status", "-z", "--cached"], cwd)
        patch += git(["diff", "--no-renames", "--unified=3"], cwd)
        patch += git(["diff", "--no-renames", "--unified=3", "--cached"], cwd)
    rows = parse_name_status(name_status)
    files = parse_diff(patch)
    if options.worktree:
        untracked_rows, untracked_files = untracked_inputs(cwd)
        known_rows = {row["path"] for row in rows}
        known_files = {file_entry["path"] for file_entry in files}
        rows.extend(row for row in untracked_rows if row["path"] not in known_rows)
        files.extend(file_entry for file_entry in untracked_files if file_entry["path"] not in known_files)
    prose_inputs = []
    if not options.no_commit_messages:
        prose_inputs.extend(commit_messages(options.base, options.head, cwd))
    prose_inputs.extend(pull_request_body(options.github_event))
    prose_inputs.extend(prose_files(options.prose_file))
    raw_violations = lint_change_set(rows, files, prose_inputs, cwd)
    violations = []
    seen = set()
    for violation in raw_violations:
        location = violation.get("path") or violation.get("label")
        key = (location, violation["line"], violation["message"])
        if key not in seen:
            seen.add(key)
            violations.append(violation)
    if not violations:
        print("agent text policy: ok")
        return 0
    for violation in violations:
        location = violation.get("path") or violation.get("label")
        print(f"{location}:{violation['line']}: {violation['message']}", file=sys.stderr)
    print(f"agent text policy: {len(violations)} violation(s)", file=sys.stderr)
    return 1


def parse_args(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument("--base", required=True)
    parser.add_argument("--head", default="HEAD")
    parser.add_argument("--github-event", default="")
    parser.add_argument("--worktree", action="store_true")
    parser.add_argument("--prose-file", action="append", default=[])
    parser.add_argument("--no-commit-messages", action="store_true")
    return parser.parse_args(argv)


def main(argv=None):
    try:
        return run(parse_args(argv))
    except (OSError, subprocess.CalledProcessError, json.JSONDecodeError, ValueError) as error:
        print(f"agent text policy: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
