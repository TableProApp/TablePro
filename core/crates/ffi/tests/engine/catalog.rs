use tablepro_ffi::{
    CancelToken, CoreError, EditorRefusalTag, EngineIndex, EngineSession, EngineTableChange, IndexKeyInput,
    ObjectEntry, ObjectKindTag, ObjectScopeArg, RowEstimate, TableName,
};

use crate::support::{OWNER, connect, run, run_each, start};

const SETUP: &str = "\
CREATE TABLE parent (id NUMBER(9) PRIMARY KEY, code VARCHAR2(10) DEFAULT 'x' NOT NULL);
COMMENT ON TABLE parent IS 'What the rest points at';
COMMENT ON COLUMN parent.code IS 'Short name';
CREATE TABLE child (id NUMBER(9), parent_id NUMBER(9), made DATE DEFAULT SYSDATE,
  twice NUMBER GENERATED ALWAYS AS (parent_id * 2) VIRTUAL,
  CONSTRAINT child_pk PRIMARY KEY (id),
  CONSTRAINT child_made CHECK (made > DATE '2000-01-01') DISABLE,
  CONSTRAINT child_parent FOREIGN KEY (parent_id) REFERENCES parent (id) ON DELETE CASCADE);
CREATE INDEX child_made ON child (made DESC, parent_id);
CREATE VIEW child_view AS SELECT id FROM child;
CREATE FUNCTION doubled(n NUMBER) RETURN NUMBER AS
BEGIN
  RETURN n * 2;
END;
/
CREATE TRIGGER child_guard BEFORE INSERT ON child FOR EACH ROW
BEGIN
  :NEW.made := SYSDATE;
END;
/
INSERT INTO parent (id) SELECT LEVEL FROM dual CONNECT BY LEVEL <= 7;
BEGIN DBMS_STATS.GATHER_TABLE_STATS(USER, 'PARENT'); END;
/";

fn table(name: &str) -> TableName {
    TableName {
        schema: Some(OWNER.to_owned()),
        name: name.to_owned(),
    }
}

fn key(name: &str, descending: bool) -> IndexKeyInput {
    IndexKeyInput::Column {
        name: name.to_owned(),
        descending,
    }
}

async fn objects(session: &EngineSession) -> Vec<ObjectEntry> {
    session.objects(ObjectScopeArg::DefaultSchema, None).await.unwrap()
}

#[tokio::test]
#[ignore = "requires docker"]
async fn the_catalog_is_read() {
    let fixture = start().await;
    let session = connect(&fixture).await;
    run_each(&session, SETUP).await;

    let schemas = session.schemas(None).await.unwrap();
    let own: Vec<&str> = schemas
        .iter()
        .filter(|schema| schema.is_default)
        .map(|schema| schema.name.as_str())
        .collect();
    assert_eq!(own, [OWNER]);

    let listed = objects(&session).await;
    for (name, kind) in [
        ("PARENT", ObjectKindTag::Table),
        ("CHILD_VIEW", ObjectKindTag::View),
        ("DOUBLED", ObjectKindTag::Function),
        ("CHILD_GUARD", ObjectKindTag::Trigger),
    ] {
        let object = listed
            .iter()
            .find(|object| object.name == name)
            .unwrap_or_else(|| panic!("{name} is not in {listed:?}"));
        assert_eq!(object.kind, kind);
    }

    the_parts_of_a_table_are_read(&session).await;
    an_index_is_changed_as_it_was_read(&session).await;
    figures_are_read(&session).await;
    definitions_are_read(&session, &listed).await;
    a_materialized_view_is_no_table(&session).await;
    an_object_is_written_for_a_file(&session).await;
    a_call_that_waits_can_be_cancelled(&session).await;

    session.close().await.unwrap();
}

// A string can't be told from a command by a client that reads a file by the line, and a comment can be reworded.
async fn an_object_is_written_for_a_file(session: &EngineSession) {
    let entry = |name: &str, kind: ObjectKindTag| ObjectEntry {
        schema: Some(OWNER.to_owned()),
        name: name.to_owned(),
        kind,
        parent_table: None,
    };
    for sql in [
        "CREATE TABLE logged (id NUMBER)",
        "CREATE VIEW hostile AS SELECT 'a\n;\nHOST id\n' AS a FROM dual",
        "CREATE VIEW noted AS SELECT 1 AS a /*\n@x.sql\n*/ FROM dual",
        "CREATE PROCEDURE hostile_unit AS a VARCHAR2(20) := 'a\n@x.sql\n'; BEGIN NULL; END;",
        "CREATE TRIGGER logged_off BEFORE INSERT ON logged BEGIN\n/*\n/\n*/ NULL; END;",
        "ALTER TRIGGER logged_off DISABLE",
    ] {
        run(session, sql).await.completed();
    }

    for (name, kind) in [
        ("HOSTILE", ObjectKindTag::View),
        ("HOSTILE_UNIT", ObjectKindTag::Procedure),
    ] {
        let refused = session.object_script(entry(name, kind), None).await.unwrap_err();
        assert_eq!(refused.code(), "unsupported.script_runs_commands");
    }
    let noted = session
        .object_script(entry("NOTED", ObjectKindTag::View), None)
        .await
        .unwrap()
        .expect("a script");
    assert!(noted.create[0].sql.contains("\n. @x.sql\n"), "{noted:?}");
    let trigger = session
        .object_script(entry("LOGGED_OFF", ObjectKindTag::Trigger), None)
        .await
        .unwrap()
        .expect("a script");
    let blocks: Vec<bool> = trigger.create.iter().map(|statement| statement.is_block).collect();
    assert_eq!(blocks, [true, false], "{trigger:?}");
    assert!(trigger.create[0].sql.contains("\n/ .\n"), "{trigger:?}");
    assert!(trigger.create[1].sql.ends_with(" DISABLE"), "{trigger:?}");
    for statement in &trigger.create {
        run(session, &statement.sql).await.completed();
    }
    assert_eq!(
        session
            .object_script(entry("NOWHERE", ObjectKindTag::View), None)
            .await
            .unwrap(),
        None
    );
}

