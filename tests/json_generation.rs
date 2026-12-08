use boxdb::{Database, Format, Value};

fn row(db: &mut Database, sql: &str) -> Vec<Value> {
    db.execute(sql).unwrap().remove(0).rows.remove(0)
}

fn texts<const N: usize>(values: [&str; N]) -> Vec<Value> {
    values.map(|text| Value::Text(text.into())).to_vec()
}

fn error(db: &mut Database, sql: &str) -> String {
    db.execute(sql).unwrap_err().to_string()
}

#[test]
fn objects_and_arrays_keep_argument_order_and_sqlite_scalars() {
    let mut db = Database::memory();
    assert_eq!(
        row(
            &mut db,
            "SELECT json_object('z',1,'a',2.5,'s','x\"y','n',NULL,'z',-3), json_array(1,'two',NULL,0.5), json_object(), json_array()",
        ),
        texts([
            r#"{"z":1,"a":2.5,"s":"x\"y","n":null,"z":-3}"#,
            r#"[1,"two",null,0.5]"#,
            "{}",
            "[]",
        ])
    );
}

#[test]
fn generated_json_nests_as_documents() {
    let mut db = Database::memory();
    assert_eq!(
        row(
            &mut db,
            "SELECT json_object('a',json_array(1,json_object('b',2))), json_array(json('{ \"x\" : [1, 2] }'), json_quote('q'), json_quote(json_array()))",
        ),
        texts([r#"{"a":[1,{"b":2}]}"#, r#"[{"x":[1,2]},"q",[]]"#])
    );
}

#[test]
fn json_validates_and_minifies_without_reordering() {
    let mut db = Database::memory();
    assert_eq!(
        row(
            &mut db,
            "SELECT json(' { \"b\" : \"a b\\t\", \"a\" : [ 1 , true ], \"b\" : 2 } '), json(7), json_quote(NULL), json_quote('say \"hi\"'), json_quote(2)",
        ),
        texts([
            r#"{"b":"a b\t","a":[1,true],"b":2}"#,
            "7",
            "null",
            r#""say \"hi\"""#,
            "2",
        ])
    );
    assert_eq!(row(&mut db, "SELECT json(NULL)"), vec![Value::Null]);
    assert!(error(&mut db, "SELECT json('{broken')").contains("malformed JSON"));
    assert!(error(&mut db, "SELECT json(x'00')").contains("malformed JSON"));
}

#[test]
fn aggregates_build_arrays_and_objects() {
    let mut db = Database::memory();
    db.execute("CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT, team INTEGER); INSERT INTO t VALUES(1,'ada',1),(2,'bob',1),(3,NULL,2)").unwrap();
    assert_eq!(
        db.execute("SELECT team, json_group_array(name), json_group_object(id, json_object('name',name)) FROM t GROUP BY team ORDER BY team").unwrap()[0].rows,
        vec![
            vec![
                Value::Integer(1),
                Value::Text(r#"["ada","bob"]"#.into()),
                Value::Text(r#"{"1":{"name":"ada"},"2":{"name":"bob"}}"#.into()),
            ],
            vec![
                Value::Integer(2),
                Value::Text("[null]".into()),
                Value::Text(r#"{"3":{"name":null}}"#.into()),
            ],
        ]
    );
    assert_eq!(
        row(
            &mut db,
            "SELECT json_group_array(id), json_group_object(name, id) FROM t WHERE id > 9",
        ),
        texts(["[]", "{}"])
    );
    assert_eq!(
        row(&mut db, "SELECT json_group_object(name, id) FROM t"),
        texts([r#"{"ada":1,"bob":2}"#])
    );
    assert_eq!(
        row(
            &mut db,
            "SELECT json_object('items',(SELECT json_group_array(json_object('id',id)) FROM t WHERE team=1))",
        ),
        texts([r#"{"items":[{"id":1},{"id":2}]}"#])
    );
}

#[test]
fn boxdb_values_use_their_array_json_encoding() {
    let mut db = Database::memory();
    db.execute(
        "CREATE TABLE v(amount DECIMAL(10,2), id UUID, at INSTANT, day DATE, clock TIME, local DATETIME, span INTERVAL, big UINT64, small UINT8, flag BOOLEAN, bytes BYTEA, tags TEXT[], body JSON);
         INSERT INTO v VALUES('12.50','550E8400-E29B-41D4-A716-446655440000','2024-02-29T12:00:00Z','2024-02-29','12:30:00','2024-02-29T12:00:00','1 day',18446744073709551615,7,1,x'00ff','[\"a\",\"b\"]','{\"k\":[1]}')",
    )
    .unwrap();
    let typed = db
        .execute("SELECT id, at, day, clock, local, span FROM v")
        .unwrap()[0]
        .rows[0]
        .clone();
    let canonical: Vec<serde_json::Value> = typed
        .iter()
        .map(|value| serde_json::Value::String(value.to_string().trim_matches('"').into()))
        .collect();
    let Value::Text(json) = row(
        &mut db,
        "SELECT json_array(amount, id, at, day, clock, local, span, big, small, flag, bytes, tags, json(tags), body, json(body)) FROM v",
    )
    .remove(0) else {
        panic!("expected text")
    };
    let mut expected = vec![serde_json::json!("12.5")];
    expected.extend(canonical);
    expected.extend([
        serde_json::json!(18446744073709551615u64),
        serde_json::json!(7),
        serde_json::json!(1),
        serde_json::json!("00ff"),
        serde_json::json!(r#"["a","b"]"#),
        serde_json::json!(["a", "b"]),
        serde_json::json!(r#"{"k":[1]}"#),
        serde_json::json!({"k": [1]}),
    ]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&json).unwrap(),
        serde_json::Value::Array(expected)
    );
}

#[test]
fn invalid_arguments_are_rejected() {
    let mut db = Database::memory();
    assert!(error(&mut db, "SELECT json_object('a')").contains("even number"));
    assert!(error(&mut db, "SELECT json_object(1,2)").contains("TEXT"));
    assert!(error(&mut db, "SELECT json_object(NULL,2)").contains("TEXT"));
    assert!(error(&mut db, "SELECT json_array(1e999)").contains("finite"));
}

#[test]
fn document_inspection_and_editing_remain_unavailable() {
    let mut db = Database::memory();
    for sql in [
        "SELECT json_extract('{\"a\":1}','$.a')",
        "SELECT '{\"a\":1}' -> '$.a'",
        "SELECT '{\"a\":1}' ->> '$.a'",
        "SELECT json_set('{}','$.a',1)",
        "SELECT * FROM json_each('[1]')",
        "SELECT jsonb_object('a',1)",
        "SELECT json_valid('{}')",
    ] {
        assert!(db.execute(sql).is_err(), "{sql}");
    }
}

#[test]
fn generated_json_fills_json_columns_and_views_after_reopen() {
    for format in [Format::Binary, Format::Readable] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("data.db");
        {
            let mut db = Database::open(&path, format).unwrap();
            db.execute(
                "CREATE TABLE users(id INTEGER PRIMARY KEY, name TEXT, profile JSON);
                 INSERT INTO users(id,name) VALUES(1,'ada');
                 UPDATE users SET profile=json_object('name',name,'tags',json_array('x'));
                 CREATE VIEW cards AS SELECT json_object('id',id,'profile',json(profile)) AS card FROM users;",
            )
            .unwrap();
        }
        let mut db = Database::open(&path, format).unwrap();
        assert_eq!(
            row(
                &mut db,
                "SELECT profile, (SELECT card FROM cards) FROM users"
            ),
            vec![
                Value::Json(serde_json::json!({"name": "ada", "tags": ["x"]})),
                Value::Text(r#"{"id":1,"profile":{"name":"ada","tags":["x"]}}"#.into()),
            ]
        );
    }
}
