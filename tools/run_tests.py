#!/usr/bin/env python3
"""Run repository test suites and reject unexpected skipped or ignored tests."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest


ANSI_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
RUST_RUNNING_RE = re.compile(r"^\s*Running\s+(.+?)\s+\([^)]+\)\s*$")
RUST_DOCTEST_RE = re.compile(r"^\s*Doc-tests\s+(\S+)\s*$")
RUST_IGNORED_RE = re.compile(r"^test (.+?) \.\.\. ignored(?:, .*)?$")
RUST_SUMMARY_RE = re.compile(
    r"test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; "
    r"(\d+) measured; (\d+) filtered out;"
)


def strip_command(command: list[str]) -> list[str]:
    if command and command[0] == "--":
        command = command[1:]
    if not command:
        raise SystemExit("error: test command is required after --")
    return command


def check_allowed_skips(
    skipped: list[str],
    allowed: list[str],
) -> list[str]:
    remaining = list(allowed)
    unexpected = []
    for item in skipped:
        if item in remaining:
            remaining.remove(item)
        else:
            unexpected.append(item)
    return unexpected


def report_unexpected_skips(runner: str, unexpected: list[str]) -> int:
    print(
        f"error: {runner} reported {len(unexpected)} unexpected skipped test(s):",
        file=sys.stderr,
    )
    for item in unexpected:
        print(f"  - {item}", file=sys.stderr)
    return 1


def run_python(args: argparse.Namespace) -> int:
    if args.cwd is not None:
        os.chdir(args.cwd)
    suite = unittest.TestLoader().discover(
        start_dir=args.start_dir,
        pattern=args.pattern,
        top_level_dir=args.top_level_dir,
    )
    result = unittest.TextTestRunner(verbosity=args.verbosity).run(suite)
    if not result.wasSuccessful():
        return 1
    skipped = []
    for test, reason in result.skipped:
        test_id = test.id() if hasattr(test, "id") else str(test)
        label = f"{test_id} ({reason})" if reason else test_id
        skipped.append((test_id, label))
    unexpected_ids = check_allowed_skips([test_id for test_id, _ in skipped], args.allow_skip)
    if unexpected_ids:
        unexpected_labels = []
        remaining = list(args.allow_skip)
        for test_id, label in skipped:
            if test_id in remaining:
                remaining.remove(test_id)
            else:
                unexpected_labels.append(label)
        return report_unexpected_skips("python", unexpected_labels)
    if result.testsRun == 0:
        print("error: no Python tests ran", file=sys.stderr)
        return 1
    return 0


def ensure_go_json_flag(command: list[str]) -> list[str]:
    if "-json" in command:
        return command
    if len(command) >= 2 and command[1] == "test":
        return [command[0], command[1], "-json", *command[2:]]
    return [*command, "-json"]


def run_go(args: argparse.Namespace) -> int:
    command = ensure_go_json_flag(strip_command(args.command))
    process = subprocess.Popen(
        command,
        cwd=args.cwd,
        stdout=subprocess.PIPE,
        stderr=None,
        text=True,
    )
    assert process.stdout is not None
    passed_tests = 0
    skipped_tests: list[str] = []
    json_events = 0
    for line in process.stdout:
        stripped = line.strip()
        if not stripped:
            continue
        try:
            event = json.loads(stripped)
        except json.JSONDecodeError:
            sys.stdout.write(line)
            sys.stdout.flush()
            continue
        if not isinstance(event, dict):
            sys.stdout.write(line)
            sys.stdout.flush()
            continue
        json_events += 1
        action = event.get("Action")
        output = event.get("Output")
        if action == "output" and isinstance(output, str):
            sys.stdout.write(output)
            sys.stdout.flush()
        elif action == "build-output" and isinstance(output, str):
            sys.stderr.write(output)
            sys.stderr.flush()
        test_name = event.get("Test")
        package = event.get("Package", "")
        if test_name:
            test_id = f"{package}::{test_name}" if package else test_name
            if action == "pass":
                passed_tests += 1
            elif action == "skip":
                skipped_tests.append(test_id)
    returncode = process.wait()
    if returncode != 0:
        return returncode
    if json_events == 0:
        print("error: go test produced no JSON test events", file=sys.stderr)
        return 1
    unexpected = check_allowed_skips(skipped_tests, args.allow_skip)
    if unexpected:
        return report_unexpected_skips("go", unexpected)
    if passed_tests == 0:
        print("error: no Go tests passed", file=sys.stderr)
        return 1
    return 0


def run_vitest(args: argparse.Namespace) -> int:
    command = strip_command(args.command)
    base_dir = Path(args.cwd).resolve() if args.cwd else Path.cwd().resolve()
    with tempfile.TemporaryDirectory(prefix="boxdb-vitest-") as tmp:
        report_path = Path(tmp) / "report.json"
        full_command = [
            *command,
            "--allowOnly=false",
            "--reporter=default",
            "--reporter=json",
            f"--outputFile.json={report_path}",
        ]
        completed = subprocess.run(full_command, cwd=args.cwd, check=False)
        if completed.returncode != 0:
            return completed.returncode
        if not report_path.is_file():
            print("error: vitest did not write its JSON report", file=sys.stderr)
            return 1
        try:
            report = json.loads(report_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as error:
            print(f"error: failed to read vitest JSON report: {error}", file=sys.stderr)
            return 1

    skipped_ids: list[str] = []
    skipped_labels: list[str] = []
    for file_result in report.get("testResults", []):
        raw_name = file_result.get("name", "")
        try:
            rel_name = Path(raw_name).resolve().relative_to(base_dir).as_posix()
        except ValueError:
            rel_name = raw_name
        for assertion in file_result.get("assertionResults", []):
            status = assertion.get("status", "")
            if status != "passed":
                full_name = assertion.get("fullName") or assertion.get("title") or "<unnamed>"
                test_id = f"{rel_name}::{full_name}" if rel_name else full_name
                skipped_ids.append(test_id)
                skipped_labels.append(f"{test_id} [{status}]")

    unexpected_ids = check_allowed_skips(skipped_ids, args.allow_skip)
    if unexpected_ids:
        remaining = list(args.allow_skip)
        unexpected_labels = []
        for test_id, label in zip(skipped_ids, skipped_labels):
            if test_id in remaining:
                remaining.remove(test_id)
            else:
                unexpected_labels.append(label)
        return report_unexpected_skips("vitest", unexpected_labels)

    num_total = report.get("numTotalTests", 0)
    num_passed = report.get("numPassedTests", 0)
    num_pending = report.get("numPendingTests", 0)
    num_todo = report.get("numTodoTests", 0)
    num_failed = report.get("numFailedTests", 0)
    allowed_skips = len(skipped_ids)
    if (
        not report.get("success", False)
        or num_failed != 0
        or (num_pending + num_todo) != allowed_skips
        or num_total != num_passed + allowed_skips
    ):
        print(
            "error: vitest report contains unattributed skipped/non-passing tests "
            f"(total={num_total}, passed={num_passed}, failed={num_failed}, "
            f"pending={num_pending}, todo={num_todo})",
            file=sys.stderr,
        )
        return 1
    if num_passed <= 0:
        print("error: no Vitest tests passed", file=sys.stderr)
        return 1
    return 0


def run_rust(args: argparse.Namespace) -> int:
    command = strip_command(args.command)
    process = subprocess.Popen(
        command,
        cwd=args.cwd,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    assert process.stdout is not None
    current_target: str | None = None
    block_ignored: list[str] = []
    skipped_tests: list[str] = []
    total_passed = 0
    total_filtered_out = 0
    summary_count = 0

    for raw_line in process.stdout:
        sys.stdout.write(raw_line)
        sys.stdout.flush()
        line = ANSI_RE.sub("", raw_line).rstrip("\r\n")

        running = RUST_RUNNING_RE.match(line)
        if running:
            current_target = running.group(1).replace("\\", "/")
            block_ignored.clear()
            continue

        doctest = RUST_DOCTEST_RE.match(line)
        if doctest:
            current_target = f"doc-tests:{doctest.group(1)}"
            block_ignored.clear()
            continue

        ignored = RUST_IGNORED_RE.match(line)
        if ignored:
            block_ignored.append(ignored.group(1))
            continue

        summary = RUST_SUMMARY_RE.search(line)
        if summary:
            summary_count += 1
            total_passed += int(summary.group(2))
            block_ignored_count = int(summary.group(4))
            total_filtered_out += int(summary.group(6))
            if block_ignored_count > 0:
                if len(block_ignored) == block_ignored_count:
                    for name in block_ignored:
                        test_id = f"{current_target}::{name}" if current_target else name
                        skipped_tests.append(test_id)
                else:
                    target = current_target or "<unknown>"
                    skipped_tests.append(
                        f"{target}::<unattributed ignored tests: "
                        f"{block_ignored_count} ignored, {len(block_ignored)} named>"
                    )
            block_ignored.clear()

    returncode = process.wait()
    if returncode != 0:
        return returncode

    unexpected = check_allowed_skips(skipped_tests, args.allow_skip)
    if unexpected:
        return report_unexpected_skips("rust", unexpected)
    if total_filtered_out > 0:
        print(
            f"error: rust reported {total_filtered_out} filtered out test(s)",
            file=sys.stderr,
        )
        return 1
    if summary_count == 0 or total_passed == 0:
        print("error: no Rust tests passed", file=sys.stderr)
        return 1
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="runner", required=True)

    py = subparsers.add_parser("python", help="Run Python unittest discovery")
    py.add_argument("--cwd", default=None)
    py.add_argument("--start-dir", default=".")
    py.add_argument("--pattern", default="test_*.py")
    py.add_argument("--top-level-dir", default=None)
    py.add_argument("--verbosity", type=int, default=2)
    py.add_argument("--allow-skip", action="append", default=[])
    py.set_defaults(handler=run_python)

    go = subparsers.add_parser("go", help="Run Go tests via go test -json")
    go.add_argument("--cwd", default=None)
    go.add_argument("--allow-skip", action="append", default=[])
    go.add_argument("command", nargs=argparse.REMAINDER)
    go.set_defaults(handler=run_go)

    vitest = subparsers.add_parser("vitest", help="Run Vitest with JSON report verification")
    vitest.add_argument("--cwd", default=None)
    vitest.add_argument("--allow-skip", action="append", default=[])
    vitest.add_argument("command", nargs=argparse.REMAINDER)
    vitest.set_defaults(handler=run_vitest)

    rust = subparsers.add_parser("rust", help="Run Cargo tests and reject unexpected ignored tests")
    rust.add_argument("--cwd", default=None)
    rust.add_argument("--allow-skip", action="append", default=[])
    rust.add_argument("command", nargs=argparse.REMAINDER)
    rust.set_defaults(handler=run_rust)

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    return args.handler(args)


if __name__ == "__main__":
    raise SystemExit(main())
