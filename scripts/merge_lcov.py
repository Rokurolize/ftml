#!/usr/bin/env python3
import argparse
import hashlib
import json
import re
import posixpath
import sys
import time
from pathlib import Path
from xml.sax.saxutils import escape, quoteattr


class FileRecord:
    def __init__(self, path):
        self.path = path
        self.fn_lines = {}
        self.fn_hits = {}
        self.max_shard_fnf = None
        self.max_shard_fnh = None
        self.da_hits = {}
        self.brda = {}

    def merge_fn(self, line_no, name):
        existing = self.fn_lines.get(name)
        if existing is None or line_no < existing:
            self.fn_lines[name] = line_no
        self.fn_hits.setdefault(name, 0)

    def merge_fnda(self, hits, name):
        self.fn_hits[name] = self.fn_hits.get(name, 0) + hits

    def merge_da(self, line_no, hits):
        self.da_hits[line_no] = self.da_hits.get(line_no, 0) + hits

    def merge_brda(self, key, taken):
        current = self.brda.get(key)
        if taken is None:
            if key not in self.brda:
                self.brda[key] = None
            return
        if current is None:
            self.brda[key] = taken
        else:
            self.brda[key] = current + taken

    def fn_totals(self):
        fnf = self.max_shard_fnf if self.max_shard_fnf is not None else len(self.fn_lines)
        distinct_hit_lines = len(
            {self.fn_lines[name] for name, hits in self.fn_hits.items() if hits > 0 and name in self.fn_lines}
        )
        base_fnh = self.max_shard_fnh if self.max_shard_fnh is not None else 0
        fnh = min(fnf, max(base_fnh, distinct_hit_lines))
        return fnf, fnh


def _parse_int(value, label, path, line_num):
    try:
        parsed = int(value)
    except ValueError as exc:
        raise ValueError(f"{path}:{line_num}: invalid {label}: {value!r}") from exc
    if parsed < 0:
        raise ValueError(f"{path}:{line_num}: negative {label}: {value!r}")
    return parsed


def parse_and_merge_file(input_path, merged):
    path = Path(input_path)
    if not path.is_file():
        raise ValueError(f"{path}: input file does not exist")
    text = path.read_text(encoding="utf-8")
    if not text.strip():
        raise ValueError(f"{path}: input file is empty")

    current = None
    shard_fnf = None
    shard_fnh = None
    records_seen = 0

    for line_num, raw_line in enumerate(text.splitlines(), 1):
        line = raw_line.strip()
        if not line or line.startswith("TN:"):
            continue
        if line.startswith("SF:"):
            if current is not None:
                raise ValueError(f"{path}:{line_num}: SF record before end_of_record")
            sf_path = line[3:].strip()
            if not sf_path:
                raise ValueError(f"{path}:{line_num}: empty SF path")
            current = merged.setdefault(sf_path, FileRecord(sf_path))
            shard_fnf = None
            shard_fnh = None
            records_seen += 1
            continue
        if line == "end_of_record":
            if current is None:
                raise ValueError(f"{path}:{line_num}: end_of_record before SF")
            if shard_fnf is not None:
                if current.max_shard_fnf is None or shard_fnf > current.max_shard_fnf:
                    current.max_shard_fnf = shard_fnf
            if shard_fnh is not None:
                if current.max_shard_fnh is None or shard_fnh > current.max_shard_fnh:
                    current.max_shard_fnh = shard_fnh
            current = None
            shard_fnf = None
            shard_fnh = None
            continue
        if current is None:
            raise ValueError(f"{path}:{line_num}: record before SF: {line}")

        if line.startswith("DA:"):
            parts = line[3:].split(",")
            if len(parts) < 2:
                raise ValueError(f"{path}:{line_num}: malformed DA record: {line}")
            line_no = _parse_int(parts[0], "DA line number", path, line_num)
            hits = _parse_int(parts[1], "DA hit count", path, line_num)
            current.merge_da(line_no, hits)
        elif line.startswith("FN:"):
            parts = line[3:].split(",", 1)
            if len(parts) != 2 or not parts[1]:
                raise ValueError(f"{path}:{line_num}: malformed FN record: {line}")
            line_no = _parse_int(parts[0], "FN line number", path, line_num)
            current.merge_fn(line_no, parts[1])
        elif line.startswith("FNDA:"):
            parts = line[5:].split(",", 1)
            if len(parts) != 2 or not parts[1]:
                raise ValueError(f"{path}:{line_num}: malformed FNDA record: {line}")
            hits = _parse_int(parts[0], "FNDA hit count", path, line_num)
            current.merge_fnda(hits, parts[1])
        elif line.startswith("FNF:"):
            shard_fnf = _parse_int(line[4:], "FNF count", path, line_num)
        elif line.startswith("FNH:"):
            shard_fnh = _parse_int(line[4:], "FNH count", path, line_num)
        elif line.startswith("BRDA:"):
            parts = line[5:].split(",")
            if len(parts) != 4:
                raise ValueError(f"{path}:{line_num}: malformed BRDA record: {line}")
            line_no = _parse_int(parts[0], "BRDA line number", path, line_num)
            taken = None if parts[3] == "-" else _parse_int(parts[3], "BRDA taken count", path, line_num)
            current.merge_brda((line_no, parts[1], parts[2]), taken)
        elif line.startswith(("BRF:", "BRH:", "LF:", "LH:")):
            continue
        else:
            raise ValueError(f"{path}:{line_num}: unsupported LCOV record: {line}")

    if current is not None:
        raise ValueError(f"{path}: missing end_of_record for {current.path}")
    if records_seen == 0:
        raise ValueError(f"{path}: no SF records found")


