use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
const BIN: &str = env!("CARGO_BIN_EXE_boxdb");

#[test]
fn recovery_commands_publish_new_files_and_machine_readable_reports() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.yaml");
    let recovered = directory.path().join("recovered.db");
    let repaired = directory.path().join("repaired.db");
    let readable = directory.path().join("recovered.yaml");
    let mut db = boxdb::Database::open(&source, boxdb::Format::Readable).unwrap();
    db.execute("CREATE TABLE items(id INTEGER PRIMARY KEY); INSERT INTO items VALUES(1)")
        .unwrap();
    drop(db);
    for (command, destination, extra) in [
        ("recover", &recovered, vec![]),
        ("repair", &repaired, vec!["--rebuild-indexes"]),
        ("recover", &readable, vec!["--format", "readable"]),
    ] {
        let output = Command::new(BIN)
            .arg(command)
            .arg(&source)
            .arg(destination)
            .arg("--json")
            .args(extra)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["output"]["status"], "valid");
        assert_eq!(report["recovered_rows"], 1);
    }
}

#[test]
fn check_reports_invalid_files_as_json_and_never_creates_a_source() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("data.db");
    let missing = Command::new(BIN)
        .arg("check")
        .arg(&path)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(!path.exists());
    std::fs::write(&path, b"SQLite format 3\0broken").unwrap();
    let output = Command::new(BIN)
        .arg("check")
        .arg(&path)
        .args(["--full", "--json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["status"], "invalid");
    assert!(!report["issues"].as_array().unwrap().is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), b"SQLite format 3\0broken");
}

#[test]
fn cli_provides_bundled_extensions_without_loading_shared_libraries() {
    let output = Command::new(BIN)
        .args(["--json", "-e", "SELECT decimal_div('0.3','1',1,'half_even') AS amount, text_lower('ПРИВЕТ') AS word, regexp_substr('order #123','\\d+') AS digits, vec_distance_cosine('[1,0]','[0,1]') AS distance"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        result["rows"][0],
        serde_json::json!([
            {"Decimal": "0.3"}, {"Text": "привет"}, {"Text": "123"}, {"Real": 1.0},
        ])
    );
}

#[test]
fn cli_reports_boxdb_name_and_release_version() {
    let output = Command::new(BIN).arg("--version").output().unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        concat!("boxdb ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn cli_prints_standalone_values_with_column_names() {
    let output = Command::new(BIN)
        .args(["-e", "VALUES (1,'Ada'),(2,'Grace')"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        "column1\tcolumn2\n1\tAda\n2\tGrace"
    );
}

#[test]
fn cli_executes_sql_reopens_readable_files_and_reports_type_errors() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("data.yaml");
    let first = Command::new(BIN)
        .arg(&path)
        .args([
            "--format",
            "readable",
            "-e",
            "CREATE TABLE t(n INT32,name TEXT); INSERT INTO t VALUES(1,'a;b'); SELECT name FROM t",
        ])
        .output()
        .unwrap();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(String::from_utf8(first.stdout).unwrap().trim(), "name\na;b");
    let second = Command::new(BIN)
        .arg(&path)
        .args(["--json", "-e", "SELECT n FROM t"])
        .output()
        .unwrap();
    assert!(second.status.success());
    let result: serde_json::Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(result["rows"][0][0]["Integer"], 1);
    let bad = Command::new(BIN)
        .arg(&path)
        .args(["-e", "INSERT INTO t VALUES(2147483648,'wrong')"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("CHECK"));
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .starts_with("- {boxdb: 5}\n")
    );
}

#[test]
fn cli_reads_sql_from_stdin_and_converts_without_overwriting_destination() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.boxdb");
    let dest = temp.path().join("dest.yaml");
    let mut child = Command::new(BIN)
        .arg(&source)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"CREATE TABLE t(n INT64);\nINSERT INTO t VALUES(7);\nSELECT n FROM t;")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "n\n7");
    let convert = Command::new(BIN)
        .arg("convert")
        .arg(&source)
        .arg(&dest)
        .args(["--format", "readable"])
        .output()
        .unwrap();
    assert!(
        convert.status.success(),
        "{}",
        String::from_utf8_lossy(&convert.stderr)
    );
    let again = Command::new(BIN)
        .arg("convert")
        .arg(&source)
        .arg(&dest)
        .args(["--format", "binary"])
        .output()
        .unwrap();
    assert!(!again.status.success());
}

