use boxdb::fmt::format_sql;
use serde::Deserialize;
use std::collections::BTreeMap;
#[allow(dead_code)]
mod common;

fn assert_fmt(input: &str, expected: &str) {
    let actual =
        format_sql(input).unwrap_or_else(|e| panic!("format failed: {e}\ninput:\n{input}"));
    assert_eq!(actual, expected, "input:\n{input}");
    let again = format_sql(&actual)
        .unwrap_or_else(|e| panic!("reformat failed: {e}\nformatted:\n{actual}"));
    assert_eq!(again, actual, "formatter is not idempotent for:\n{actual}");
}

#[test]
fn empty_and_whitespace_only_inputs_format_to_empty() {
    assert_eq!(format_sql("").unwrap(), "");
    assert_eq!(format_sql("   \n\t\r\n  ").unwrap(), "");
    assert_eq!(format_sql(";;;").unwrap(), "");
}

#[test]
fn create_table_formats_boxdb_types_readonly_and_casing() {
    let input = "create table if not exists Tasks(\
        ID int64 primary key readonly,\
        Tenant_ID uuid not null readonly,\
        Count_U8 uint8 default 0,\
        Big_ID uint64,\
        Title varchar( 200 ) not null,\
        Status enum( 'todo' , 'doing' , 'done' ) not null default 'todo',\
        Budget decimal( 12 , 2 ),\
        Done boolean not null default false,\
        Due_At instant,\
        Born date,\
        Wake time,\
        Local_DT datetime,\
        Span interval,\
        Raw bytea,\
        Payload json,\
        Tags text [],\
        Matrix int64 [][],\
        States enum( 'a' , 'b' ) [],\
        Items array<text>,\
        Score double,\
        Flex any,\
        Slug text generated always as ( lower( Title ) ) stored,\
        \"MixedCol\" text,\
        `BacktickCol` text,\
        [BracketCol] text,\
        unique( Tenant_ID , \"MixedCol\" )\
    ) strict , without rowid";

    let expected = "\
CREATE TABLE IF NOT EXISTS tasks (
    id INT64 PRIMARY KEY READONLY,
    tenant_id UUID NOT NULL READONLY,
    count_u8 UINT8 DEFAULT 0,
    big_id UINT64,
    title VARCHAR(200) NOT NULL,
    status ENUM('todo', 'doing', 'done') NOT NULL DEFAULT 'todo',
    budget DECIMAL(12, 2),
    done BOOLEAN NOT NULL DEFAULT FALSE,
    due_at INSTANT,
    born DATE,
    wake TIME,
    local_dt DATETIME,
    span INTERVAL,
    raw BYTEA,
    payload JSON,
    tags TEXT[],
    matrix INT64[][],
    states ENUM('a', 'b')[],
    items ARRAY<TEXT>,
    score DOUBLE,
    flex ANY,
    slug TEXT GENERATED ALWAYS AS (lower(title)) STORED,
    \"MixedCol\" TEXT,
    `BacktickCol` TEXT,
    [BracketCol] TEXT,
    UNIQUE (tenant_id, \"MixedCol\")
) STRICT, WITHOUT ROWID;
";
    assert_fmt(input, expected);
}

#[test]
fn create_table_wraps_long_enum_and_preserves_crlf_and_table_constraints() {
    let input = "create temp table main_tmp (id serial primary key, state enum('alpha_state', 'beta_state', 'gamma_state', 'delta_state', 'epsilon_state', 'zeta_state', 'eta_state') not null, parent_id int64 references parents(id) on delete cascade on update no action, constraint chk_pos check (id > 0), foreign key (parent_id) references parents (id) deferrable initially deferred)\r\n";
    let expected = "\
CREATE TEMP TABLE main_tmp (
    id SERIAL PRIMARY KEY,
    state ENUM(
        'alpha_state',
        'beta_state',
        'gamma_state',
        'delta_state',
        'epsilon_state',
        'zeta_state',
        'eta_state'
    ) NOT NULL,
    parent_id INT64 REFERENCES parents(id) ON DELETE CASCADE ON UPDATE NO ACTION,
    CONSTRAINT chk_pos CHECK (id > 0),
    FOREIGN KEY (parent_id) REFERENCES parents(id) DEFERRABLE INITIALLY DEFERRED
);
";
    assert_fmt(input, expected);
}

