use boxdb::{CheckMode, CheckStatus, Database, Format, Value};
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Replicator(Child);
impl Drop for Replicator {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn litestream_restore(replica: &str, destination: &Path) -> std::process::Output {
    Command::new("litestream")
        .args([
            "restore",
            "-integrity-check",
            "full",
            "-o",
            destination.to_str().unwrap(),
            replica,
        ])
        .output()
        .expect("install original Litestream to run this integration test")
}

#[test]
fn original_litestream_replicates_while_writing_and_restores_typed_database() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("source.db");
    let config = temp.path().join("litestream.yml");
    let replica_dir = temp.path().join("replica");
    let replica = format!("file://{}", replica_dir.display());

    let mut db = Database::open(&path, Format::Binary).unwrap();
    db.execute(
        "CREATE TABLE records (
            id INT64 PRIMARY KEY,
            at INSTANT NOT NULL,
            amount DECIMAL(12, 2) NOT NULL,
            small UINT8 NOT NULL,
            big UINT64 NOT NULL,
            uid UUID NOT NULL READONLY,
            status ENUM('todo', 'done') NOT NULL,
            tags TEXT[],
            raw BYTEA NOT NULL,
            doubled DECIMAL(12, 2) GENERATED ALWAYS AS (amount * 2) STORED
        );
        CREATE INDEX idx_records_at ON records(at);
        CREATE INDEX idx_records_amount ON records(amount);
        INSERT INTO records(id, at, amount, small, big, uid, status, tags, raw) VALUES (
            1,
            '2024-01-01T04:00:00+04:00',
            '12.50',
            250,
            18446744073709551615,
            '550e8400-e29b-41d4-a716-446655440000',
            'todo',
            '[\"alpha\"]',
            X'00ff'
        );",
    )
    .unwrap();

    // Start continuous Litestream replication against the live WAL database.
    std::fs::write(
        &config,
        format!(
            "dbs:\n  - path: \"{}\"\n    monitor-interval: 50ms\n    replica:\n      url: \"{}\"\n      sync-interval: 50ms\n",
            path.display(),
            replica
        ),
    )
    .unwrap();
    let mut replicator = Replicator(
        Command::new("litestream")
            .args(["replicate", "-config", config.to_str().unwrap()])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("install original Litestream to run this integration test"),
    );

    // Perform live writes, updates, and schema alterations while Litestream is
    // actively replicating the WAL.
    db.execute(
        "INSERT INTO records(id, at, amount, small, big, uid, status, tags, raw) VALUES (
            2,
            '2024-02-29T00:00:00.123456Z',
            '99.95',
            7,
            9223372036854775808,
            '11111111-2222-3333-4444-555555555555',
            'done',
            '[\"beta\",\"gamma\"]',
            X'643132'
        );",
    )
    .unwrap();
    thread::sleep(Duration::from_millis(120));
    db.execute(
        "ALTER TABLE records ADD COLUMN clock TIME DEFAULT '08:30:00';
         UPDATE records SET status = 'done' WHERE id = 1;
         INSERT INTO records(id, at, amount, small, big, uid, status, tags, raw, clock) VALUES (
            3,
            '2025-06-15T12:00:00Z',
            '0.25',
            255,
            0,
            '22222222-3333-4444-5555-666666666666',
            'todo',
            '[]',
            X'',
            '23:59:59.999999'
        );",
    )
    .unwrap();

    // Poll until the live replicator has shipped all three rows to the replica.
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut restored_path = None;
    let mut attempt = 0usize;
    let mut last_stderr = String::new();
    while Instant::now() < deadline {
        if let Some(status) = replicator.0.try_wait().unwrap() {
            let mut stderr = String::new();
            if let Some(mut pipe) = replicator.0.stderr.take() {
                use std::io::Read;
                let _ = pipe.read_to_string(&mut stderr);
            }
            panic!("litestream replicate exited prematurely ({status}): {stderr}");
        }
        attempt += 1;
        let candidate = temp.path().join(format!("restored-{attempt}.db"));
        let output = litestream_restore(&replica, &candidate);
        if output.status.success() {
            if let Ok(mut check_db) = Database::open(&candidate, Format::Binary)
                && let Ok(res) = check_db.execute("SELECT COUNT(*) FROM records")
                && res[0].rows == vec![vec![Value::Integer(3)]]
            {
                restored_path = Some(candidate);
                break;
            }
        } else {
            last_stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        }
        thread::sleep(Duration::from_millis(100));
    }

    drop(replicator);
    drop(db);

    let restored_path = restored_path.unwrap_or_else(|| {
        panic!("Litestream replica did not receive all live writes in time; last restore stderr: {last_stderr}")
    });

    // Run full BoxDB diagnostics on the restored database.
    let report = Database::check_file(&restored_path, CheckMode::Full).unwrap();
    assert_eq!(report.status, CheckStatus::Valid, "{report:?}");
    assert!(report.complete, "{report:?}");
    assert!(report.issues.is_empty(), "{report:?}");

    // Verify BoxDB typed reads, native typeof, indexed lookups, and constraints.
    let mut restored = Database::open(&restored_path, Format::Binary).unwrap();
    assert_eq!(
        restored
            .execute(
                "SELECT id, at, amount, small, big, uid, status, tags, raw, doubled, clock,
                        typeof(at), typeof(amount), typeof(small), typeof(big), typeof(clock)
                 FROM records ORDER BY id",
            )
            .unwrap()[0]
            .rows,
        vec![
            vec![
                Value::Integer(1),
                Value::Instant("2024-01-01T00:00:00.000000Z".into()),
                Value::Decimal("12.50".into()),
                Value::UnsignedInteger(250),
                Value::UnsignedInteger(u64::MAX),
                Value::Uuid("550e8400-e29b-41d4-a716-446655440000".into()),
                Value::Text("done".into()),
                Value::Array(vec![Value::Text("alpha".into())]),
                Value::Bytea(vec![0x00, 0xff]),
                Value::Decimal("25.00".into()),
                Value::Time("08:30:00.000000".into()),
                Value::Text("instant".into()),
                Value::Text("decimal".into()),
                Value::Text("uint8".into()),
                Value::Text("uint64".into()),
                Value::Text("time".into()),
            ],
            vec![
                Value::Integer(2),
                Value::Instant("2024-02-29T00:00:00.123456Z".into()),
                Value::Decimal("99.95".into()),
                Value::UnsignedInteger(7),
                Value::UnsignedInteger(1 << 63),
                Value::Uuid("11111111-2222-3333-4444-555555555555".into()),
                Value::Text("done".into()),
                Value::Array(vec![
                    Value::Text("beta".into()),
                    Value::Text("gamma".into())
                ]),
                Value::Bytea(b"d12".to_vec()),
                Value::Decimal("199.90".into()),
                Value::Time("08:30:00.000000".into()),
                Value::Text("instant".into()),
                Value::Text("decimal".into()),
                Value::Text("uint8".into()),
                Value::Text("uint64".into()),
                Value::Text("time".into()),
            ],
            vec![
                Value::Integer(3),
                Value::Instant("2025-06-15T12:00:00.000000Z".into()),
                Value::Decimal("0.25".into()),
                Value::UnsignedInteger(255),
                Value::UnsignedInteger(0),
                Value::Uuid("22222222-3333-4444-5555-666666666666".into()),
                Value::Text("todo".into()),
                Value::Array(vec![]),
                Value::Bytea(vec![]),
                Value::Decimal("0.50".into()),
                Value::Time("23:59:59.999999".into()),
                Value::Text("instant".into()),
                Value::Text("decimal".into()),
                Value::Text("uint8".into()),
                Value::Text("uint64".into()),
                Value::Text("time".into()),
            ],
        ]
    );
    assert_eq!(
        restored
            .execute("SELECT id FROM records INDEXED BY idx_records_amount WHERE amount = '99.950'")
            .unwrap()[0]
            .rows,
        vec![vec![Value::Integer(2)]]
    );
    assert_eq!(
        restored
            .execute(
                "SELECT id FROM records INDEXED BY idx_records_at WHERE at = '2024-01-01T00:00:00Z'"
            )
            .unwrap()[0]
            .rows,
        vec![vec![Value::Integer(1)]]
    );

    // Validation and constraints must hold on writes after restore.
    for invalid_sql in [
        "UPDATE records SET at = 'not-an-instant' WHERE id = 1",
        "UPDATE records SET amount = '1.234' WHERE id = 1",
        "UPDATE records SET small = 256 WHERE id = 1",
        "UPDATE records SET status = 'invalid' WHERE id = 1",
        "UPDATE records SET uid = '550e8400-e29b-41d4-a716-446655440000' WHERE id = 1",
        "UPDATE records SET clock = '25:00:00' WHERE id = 1",
    ] {
        assert!(
            restored.execute(invalid_sql).is_err(),
            "expected restored DB to reject: {invalid_sql}"
        );
    }
}
