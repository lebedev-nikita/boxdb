use boxdb::lint::{Diagnostic, LintOptions, Severity, lint_migrations, lint_paths, lint_sql};

fn rules(diags: &[Diagnostic]) -> Vec<(Severity, &str)> {
    diags
        .iter()
        .map(|d| (d.severity, d.rule.as_str()))
        .collect()
}

#[test]
fn idiom_rules_flag_enum_boolean_varchar_and_exact_sized_int_checks() {
    let sql = "\
CREATE TABLE items (
    id INTEGER PRIMARY KEY CHECK (id IN (0, 1)),
    seq INTEGER PRIMARY KEY AUTOINCREMENT CHECK (seq BETWEEN 0 AND 255),
    status TEXT NOT NULL CHECK (status IN ('open', 'closed')),
    kind VARCHAR(32) CHECK (kind IS NULL OR kind IN ('a', 'b')),
    dup_enum TEXT CHECK (dup_enum IN ('a', 'a')),
    nocase_enum TEXT COLLATE NOCASE CHECK (nocase_enum IN ('a', 'b')),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    enabled BOOLEAN NOT NULL DEFAULT 1,
    archived BOOLEAN NOT NULL DEFAULT 0,
    ready BOOLEAN NOT NULL DEFAULT TRUE,
    code TEXT CHECK (length(code) <= 12),
    short_code TEXT CHECK (length(short_code) < 11),
    tiny_s INTEGER CHECK (tiny_s BETWEEN -128 AND 127),
    tiny_u INTEGER CHECK (tiny_u >= 0 AND tiny_u <= 255),
    mid_s INTEGER CHECK (mid_s > -32769 AND mid_s < 32768),
    mid_u INTEGER CHECK (mid_u BETWEEN 0 AND 65535),
    big_s INTEGER CHECK (big_s BETWEEN -2147483648 AND 2147483647),
    big_u INTEGER CHECK (big_u BETWEEN 0 AND 4294967295),
    tier INTEGER NOT NULL CHECK (tier BETWEEN 1 AND 4),
    pct INTEGER CHECK (pct BETWEEN 0 AND 100),
    nonneg INTEGER CHECK (nonneg >= 0),
    CHECK (tbl_state IN ('x', 'y')),
    tbl_state TEXT
);
ALTER TABLE items ADD COLUMN flag INTEGER CHECK (flag IN (1, 0));
ALTER TABLE items ADD COLUMN mode TEXT CHECK (mode IN ('fast', 'slow'));
";
    let report = lint_sql(sql, &LintOptions::default()).unwrap();
    assert_eq!(report.errors, 0, "{:?}", report.diagnostics);

    let got = rules(&report.diagnostics);
    assert_eq!(
        got,
        vec![
            (Severity::Warning, "prefer-enum"),
            (Severity::Warning, "prefer-enum"),
            (Severity::Warning, "prefer-boolean"),
            (Severity::Warning, "prefer-boolean-literal"),
            (Severity::Warning, "prefer-boolean-literal"),
            (Severity::Warning, "prefer-varchar"),
            (Severity::Warning, "prefer-varchar"),
            (Severity::Warning, "prefer-sized-int"),
            (Severity::Warning, "prefer-sized-int"),
            (Severity::Warning, "prefer-sized-int"),
            (Severity::Warning, "prefer-sized-int"),
            (Severity::Warning, "prefer-sized-int"),
            (Severity::Warning, "prefer-sized-int"),
            (Severity::Warning, "prefer-enum"),
            (Severity::Warning, "prefer-boolean"),
            (Severity::Warning, "prefer-enum"),
        ],
        "{:#?}",
        report.diagnostics
    );

    let suggestions: Vec<_> = report
        .diagnostics
        .iter()
        .map(|d| d.suggestion.as_deref())
        .collect();
    assert_eq!(
        suggestions,
        vec![
            Some("ENUM('open', 'closed')"),
            Some("ENUM('a', 'b')"),
            Some("BOOLEAN"),
            Some("DEFAULT TRUE"),
            Some("DEFAULT FALSE"),
            Some("VARCHAR(12)"),
            Some("VARCHAR(10)"),
            Some("INT8"),
            Some("UINT8"),
            Some("INT16"),
            Some("UINT16"),
            Some("INT32"),
            Some("UINT32"),
            Some("ENUM('x', 'y')"),
            Some("BOOLEAN"),
            Some("ENUM('fast', 'slow')"),
        ]
    );
    assert_eq!(report.diagnostics[0].line, Some(4));
    assert_eq!(report.diagnostics[3].line, Some(9));
    assert_eq!(report.diagnostics[4].line, Some(10));
}

