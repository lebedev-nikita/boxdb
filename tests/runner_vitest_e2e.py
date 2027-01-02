"""End-to-end Vitest runner regression tests for tools/run_tests.py."""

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


class VitestRunnerE2ECheck(unittest.TestCase):
    VITEST = ROOT / "node_modules" / ".bin" / "vitest"

    def test_passes_clean_suite(self):
        with tempfile.TemporaryDirectory() as directory:
            Path(directory, "ok.test.ts").write_text(textwrap.dedent("""
                import { expect, test } from "vitest";
                test("adds numbers", () => {
                  expect(2 + 2).toBe(4);
                });
            """))
            result = run_cli(
                "vitest", "--", str(self.VITEST), "run", "--root", directory,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("ok.test.ts", result.stdout)
            self.assertIn("1 passed (1)", result.stdout)

    def test_rejects_static_todo_dynamic_suite_skips_and_only(self):
        cases = {
            "test_skip": """
                import { expect, test } from "vitest";
                test("ok", () => { expect(1).toBe(1); });
                test.skip("skipped case", () => { expect(1).toBe(2); });
            """,
            "describe_skip": """
                import { describe, expect, test } from "vitest";
                test("ok", () => { expect(1).toBe(1); });
                describe.skip("skipped suite", () => {
                  test("inside", () => { expect(1).toBe(1); });
                });
            """,
            "todo": """
                import { expect, test } from "vitest";
                test("ok", () => { expect(1).toBe(1); });
                test.todo("future case");
            """,
            "skip_if": """
                import { expect, test } from "vitest";
                test("ok", () => { expect(1).toBe(1); });
                test.skipIf(true)("conditional skip", () => { expect(1).toBe(1); });
            """,
            "dynamic_ctx_skip": """
                import { expect, test } from "vitest";
                test("ok", () => { expect(1).toBe(1); });
                test("runtime skip", (ctx) => { ctx.skip("missing dependency"); });
            """,
            "only": """
                import { expect, test } from "vitest";
                test.only("focused test", () => { expect(1).toBe(1); });
            """,
        }
        for name, source in cases.items():
            with self.subTest(case=name), tempfile.TemporaryDirectory() as directory:
                Path(directory, "case.test.ts").write_text(textwrap.dedent(source))
                result = run_cli(
                    "vitest", "--", str(self.VITEST), "run", "--root", directory,
                )
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                if name == "only":
                    self.assertIn(".only", result.stdout + result.stderr)
                else:
                    self.assertIn("unexpected skipped", result.stderr.lower())

    def test_preserves_real_failure_output(self):
        with tempfile.TemporaryDirectory() as directory:
            Path(directory, "fail.test.ts").write_text(textwrap.dedent("""
                import { expect, test } from "vitest";
                test("real failure", () => {
                  expect("actual_marker").toBe("expected_marker");
                });
            """))
            result = run_cli(
                "vitest", "--", str(self.VITEST), "run", "--root", directory,
            )
            self.assertNotEqual(result.returncode, 0)
            combined = result.stdout + result.stderr
            self.assertIn("actual_marker", combined)
            self.assertNotIn("unexpected skipped", result.stderr.lower())


if __name__ == "__main__":
    unittest.main()
