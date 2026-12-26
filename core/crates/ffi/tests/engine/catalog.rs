use tablepro_ffi::{
    CancelToken, CoreError, EngineSession, ObjectEntry, ObjectKindTag, ObjectScopeArg, RowEstimate, TableName,
};

use crate::support::{OWNER, connect, run, start};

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

async fn objects(session: &EngineSession) -> Vec<ObjectEntry> {
    session.objects(ObjectScopeArg::DefaultSchema, None).await.unwrap()
}

#[tokio::test]
#[ignore = "requires docker"]
async fn the_catalog_is_read() {
    let fixture = start().await;
    let session = connect(&fixture).await;
    run(&session, SETUP).await.completed();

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
    figures_are_read(&session).await;
    definitions_are_read(&session, &listed).await;
    a_call_that_waits_can_be_cancelled(&session).await;

    session.close().await.unwrap();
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
    assert_eq!(made.keys, ["MADE DESC", "PARENT_ID"]);
    assert!(!made.unique);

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
    run(
        session,
        "ALTER TABLE child RENAME TO child_kept; ALTER TRIGGER child_guard DISABLE",
    )
    .await
    .completed();
    run(session, &script.create[0].sql).await.completed();
    run(
        session,
        "DROP TABLE child PURGE; ALTER TABLE child_kept RENAME TO child; ALTER TRIGGER child_guard ENABLE",
    )
    .await
    .completed();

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

async fn a_call_that_waits_can_be_cancelled(session: &EngineSession) {
    let cancel = CancelToken::new();
    cancel.cancel();

    let read = session.objects(ObjectScopeArg::AllSchemas, Some(cancel)).await;

    assert!(matches!(read, Err(CoreError::Cancelled)));
    assert!(!objects(session).await.is_empty());
}
