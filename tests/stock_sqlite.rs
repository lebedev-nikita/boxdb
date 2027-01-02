use boxdb::{Database, Format, Value};
use std::{path::Path, process::Command};

fn run_stock_sqlite(path: &Path, sql: &str) -> String {
    let output = Command::new("sqlite3")
        .arg("-bail")
        .arg(path)
        .arg(sql)
        .output()
        .expect("install unmodified sqlite3 to run stock SQLite compatibility tests");
    assert!(
        output.status.success(),
        "stock sqlite3 failed for `{sql}`:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    String::from_utf8(output.stdout).expect("sqlite3 output must be UTF-8")
}

fn verify_stock_sqlite(path: &Path, stage: &str, tables: &[(&str, usize)]) {
    let schema = run_stock_sqlite(
        path,
        "SELECT name, sql FROM sqlite_schema WHERE type='table' ORDER BY name;",
    );
    for (table, _) in tables {
        assert!(
            schema.contains(table),
            "{stage}: missing {table} in {schema}"
        );
    }
    assert!(
        !schema.contains("__boxdb_decimal_valid"),
        "{stage}: non-standard function in schema: {schema}"
    );

    for (table, expected_rows) in tables {
        let info = run_stock_sqlite(path, &format!("PRAGMA table_xinfo({table});"));
        assert!(
            !info.trim().is_empty(),
            "{stage}: empty table_xinfo for {table}"
        );
        let count = run_stock_sqlite(path, &format!("SELECT COUNT(*) FROM {table};"));
        assert_eq!(
            count.trim(),
            expected_rows.to_string(),
            "{stage}: unexpected row count for {table}"
        );
    }

    let quick = run_stock_sqlite(path, "PRAGMA quick_check;");
    assert_eq!(quick.trim(), "ok", "{stage}: quick_check failed: {quick}");
    let integrity = run_stock_sqlite(path, "PRAGMA integrity_check;");
    assert_eq!(
        integrity.trim(),
        "ok",
        "{stage}: integrity_check failed: {integrity}"
    );
}

#[test]
fn stock_sqlite_opens_and_reads_schema_with_all_supported_column_types() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("all_types.db");
    let mut db = Database::open(&path, Format::Binary).unwrap();

    db.execute(
        "CREATE TABLE all_types (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            i8 INT8 NOT NULL,
            i16 INT16 NOT NULL,
            i32 INT32 NOT NULL,
            i64 INT64 NOT NULL,
            u8 UINT8 NOT NULL DEFAULT 7,
            u16 UINT16 NOT NULL DEFAULT 300,
            u32 UINT32 NOT NULL DEFAULT 70000,
            u64 UINT64 NOT NULL DEFAULT 18446744073709551615,
            r REAL NOT NULL,
            d DOUBLE NOT NULL,
            dec DECIMAL NOT NULL,
            dec_ps DECIMAL(12, 2) NOT NULL DEFAULT '10.50',
            dec_p DECIMAL(10) NOT NULL DEFAULT '42',
            flag BOOLEAN NOT NULL DEFAULT TRUE,
            flag2 BOOL NOT NULL DEFAULT FALSE,
            txt TEXT NOT NULL,
            vc VARCHAR NOT NULL,
            vc_n VARCHAR(16) NOT NULL,
            status ENUM('todo', 'doing', 'done') NOT NULL DEFAULT 'todo',
            raw BLOB NOT NULL,
            bin BYTEA NOT NULL,
            uid UUID NOT NULL,
            doc JSON NOT NULL,
            ts INSTANT NOT NULL DEFAULT '2026-10-13T16:00:00+04:00',
            day DATE NOT NULL,
            clock TIME NOT NULL DEFAULT '08:30:00',
            dt DATETIME NOT NULL,
            span INTERVAL NOT NULL,
            anything ANY,
            tags TEXT[],
            matrix INT64[][],
            amounts DECIMAL(12, 2)[],
            moments INSTANT[],
            bigs UINT64[],
            states ENUM('todo', 'done')[],
            blobs BYTEA[],
            tenant_id UUID NOT NULL READONLY,
            gen_dec DECIMAL(12, 2) GENERATED ALWAYS AS (dec_ps) STORED,
            gen_ts INSTANT GENERATED ALWAYS AS (ts) VIRTUAL,
            gen_u8 UINT8 GENERATED ALWAYS AS (u8) STORED
        );
        CREATE TABLE serial_pk (
            id SERIAL PRIMARY KEY,
            amount DECIMAL(12, 2) UNIQUE
        );
        CREATE TABLE wr_uint (
            k UINT8 PRIMARY KEY,
            v UINT64 NOT NULL
        ) WITHOUT ROWID;
        CREATE TABLE fk_child (
            id INTEGER PRIMARY KEY,
            amount DECIMAL(12, 2) REFERENCES serial_pk(amount)
        );
        CREATE INDEX idx_all_types_ts ON all_types(ts);
        CREATE UNIQUE INDEX idx_all_types_u64 ON all_types(u64);
        CREATE INDEX idx_all_types_dec ON all_types(dec_ps);
        CREATE INDEX idx_all_types_u8 ON all_types(u8);",
    )
    .unwrap();

    db.execute_params(
        "INSERT INTO all_types (
            i8, i16, i32, i64, u8, u16, u32, u64, r, d,
            dec, dec_ps, dec_p, flag, flag2, txt, vc, vc_n, status,
            raw, bin, uid, doc, ts, day, clock, dt, span, anything,
            tags, matrix, amounts, moments, bigs, states, blobs, tenant_id
        ) VALUES (
            ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
            ?, ?, ?, ?, ?, ?, ?, ?, ?,
            ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
            ?, ?, ?, ?, ?, ?, ?, ?
        )",
        &[
            Value::Integer(-128),
            Value::Integer(32767),
            Value::Integer(-2_147_483_648),
            Value::Integer(i64::MAX),
            Value::UnsignedInteger(255),
            Value::UnsignedInteger(65535),
            Value::UnsignedInteger(4_294_967_295),
            Value::UnsignedInteger(u64::MAX),
            Value::Real(1.25),
            Value::Real(2.5),
            Value::Decimal("12345678901234567890.12345".into()),
            Value::Decimal("12.50".into()),
            Value::Decimal("999".into()),
            Value::Boolean(true),
            Value::Boolean(false),
            Value::Text("hello".into()),
            Value::Text("var".into()),
            Value::Text("short".into()),
            Value::Text("doing".into()),
            Value::Bytea(vec![0, 1, 2]),
            Value::Bytea(b"d12".to_vec()),
            Value::Uuid("550e8400-e29b-41d4-a716-446655440000".into()),
            Value::Json(serde_json::json!({"ok": true})),
            Value::Instant("2026-10-13T16:00:00.123456+04:00".into()),
            Value::Date("2026-10-13".into()),
            Value::Time("12:34:56.789012".into()),
            Value::DateTime("2026-10-13T12:34:56.000000".into()),
            Value::Interval("1 mons 2 days 03:04:05.000006".into()),
            Value::Decimal("0.1".into()),
            Value::Array(vec![Value::Text("a".into()), Value::Text("b".into())]),
            Value::Array(vec![Value::Array(vec![
                Value::Integer(1),
                Value::Integer(2),
            ])]),
            Value::Array(vec![Value::Decimal("3.25".into())]),
            Value::Array(vec![Value::Instant("2026-10-13T16:00:00+04:00".into())]),
            Value::Array(vec![Value::UnsignedInteger(u64::MAX)]),
            Value::Array(vec![Value::Text("done".into())]),
            Value::Array(vec![Value::Bytea(vec![0xff, 0x00])]),
            Value::Uuid("11111111-2222-3333-4444-555555555555".into()),
        ],
    )
    .unwrap();

    db.execute(
        "INSERT INTO serial_pk(amount) VALUES('12.50');
         INSERT INTO wr_uint VALUES(250, 18446744073709551614);
         INSERT INTO fk_child VALUES(1, '12.5');
         ALTER TABLE all_types ADD COLUMN added_dec DECIMAL(8, 2) DEFAULT '1.25';
         ALTER TABLE all_types ADD COLUMN added_ts INSTANT DEFAULT '2026-10-13T16:00:00+04:00';
         ALTER TABLE all_types ADD COLUMN added_u16 UINT16 DEFAULT 1024;
         CREATE TABLE ctas_copy AS SELECT dec, dec_ps, ts, u8, u64, clock FROM all_types;
         VACUUM;",
    )
    .unwrap();

    // Native semantics must survive VACUUM on the same open connection.
    assert_eq!(
        db.execute("SELECT typeof(dec_ps), typeof(ts), typeof(u8) FROM all_types")
            .unwrap()[0]
            .rows,
        vec![vec![
            Value::Text("decimal".into()),
            Value::Text("instant".into()),
            Value::Text("uint8".into()),
        ]]
    );
    assert!(db.execute("UPDATE all_types SET dec_ps='1.234'").is_err());

    let expected_tables = [
        ("all_types", 1),
        ("serial_pk", 1),
        ("wr_uint", 1),
        ("fk_child", 1),
        ("ctas_copy", 1),
    ];

    // Independent unmodified sqlite3 must open the live WAL database and pass
    // all schema, row, and integrity checks.
    verify_stock_sqlite(&path, "live-wal", &expected_tables);
    drop(db);
    verify_stock_sqlite(&path, "closed", &expected_tables);

    // Binary -> Readable -> Binary conversion must also remain stock-SQLite valid.
    let readable = temp.path().join("roundtrip.yaml");
    let roundtrip = temp.path().join("roundtrip.db");
    Database::convert(&path, &readable, Format::Readable).unwrap();
    Database::convert(&readable, &roundtrip, Format::Binary).unwrap();
    verify_stock_sqlite(&roundtrip, "readable-roundtrip", &expected_tables);

    // Reopen through BoxDB and confirm all native semantics, types, indexes and
    // constraints remain intact.
    for db_path in [&path, &roundtrip] {
        let mut reopened = Database::open(db_path, Format::Binary).unwrap();
        assert_eq!(
            reopened
                .execute(
                    "SELECT typeof(dec), typeof(dec_ps), typeof(ts), typeof(u8), typeof(u16),
                            typeof(u32), typeof(u64), typeof(added_dec), typeof(added_ts),
                            typeof(added_u16), added_dec, added_ts, added_u16
                     FROM all_types",
                )
                .unwrap()[0]
                .rows,
            vec![vec![
                Value::Text("decimal".into()),
                Value::Text("decimal".into()),
                Value::Text("instant".into()),
                Value::Text("uint8".into()),
                Value::Text("uint16".into()),
                Value::Text("uint32".into()),
                Value::Text("uint64".into()),
                Value::Text("decimal".into()),
                Value::Text("instant".into()),
                Value::Text("uint16".into()),
                Value::Decimal("1.25".into()),
                Value::Instant("2026-10-13T12:00:00.000000Z".into()),
                Value::UnsignedInteger(1024),
            ]]
        );
        assert_eq!(
            reopened
                .execute(
                    "SELECT dec_ps FROM all_types INDEXED BY idx_all_types_dec WHERE dec_ps='12.5'"
                )
                .unwrap()[0]
                .rows,
            vec![vec![Value::Decimal("12.50".into())]]
        );
        assert_eq!(
            reopened
                .execute("SELECT u8 FROM all_types INDEXED BY idx_all_types_u8 WHERE u8=255")
                .unwrap()[0]
                .rows,
            vec![vec![Value::UnsignedInteger(255)]]
        );
        assert_eq!(
            reopened
                .execute(
                    "SELECT typeof(dec), typeof(ts), typeof(u8), typeof(u64), typeof(clock) FROM ctas_copy"
                )
                .unwrap()[0]
                .rows,
            vec![vec![
                Value::Text("decimal".into()),
                Value::Text("instant".into()),
                Value::Text("uint8".into()),
                Value::Text("uint64".into()),
                Value::Text("time".into()),
            ]]
        );
        assert!(
            reopened
                .execute("UPDATE all_types SET dec_ps='1.234'")
                .is_err()
        );
        assert!(
            reopened
                .execute("UPDATE all_types SET ts='not-an-instant'")
                .is_err()
        );
        assert!(reopened.execute("UPDATE all_types SET u8=256").is_err());
        assert!(
            reopened
                .execute("UPDATE all_types SET tenant_id='550e8400-e29b-41d4-a716-446655440000'")
                .is_err()
        );
    }
}
