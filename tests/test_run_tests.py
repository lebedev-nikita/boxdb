"""Contract and regression tests for tools/run_tests.py (Rust, Python, and JSON report contracts)."""

import json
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


class PythonRunnerCheck(unittest.TestCase):
    def test_passes_normal_suite_without_skips(self):
        with tempfile.TemporaryDirectory() as directory:
            Path(directory, "test_ok.py").write_text(textwrap.dedent("""
                import unittest

                class Passing(unittest.TestCase):
                    def test_adds(self):
                        self.assertEqual(2 + 2, 4)
            """))
            result = run_cli("python", "--start-dir", directory, "--pattern", "test_*.py")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("Ran 1 test", result.stderr)

    def test_rejects_static_dynamic_subtest_and_setup_skips(self):
        cases = {
            "static": """
                import unittest

                class Suite(unittest.TestCase):
                    def test_ok(self):
                        self.assertTrue(True)
                    @unittest.skip("not now")
                    def test_skipped(self):
                        pass
            """,
            "dynamic": """
                import unittest

                class Suite(unittest.TestCase):
                    def test_ok(self):
                        self.assertTrue(True)
                    def test_dynamic(self):
                        if True:
                            self.skipTest("missing tool")
            """,
            "subtest": """
                import unittest

                class Suite(unittest.TestCase):
                    def test_sub(self):
                        for i in range(2):
                            with self.subTest(i=i):
                                if i == 1:
                                    self.skipTest("subtest skip")
            """,
            "setup_class": """
                import unittest

                class Suite(unittest.TestCase):
                    @classmethod
                    def setUpClass(cls):
                        raise unittest.SkipTest("class setup skip")
                    def test_never(self):
                        pass
            """,
        }
        for name, source in cases.items():
            with self.subTest(case=name), tempfile.TemporaryDirectory() as directory:
                Path(directory, "test_skip.py").write_text(textwrap.dedent(source))
                result = run_cli("python", "--start-dir", directory, "--pattern", "test_*.py")
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn("skipped", result.stderr.lower())

    def test_rejects_empty_discovery_and_preserves_real_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            empty = run_cli("python", "--start-dir", directory, "--pattern", "test_*.py")
            self.assertNotEqual(empty.returncode, 0, empty.stdout + empty.stderr)
            self.assertIn("no python tests ran", empty.stderr.lower())

            Path(directory, "test_fail.py").write_text(textwrap.dedent("""
                import unittest

                class Failing(unittest.TestCase):
                    def test_boom(self):
                        self.assertEqual(1, 2, "distinctive failure marker")
            """))
            failed = run_cli("python", "--start-dir", directory, "--pattern", "test_*.py")
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn("distinctive failure marker", failed.stderr)
            self.assertNotIn("unexpected skipped", failed.stderr.lower())