def format_lcov(merged):
    out = []
    for sf_path in sorted(merged):
        record = merged[sf_path]
        out.append(f"SF:{record.path}")
        sorted_fns = sorted(record.fn_lines.items(), key=lambda item: (item[1], item[0]))
        for name, line_no in sorted_fns:
            out.append(f"FN:{line_no},{name}")
        for name, _ in sorted_fns:
            out.append(f"FNDA:{record.fn_hits.get(name, 0)},{name}")
        fnf, fnh = record.fn_totals()
        out.append(f"FNF:{fnf}")
        out.append(f"FNH:{fnh}")
        lines_hit = 0
        for line_no in sorted(record.da_hits):
            hits = record.da_hits[line_no]
            if hits > 0:
                lines_hit += 1
            out.append(f"DA:{line_no},{hits}")
        branches_hit = 0
        for key in sorted(record.brda):
            line_no, block, branch = key
            taken = record.brda[key]
            if taken is None:
                taken_str = "-"
            else:
                taken_str = str(taken)
                if taken > 0:
                    branches_hit += 1
            out.append(f"BRDA:{line_no},{block},{branch},{taken_str}")
        out.append(f"BRF:{len(record.brda)}")
        out.append(f"BRH:{branches_hit}")
        out.append(f"LF:{len(record.da_hits)}")
        out.append(f"LH:{lines_hit}")
        out.append("end_of_record")
    return "\n".join(out) + "\n"


def _relative_posix(raw_path, repo_root_posix):
    normalized = posixpath.normpath(raw_path.strip().replace("\\", "/"))
    prefix = repo_root_posix.rstrip("/") + "/"
    if normalized.startswith(prefix):
        normalized = normalized[len(prefix):]
    return normalized


def _rate(covered, valid):
    if valid == 0:
        return "0"
    return repr(covered / valid)


