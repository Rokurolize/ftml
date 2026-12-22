import os
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HELPER = ROOT / "scripts" / "gh_api_retry.sh"


def make_fake_gh(directory: Path, responses: list[tuple[int, str, str]]) -> tuple[Path, Path]:
    count_file = directory / "count"
    count_file.write_text("0", encoding="utf-8")
    script = directory / "gh"
    cases = []
    for idx, (code, stdout, stderr) in enumerate(responses, start=1):
        out_path = directory / f"out-{idx}"
        err_path = directory / f"err-{idx}"
        out_path.write_text(stdout, encoding="utf-8")
        err_path.write_text(stderr, encoding="utf-8")
        cases.append(
            f"  {idx})\n"
            f"    cat {out_path}\n"
            f"    cat {err_path} >&2\n"
            f"    exit {code}\n"
            f"    ;;"
        )
    cases_text = "\n".join(cases)
    script.write_text(
        f"""#!/usr/bin/env bash
set -euo pipefail
count="$(cat {count_file})"
count=$((count + 1))
echo "$count" > {count_file}
if [ "${{1:-}}" != "api" ]; then
  echo "expected api subcommand" >&2
  exit 99
fi
case "$count" in
{cases_text}
  *)
    echo "unexpected attempt $count" >&2
    exit 98
    ;;
esac
""",
        encoding="utf-8",
    )
    script.chmod(script.stat().st_mode | stat.S_IEXEC)
    return script, count_file


class GhApiRetryTest(unittest.TestCase):
    def run_helper(
        self,
        fake_gh: Path,
        args: list[str],
        max_attempts: int = 3,
        delays: str = "0 0",
    ) -> subprocess.CompletedProcess[str]:
        env = os.environ.copy()
        env["GH_API_RETRY_BIN"] = str(fake_gh)
        env["GH_API_RETRY_MAX_ATTEMPTS"] = str(max_attempts)
        env["GH_API_RETRY_DELAYS"] = delays
        return subprocess.run(
            ["bash", str(HELPER), *args],
            env=env,
            text=True,
            capture_output=True,
            check=False,
        )

    def test_succeeds_on_first_attempt_and_preserves_stdout(self):
        with tempfile.TemporaryDirectory() as tmp:
            fake_gh, count_file = make_fake_gh(
                Path(tmp),
                [(0, "commit-1\n---\n", "")],
            )
            result = self.run_helper(
                fake_gh,
                ["repos/o/r/pulls/1/commits", "--paginate", "--jq", ".[].commit.message"],
            )
            self.assertEqual(result.returncode, 0)
            self.assertEqual(result.stdout, "commit-1\n---\n")
            self.assertEqual(count_file.read_text(encoding="utf-8").strip(), "1")

    def test_retries_transient_503_and_discards_partial_stdout(self):
        with tempfile.TemporaryDirectory() as tmp:
            fake_gh, count_file = make_fake_gh(
                Path(tmp),
                [
                    (1, "partial-page-1\n", "gh: Service Unavailable (HTTP 503)\n"),
                    (0, "full-page-1\nfull-page-2\n", ""),
                ],
            )
            result = self.run_helper(fake_gh, ["repos/o/r/pulls/1/commits", "--paginate"])
            self.assertEqual(result.returncode, 0)
            self.assertEqual(result.stdout, "full-page-1\nfull-page-2\n")
            self.assertIn("retrying", result.stderr)
            self.assertIn("HTTP 503", result.stderr)
            self.assertEqual(count_file.read_text(encoding="utf-8").strip(), "2")

    def test_retries_network_error_and_succeeds(self):
        with tempfile.TemporaryDirectory() as tmp:
            fake_gh, count_file = make_fake_gh(
                Path(tmp),
                [
                    (1, "", 'Get "https://api.github.com/repos/o/r": read tcp 1.2.3.4: connection reset by peer\n'),
                    (0, '{"ok":true}\n', ""),
                ],
            )
            result = self.run_helper(fake_gh, ["repos/o/r/compare/a...b"])
            self.assertEqual(result.returncode, 0)
            self.assertEqual(result.stdout, '{"ok":true}\n')
            self.assertEqual(count_file.read_text(encoding="utf-8").strip(), "2")

    def test_does_not_retry_4xx_errors(self):
        for status in ("400", "401", "403", "404", "422"):
            with self.subTest(status=status):
                with tempfile.TemporaryDirectory() as tmp:
                    fake_gh, count_file = make_fake_gh(
                        Path(tmp),
                        [(1, "", f"gh: Client error (HTTP {status})\n")],
                    )
                    result = self.run_helper(fake_gh, ["repos/o/r/pulls/999/files"])
                    self.assertEqual(result.returncode, 1)
                    self.assertIn(f"HTTP {status}", result.stderr)
                    self.assertNotIn("retrying", result.stderr)
                    self.assertEqual(count_file.read_text(encoding="utf-8").strip(), "1")

    def test_stops_after_max_attempts_on_persistent_5xx(self):
        with tempfile.TemporaryDirectory() as tmp:
            fake_gh, count_file = make_fake_gh(
                Path(tmp),
                [
                    (1, "", "gh: Bad Gateway (HTTP 502)\n"),
                    (1, "", "gh: Service Unavailable (HTTP 503)\n"),
                    (1, "", "gh: Gateway Timeout (HTTP 504)\n"),
                ],
            )
            result = self.run_helper(fake_gh, ["repos/o/r/pulls/1/files"], max_attempts=3)
            self.assertEqual(result.returncode, 1)
            self.assertIn("HTTP 504", result.stderr)
            self.assertEqual(count_file.read_text(encoding="utf-8").strip(), "3")

    def test_does_not_retry_non_transient_non_http_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            fake_gh, count_file = make_fake_gh(
                Path(tmp),
                [(1, "", "jq: error: syntax error\n")],
            )
            result = self.run_helper(fake_gh, ["repos/o/r/pulls/1/files"])
            self.assertEqual(result.returncode, 1)
            self.assertNotIn("retrying", result.stderr)
            self.assertEqual(count_file.read_text(encoding="utf-8").strip(), "1")


if __name__ == "__main__":
    unittest.main()