#[test]
fn idiom_rules_respect_temp_schema_and_non_binary_check_collation() {
    let sql = "\
CREATE TEMP TABLE scratch (
    status TEXT CHECK (status IN ('a', 'b')),
    active INTEGER CHECK (active IN (0, 1)),
    code TEXT CHECK (length(code) <= 8),
    signed_byte INTEGER CHECK (signed_byte BETWEEN -128 AND 127),
    unsigned_byte INTEGER CHECK (unsigned_byte BETWEEN 0 AND 255)
);
CREATE TABLE main_tbl (
    status TEXT CHECK (status COLLATE NOCASE IN ('a', 'b')),
    bin_status TEXT CHECK (bin_status COLLATE BINARY IN ('a', 'b')),
    zero_len TEXT CHECK (length(zero_len) <= 0),
    real_enum ENUM('a', 'b') NOT NULL DEFAULT 'a'
);
";
    let report = lint_sql(sql, &LintOptions::default()).unwrap();
    assert_eq!(report.errors, 0, "{:?}", report.diagnostics);
    assert_eq!(
        rules(&report.diagnostics),
        vec![
            (Severity::Warning, "prefer-sized-int"),
            (Severity::Warning, "prefer-enum"),
        ],
        "{:#?}",
        report.diagnostics
    );
    assert_eq!(report.diagnostics[0].suggestion.as_deref(), Some("UINT8"));
    assert_eq!(
        report.diagnostics[1].suggestion.as_deref(),
        Some("ENUM('a', 'b')")
    );
}

#[test]
fn pitfall_rules_flag_decimal_real_literals_and_readonly_replace() {
    let sql = "\
SELECT CAST(0.1 AS DECIMAL), CAST(-2.5e1 AS DECIMAL(10, 2)), CAST('0.1' AS DECIMAL), CAST(42 AS DECIMAL), CAST(0x10 AS DECIMAL);
CREATE TABLE invoices (
    id INT64 PRIMARY KEY READONLY,
    tenant_id UUID NOT NULL READONLY,
    amount DECIMAL(12, 2)
);
INSERT OR REPLACE INTO invoices (id, tenant_id, amount) VALUES (1, '550e8400-e29b-41d4-a716-446655440000', '1.00');
REPLACE INTO invoices (id, tenant_id, amount) VALUES (2, '550e8400-e29b-41d4-a716-446655440000', '2.00');
INSERT INTO invoices (id, tenant_id, amount) VALUES (1, '550e8400-e29b-41d4-a716-446655440000', '3.00')
    ON CONFLICT (id) DO UPDATE SET amount = excluded.amount;
CREATE TRIGGER sync_inv AFTER INSERT ON invoices BEGIN
    INSERT OR REPLACE INTO invoices (id, tenant_id, amount) VALUES (NEW.id, NEW.tenant_id, NEW.amount);
END;
";
    let report = lint_sql(sql, &LintOptions::default()).unwrap();
    assert_eq!(report.errors, 0, "{:?}", report.diagnostics);
    assert_eq!(
        rules(&report.diagnostics),
        vec![
            (Severity::Warning, "decimal-from-real-literal"),
            (Severity::Warning, "decimal-from-real-literal"),
            (Severity::Warning, "readonly-replace"),
            (Severity::Warning, "readonly-replace"),
            (Severity::Warning, "readonly-replace"),
        ],
        "{:#?}",
        report.diagnostics
    );
    assert_eq!(
        report.diagnostics[0].suggestion.as_deref(),
        Some("CAST('0.1' AS DECIMAL)")
    );
    assert_eq!(
        report.diagnostics[1].suggestion.as_deref(),
        Some("CAST('-2.5e1' AS DECIMAL)")
    );
    assert!(report.diagnostics[2].message.contains("id"));
    assert!(report.diagnostics[2].message.contains("tenant_id"));
}