#[test]
fn keyword_names_used_as_identifiers_stay_lowercase() {
    let input = "CREATE TABLE Status(Type TEXT NOT NULL, Value INT32, Date DATE, Time TIME, Key TEXT, Action TEXT, Conflict TEXT, Readonly BOOLEAN, Strict INT8);";
    let expected = "\
CREATE TABLE status (
    type TEXT NOT NULL,
    value INT32,
    date DATE,
    time TIME,
    key TEXT,
    action TEXT,
    conflict TEXT,
    readonly BOOLEAN,
    strict INT8
);
";
    assert_fmt(input, expected);
}

#[test]
fn migration_sections_comments_and_blank_lines_are_preserved() {
    let input = "\
-- Migration header comment


-- migrate:up

-- Users table
CREATE TABLE users(
    -- primary key
    id INT64 PRIMARY KEY, -- rowid alias
    email TEXT NOT NULL /* unique later */,



    status ENUM('active', -- active user
        'disabled') NOT NULL DEFAULT 'active'
); -- end of users


CREATE TABLE roles(
    id INT64 PRIMARY KEY,
    name TEXT NOT NULL
    -- trailing comment before closing paren
);


-- migrate:down


";
    let expected = "\
-- Migration header comment

-- migrate:up
-- Users table
CREATE TABLE users (
    -- primary key
    id INT64 PRIMARY KEY, -- rowid alias
    email TEXT NOT NULL, /* unique later */

    status ENUM(
        'active', -- active user
        'disabled'
    ) NOT NULL DEFAULT 'active'
); -- end of users

CREATE TABLE roles (
    id INT64 PRIMARY KEY,
    name TEXT NOT NULL
    -- trailing comment before closing paren
);

-- migrate:down
";
    assert_fmt(input, expected);
}

#[test]
fn migration_with_empty_down_and_block_comments_and_eof_comment() {
    let input = "-- migrate:up\nCREATE TABLE t (id INT64 PRIMARY KEY);\n/* trailing note */\n-- migrate:down\n/* irreversible */\n";
    let expected = "\
-- migrate:up
CREATE TABLE t (
    id INT64 PRIMARY KEY
);
/* trailing note */

-- migrate:down
/* irreversible */
";
    assert_fmt(input, expected);
}

#[test]
fn script_preserves_blank_lines_and_collapses_multiple_blank_lines() {
    let input =
        "/* top */\n\n\n\nCREATE TABLE a(id INT64);\n\n\nCREATE TABLE b(id INT64);\n-- eof\n";
    let expected = "\
/* top */

CREATE TABLE a (
    id INT64
);

CREATE TABLE b (
    id INT64
);
-- eof
";
    assert_fmt(input, expected);
}

#[test]
fn alter_table_index_drop_and_virtual_table_format_cleanly() {
    let input = "\
alter table Tasks add column Tags text[] readonly;
alter table Tasks rename column Old_Name to New_Name;
alter table Tasks rename to Work_Items;
alter table Tasks drop column Legacy_Col;
create unique index if not exists Tasks_Email_Idx on Tasks(text_lower(Email) collate BINARY asc) where Active = true;
create index Long_Partial_Idx on Tasks(Tenant_ID, Status, Due_At desc, Priority asc) where Deleted_At is null and Status in ('todo', 'doing');
create virtual table if not exists Documents using fts5(Title, Body, tokenize='trigram');
create virtual table Embeddings using vec0(Embedding float[3]);
drop index if exists Old_Idx;
drop view if exists Old_View;
drop trigger if exists Old_Trg;
drop table if exists Old_Tbl;
";
    let expected = "\
ALTER TABLE tasks ADD COLUMN tags TEXT[] READONLY;
ALTER TABLE tasks RENAME COLUMN old_name TO new_name;
ALTER TABLE tasks RENAME TO work_items;
ALTER TABLE tasks DROP COLUMN legacy_col;

CREATE UNIQUE INDEX IF NOT EXISTS tasks_email_idx
    ON tasks(text_lower(email) COLLATE BINARY ASC)
    WHERE active = TRUE;

CREATE INDEX long_partial_idx
    ON tasks(tenant_id, status, due_at DESC, priority ASC)
    WHERE deleted_at IS NULL AND status IN ('todo', 'doing');

CREATE VIRTUAL TABLE IF NOT EXISTS documents USING fts5(title, body, tokenize = 'trigram');
CREATE VIRTUAL TABLE embeddings USING vec0(embedding float[3]);
DROP INDEX IF EXISTS old_idx;
DROP VIEW IF EXISTS old_view;
DROP TRIGGER IF EXISTS old_trg;
DROP TABLE IF EXISTS old_tbl;
";
    assert_fmt(input, expected);
}