class RustRunnerCheck(unittest.TestCase):
    def make_crate(self, directory, lib_rs, integration_tests=None):
        root = Path(directory)
        (root / "Cargo.toml").write_text(textwrap.dedent("""
            [package]
            name = "skip_probe"
            version = "0.1.0"
            edition = "2024"
        """))
        (root / "src").mkdir()
        (root / "src" / "lib.rs").write_text(textwrap.dedent(lib_rs))
        if integration_tests:
            (root / "tests").mkdir()
            for name, source in integration_tests.items():
                (root / "tests" / name).write_text(textwrap.dedent(source))

    def test_passes_clean_crate_and_ignores_fake_nocapture_text(self):
        with tempfile.TemporaryDirectory() as directory:
            self.make_crate(
                directory,
                """
                /// ```
                /// assert_eq!(skip_probe::add(1, 2), 3);
                /// ```
                pub fn add(a: i32, b: i32) -> i32 { a + b }

                #[cfg(test)]
                mod tests {
                    #[test]
                    fn unit_ok() {
                        println!("test fake_name ... ignored");
                        assert_eq!(super::add(2, 2), 4);
                    }
                }
                """,
                {"int.rs": "#[test]\nfn int_ok() { assert_eq!(skip_probe::add(1, 1), 2); }\n"},
            )
            result = run_cli(
                "rust", "--cwd", directory, "--", "cargo", "test", "--", "--nocapture",
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("test tests::unit_ok ... ok", result.stdout)
            self.assertIn("test int_ok ... ok", result.stdout)

    def test_rejects_unit_integration_doctest_filtered_and_quiet_skips(self):
        with tempfile.TemporaryDirectory() as directory:
            self.make_crate(
                directory,
                """
                #[test]
                fn ok_unit() {}
                #[test]
                #[ignore]
                fn ignored_unit() {}
                """,
            )
            unit = run_cli("rust", "--cwd", directory, "--", "cargo", "test")
            self.assertNotEqual(unit.returncode, 0, unit.stdout + unit.stderr)
            self.assertIn("ignored_unit", unit.stderr)

            quiet = run_cli("rust", "--cwd", directory, "--", "cargo", "test", "--", "--quiet")
            self.assertNotEqual(quiet.returncode, 0, quiet.stdout + quiet.stderr)
            self.assertIn("ignored", quiet.stderr.lower())

        with tempfile.TemporaryDirectory() as directory:
            self.make_crate(
                directory,
                """
                /// ```ignore
                /// panic!("never ran");
                /// ```
                pub fn doc_fn() {}
                #[test]
                fn ok_unit() {}
                """,
            )
            doc = run_cli("rust", "--cwd", directory, "--", "cargo", "test")
            self.assertNotEqual(doc.returncode, 0, doc.stdout + doc.stderr)
            self.assertIn("doc-tests:skip_probe", doc.stderr)

        with tempfile.TemporaryDirectory() as directory:
            self.make_crate(
                directory,
                """
                #[test]
                fn first_test() {}
                #[test]
                fn second_test() {}
                """,
            )
            filtered = run_cli(
                "rust", "--cwd", directory, "--", "cargo", "test", "--", "--skip", "second_test",
            )
            self.assertNotEqual(filtered.returncode, 0, filtered.stdout + filtered.stderr)
            self.assertIn("filtered out", filtered.stderr.lower())

            zero_ignored = run_cli(
                "rust", "--cwd", directory, "--", "cargo", "test", "--", "--ignored",
            )
            self.assertNotEqual(zero_ignored.returncode, 0, zero_ignored.stdout + zero_ignored.stderr)

        with tempfile.TemporaryDirectory() as directory:
            self.make_crate(directory, "pub fn empty() {}\n")
            empty = run_cli("rust", "--cwd", directory, "--", "cargo", "test")
            self.assertNotEqual(empty.returncode, 0, empty.stdout + empty.stderr)
            self.assertIn("no rust tests passed", empty.stderr.lower())

    def test_allow_skip_is_scoped_to_target_and_name(self):
        with tempfile.TemporaryDirectory() as directory:
            self.make_crate(
                directory,
                "pub fn marker() -> i32 { 1 }\n#[test]\nfn unit_ok() { assert_eq!(marker(), 1); }\n",
                {
                    "allowed.rs": """
                        #[test]
                        #[ignore = "dedicated job"]
                        fn allowed_case() {}
                    """,
                },
            )
            ok = run_cli(
                "rust", "--cwd", directory,
                "--allow-skip", "tests/allowed.rs::allowed_case",
                "--", "cargo", "test",
            )
            self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)

            # Same name in another integration test file must still be rejected.
            Path(directory, "tests", "other.rs").write_text(textwrap.dedent("""
                #[test]
                #[ignore = "sneaky"]
                fn allowed_case() {}
            """))
            wrong_target = run_cli(
                "rust", "--cwd", directory,
                "--allow-skip", "tests/allowed.rs::allowed_case",
                "--", "cargo", "test",
            )
            self.assertNotEqual(wrong_target.returncode, 0, wrong_target.stdout + wrong_target.stderr)
            self.assertIn("tests/other.rs::allowed_case", wrong_target.stderr)

            # Second ignored test in the same allowed file must also be rejected.
            Path(directory, "tests", "other.rs").unlink()
            Path(directory, "tests", "allowed.rs").write_text(textwrap.dedent("""
                #[test]
                #[ignore = "dedicated job"]
                fn allowed_case() {}
                #[test]
                #[ignore = "extra"]
                fn extra_case() {}
            """))
            extra = run_cli(
                "rust", "--cwd", directory,
                "--allow-skip", "tests/allowed.rs::allowed_case",
                "--", "cargo", "test",
            )
            self.assertNotEqual(extra.returncode, 0, extra.stdout + extra.stderr)
            self.assertIn("tests/allowed.rs::extra_case", extra.stderr)

    def test_preserves_real_failure_output(self):
        with tempfile.TemporaryDirectory() as directory:
            self.make_crate(
                directory,
                """
                #[test]
                fn failing_test() {
                    panic!("distinctive rust failure marker");
                }
                """,
            )
            failed = run_cli("rust", "--cwd", directory, "--", "cargo", "test")
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn("distinctive rust failure marker", failed.stdout + failed.stderr)
            self.assertNotIn("unexpected skipped", failed.stderr.lower())