#[test]
fn readonly_replace_uses_external_sql_and_yaml_schemas() {
    let dir = tempfile::tempdir().unwrap();
    let sql_schema = dir.path().join("schema.sql");
    std::fs::write(
        &sql_schema,
        "CREATE TABLE accounts (id INT64 PRIMARY KEY READONLY, name TEXT);\n\
         ALTER TABLE accounts ADD COLUMN org_id UUID READONLY;\n\
         CREATE TABLE temp_tbl (id INT64 PRIMARY KEY READONLY);\n\
         DROP TABLE temp_tbl;\n",
    )
    .unwrap();
    let yaml_schema = dir.path().join("schema.yaml");
    std::fs::write(
        &yaml_schema,
        "format: boxdb-schema\n\
version: 1\n\
tables:\n  accounts:\n    columns:\n      id: INTEGER PRIMARY KEY READONLY\n      org_id?: UUID READONLY\n      name?: TEXT\n",
    )
    .unwrap();

    for schema_path in [sql_schema, yaml_schema] {
        let options = LintOptions {
            schema: Some(schema_path),
            ..Default::default()
        };
        let report = lint_sql(
            "REPLACE INTO accounts (id, name) VALUES (1, 'Ada');",
            &options,
        )
        .unwrap();
        assert_eq!(
            rules(&report.diagnostics),
            vec![(Severity::Warning, "readonly-replace")],
            "{:#?}",
            report.diagnostics
        );
        assert!(report.diagnostics[0].message.contains("org_id"));
    }
}

#[test]
fn contract_rules_reject_missing_and_unsupported_types_and_invalid_params() {
    let sql = "\
CREATE TABLE bad_types (
    no_type NOT NULL,
    a INT,
    b BIGINT,
    c SMALLINT,
    d FLOAT,
    e FLOAT4,
    f FLOAT8,
    g DOUBLE PRECISION,
    h CHARACTER VARYING(10),
    i NUMERIC(10, 2),
    j JSONB,
    k INT64(1),
    l DECIMAL(),
    m DECIMAL(0, 0),
    n DECIMAL(1001, 2),
    o DECIMAL(2, 3),
    p DECIMAL(4, 2, 1),
    q VARCHAR(0),
    r VARCHAR(10, 2),
    s ENUM,
    t ENUM(),
    u ENUM('a', 'a'),
    v ENUM(1),
    w ENUM('a',),
    x ANY[],
    y SERIAL[],
    ok_dec DECIMAL(12, 2),
    ok_dec_plain DECIMAL,
    ok_var VARCHAR(10),
    ok_var_plain VARCHAR,
    ok_enum ENUM('todo', 'done')
);
ALTER TABLE bad_types ADD COLUMN gen_no_type AS (1 + 1) STORED;
";
    let report = lint_sql(sql, &LintOptions::default()).unwrap();
    let got = rules(&report.diagnostics);
    assert_eq!(
        got,
        vec![
            (Severity::Error, "missing-column-type"),
            (Severity::Error, "unsupported-type"),
            (Severity::Error, "unsupported-type"),
            (Severity::Error, "unsupported-type"),
            (Severity::Error, "unsupported-type"),
            (Severity::Error, "unsupported-type"),
            (Severity::Error, "unsupported-type"),
            (Severity::Error, "unsupported-type"),
            (Severity::Error, "unsupported-type"),
            (Severity::Error, "unsupported-type"),
            (Severity::Error, "unsupported-type"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "invalid-type-params"),
            (Severity::Error, "missing-column-type"),
        ],
        "{:#?}",
        report.diagnostics
    );
    assert_eq!(report.diagnostics[0].line, Some(2));
    assert_eq!(report.diagnostics[1].line, Some(3));
    assert_eq!(report.diagnostics[1].suggestion.as_deref(), Some("INTEGER"));
    assert_eq!(
        report.diagnostics[9].suggestion.as_deref(),
        Some("DECIMAL(p, s)")
    );
    assert_eq!(report.diagnostics[10].suggestion.as_deref(), Some("JSON"));
}