#[test]
fn create_view_ctas_and_trigger_with_nested_case_and_new_begin() {
    let input = "\
create temp view if not exists Active_Tasks(ID, Label) as select ID, Status from Tasks where Active = true;
create table Archive as select ID, Title from Tasks where Done = true;
create trigger Tasks_Audit after update of Status, Begin on Tasks for each row when NEW.Status <> OLD.Status and NEW.Begin is not null begin insert into Audit(Task_ID, Kind) values (NEW.ID, case when NEW.Status = 'done' then 'closed' else 'changed' end); update Tasks set Updated_At = CURRENT_TIMESTAMP where ID = NEW.ID; end;
";
    let expected = "\
CREATE TEMP VIEW IF NOT EXISTS active_tasks (id, label) AS
SELECT id, status FROM tasks WHERE active = TRUE;

CREATE TABLE archive AS
SELECT id, title FROM tasks WHERE done = TRUE;

CREATE TRIGGER tasks_audit
AFTER UPDATE OF status, begin ON tasks
FOR EACH ROW
WHEN NEW.status <> OLD.status AND NEW.begin IS NOT NULL
BEGIN
    INSERT INTO audit (task_id, kind)
    VALUES (NEW.id, CASE WHEN NEW.status = 'done' THEN 'closed' ELSE 'changed' END);
    UPDATE tasks SET updated_at = CURRENT_TIMESTAMP WHERE id = NEW.id;
END;
";
    assert_fmt(input, expected);
}

#[test]
fn simple_queries_stay_single_line_and_complex_cte_window_queries_format_cleanly() {
    assert_fmt(
        "select ID, Name from Users where ID = :userId and Active = true;",
        "SELECT id, name FROM users WHERE id = :userId AND active = TRUE;\n",
    );

    let complex = "\
with recursive Tree(ID, Parent_ID) as materialized (select ID, Parent_ID from Nodes where Parent_ID is null union all select N.ID, N.Parent_ID from Nodes N inner join Tree T on T.ID = N.Parent_ID) select T.ID, COUNT(*) filter (where T.Parent_ID is not null) over (partition by T.Parent_ID order by T.ID asc rows between unbounded preceding and current row) as Cnt, GROUP_CONCAT(T.ID order by T.ID desc) as Ids, CAST('0.1' as decimal) as Amount, JSON_OBJECT('id', T.ID, 'label', TEXT_LOWER(T.ID)) as Doc, - -1 as DoubleNeg from Tree T where T.ID between 1 and 10 and T.Parent_ID is not distinct from :parentId group by T.ID having COUNT(*) > 0 order by T.ID asc nulls last limit 10, 20;";

    let expected = "\
WITH RECURSIVE tree (id, parent_id) AS MATERIALIZED (
    SELECT
        id,
        parent_id
    FROM nodes
    WHERE parent_id IS NULL
    UNION ALL
    SELECT
        n.id,
        n.parent_id
    FROM nodes n
    INNER JOIN tree t ON t.id = n.parent_id
)
SELECT
    t.id,
    count(*) FILTER (WHERE t.parent_id IS NOT NULL) OVER (
        PARTITION BY t.parent_id
        ORDER BY t.id ASC
        ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW
    ) AS cnt,
    group_concat(t.id ORDER BY t.id DESC) AS ids,
    CAST('0.1' AS DECIMAL) AS amount,
    json_object('id', t.id, 'label', text_lower(t.id)) AS doc,
    - -1 AS doubleneg