class JsonReportContractCheck(unittest.TestCase):
    """Verify Go and Vitest report handling without requiring Go or Node toolchains."""

    def test_go_json_report_contract_rejects_unexpected_and_missing_events(self):
        with tempfile.TemporaryDirectory() as directory:
            stub = Path(directory, "fake_go.py")
            stub.write_text(textwrap.dedent("""
                import json, sys
                events = json.loads(sys.argv[1])
                for event in events:
                    print(json.dumps(event))
            """))
            skip_events = [
                {"Action": "pass", "Package": "pkg/a", "Test": "TestOk"},
                {"Action": "skip", "Package": "pkg/a", "Test": "TestSkipped"},
            ]
            rejected = run_cli(
                "go", "--", sys.executable, str(stub), json.dumps(skip_events),
            )
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn("pkg/a::TestSkipped", rejected.stderr)

            allowed = run_cli(
                "go", "--allow-skip", "pkg/a::TestSkipped",
                "--", sys.executable, str(stub), json.dumps(skip_events),
            )
            self.assertEqual(allowed.returncode, 0, allowed.stdout + allowed.stderr)

            empty = run_cli("go", "--", sys.executable, str(stub), "[]")
            self.assertNotEqual(empty.returncode, 0)
            self.assertIn("no json test events", empty.stderr.lower())

    def test_vitest_json_report_contract_rejects_missing_and_unattributed_skips(self):
        with tempfile.TemporaryDirectory() as directory:
            stub = Path(directory, "fake_vitest.py")
            stub.write_text(textwrap.dedent("""
                import json, pathlib, sys
                mode = sys.argv[1]
                out = next(a.split("=", 1)[1] for a in sys.argv[2:] if a.startswith("--outputFile.json="))
                if mode == "missing":
                    raise SystemExit(0)
                report = {
                    "success": True,
                    "numTotalTests": 2,
                    "numPassedTests": 1,
                    "numFailedTests": 0,
                    "numPendingTests": 1,
                    "numTodoTests": 0,
                    "testResults": [{
                        "name": "sample.test.ts",
                        "assertionResults": [
                            {"fullName": "ok", "status": "passed"},
                        ] if mode == "unattributed" else [
                            {"fullName": "ok", "status": "passed"},
                            {"fullName": "skipped", "status": "skipped"},
                        ],
                    }],
                }
                pathlib.Path(out).write_text(json.dumps(report))
            """))
            missing = run_cli("vitest", "--", sys.executable, str(stub), "missing")
            self.assertNotEqual(missing.returncode, 0)
            self.assertIn("did not write its json report", missing.stderr.lower())

            skipped = run_cli("vitest", "--", sys.executable, str(stub), "skipped")
            self.assertNotEqual(skipped.returncode, 0)
            self.assertIn("sample.test.ts::skipped", skipped.stderr)

            unattributed = run_cli("vitest", "--", sys.executable, str(stub), "unattributed")
            self.assertNotEqual(unattributed.returncode, 0)
            self.assertIn("unattributed", unattributed.stderr.lower())


if __name__ == "__main__":
    unittest.main()