#[test]
fn contract_rules_reject_bad_constraints_names_reserved_json_and_casts() {
    let sql = "\
CREATE TABLE bad_constraints (
    \"ask?\" TEXT,
    __boxdb_col TEXT,
    state ENUM('a', 'b') COLLATE NOCASE,
    gen_ro TEXT GENERATED ALWAYS AS ('x') STORED READONLY,
    fk_ro INT64 READONLY REFERENCES other(id) ON UPDATE CASCADE,
    tbl_fk_ro INT64 READONLY,
    FOREIGN KEY (tbl_fk_ro) REFERENCES other(id) ON UPDATE SET NULL
);
CREATE TEMP TABLE tmp_bad (
    ro INT64 READONLY,
    b BOOLEAN,
    u UINT8
);
CREATE TABLE __boxdb_secret (id INT64 PRIMARY KEY);
INSERT INTO __boxdb_secret VALUES (1);
SELECT name FROM __boxdb_columns;
SELECT
    body -> '$.a',
    body ->> '$.a',
    json_extract(body, '$.a'),
    json_set(body, '$.a', 1),
    json_remove(body, '$.a'),
    json_replace(body, '$.a', 1),
    json_insert(body, '$.a', 1),
    json_patch(body, '{}'),
    jsonb_object('a', 1),
    json_group_array(body) OVER (),
    json_object('ok', json_array(json(body), json_quote(1))),
    json_group_object('k', body),
    CAST('a' AS ENUM),
    CAST(1 AS FLOAT),
    CAST(1 AS JSONB),
    CAST(1 AS DOUBLE PRECISION)
FROM docs, json_each(docs.body), json_tree(docs.body);
";
    let report = lint_sql(sql, &LintOptions::default()).unwrap();
    let got = rules(&report.diagnostics);
    assert_eq!(
        got,
        vec![
            (Severity::Error, "invalid-column-name"),
            (Severity::Error, "reserved-name"),
            (Severity::Error, "invalid-column-constraint"),
            (Severity::Error, "invalid-column-constraint"),
            (Severity::Error, "invalid-column-constraint"),
            (Severity::Error, "invalid-column-constraint"),
            (Severity::Error, "invalid-column-constraint"),
            (Severity::Error, "invalid-column-constraint"),
            (Severity::Error, "reserved-name"),
            (Severity::Error, "reserved-name"),
            (Severity::Error, "unsupported-json"),
            (Severity::Error, "unsupported-json"),
            (Severity::Error, "unsupported-json"),
            (Severity::Error, "unsupported-json"),
            (Severity::Error, "unsupported-json"),
            (Severity::Error, "unsupported-json"),
            (Severity::Error, "unsupported-json"),
            (Severity::Error, "unsupported-json"),
            (Severity::Error, "unsupported-json"),
            (Severity::Error, "unsupported-json"),
            (Severity::Error, "unsupported-cast"),
            (Severity::Error, "unsupported-cast"),
            (Severity::Error, "unsupported-cast"),
            (Severity::Error, "unsupported-cast"),
            (Severity::Error, "unsupported-json"),
            (Severity::Error, "unsupported-json"),
        ],
        "{:#?}",
        report.diagnostics
    );
}