FROM tree t
WHERE t.id BETWEEN 1 AND 10 AND t.parent_id IS NOT DISTINCT FROM :parentId
GROUP BY t.id
HAVING count(*) > 0
ORDER BY t.id ASC NULLS LAST
LIMIT 10, 20;
";
    assert_fmt(complex, expected);
}

#[test]
fn insert_upsert_update_from_delete_values_and_params_format_cleanly() {
    let input = "\
insert into Tasks(ID, Title) values (1, 'a'), (2, 'b') on conflict (ID) where ID > 0 do update set Title = excluded.Title where excluded.Title <> '' returning ID, Title;
update Tasks set (Title, Status) = (S.Title, S.Status) from Staging S where Tasks.ID = S.ID returning Tasks.ID;
delete from Tasks where ID = @taskId and Kind = $kind returning ID;
values (1, 'Ada'), (2, 'Grace');
";
    let expected = "\
INSERT INTO tasks (id, title)
VALUES
    (1, 'a'),
    (2, 'b')
ON CONFLICT (id) WHERE id > 0
DO UPDATE SET
    title = excluded.title
WHERE excluded.title <> ''
RETURNING id, title;

UPDATE tasks
SET
    (title, status) = (s.title, s.status)
FROM staging s
WHERE tasks.id = s.id
RETURNING tasks.id;

DELETE FROM tasks
WHERE id = @taskId AND kind = $kind
RETURNING id;

VALUES
    (1, 'Ada'),
    (2, 'Grace');
";
    assert_fmt(input, expected);
}

#[test]
fn utility_and_transaction_statements_format_cleanly() {
    let input = "\
begin immediate transaction;
savepoint Sp_One;
release savepoint Sp_One;
rollback to savepoint Sp_One;
commit;
pragma Journal_Mode = WAL;
pragma Foreign_Keys = on;
pragma table_info(Tasks);
vacuum main into 'backup.db';
attach database 'other.db' as Other_DB;
detach database Other_DB;
analyze Tasks;
reindex Tasks;
explain query plan select 1;
";
    let expected = "\
BEGIN IMMEDIATE TRANSACTION;
SAVEPOINT sp_one;
RELEASE SAVEPOINT sp_one;
ROLLBACK TO SAVEPOINT sp_one;
COMMIT;
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA table_info(tasks);
VACUUM main INTO 'backup.db';
ATTACH DATABASE 'other.db' AS other_db;
DETACH DATABASE other_db;
ANALYZE tasks;
REINDEX tasks;
EXPLAIN QUERY PLAN SELECT 1;
";
    assert_fmt(input, expected);
}

#[test]
fn syntax_and_migration_errors_report_location_or_reason() {
    for (input, needle) in [
        ("SELECT 'unterminated", "1:8"),
        ("SELECT /* unterminated", "1:8"),
        ("CREATE TABLE t (id INT64", "expected ')'"),
        ("SELECT FROM", "expected"),
        ("BOGUS STATEMENT;", "1:1"),
        (
            "SELECT 1;\n-- migrate:up\nSELECT 2;\n-- migrate:down\n",
            "migrate:up",
        ),
        ("-- migrate:up\nSELECT 1;\n", "migrate:down"),
        ("SELECT :;", "1:8"),
    ] {
        let err = format_sql(input).expect_err(&format!("expected error for: {input}"));
        assert!(
            err.to_string().contains(needle),
            "expected '{needle}' in error '{err}' for input:\n{input}"
        );
    }
}

#[test]
fn trigger_raise_and_complex_dml_comments_are_preserved() {
    let input = "\
CREATE TRIGGER guard_update
BEFORE UPDATE OF tenant_id ON invoices
BEGIN
    SELECT RAISE(ABORT, 'cannot change tenant') WHERE NEW.tenant_id <> OLD.tenant_id;
END;
";
    assert_fmt(input, input);

    let dml = "\
SELECT
    -- user id
    id, -- primary key
    name
FROM users
WHERE active = TRUE; -- only active
";
    let expected_dml = "\
SELECT
    -- user id
    id, -- primary key
    name
FROM users
WHERE active = TRUE; -- only active
";
    assert_fmt(dml, expected_dml);
}

