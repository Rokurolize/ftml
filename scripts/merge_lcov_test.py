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

    def test_parse_codecov_ignore_extracts_top_level_entries(self):
        cfg = self.write(
            "codecov.yml",
            "ignore:\n"
            "  - examples/perf_scale.rs # comment\n"
            "  - 'src/test/large.rs'\n"
            '  - "crates/ftml-includes/src/test.rs"\n'
            "coverage:\n"
            "  status:\n"
            "    - not-ignored.rs\n",
        )
        self.assertEqual(
            coverage_receipt.parse_codecov_ignore(cfg),
            ["examples/perf_scale.rs", "src/test/large.rs", "crates/ftml-includes/src/test.rs"],
        )
        self.assertEqual(coverage_receipt.parse_codecov_ignore(""), [])
        self.assertEqual(len(coverage_receipt.parse_codecov_ignore(ROOT / "codecov.yml")), 13)

    def _run_review_case(self, *, staged_files, upload_results_seq, totals_seq, codecov_config="", wait_seconds=10):
        import argparse
        from unittest import mock

        lane_dir = self.dir / "ftml-workspace"
        lane_dir.mkdir(exist_ok=True)
        run_url = "https://github.com/Rokurolize/ftml/actions/runs/999"
        sha = "a" * 40
        receipt = {
            "lane": "ftml-workspace",
            "run_url": run_url,
            "reports": [
                {
                    "path": "lcov.info",
                    "format": "lcov",
                    "present": True,
                    "parse_ok": True,
                    "empty": False,
                    "counts": {"files": staged_files, "lines_found": 271216, "lines_hit": 269615, "branches_found": 0, "branches_hit": 0},
                }
            ],
            "uploader": {"outcome": "success", "conclusion": "success"},
        }
        (lane_dir / "receipt.json").write_text(json.dumps(receipt), encoding="utf-8")
        out_md = self.dir / "review.md"
        args = argparse.Namespace(
            receipts_root=str(self.dir),
            expected="ftml-workspace",
            flags="ftml-workspace=ftml",
            job_results="ftml-workspace=success",
            repo="Rokurolize/ftml",
            checkout_sha=sha,
            event_sha=sha,
            pr_head_sha=sha,
            run_url=run_url,
            out=str(out_md),
            wait_seconds=wait_seconds,
            poll_seconds=5,
            codecov_config=str(codecov_config) if codecov_config else "",
        )
        uploads_iter = iter(upload_results_seq)
        last_uploads = upload_results_seq[-1]
        totals_iter = iter(totals_seq)
        last_totals = totals_seq[-1]

        def fake_uploads(_owner, _repo, _sha):
            try:
                return next(uploads_iter)
            except StopIteration:
                return last_uploads

        def fake_totals(_owner, _repo, _sha, _flag):
            try:
                return next(totals_iter)
            except StopIteration:
                return last_totals

        with (
            mock.patch.object(coverage_receipt, "query_codecov_uploads", side_effect=fake_uploads) as uploads_mock,
            mock.patch.object(coverage_receipt, "query_codecov_totals", side_effect=fake_totals),
            mock.patch.object(coverage_receipt, "query_github_status", return_value=(200, [])),
            mock.patch.object(coverage_receipt.time, "sleep", return_value=None),
        ):
            rc = coverage_receipt.review(args)
        return rc, out_md.read_text(encoding="utf-8"), uploads_mock.call_count

    def test_review_accepts_ignored_file_delta_and_repolls_empty_uploads(self):
        run_url = "https://github.com/Rokurolize/ftml/actions/runs/999"
        matched_upload = {"build_url": run_url, "flags": ["ftml"], "totals": {"files": 339, "lines": 268233}}
        rc, summary, calls = self._run_review_case(
            staged_files=351,
            upload_results_seq=[(200, {"results": []}), (200, {"results": [matched_upload]})],
            totals_seq=[(200, {"totals": {"files": 339, "sessions": 1, "lines": 268233, "hits": 266000, "misses": 2233}})],
            codecov_config=ROOT / "codecov.yml",
        )
        self.assertEqual(rc, 0)
        self.assertGreaterEqual(calls, 2)
        self.assertIn("339 of 351 staged files; Codecov processed 268233 of 271216 staged lines", summary)

    def test_review_rejects_upload_below_ignore_adjusted_floor(self):
        run_url = "https://github.com/Rokurolize/ftml/actions/runs/999"
        too_few = {"build_url": run_url, "flags": ["ftml"], "totals": {"files": 337, "lines": 260000}}
        rc, summary, _calls = self._run_review_case(
            staged_files=351,
            upload_results_seq=[(200, {"results": [too_few]})],
            totals_seq=[(200, {"totals": {"files": 337, "sessions": 1, "lines": 260000, "hits": 258000, "misses": 2000}})],
            codecov_config=ROOT / "codecov.yml",
            wait_seconds=0,
        )
        self.assertEqual(rc, 0)
        self.assertIn("not observed (no upload from this run matched the staged report within the polling window)", summary)

    def test_strip_closing_delimiter_lines_drops_non_empty_rs_delimiters_only(self):
        repo_posix = self.dir.resolve().as_posix()
        rs_source = (
            "fn demo(flag: bool) {\n"
            "    if flag {\n"
            "        work();\n"
            "    }\n"
            "    if flag {\n"
            "    }\n"
            "    if flag {\n"
            "        // comment only\n"
            "    }\n"
            "    call(\n"
            "        arg,\n"
            "    );\n"
            "    empty(\n"
            "    );\n"
            "    ;\n"
            "    let x = 1; }\n"
            "    }\n"
            "}\n"
        )
        self.write("demo.rs", rs_source)
        self.write("demo.py", "def f():\n    return 1\n}\n")
        lcov_in = self.write(
            "raw.lcov",
            f"SF:{repo_posix}/demo.rs\n"
            "DA:2,1\nDA:3,1\nDA:4,0\nDA:5,1\nDA:6,0\nDA:7,1\nDA:9,0\n"
            "DA:11,1\nDA:12,0\nDA:13,1\nDA:14,0\nDA:15,0\nDA:16,1\nDA:17,0\nDA:18,2\n"
            "end_of_record\n"
            f"SF:{repo_posix}/demo.py\nDA:3,0\nend_of_record\n"
            f"SF:{repo_posix}/missing.rs\nDA:1,0\nend_of_record\n",
        )
        out_lcov = self.dir / "stripped.lcov"
        out_xml = self.dir / "stripped.xml"
        rc = merge_lcov.main(
            [
                "--strip-closing-delimiters",
                "--repo-root",
                str(self.dir),
                "--output",
                str(out_lcov),
                "--cobertura-out",
                str(out_xml),
                str(lcov_in),
            ]
        )
        self.assertEqual(rc, 0)
        merged = {}
        merge_lcov.parse_and_merge_file(out_lcov, merged)
        demo_rs = merged[f"{repo_posix}/demo.rs"]
        self.assertEqual(
            sorted(demo_rs.da_hits),
            [2, 3, 5, 6, 7, 9, 11, 13, 14, 15, 16],
        )
        self.assertIn(3, merged[f"{repo_posix}/demo.py"].da_hits)
        self.assertIn(1, merged[f"{repo_posix}/missing.rs"].da_hits)
        self.assertEqual(coverage_receipt.parse_lcov(out_lcov), coverage_receipt.parse_cobertura(out_xml))

    def test_strip_closing_delimiter_lines_retains_empty_match_arm_and_sof(self):
        self.write("edge.rs", "}\nmatch x {\n    A =>\n    }\n}\n")
        record = merge_lcov.FileRecord("edge.rs")
        record.da_hits = {1: 0, 4: 0, 5: 0}
        excluded = merge_lcov.strip_closing_delimiter_lines({"edge.rs": record}, self.dir)
        self.assertEqual(excluded, 1)
        self.assertEqual(sorted(record.da_hits), [1, 4])

    def test_strip_closing_delimiter_lines_handles_comment_trivia_after_opener(self):
        source = (
            "fn demo(flag: bool) {\n"
            "    if flag { // trailing note\n"
            "    }\n"
            "    if flag {\n"
            "        /* single-line block comment */\n"
            "    }\n"
            "    if flag { /* outer\n"
            "        /* nested */\n"
            "        end */\n"
            "    }\n"
            "    if flag {\n"
            "        let url = \"http://example.com\"; // note\n"
            "    }\n"
            "}\n"
        )
        self.write("trivia.rs", source)
        record = merge_lcov.FileRecord("trivia.rs")
        record.da_hits = {3: 0, 6: 0, 10: 0, 13: 0, 14: 0}
        excluded = merge_lcov.strip_closing_delimiter_lines({"trivia.rs": record}, self.dir)
        self.assertEqual(excluded, 2)
        self.assertEqual(sorted(record.da_hits), [3, 6, 10])

    def test_codecov_workflow_strips_closing_delimiters(self):
        text = (ROOT / ".github" / "workflows" / "codecov.yml").read_text(encoding="utf-8")
        self.assertIn("--strip-closing-delimiters", text)

    def test_codecov_review_job_skips_when_cancelled(self):
        text = (ROOT / ".github" / "workflows" / "codecov.yml").read_text(encoding="utf-8")
        _, _, block = text.partition("  coverage-review:\n")
        self.assertIn("    if: ${{ !cancelled() }}\n", block)
        self.assertNotIn("    if: ${{ always() }}\n", block)
        self.assertIn("--codecov-config codecov.yml", block)
        self.assertIn("--poll-seconds 10", block)


if __name__ == "__main__":
    unittest.main()