#[test]
fn readable_format_rejects_virtual_tables_and_overlong_column_names() {
    let long_col = "c".repeat(1001);
    let sql = format!(
        "CREATE VIRTUAL TABLE docs USING fts5(title, body);\nCREATE TABLE t ({long_col} TEXT);\n"
    );
    let readable = LintOptions {
        format: boxdb::Format::Readable,
        ..Default::default()
    };
    let report = lint_sql(&sql, &readable).unwrap();
    assert_eq!(
        rules(&report.diagnostics),
        vec![
            (Severity::Error, "readable-incompatible"),
            (Severity::Error, "readable-incompatible"),
        ],
        "{:#?}",
        report.diagnostics
    );
    let binary = lint_sql(&sql, &LintOptions::default()).unwrap();
    assert_eq!(binary.errors, 0, "{:#?}", binary.diagnostics);
}

#[test]
fn single_migration_document_checks_sections_empty_up_and_forbidden_statements() {
    let sql = "\
-- migrate:up
BEGIN;
PRAGMA foreign_keys = ON;
CREATE TABLE t (id INT64 PRIMARY KEY);
-- migrate:down
ROLLBACK;
";
    let report = lint_sql(sql, &LintOptions::default()).unwrap();
    assert_eq!(
        rules(&report.diagnostics),
        vec![
            (Severity::Error, "migration-forbidden-statement"),
            (Severity::Error, "migration-forbidden-statement"),
            (Severity::Error, "migration-forbidden-statement"),
        ],
        "{:#?}",
        report.diagnostics
    );
    assert_eq!(report.diagnostics[0].line, Some(2));
    assert_eq!(report.diagnostics[1].line, Some(3));
    assert_eq!(report.diagnostics[2].line, Some(6));

    let empty_up = "-- migrate:up\n\n-- migrate:down\n";
    let report = lint_sql(empty_up, &LintOptions::default()).unwrap();
    assert_eq!(
        rules(&report.diagnostics),
        vec![(Severity::Error, "migration-empty-up")],
        "{:#?}",
        report.diagnostics
    );
    assert_eq!(report.diagnostics[0].line, Some(1));

    let missing_down = "-- migrate:up\nCREATE TABLE t (id INT64);\n";
    let report = lint_sql(missing_down, &LintOptions::default()).unwrap();
    assert_eq!(
        rules(&report.diagnostics),
        vec![(Severity::Error, "migration-sections")],
        "{:#?}",
        report.diagnostics
    );
}