#[test]
fn cli_accepts_multiline_sqlite_trigger_bodies() {
    let mut child = Command::new(BIN)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"CREATE TABLE t(n INT64);\nCREATE TABLE log(n INT64);\nCREATE TRIGGER track AFTER INSERT ON t BEGIN\n INSERT INTO log VALUES(NEW.n);\n INSERT INTO log VALUES(NEW.n+1);\nEND;\nINSERT INTO t VALUES(5);\nSELECT n FROM log ORDER BY n;\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "n\n5\n6");
}

struct Session {
    child: Child,
    results: Receiver<serde_json::Value>,
}
impl Session {
    fn open(path: &std::path::Path) -> Self {
        let mut child = Command::new(BIN)
            .arg(path)
            .args(["--format", "readable", "--json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (sender, results) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let result = serde_json::from_str(&line).unwrap();
                if sender.send(result).is_err() {
                    break;
                }
            }
        });
        Self { child, results }
    }
    fn send(&mut self, sql: &str) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{sql}").unwrap();
    }
    fn execute(&mut self, sql: &str) -> serde_json::Value {
        self.send(sql);
        self.results
            .recv_timeout(Duration::from_secs(20))
            .expect("CLI query acknowledgement")
    }
    fn kill(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn cli_crash_preserves_acknowledged_commits_and_discards_pending_writes() {
    use boxdb::{Database, Format, Value};
    for commit in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("crash.yaml");
        let mut session = Session::open(&path);
        assert_eq!(
            session.execute(
                "CREATE TABLE t(n INT64); INSERT INTO t VALUES(1); SELECT COUNT(*) FROM t;"
            )["rows"][0][0]["Integer"],
            1
        );
        let sql = if commit {
            "BEGIN; INSERT INTO t VALUES(2); COMMIT; SELECT COUNT(*) FROM t;"
        } else {
            "BEGIN; INSERT INTO t VALUES(2); SELECT COUNT(*) FROM t;"
        };
        assert_eq!(session.execute(sql)["rows"][0][0]["Integer"], 2);
        session.kill();
        let mut db = Database::open(&path, Format::Readable).unwrap();
        let expected = if commit {
            vec![vec![Value::Integer(1)], vec![Value::Integer(2)]]
        } else {
            vec![vec![Value::Integer(1)]]
        };
        assert_eq!(
            db.execute("SELECT n FROM t ORDER BY n").unwrap()[0].rows,
            expected
        );
    }
}

#[test]
fn interrupting_readable_commit_leaves_a_complete_old_or_new_database() {
    use boxdb::{Database, Format, Value};
    // Different interruption delays exercise publication without depending on
    // private callbacks or temporary-file names. Either commit outcome is valid.
    for delay in [0, 2, 10, 25] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("interrupted.yaml");
        let mut session = Session::open(&path);
        assert_eq!(session.execute("CREATE TABLE t(id INT64 PRIMARY KEY,body TEXT,revision INT64); BEGIN; WITH RECURSIVE rows(n) AS(VALUES(1) UNION ALL SELECT n+1 FROM rows WHERE n<1500) INSERT INTO t SELECT n,printf('%04096d',0),0 FROM rows; COMMIT; SELECT COUNT(*) FROM t;")["rows"][0][0]["Integer"], 1500);
        assert_eq!(
            session.execute(
                "BEGIN; UPDATE t SET revision=1 WHERE id=1; SELECT revision FROM t WHERE id=1;"
            )["rows"][0][0]["Integer"],
            1
        );
        session.send("COMMIT; SELECT COUNT(*) FROM t;");
        std::thread::sleep(Duration::from_millis(delay));
        session.kill();
        let mut db = Database::open(&path, Format::Readable).unwrap();
        let row = &db
            .execute("SELECT COUNT(*),SUM(id),SUM(length(body)),SUM(revision) FROM t")
            .unwrap()[0]
            .rows[0];
        let old = vec![
            Value::Integer(1500),
            Value::Integer(1_125_750),
            Value::Integer(6_144_000),
            Value::Integer(0),
        ];
        let new = vec![
            Value::Integer(1500),
            Value::Integer(1_125_750),
            Value::Integer(6_144_000),
            Value::Integer(1),
        ];
        assert!(row == &old || row == &new, "delay={delay}: {row:?}");
        assert_eq!(
            db.execute("PRAGMA quick_check").unwrap()[0].rows,
            vec![vec![Value::Text("ok".into())]]
        );
    }
}