def format_cobertura(merged, repo_root):
    repo_root_posix = repo_root.resolve().as_posix()
    packages = {}
    total_lines_valid = 0
    total_lines_covered = 0
    total_branches_valid = 0
    total_branches_covered = 0

    for sf_path in sorted(merged):
        record = merged[sf_path]
        rel = _relative_posix(record.path, repo_root_posix)
        parent = posixpath.dirname(rel)
        package_name = parent.replace("/", ".") if parent and parent != "." else "."
        class_name = rel.replace("/", ".")
        lines_valid = len(record.da_hits)
        lines_covered = sum(1 for hits in record.da_hits.values() if hits > 0)
        branches_by_line = {}
        for (line_no, _, _), taken in record.brda.items():
            entry = branches_by_line.setdefault(line_no, [0, 0])
            entry[1] += 1
            if taken is not None and taken > 0:
                entry[0] += 1
        branches_valid = len(record.brda)
        branches_covered = sum(1 for taken in record.brda.values() if taken is not None and taken > 0)
        total_lines_valid += lines_valid
        total_lines_covered += lines_covered
        total_branches_valid += branches_valid
        total_branches_covered += branches_covered
        packages.setdefault(package_name, []).append(
            (rel, class_name, record, lines_valid, lines_covered, branches_valid, branches_covered, branches_by_line)
        )

    out = [
        '<?xml version="1.0" ?>',
        '<!DOCTYPE coverage SYSTEM "https://cobertura.sourceforge.net/xml/coverage-04.dtd">',
        (
            f'<coverage branch-rate={quoteattr(_rate(total_branches_covered, total_branches_valid))} '
            f'branches-covered="{total_branches_covered}" '
            f'branches-valid="{total_branches_valid}" '
            f'complexity="0" '
            f'line-rate={quoteattr(_rate(total_lines_covered, total_lines_valid))} '
            f'lines-covered="{total_lines_covered}" '
            f'lines-valid="{total_lines_valid}" '
            f'timestamp="{int(time.time())}" '
            f'version="2.0.3">'
        ),
        "    <sources>",
        f"        <source>{escape(repo_root_posix)}</source>",
        "    </sources>",
        "    <packages>",
    ]
    for package_name in sorted(packages):
        classes = packages[package_name]
        pkg_lv = sum(item[3] for item in classes)
        pkg_lc = sum(item[4] for item in classes)
        pkg_bv = sum(item[5] for item in classes)
        pkg_bc = sum(item[6] for item in classes)
        out.append(
            f'        <package line-rate={quoteattr(_rate(pkg_lc, pkg_lv))} '
            f'branch-rate={quoteattr(_rate(pkg_bc, pkg_bv))} '
            f'name={quoteattr(package_name)} complexity="0">'
        )
        out.append("            <classes>")
        for rel, class_name, record, lv, lc, bv, bc, branches_by_line in classes:
            out.append(
                f'                <class branch-rate={quoteattr(_rate(bc, bv))} '
                f'complexity="0" filename={quoteattr(rel)} '
                f'line-rate={quoteattr(_rate(lc, lv))} name={quoteattr(class_name)}>'
            )
            out.append("                    <methods/>")
            out.append("                    <lines>")
            for line_no in sorted(record.da_hits):
                hits = record.da_hits[line_no]
                branch_info = branches_by_line.get(line_no)
                if branch_info is None:
                    out.append(f'                        <line hits="{hits}" number="{line_no}" branch="false"/>')
                else:
                    covered, total = branch_info
                    pct = int((covered * 100) / total) if total else 0
                    cond = f"{pct}% ({covered}/{total})"
                    out.append(
                        f'                        <line hits="{hits}" number="{line_no}" '
                        f'branch="true" condition-coverage={quoteattr(cond)}/>'
                    )
            out.append("                    </lines>")
            out.append("                </class>")
        out.append("            </classes>")
        out.append("        </package>")
    out.append("    </packages>")
    out.append("</coverage>")
    return "\n".join(out) + "\n"


def guard_locations(source):
    locations = {}
    for line, text in enumerate(source, 1):
        if "unreachable!" not in text:
            continue
        if not re.fullmatch(r'(?:[\w:(),. {}]+=>\s*)?unreachable!\((?:"[^"]*")?\)?[;,]?', text.strip()):
            continue
        context = "\n".join(source[max(0, line - 16):line])
        digest = hashlib.sha256(context.encode()).hexdigest()[:16]
        locations.setdefault(digest, []).append(line)
    return locations


def apply_unreachable_sites(merged, root, manifest):
    root = Path(root).resolve()
    records = {_relative_posix(path, root.as_posix()): rec for path, rec in merged.items()}
    excluded = 0
    for path, sites in manifest.items():
        record = records.get(path)
        if record is None:
            continue
        source = (root / path).read_text(encoding="utf-8").split("\n")
        locations = guard_locations(source)
        for original, routine, digest, evidence in sites:
            if not evidence.strip() or not routine:
                raise ValueError(f"invalid invariant entry at {path}:{original}")
            candidates = locations.get(digest, [])
            if len(candidates) != 1:
                print(f"merge_lcov: retaining changed or ambiguous guard {path}:{original} ({routine})", file=sys.stderr)
                continue
            line = candidates[0]
            if record.da_hits.get(line, 0):
                raise ValueError(f"reviewed guard executed at {path}:{line} ({routine})")
            if line in record.da_hits:
                del record.da_hits[line]
                excluded += 1
    return excluded


CLOSING_DELIMITER_LINE = re.compile(r"[}),;]*[})][}),;]*")
EMPTY_OPEN_SUFFIXES = ("{", "(", "[", "=>")


