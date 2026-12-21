import hashlib
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from scripts import coverage_receipt, merge_lcov, validate_coverage_report

ROOT = Path(__file__).resolve().parents[1]


def extract_enforce_step_script(workflow_path):
    lines = Path(workflow_path).read_text(encoding="utf-8").splitlines()
    target_idx = None
    for idx, line in enumerate(lines):
        if line.strip() == "- name: Enforce the coverage upload outcome":
            target_idx = idx
            break
    if target_idx is None:
        raise AssertionError("Enforce the coverage upload outcome step not found")
    run_idx = None
    for idx in range(target_idx + 1, len(lines)):
        if lines[idx].strip() == "run: |":
            run_idx = idx
            break
        if lines[idx].strip().startswith("- name:"):
            break
    if run_idx is None:
        raise AssertionError("run: | block not found for enforce step")
    run_indent = len(lines[run_idx]) - len(lines[run_idx].lstrip(" "))
    body = []
    for line in lines[run_idx + 1:]:
        if not line.strip():
            body.append("")
            continue
        indent = len(line) - len(line.lstrip(" "))
        if indent <= run_indent:
            break
        body.append(line[run_indent + 2:])
    return "\n".join(body) + "\n"


class MergeLcovTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def write(self, name, content):
        path = self.dir / name
        path.write_text(content, encoding="utf-8")
        return path

    def test_reviewed_guards_only_remove_the_exact_unexecuted_line(self):
        source = "fn guard() {\n    unreachable!();\n}"
        self.write("guard.rs", source)
        digest = hashlib.sha256(source.rsplit("\n", 1)[0].encode()).hexdigest()[:16]
        manifest = {"guard.rs": [[2, "guard", digest, "checked variant"]]}
        record = merge_lcov.FileRecord("guard.rs")
        records = {"guard.rs": record}
        record.da_hits = {1: 0, 2: 0, 3: 1}
        self.assertEqual(merge_lcov.apply_unreachable_sites(records, self.dir, manifest), 1)
        self.assertEqual(record.da_hits, {1: 0, 3: 1})
        record.da_hits[2] = 1
        with self.assertRaisesRegex(ValueError, "guard executed"):
            merge_lcov.apply_unreachable_sites(records, self.dir, manifest)
        record.da_hits[2] = 0
        self.write("guard.rs", source.replace("unreachable!()", "work()"))
        self.assertEqual(merge_lcov.apply_unreachable_sites(records, self.dir, manifest), 0)
        self.assertIn(2, record.da_hits)
        manifest["guard.rs"][0][2] = hashlib.sha256(b"fn guard() {\n    work();").hexdigest()[:16]
        self.assertEqual(merge_lcov.apply_unreachable_sites(records, self.dir, manifest), 0)
        self.assertIn(2, record.da_hits)

    def test_reviewed_sites_match_their_guard_contexts(self):
        manifest = json.loads((ROOT / "scripts/coverage_unreachable.json").read_text())
        records = {}
        for path, sites in manifest.items():
            record = merge_lcov.FileRecord(path)
            lines = (ROOT / path).read_text().split("\n")
            record.da_hits = {n: 0 for n in range(1, len(lines) + 1)}
            records[path] = record
        count = merge_lcov.apply_unreachable_sites(records, ROOT, manifest)
        self.assertEqual(count, sum(map(len, manifest.values())))

    def test_merges_disjoint_and_overlapping_files_and_sums_hits(self):
        repo_posix = self.dir.resolve().as_posix()
        a = self.write(
            "a.lcov",
            f"TN:\nSF:{repo_posix}/src/a.rs\nDA:1,2\nDA:2,0\nDA:3,5\nLF:3\nLH:2\nend_of_record\n"
            f"SF:{repo_posix}/src/b.rs\nDA:10,0\nLF:1\nLH:0\nend_of_record\n",
        )
        b = self.write(
            "b.lcov",
            f"SF:{repo_posix}/src/a.rs\nDA:1,3\nDA:2,0\nDA:4,1\nLF:3\nLH:2\nend_of_record\n"
            f"SF:{repo_posix}/src/c.rs\nDA:7,4\nLF:1\nLH:1\nend_of_record\n",
        )
        out_lcov = self.dir / "merged.lcov"
        out_xml = self.dir / "merged.xml"
        merge_lcov.merge_files([a, b], out_lcov, out_xml, self.dir)

        parsed_lcov = validate_coverage_report.parse_lcov(out_lcov.read_text(encoding="utf-8"))
        self.assertEqual(len(parsed_lcov), 3)
        self.assertEqual(parsed_lcov[f"{repo_posix}/src/a.rs"].lines_found, 4)
        self.assertEqual(parsed_lcov[f"{repo_posix}/src/a.rs"].lines_hit, 3)
        self.assertEqual(parsed_lcov[f"{repo_posix}/src/b.rs"].lines_found, 1)
        self.assertEqual(parsed_lcov[f"{repo_posix}/src/b.rs"].lines_hit, 0)
        self.assertEqual(parsed_lcov[f"{repo_posix}/src/c.rs"].lines_found, 1)
        self.assertEqual(parsed_lcov[f"{repo_posix}/src/c.rs"].lines_hit, 1)

        merged_text = out_lcov.read_text(encoding="utf-8")
        self.assertIn("DA:1,5\n", merged_text)
        self.assertIn("DA:2,0\n", merged_text)
        self.assertIn("DA:3,5\n", merged_text)
        self.assertIn("DA:4,1\n", merged_text)

        lcov_counts = coverage_receipt.parse_lcov(out_lcov)
        cob_counts = coverage_receipt.parse_cobertura(out_xml)
        self.assertEqual(lcov_counts, cob_counts)

        parsed_cob = validate_coverage_report.parse_cobertura(out_xml.read_text(encoding="utf-8"))
        self.assertEqual(sorted(parsed_cob), ["src/a.rs", "src/b.rs", "src/c.rs"])
        self.assertEqual(parsed_cob["src/a.rs"].lines_found, 4)
        self.assertEqual(parsed_cob["src/a.rs"].lines_hit, 3)

    def test_merges_functions_with_monomorphizations_and_bounds_fnh(self):
        a = self.write(
            "a.lcov",
            "SF:src/lib.rs\nFN:10,mono_a\nFN:10,mono_b\nFNDA:0,mono_a\nFNDA:3,mono_b\nFNF:1\nFNH:1\nDA:10,3\nend_of_record\n",
        )
        b = self.write(
            "b.lcov",
            "SF:src/lib.rs\nFN:10,mono_a\nFN:20,other\nFNDA:2,mono_a\nFNDA:0,other\nFNF:2\nFNH:1\nDA:10,2\nDA:20,0\nend_of_record\n",
        )
        out_lcov = self.dir / "merged.lcov"
        merge_lcov.merge_files([a, b], out_lcov)
        text = out_lcov.read_text(encoding="utf-8")
        self.assertIn("FNDA:2,mono_a\n", text)
        self.assertIn("FNDA:3,mono_b\n", text)
        self.assertIn("FNDA:0,other\n", text)
        self.assertIn("FNF:2\n", text)
        self.assertIn("FNH:1\n", text)

    def test_merges_branches_and_emits_cobertura_branch_counts(self):
        a = self.write(
            "a.lcov",
            "SF:src/br.rs\nDA:5,1\nBRDA:5,0,0,-\nBRDA:5,0,1,-\nBRDA:5,0,2,1\nend_of_record\n",
        )
        b = self.write(
            "b.lcov",
            "SF:src/br.rs\nDA:5,2\nBRDA:5,0,0,-\nBRDA:5,0,1,2\nBRDA:5,0,2,3\nend_of_record\n",
        )
        out_lcov = self.dir / "merged.lcov"
        out_xml = self.dir / "merged.xml"
        merge_lcov.merge_files([a, b], out_lcov, out_xml, self.dir)
        text = out_lcov.read_text(encoding="utf-8")
        self.assertIn("BRDA:5,0,0,-\n", text)
        self.assertIn("BRDA:5,0,1,2\n", text)
        self.assertIn("BRDA:5,0,2,4\n", text)
        self.assertIn("BRF:3\n", text)
        self.assertIn("BRH:2\n", text)
        self.assertEqual(coverage_receipt.parse_lcov(out_lcov), coverage_receipt.parse_cobertura(out_xml))
        parsed_cob = validate_coverage_report.parse_cobertura(out_xml.read_text(encoding="utf-8"))
        self.assertEqual(parsed_cob["src/br.rs"].branches_found, 1)

    def test_rejects_invalid_inputs(self):
        missing = self.dir / "missing.lcov"
        empty = self.write("empty.lcov", "   \n")
        no_sf = self.write("nosf.lcov", "TN:\n")
        bad_da = self.write("badda.lcov", "SF:src/a.rs\nDA:1,notanint\nend_of_record\n")
        unclosed = self.write("unclosed.lcov", "SF:src/a.rs\nDA:1,1\n")
        out_lcov = self.dir / "out.lcov"
        for bad in (missing, empty, no_sf, bad_da, unclosed):
            with self.subTest(bad=bad.name):
                self.assertEqual(merge_lcov.main(["--output", str(out_lcov), str(bad)]), 1)

    def test_cobertura_only_conversion_matches_full_merge(self):
        repo_posix = self.dir.resolve().as_posix()
        a = self.write(
            "a.lcov",
            f"SF:{repo_posix}/src/a.rs\nDA:1,2\nDA:2,0\nBRDA:2,0,0,-\nBRDA:2,0,1,1\nend_of_record\n",
        )
        b = self.write(
            "b.lcov",
            f"SF:{repo_posix}/src/b.rs\nDA:3,5\nend_of_record\n",
        )
        merged_lcov = self.dir / "merged.lcov"
        direct_xml = self.dir / "direct.xml"
        converted_xml = self.dir / "converted.xml"
        self.assertEqual(merge_lcov.main([str(a)]), 1)
        self.assertEqual(
            merge_lcov.main(["--output", str(merged_lcov), "--cobertura-out", str(direct_xml), "--repo-root", str(self.dir), str(a), str(b)]),
            0,
        )
        self.assertEqual(
            merge_lcov.main(["--cobertura-out", str(converted_xml), "--repo-root", str(self.dir), str(merged_lcov)]),
            0,
        )
        self.assertEqual(coverage_receipt.parse_cobertura(direct_xml), coverage_receipt.parse_cobertura(converted_xml))
        direct_parsed = validate_coverage_report.parse_cobertura(direct_xml.read_text(encoding="utf-8"))
        conv_parsed = validate_coverage_report.parse_cobertura(converted_xml.read_text(encoding="utf-8"))
        self.assertEqual(sorted(direct_parsed), sorted(conv_parsed))
        for path in direct_parsed:
            self.assertEqual(direct_parsed[path].lines_found, conv_parsed[path].lines_found)
            self.assertEqual(direct_parsed[path].lines_hit, conv_parsed[path].lines_hit)
            self.assertEqual(direct_parsed[path].branches_found, conv_parsed[path].branches_found)

    def test_codecov_enforce_step_fails_closed_on_non_success_states(self):
        script = extract_enforce_step_script(ROOT / ".github" / "workflows" / "codecov.yml")
        summary_file = self.dir / "summary.md"
        base_env = {
            "PATH": os.environ.get("PATH", ""),
            "GITHUB_STEP_SUMMARY": str(summary_file),
            "EVENT_CLASS": "same_repository_pull_request",
            "CREDENTIAL_MODE": "repository_token",
            "PAYLOAD_STATE": "verified",
            "UPLOAD_OUTCOME": "success",
            "INGEST_STATE": "ingested",
        }
        cases = [
            ("trusted_success", {}, 0, "Coverage upload confirmed"),
            ("upload_failure", {"UPLOAD_OUTCOME": "failure"}, 1, "::error title=Coverage upload failed::"),
            ("upload_skipped", {"UPLOAD_OUTCOME": "skipped"}, 1, "::error title=Coverage upload failed::"),
            ("ingest_unavailable", {"INGEST_STATE": "unavailable"}, 1, "::error title=Coverage upload failed::"),
            ("token_missing", {"CREDENTIAL_MODE": "tokenless"}, 1, "::error title=Coverage upload failed::"),
            ("payload_unverified", {"PAYLOAD_STATE": "unverified"}, 1, "::error title=Coverage upload failed::"),
            (
                "dependabot_unauthenticated",
                {"EVENT_CLASS": "dependabot_pull_request", "CREDENTIAL_MODE": "tokenless", "UPLOAD_OUTCOME": "failure", "INGEST_STATE": "unavailable"},
                0,
                "::warning title=Coverage upload unauthenticated::",
            ),
            (
                "fork_unauthenticated",
                {"EVENT_CLASS": "fork_pull_request", "CREDENTIAL_MODE": "tokenless", "UPLOAD_OUTCOME": "failure", "INGEST_STATE": "unavailable"},
                0,
                "::warning title=Coverage upload unauthenticated::",
            ),
        ]
        for label, overrides, expected_rc, expected_text in cases:
            with self.subTest(case=label):
                env = dict(base_env)
                env.update(overrides)
                result = subprocess.run(["bash", "-c", script], env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, expected_rc, f"{label}: stdout={result.stdout} stderr={result.stderr}")
                self.assertIn(expected_text, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