fn run_stdin(args: &[&str], input: &str) -> std::process::Output {
    let mut child = Command::new(BIN)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn fmt_stdin_formats_sql_and_migrations_and_checks_without_stdout() {
    let input = "-- migrate:up\ncreate table Tasks(ID int64 primary key readonly, Tags text[]);\n-- migrate:down\n";
    let expected = "-- migrate:up\nCREATE TABLE tasks (\n    id INT64 PRIMARY KEY READONLY,\n    tags TEXT[]\n);\n\n-- migrate:down\n";

    let ok = run_stdin(&["fmt", "--stdin"], input);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(String::from_utf8(ok.stdout).unwrap(), expected);

    let check_fail = run_stdin(&["fmt", "--stdin", "--check"], input);
    assert!(!check_fail.status.success());
    assert!(check_fail.stdout.is_empty());

    let check_ok = run_stdin(&["fmt", "--stdin", "--check"], expected);
    assert!(
        check_ok.status.success(),
        "{}",
        String::from_utf8_lossy(&check_ok.stderr)
    );
    assert!(check_ok.stdout.is_empty());

    let bad = run_stdin(
        &["fmt", "--stdin", "--stdin-path", "db/migrations/001.sql"],
        "SELECT 'unterminated",
    );
    assert!(!bad.status.success());
    assert!(bad.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(stderr.contains("db/migrations/001.sql"), "stderr: {stderr}");
    assert!(stderr.contains("1:8"), "stderr: {stderr}");
}

#[test]
fn fmt_files_and_directories_format_in_place_and_skip_ignored_dirs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let nested = root.join("migrations");
    std::fs::create_dir_all(&nested).unwrap();
    let f1 = root.join("a.sql");
    let f2 = nested.join("b.sql");
    let txt = root.join("notes.txt");
    std::fs::write(&f1, "select ID from Users;").unwrap();
    std::fs::write(&f2, "create table t(id int64);").unwrap();
    std::fs::write(&txt, "select ignored;").unwrap();

    for ignored in [".git", "node_modules", "target"] {
        let dir = root.join(ignored);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("skip.sql"), "select   1").unwrap();
    }

    let check_before = Command::new(BIN)
        .args(["fmt", "--check"])
        .arg(root)
        .output()
        .unwrap();
    assert!(!check_before.status.success());
    let stderr = String::from_utf8_lossy(&check_before.stderr);
    assert!(stderr.contains("a.sql"), "stderr: {stderr}");
    assert!(stderr.contains("b.sql"), "stderr: {stderr}");
    assert!(!stderr.contains("skip.sql"), "stderr: {stderr}");
    assert_eq!(
        std::fs::read_to_string(&f1).unwrap(),
        "select ID from Users;"
    );

    let write_out = Command::new(BIN).arg("fmt").arg(root).output().unwrap();
    assert!(
        write_out.status.success(),
        "{}",
        String::from_utf8_lossy(&write_out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&f1).unwrap(),
        "SELECT id FROM users;\n"
    );
    assert_eq!(
        std::fs::read_to_string(&f2).unwrap(),
        "CREATE TABLE t (\n    id INT64\n);\n"
    );
    assert_eq!(std::fs::read_to_string(&txt).unwrap(), "select ignored;");
    for ignored in [".git", "node_modules", "target"] {
        assert_eq!(
            std::fs::read_to_string(root.join(ignored).join("skip.sql")).unwrap(),
            "select   1"
        );
    }

    let mtime_before = std::fs::metadata(&f1).unwrap().modified().unwrap();
    let check_after = Command::new(BIN)
        .args(["fmt", "--check"])
        .arg(root)
        .output()
        .unwrap();
    assert!(
        check_after.status.success(),
        "{}",
        String::from_utf8_lossy(&check_after.stderr)
    );
    let fmt_again = Command::new(BIN).arg("fmt").arg(&f1).output().unwrap();
    assert!(fmt_again.status.success());
    assert_eq!(
        std::fs::metadata(&f1).unwrap().modified().unwrap(),
        mtime_before
    );
}