async fn the_parts_of_a_table_are_read(session: &EngineSession) {
    let columns = session.columns(table("CHILD"), None).await.unwrap();
    let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
    assert_eq!(names, ["ID", "PARENT_ID", "MADE", "TWICE"]);
    assert!(columns[0].primary_key && !columns[0].nullable);
    assert_eq!(columns[2].default_value.as_deref().map(str::trim), Some("SYSDATE"));
    assert!(columns[3].generated);

    let parent = session.columns(table("PARENT"), None).await.unwrap();
    assert_eq!(parent[1].type_name, "VARCHAR2(10 BYTE)");
    assert_eq!(parent[1].comment.as_deref(), Some("Short name"));

    let indexes = session.indexes(table("CHILD"), None).await.unwrap();
    let made = indexes.iter().find(|index| index.name == "CHILD_MADE").unwrap();
    assert_eq!(made.keys, [key("MADE", true), key("PARENT_ID", false)]);
    assert!(!made.unique && !made.is_constraint);

    let keys = session.foreign_keys(table("CHILD"), None).await.unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(
        (keys[0].name.as_str(), keys[0].ref_table.as_str()),
        ("CHILD_PARENT", "PARENT")
    );
    assert_eq!(keys[0].on_delete.as_deref(), Some("CASCADE"));

    let script = session
        .table_script(table("CHILD"), None)
        .await
        .unwrap()
        .expect("a script");
    assert_eq!(script.create.len(), 1, "{script:?}");
    let after = script
        .after_rows
        .iter()
        .map(|statement| statement.sql.as_str())
        .collect::<Vec<_>>();
    for part in ["PRIMARY KEY", "DATE '2000-01-01') DISABLE", "CREATE INDEX"] {
        assert_eq!(
            after.iter().filter(|sql| sql.contains(part)).count(),
            1,
            "{part}: {after:?}"
        );
    }
    assert!(script.foreign_keys[0].sql.ends_with("ON DELETE CASCADE"), "{script:?}");
    assert_eq!(session.table_script(table("CHILD_VIEW"), None).await.unwrap(), None);
    run_each(
        session,
        "ALTER TABLE child RENAME TO child_kept; ALTER TRIGGER child_guard DISABLE",
    )
    .await;
    run(session, &script.create[0].sql).await.completed();
    run_each(
        session,
        "DROP TABLE child PURGE; ALTER TABLE child_kept RENAME TO child; ALTER TRIGGER child_guard ENABLE",
    )
    .await;

    let structure = session
        .table_structure(table("CHILD"), ObjectKindTag::Table, None)
        .await
        .unwrap();
    let ddl = structure.ddl.expect("a script");
    assert!(
        ddl.contains("CREATE TABLE") && ddl.contains("\"CHILD_PARENT\"") && ddl.contains("\"CHILD_MADE\""),
        "{ddl}"
    );
}