#[test]
fn migration_directory_validates_filenames_duplicates_and_up_down_chains() {
    let bad_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        bad_dir.path().join("bad_name.sql"),
        "-- migrate:up\nCREATE TABLE a (id INT64);\n-- migrate:down\nDROP TABLE a;\n",
    )
    .unwrap();
    std::fs::write(
        bad_dir.path().join("20260101000001_first.sql"),
        "-- migrate:up\nCREATE TABLE a (id INT64);\n-- migrate:down\nDROP TABLE a;\n",
    )
    .unwrap();
    std::fs::write(
        bad_dir.path().join("20260101000001_dup.sql"),
        "-- migrate:up\nCREATE TABLE b (id INT64);\n-- migrate:down\nDROP TABLE b;\n",
    )
    .unwrap();
    let bad_report = lint_migrations(bad_dir.path(), &LintOptions::default()).unwrap();
    assert_eq!(
        rules(&bad_report.diagnostics),
        vec![
            (Severity::Error, "migration-duplicate-version"),
            (Severity::Error, "migration-filename"),
        ],
        "{:#?}",
        bad_report.diagnostics
    );

    let chain_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        chain_dir.path().join("20260101000001_parents.sql"),
        "-- migrate:up\nCREATE TABLE parents (\n    id INT64 PRIMARY KEY READONLY\n);\n-- migrate:down\nDROP TABLE parents;\n",
    )
    .unwrap();
    std::fs::write(
        chain_dir.path().join("20260101000002_children.sql"),
        "-- migrate:up\nCREATE TABLE children (\n    id INT64 PRIMARY KEY,\n    parent_id INT64 REFERENCES parents(id)\n);\nINSERT OR REPLACE INTO parents (id) VALUES (1);\n-- migrate:down\nDROP TABLE children;\n",
    )
    .unwrap();
    let ok = lint_migrations(
        chain_dir.path(),
        &LintOptions {
            check_down: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(ok.errors, 0, "{:#?}", ok.diagnostics);
    assert_eq!(
        rules(&ok.diagnostics),
        vec![(Severity::Warning, "readonly-replace")],
        "{:#?}",
        ok.diagnostics
    );

    let bad_up = tempfile::tempdir().unwrap();
    std::fs::write(
        bad_up.path().join("20260101000001_bad_up.sql"),
        "-- migrate:up\nCREATE TABLE a (id INT64 PRIMARY KEY);\nCREATE INDEX idx_missing ON a (missing_col);\n-- migrate:down\nDROP TABLE a;\n",
    )
    .unwrap();
    let bad_up_report =
        lint_paths(&[bad_up.path().to_path_buf()], &LintOptions::default()).unwrap();
    assert_eq!(
        rules(&bad_up_report.diagnostics),
        vec![(Severity::Error, "migration-up")],
        "{:#?}",
        bad_up_report.diagnostics
    );
    assert_eq!(bad_up_report.diagnostics[0].line, Some(3));

    let bad_down = tempfile::tempdir().unwrap();
    std::fs::write(
        bad_down.path().join("20260101000001_one.sql"),
        "-- migrate:up\nCREATE TABLE p (id INT64 PRIMARY KEY);\n-- migrate:down\n\n",
    )
    .unwrap();
    std::fs::write(
        bad_down.path().join("20260101000002_two.sql"),
        "-- migrate:up\nCREATE TABLE c (id INT64 PRIMARY KEY, pid INT64 REFERENCES p(id));\n-- migrate:down\nDROP TABLE missing_tbl;\n",
    )
    .unwrap();
    let bad_down_report = lint_migrations(
        bad_down.path(),
        &LintOptions {
            check_down: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        rules(&bad_down_report.diagnostics),
        vec![
            (Severity::Error, "migration-down"),
            (Severity::Error, "migration-down"),
        ],
        "{:#?}",
        bad_down_report.diagnostics
    );
    assert_eq!(bad_down_report.diagnostics[0].line, Some(3));
    assert_eq!(bad_down_report.diagnostics[1].line, Some(4));
}

#[test]
fn migration_directory_checks_readable_compatibility() {
    let vtab_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        vtab_dir.path().join("20260101000001_fts.sql"),
        "-- migrate:up\nCREATE VIRTUAL TABLE docs USING fts5(title, body);\n-- migrate:down\nDROP TABLE docs;\n",
    )
    .unwrap();
    let report = lint_migrations(
        vtab_dir.path(),
        &LintOptions {
            format: boxdb::Format::Readable,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        rules(&report.diagnostics),
        vec![(Severity::Error, "readable-incompatible")],
        "{:#?}",
        report.diagnostics
    );
    assert_eq!(report.diagnostics[0].line, Some(2));

    let inf_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        inf_dir.path().join("20260101000001_inf.sql"),
        "-- migrate:up\nCREATE TABLE nums (v REAL);\nINSERT INTO nums VALUES (1e999);\n-- migrate:down\nDROP TABLE nums;\n",
    )
    .unwrap();
    let inf_report = lint_migrations(
        inf_dir.path(),
        &LintOptions {
            format: boxdb::Format::Readable,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        rules(&inf_report.diagnostics),
        vec![(Severity::Error, "readable-incompatible")],
        "{:#?}",
        inf_report.diagnostics
    );
}