#[test]
fn fmt_preserves_invalid_file_and_rejects_missing_arguments_or_paths() {
    let temp = tempfile::tempdir().unwrap();
    let bad = temp.path().join("bad.sql");
    std::fs::write(&bad, "CREATE TABLE t (id INT64").unwrap();
    let err = Command::new(BIN).arg("fmt").arg(&bad).output().unwrap();
    assert!(!err.status.success());
    let stderr = String::from_utf8_lossy(&err.stderr);
    assert!(stderr.contains("bad.sql"), "stderr: {stderr}");
    assert_eq!(
        std::fs::read_to_string(&bad).unwrap(),
        "CREATE TABLE t (id INT64"
    );

    let no_args = Command::new(BIN).arg("fmt").output().unwrap();
    assert!(!no_args.status.success());

    let missing = Command::new(BIN)
        .arg("fmt")
        .arg(temp.path().join("nope.sql"))
        .output()
        .unwrap();
    assert!(!missing.status.success());
}

#[test]
fn lint_cli_supports_warnings_errors_json_schema_stdin_and_migrations() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();

    let clean = root.join("clean.sql");
    std::fs::write(&clean, "CREATE TABLE ok (id INT64 PRIMARY KEY);\n").unwrap();
    let out = Command::new(BIN)
        .args(["lint"])
        .arg(&clean)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let warn_file = root.join("warn.sql");
    std::fs::write(
        &warn_file,
        "CREATE TABLE items (state TEXT CHECK (state IN ('a', 'b')));\n",
    )
    .unwrap();
    let warn_out = Command::new(BIN)
        .args(["lint"])
        .arg(&warn_file)
        .output()
        .unwrap();
    assert!(
        warn_out.status.success(),
        "warnings should exit 0: {}",
        String::from_utf8_lossy(&warn_out.stderr)
    );
    let warn_stdout = String::from_utf8_lossy(&warn_out.stdout);
    assert!(warn_stdout.contains("prefer-enum"), "stdout: {warn_stdout}");
    assert!(warn_stdout.contains(":1:"), "stdout: {warn_stdout}");

    let err_file = root.join("err.sql");
    std::fs::write(&err_file, "CREATE TABLE bad (n INT);\n").unwrap();
    let err_json = Command::new(BIN)
        .args(["lint", "--json"])
        .arg(&err_file)
        .output()
        .unwrap();
    assert_eq!(err_json.status.code(), Some(1));
    assert!(
        err_json.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&err_json.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&err_json.stdout).unwrap();
    assert_eq!(report["errors"], 1);
    assert_eq!(report["warnings"], 0);
    assert_eq!(report["files"], 1);
    assert_eq!(report["diagnostics"][0]["rule"], "unsupported-type");

    let schema = root.join("schema.yaml");
    std::fs::write(
        &schema,
        "format: boxdb-schema\nversion: 1\ntables:\n  users:\n    columns:\n      id: INTEGER PRIMARY KEY READONLY\n",
    )
    .unwrap();
    let stdin_out = run_stdin(
        &[
            "lint",
            "--stdin",
            "--stdin-path",
            "query.sql",
            "--schema",
            schema.to_str().unwrap(),
            "--json",
        ],
        "REPLACE INTO users (id) VALUES (1);\n",
    );
    assert!(stdin_out.status.success());
    let stdin_report: serde_json::Value = serde_json::from_slice(&stdin_out.stdout).unwrap();
    assert_eq!(stdin_report["warnings"], 1);
    assert_eq!(stdin_report["diagnostics"][0]["path"], "query.sql");
    assert_eq!(stdin_report["diagnostics"][0]["rule"], "readonly-replace");

    let mig_dir = root.join("migrations");
    std::fs::create_dir_all(&mig_dir).unwrap();
    std::fs::write(
        mig_dir.join("20260101000001_vtab.sql"),
        "-- migrate:up\nCREATE VIRTUAL TABLE docs USING fts5(body);\n-- migrate:down\nDROP TABLE docs;\n",
    )
    .unwrap();
    let readable = Command::new(BIN)
        .args(["lint", "--check-down", "--format", "readable"])
        .arg(&mig_dir)
        .output()
        .unwrap();
    assert_eq!(readable.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&readable.stdout).contains("readable-incompatible"),
        "{}",
        String::from_utf8_lossy(&readable.stdout)
    );

    let no_args = Command::new(BIN).arg("lint").output().unwrap();
    assert!(!no_args.status.success());
    let missing = Command::new(BIN)
        .args(["lint"])
        .arg(root.join("missing.sql"))
        .output()
        .unwrap();
    assert!(!missing.status.success());
}