#[test]
fn with_clause_works_with_insert_update_and_delete() {
    let input = "\
with Src(ID, Name) as (select ID, Name from Staging) insert into Users(ID, Name) select ID, Name from Src;
with Target as (select ID from Users where Active = false) update Users set Archived = true where ID in (select ID from Target);
with Expired as (select ID from Sessions where Expires_At < CURRENT_TIMESTAMP) delete from Sessions where ID in (select ID from Expired);
";
    let expected = "\
WITH src (id, name) AS (
    SELECT id, name FROM staging
)
INSERT INTO users (id, name)
SELECT id, name FROM src;

WITH target AS (
    SELECT id FROM users WHERE active = FALSE
)
UPDATE users
SET
    archived = TRUE
WHERE id IN (
    SELECT id FROM target
);

WITH expired AS (
    SELECT id FROM sessions WHERE expires_at < CURRENT_TIMESTAMP
)
DELETE FROM sessions
WHERE id IN (
    SELECT id FROM expired
);
";
    assert_fmt(input, expected);
}

#[test]
fn comments_in_ctes_joins_where_assignments_and_values_are_preserved() {
    let input = "\
WITH
    -- active users CTE
    active_users AS ( -- cte comment
        SELECT id, name FROM users WHERE active = TRUE
    )
SELECT
    u.id,
    o.total
-- source clause
FROM active_users u
-- join orders
INNER JOIN orders o ON o.user_id = u.id -- inline join
-- filter rows
WHERE o.total > 0
-- group rows
GROUP BY u.id
-- having filter
HAVING count(*) > 0
-- sort order
ORDER BY u.id ASC
-- page size
LIMIT 10;

UPDATE users
SET
    -- set name
    name = 'Ada', -- inline assign
    active = TRUE
WHERE id = 1;

INSERT INTO tags (id, label)
VALUES
    -- first row
    (1, 'a'), -- inline row
    (2, 'b')
-- upsert clause
ON CONFLICT (id) DO NOTHING
-- return row
RETURNING id;
";
    assert_fmt(input, input);
}

#[test]
fn boxdb_specific_queries_format_and_preserve_execution_results() {
    let setup = "\
CREATE TABLE invoices (
    id INT64 PRIMARY KEY READONLY,
    tenant_id UUID NOT NULL READONLY,
    status ENUM('draft', 'sent', 'paid') NOT NULL DEFAULT 'draft',
    amount DECIMAL(12, 2) NOT NULL,
    tags TEXT[] NOT NULL,
    created_at INSTANT NOT NULL
);
INSERT INTO invoices (id, tenant_id, status, amount, tags, created_at) VALUES
    (1, '550e8400-e29b-41d4-a716-446655440000', 'paid', '10.50', '[\"a\",\"b\"]', '2026-01-15T10:30:00Z'),
    (2, '550e8400-e29b-41d4-a716-446655440000', 'sent', '20.25', '[\"c\"]', '2026-02-20T12:00:00Z');
";
    let query = "\
select Status, SUM(Amount) as Total, DECIMAL_ROUND(DECIMAL_DIV(SUM(Amount), '3', 4, 'half_even'), 2, 'half_even') as Third, DATE_TRUNC('month', Created_At) as Month, EXTRACT('year', Created_At) as Year, JSON_OBJECT('tags', JSON(Tags), 'label', TEXT_LOWER('ПРИВЕТ')) as Doc from Invoices where Created_At >= CAST('2026-01-01T00:00:00Z' as instant) + MAKE_INTERVAL(0, 1) group by Status order by Status asc;";
    let fmt_setup = format_sql(setup).unwrap();
    assert_eq!(format_sql(&fmt_setup).unwrap(), fmt_setup);
    let fmt_query = format_sql(query).unwrap();
    assert_eq!(format_sql(&fmt_query).unwrap(), fmt_query);

    let mut db1 = boxdb::Database::memory();
    db1.execute(setup).unwrap();
    let r1 = db1.execute(query).unwrap();

    let mut db2 = boxdb::Database::memory();
    db2.execute(&fmt_setup).unwrap();
    let r2 = db2.execute(&fmt_query).unwrap();

    assert_eq!(r1.len(), r2.len());
    for (a, b) in r1.iter().zip(&r2) {
        let a_cols: Vec<_> = a.columns.iter().map(|c| c.to_ascii_lowercase()).collect();
        let b_cols: Vec<_> = b.columns.iter().map(|c| c.to_ascii_lowercase()).collect();
        assert_eq!(a_cols, b_cols);
        assert_eq!(a.rows, b.rows);
        assert_eq!(a.affected, b.affected);
    }
}