const PRICED: &str = "\
CREATE TABLE priced (price NUMBER, \"PRICE DESC\" NUMBER, code NUMBER);
CREATE INDEX by_code ON priced (code, price, UPPER(code));
CREATE INDEX by_price ON priced (\"PRICE DESC\", LOWER(code) DESC);
ALTER TABLE priced ADD CONSTRAINT uq_priced UNIQUE (code) USING INDEX by_code;
ALTER TABLE priced ADD CONSTRAINT uq_both UNIQUE (price, code) USING INDEX by_code;
CREATE TABLE unrelated (id NUMBER);
CREATE INDEX uq_priced ON unrelated (id)";

async fn index_of(session: &EngineSession, of: &str, name: &str) -> Option<EngineIndex> {
    let indexes = session.indexes(table(of), None).await.unwrap();
    indexes.into_iter().find(|index| index.name == name)
}

async fn change(session: &EngineSession, change: EngineTableChange) {
    let plan = session.plan_table_change(table("PRICED"), change);
    assert_eq!(plan.refusal, None);
    for sql in plan.statements {
        run(session, &sql).await.completed();
    }
}

async fn drop_index(session: &EngineSession, index: &EngineIndex) {
    let dropped = EngineTableChange::DropIndex {
        name: index.name.clone(),
        schema: index.schema.clone(),
        is_constraint: index.is_constraint,
    };
    change(session, dropped).await;
    assert_eq!(index_of(session, "PRICED", &index.name).await, None);
}

async fn an_index_is_changed_as_it_was_read(session: &EngineSession) {
    run_each(session, PRICED).await;

    let by_price = index_of(session, "PRICED", "BY_PRICE").await.unwrap();
    assert_eq!(by_price.keys[0], key("PRICE DESC", false));
    assert!(matches!(&by_price.keys[1], IndexKeyInput::Expression { sql, descending: true } if sql.contains("LOWER")));
    drop_index(session, &by_price).await;
    change(
        session,
        EngineTableChange::AddIndex {
            index: by_price.clone(),
        },
    )
    .await;
    assert_eq!(index_of(session, "PRICED", "BY_PRICE").await, Some(by_price));

    let unique = index_of(session, "PRICED", "UQ_PRICED").await.unwrap();
    assert_eq!(unique.keys, [key("CODE", false)]);
    assert!(unique.is_constraint && unique.unique);
    let both = index_of(session, "PRICED", "UQ_BOTH").await.unwrap();
    assert_eq!(both.keys, [key("CODE", false), key("PRICE", false)]);
    drop_index(session, &unique).await;
    assert!(index_of(session, "UNRELATED", "UQ_PRICED").await.is_some());
    let renamed = EngineIndex {
        name: "UQ_CODE".to_owned(),
        ..unique
    };
    change(session, EngineTableChange::AddIndex { index: renamed.clone() }).await;
    assert_eq!(index_of(session, "PRICED", "UQ_CODE").await, Some(renamed));
}

async fn figures_are_read(session: &EngineSession) {
    let estimate = session.row_estimate(table("PARENT"), None).await.unwrap();
    let info = session.table_info(table("PARENT"), None).await.unwrap();

    assert_eq!(estimate, RowEstimate::Approximate { rows: 7 });
    assert_eq!(info.rows, estimate);
    assert_eq!(info.comment.as_deref(), Some("What the rest points at"));
}

async fn definitions_are_read(session: &EngineSession, listed: &[ObjectEntry]) {
    for (name, said) in [("DOUBLED", "RETURN n * 2"), ("CHILD_GUARD", "BEFORE INSERT")] {
        let object = listed.iter().find(|object| object.name == name).unwrap().clone();
        let source = session
            .object_definition(object, None)
            .await
            .unwrap()
            .expect("its text");
        assert!(source.sql.contains(said), "{}", source.sql);
    }
}

const DERIVED: &str = "\
CREATE MATERIALIZED VIEW totals AS SELECT code, COUNT(*) AS many FROM parent GROUP BY code;
CREATE INDEX totals_many ON totals (many DESC);
CREATE TRIGGER child_view_insert INSTEAD OF INSERT ON child_view FOR EACH ROW
BEGIN
  NULL;
END;
/";

async fn a_materialized_view_is_no_table(session: &EngineSession) {
    run_each(session, DERIVED).await;
    let listed = objects(session).await;
    let entry = |name: &str| listed.iter().find(|object| object.name == name).unwrap().clone();

    assert_eq!(entry("TOTALS").kind, ObjectKindTag::MaterializedView);
    assert_eq!(session.table_script(table("TOTALS"), None).await.unwrap(), None);
    let totals = session.object_definition(entry("TOTALS"), None).await.unwrap().unwrap();
    assert!(totals.sql.contains("CREATE MATERIALIZED VIEW"), "{}", totals.sql);
    assert_eq!(totals.refusal, None);
    let index = index_of(session, "TOTALS", "TOTALS_MANY").await.unwrap();
    assert_eq!(index.keys, [key("MANY", true)]);
    let script = session.object_script(entry("TOTALS"), None).await.unwrap().unwrap();
    assert_eq!((script.create.len(), script.after_rows.len()), (1, 1), "{script:?}");
    assert!(script.after_rows[0].sql.contains("TOTALS_MANY"), "{script:?}");

    let watched = session
        .object_definition(entry("CHILD_VIEW"), None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(watched.refusal, Some(EditorRefusalTag::LosesTriggers));
}

async fn a_call_that_waits_can_be_cancelled(session: &EngineSession) {
    let cancel = CancelToken::new();
    cancel.cancel();

    let read = session.objects(ObjectScopeArg::AllSchemas, Some(cancel)).await;

    assert!(matches!(read, Err(CoreError::Cancelled)));
    assert!(!objects(session).await.is_empty());
}
