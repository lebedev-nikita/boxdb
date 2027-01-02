"""End-to-end Go test runner regression tests for tools/run_tests.py."""

from pathlib import Path
import subprocess
import sys
import tempfile
import textwrap
import unittest


ROOT = Path(__file__).resolve().parents[1]
RUNNER = ROOT / "tools" / "run_tests.py"


def run_cli(*args, cwd=None):
    return subprocess.run(
        [sys.executable, str(RUNNER), *map(str, args)],
        cwd=cwd,
        text=True,
        capture_output=True,
        check=False,
    )


class GoRunnerE2ECheck(unittest.TestCase):
    def make_module(self, directory, test_source):
        Path(directory, "go.mod").write_text("module example.com/skiptest\n\ngo 1.23\n")
        Path(directory, "sample_test.go").write_text(textwrap.dedent(test_source))

    def test_passes_clean_suite_and_rejects_skips_and_subtest_skips(self):
        with tempfile.TemporaryDirectory() as directory:
            self.make_module(directory, """
                package skiptest
                import "testing"
                func TestOk(t *testing.T) {}
            """)
            ok = run_cli("go", "--cwd", directory, "--", "go", "test", "-count=1", "./...")
            self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)
            self.assertIn("--- PASS: TestOk", ok.stdout)

        with tempfile.TemporaryDirectory() as directory:
            self.make_module(directory, """
                package skiptest
                import "testing"
                func TestOk(t *testing.T) {}
                func TestDynamicSkip(t *testing.T) {
                    if true {
                        t.Skip("dynamic reason")
                    }
                }
            """)
            skipped = run_cli("go", "--cwd", directory, "--", "go", "test", "-count=1", "./...")
            self.assertNotEqual(skipped.returncode, 0, skipped.stdout + skipped.stderr)
            self.assertIn("example.com/skiptest::TestDynamicSkip", skipped.stderr)

        with tempfile.TemporaryDirectory() as directory:
            self.make_module(directory, """
                package skiptest
                import "testing"
                func TestParent(t *testing.T) {
                    t.Run("ok", func(t *testing.T) {})
                    t.Run("child_skip", func(t *testing.T) { t.Skip("child") })
                }
            """)
            sub = run_cli("go", "--cwd", directory, "--", "go", "test", "-count=1", "./...")
            self.assertNotEqual(sub.returncode, 0, sub.stdout + sub.stderr)
            self.assertIn("example.com/skiptest::TestParent/child_skip", sub.stderr)

    def test_allow_skip_is_narrow_and_rejects_extra_or_subtest_skips(self):
        with tempfile.TemporaryDirectory() as directory:
            self.make_module(directory, """
                package skiptest
                import "testing"
                func TestOk(t *testing.T) {}
                func TestAllowed(t *testing.T) { t.Skip("dedicated job") }
            """)
            allowed = run_cli(
                "go", "--cwd", directory,
                "--allow-skip", "example.com/skiptest::TestAllowed",
                "--", "go", "test", "-count=1", "./...",
            )
            self.assertEqual(allowed.returncode, 0, allowed.stdout + allowed.stderr)

        with tempfile.TemporaryDirectory() as directory:
            self.make_module(directory, """
                package skiptest
                import "testing"
                func TestOk(t *testing.T) {}
                func TestAllowed(t *testing.T) { t.Skip("dedicated job") }
                func TestExtraSkip(t *testing.T) { t.Skip("unexpected") }
            """)
            extra = run_cli(
                "go", "--cwd", directory,
                "--allow-skip", "example.com/skiptest::TestAllowed",
                "--", "go", "test", "-count=1", "./...",
            )
            self.assertNotEqual(extra.returncode, 0, extra.stdout + extra.stderr)
            self.assertIn("example.com/skiptest::TestExtraSkip", extra.stderr)

        with tempfile.TemporaryDirectory() as directory:
            self.make_module(directory, """
                package skiptest
                import "testing"
                func TestOk(t *testing.T) {}
                func TestAllowed(t *testing.T) {
                    t.Run("sub", func(t *testing.T) { t.Skip("subtest") })
                }
            """)
            sub = run_cli(
                "go", "--cwd", directory,
                "--allow-skip", "example.com/skiptest::TestAllowed",
                "--", "go", "test", "-count=1", "./...",
            )
            self.assertNotEqual(sub.returncode, 0, sub.stdout + sub.stderr)
            self.assertIn("example.com/skiptest::TestAllowed/sub", sub.stderr)

    def test_rejects_zero_tests_and_preserves_real_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            self.make_module(directory, """
                package skiptest
                import "testing"
                func TestFail(t *testing.T) { t.Fatal("distinctive go failure") }
            """)
            empty = run_cli(
                "go", "--cwd", directory,
                "--", "go", "test", "-run", "^DoesNotExist$", "-count=1", "./...",
            )
            self.assertNotEqual(empty.returncode, 0, empty.stdout + empty.stderr)
            self.assertIn("no go tests passed", empty.stderr.lower())

            failed = run_cli("go", "--cwd", directory, "--", "go", "test", "-count=1", "./...")
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn("distinctive go failure", failed.stdout + failed.stderr)
            self.assertNotIn("unexpected skipped", failed.stderr.lower())


if __name__ == "__main__":
    unittest.main()