#[derive(Deserialize)]
struct SqliteCase {
    id: String,
    file: String,
    line: usize,
    setup: String,
    sql: String,
    error: Option<String>,
}

#[test]
fn sqlite_corpus_formats_idempotently_and_preserves_boxdb_execution() {
    let suites: BTreeMap<String, Vec<SqliteCase>> =
        serde_json::from_str(include_str!("sqlite/cases.json")).unwrap();
    let mut format_failures = Vec::new();
    let mut exec_failures = Vec::new();
    let mut checked = 0usize;

    for (group, cases) in &suites {
        for case in cases {
            if case.error.is_some() {
                continue;
            }
            checked += 1;
            let label = format!("{group}/{} ({}:{})", case.id, case.file, case.line);
            let setup = common::integer_sql(&case.setup, true);
            let sql = common::integer_sql(&case.sql, true);
            let fmt_setup = match format_sql(&setup) {
                Ok(s) => s,
                Err(e) => {
                    format_failures.push(format!("{label} setup format: {e}\n{setup}"));
                    continue;
                }
            };
            let fmt_sql = match format_sql(&sql) {
                Ok(s) => s,
                Err(e) => {
                    format_failures.push(format!("{label} sql format: {e}\n{sql}"));
                    continue;
                }
            };
            if let Ok(again) = format_sql(&fmt_setup) {
                if again != fmt_setup {
                    format_failures.push(format!(
                        "{label} setup not idempotent:\n{fmt_setup}\nvs\n{again}"
                    ));
                }
            } else {
                format_failures.push(format!("{label} setup reformat failed:\n{fmt_setup}"));
            }
            if let Ok(again) = format_sql(&fmt_sql) {
                if again != fmt_sql {
                    format_failures.push(format!(
                        "{label} sql not idempotent:\n{fmt_sql}\nvs\n{again}"
                    ));
                }
            } else {
                format_failures.push(format!("{label} sql reformat failed:\n{fmt_sql}"));
            }

            let mut db1 = boxdb::Database::memory();
            let mut db2 = boxdb::Database::memory();
            if let (Ok(_), Ok(_)) = (db1.execute(&setup), db2.execute(&fmt_setup)) {
                match (db1.execute(&sql), db2.execute(&fmt_sql)) {
                    (Ok(r1), Ok(r2)) => {
                        let same = r1.len() == r2.len()
                            && r1
                                .iter()
                                .zip(&r2)
                                .all(|(a, b)| a.rows == b.rows && a.affected == b.affected);
                        if !same {
                            exec_failures.push(format!(
                                "{label} result mismatch:\norig: {sql}\nfmt: {fmt_sql}"
                            ));
                        }
                    }
                    (Ok(_), Err(e)) => {
                        exec_failures.push(format!(
                            "{label} formatted sql failed: {e}\norig: {sql}\nfmt: {fmt_sql}"
                        ));
                    }
                    _ => {}
                }
            }
        }
    }

    assert!(checked > 100, "expected large SQLite corpus, got {checked}");
    assert!(
        format_failures.is_empty(),
        "{} format failures (showing first 15):\n{}",
        format_failures.len(),
        format_failures
            .iter()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n---\n")
    );
    assert!(
        exec_failures.is_empty(),
        "{} execution failures (showing first 15):\n{}",
        exec_failures.len(),
        exec_failures
            .iter()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n---\n")
    );
}