def _strip_rust_comments(text):
    out = []
    i = 0
    n = len(text)
    block_depth = 0
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if block_depth > 0:
            if ch == "/" and nxt == "*":
                block_depth += 1
                i += 2
            elif ch == "*" and nxt == "/":
                block_depth -= 1
                i += 2
            else:
                if ch == "\n":
                    out.append("\n")
                i += 1
            continue
        if ch == "/" and nxt == "/":
            while i < n and text[i] != "\n":
                i += 1
            continue
        if ch == "/" and nxt == "*":
            block_depth = 1
            i += 2
            continue
        if ch == "r" and nxt in ('"', "#"):
            j = i + 1
            while j < n and text[j] == "#":
                j += 1
            if j < n and text[j] == '"':
                hashes = j - (i + 1)
                closing = '"' + ("#" * hashes)
                end = text.find(closing, j + 1)
                stop = n if end == -1 else end + len(closing)
                out.append(text[i:stop])
                i = stop
                continue
        if ch == '"':
            out.append(ch)
            i += 1
            while i < n:
                c = text[i]
                out.append(c)
                i += 1
                if c == "\\" and i < n:
                    out.append(text[i])
                    i += 1
                elif c == '"':
                    break
            continue
        if ch == "'":
            if nxt == "\\" and i + 2 < n:
                end = text.find("'", i + 2)
                if end != -1 and end - i <= 10:
                    out.append(text[i : end + 1])
                    i = end + 1
                    continue
            elif i + 2 < n and text[i + 2] == "'" and nxt not in ("\n", "\r"):
                out.append(text[i : i + 3])
                i += 3
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def _previous_code_line(stripped_source, line_no):
    for idx in range(line_no - 2, -1, -1):
        stripped = stripped_source[idx].strip()
        if stripped:
            return stripped
    return None


def strip_closing_delimiter_lines(merged, root):
    root = Path(root).resolve()
    root_posix = root.as_posix()
    excluded = 0
    for raw_path, record in merged.items():
        rel = _relative_posix(raw_path, root_posix)
        if not rel.endswith(".rs"):
            continue
        source_path = root / rel
        if not source_path.is_file():
            continue
        raw_text = source_path.read_text(encoding="utf-8")
        source = raw_text.split("\n")
        stripped_source = _strip_rust_comments(raw_text).split("\n")
        for line_no in list(record.da_hits):
            if line_no < 1 or line_no > len(source):
                continue
            if not CLOSING_DELIMITER_LINE.fullmatch(source[line_no - 1].strip()):
                continue
            prev = _previous_code_line(stripped_source, line_no)
            if prev is None or prev.endswith(EMPTY_OPEN_SUFFIXES):
                continue
            del record.da_hits[line_no]
            excluded += 1
    return excluded


def merge_files(
    inputs,
    output=None,
    cobertura_out=None,
    repo_root=Path("."),
    unreachable=None,
    strip_closing_delimiters=False,
):
    if output is None and cobertura_out is None:
        raise ValueError("at least one of --output or --cobertura-out is required")
    merged = {}
    for input_path in inputs:
        parse_and_merge_file(input_path, merged)
    if not merged:
        raise ValueError("no coverage records found across input files")
    if unreachable is not None:
        manifest = json.loads(Path(unreachable).read_text(encoding="utf-8"))
        count = apply_unreachable_sites(merged, repo_root, manifest)
        print(f"merge_lcov: excluded {count} reviewed unreachable guards")
    if strip_closing_delimiters:
        count = strip_closing_delimiter_lines(merged, repo_root)
        print(f"merge_lcov: excluded {count} closing-delimiter line(s)")
    if output is not None:
        Path(output).write_text(format_lcov(merged), encoding="utf-8")
    if cobertura_out is not None:
        Path(cobertura_out).write_text(format_cobertura(merged, repo_root), encoding="utf-8")
    return merged


def main(argv=None):
    parser = argparse.ArgumentParser(description="Merge shard LCOV reports and optionally emit Cobertura XML.")
    parser.add_argument("--unreachable", type=Path)
    parser.add_argument("--strip-closing-delimiters", action="store_true")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--cobertura-out", type=Path)
    parser.add_argument("--repo-root", type=Path, default=Path("."))
    parser.add_argument("inputs", nargs="+", type=Path)
    args = parser.parse_args(argv)
    if args.output is None and args.cobertura_out is None:
        print("merge_lcov: at least one of --output or --cobertura-out is required", file=sys.stderr)
        return 1
    try:
        merged = merge_files(
            args.inputs,
            args.output,
            args.cobertura_out,
            args.repo_root,
            args.unreachable,
            args.strip_closing_delimiters,
        )
    except (OSError, ValueError) as error:
        print(f"merge_lcov: {error}", file=sys.stderr)
        return 1
    total_lines = sum(len(rec.da_hits) for rec in merged.values())
    total_hits = sum(sum(1 for h in rec.da_hits.values() if h > 0) for rec in merged.values())
    print(f"merge_lcov: merged {len(args.inputs)} shard(s) into {len(merged)} file(s), {total_hits}/{total_lines} lines hit")
    return 0


if __name__ == "__main__":
    sys.exit(main())
