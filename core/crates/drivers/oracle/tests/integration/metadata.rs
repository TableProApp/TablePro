use tablepro_core::column::{ColumnDefault, ColumnInfo};
use tablepro_core::ddl::{ColumnVisibility, IdentityStyle, ReferentialAction, TableDefinition, UnseenPart};
use tablepro_core::dialect::KeysetDirection;
use tablepro_core::meta::{IndexKey, ObjectInfo, ObjectKind, ObjectScope, RowCountEstimate, TableRef};
use tablepro_core::statement::{BoundParam, ParamType, StatementBuilder};
use tablepro_core::value::Temporal;
use tablepro_core::{Connection, RowLimit, Value, WorkspaceSettings};
use tablepro_test_fixtures::FixtureCredentials;

use crate::support::{
    CALL, connect, dial, fixture_options_as, owned, run_ok, scalar, session, setup, start, text, within,
};

async fn listed(connection: &dyn Connection) -> Vec<ObjectInfo> {
    connection
        .list_objects(&ObjectScope::DefaultSchema, within(CALL))
        .await
        .expect("the objects")
}

async fn definition(connection: &dyn Connection, name: &str) -> TableDefinition {
    connection
        .fetch_table_definition(&owned(name), within(CALL))
        .await
        .expect("a definition")
}

fn named<'a>(columns: impl IntoIterator<Item = &'a ColumnInfo>, name: &str) -> &'a ColumnInfo {
    columns
        .into_iter()
        .find(|column| column.name == name)
        .expect("the column")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_table_is_described_as_it_was_declared() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let (numbered, hidden) = match fixture.version().major() >= 12 {
        true => (" GENERATED ALWAYS AS IDENTITY", " INVISIBLE"),
        false => ("", ""),
    };
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE places (id NUMBER(9) CONSTRAINT places_key PRIMARY KEY, name VARCHAR2(20 CHAR))",
            &format!(
                "CREATE TABLE people (id NUMBER{numbered}, first_name VARCHAR2(40) NOT NULL, \
             status VARCHAR2(10) DEFAULT 'new', born DATE DEFAULT SYSDATE, \
             shout GENERATED ALWAYS AS (UPPER(first_name)) VIRTUAL, secret NUMBER{hidden}, place NUMBER(9), \
             CONSTRAINT people_key PRIMARY KEY (id), \
             CONSTRAINT people_place FOREIGN KEY (place) REFERENCES places (id) ON DELETE SET NULL, \
             CONSTRAINT people_name UNIQUE (first_name, place))"
            ),
            "CREATE INDEX people_lower ON people (LOWER(first_name), born DESC)",
            "COMMENT ON TABLE people IS 'who''s who'",
            "COMMENT ON COLUMN people.status IS 'where they stand'",
        ],
    )
    .await;

    let people = definition(connection.as_ref(), "PEOPLE").await;
    let columns = connection
        .fetch_columns(&owned("PEOPLE"), within(CALL))
        .await
        .expect("the columns");
    let attributes = |name: &str| &people.column(name).expect("the column").attributes;

    let is_numbered = !numbered.is_empty();
    assert_eq!(attributes("ID").identity == IdentityStyle::GeneratedAlways, is_numbered);
    assert_eq!(named(&columns, "ID").is_auto_increment, is_numbered);
    assert!(named(&columns, "ID").primary_key);
    assert!(!named(&columns, "FIRST_NAME").nullable);
    assert!(named(&columns, "SHOUT").is_generated);
    assert_eq!(
        attributes("SECRET").visibility == ColumnVisibility::Invisible,
        !hidden.is_empty()
    );
    assert_eq!(
        named(&columns, "STATUS").default.literal().map(text).as_deref(),
        Some("new")
    );
    assert!(matches!(named(&columns, "BORN").default, ColumnDefault::Expression(_)));
    assert_eq!(named(&columns, "STATUS").comment.as_deref(), Some("where they stand"));
    assert_eq!(
        people.primary_key.as_ref().and_then(|key| key.name.as_deref()),
        Some("PEOPLE_KEY")
    );

    let index = |name: &str| {
        people
            .indexes
            .iter()
            .find(|index| index.name == name)
            .expect("the index")
    };
    assert!(index("PEOPLE_NAME").unique && index("PEOPLE_NAME").constraint.is_some());
    assert!(
        matches!(
            index("PEOPLE_LOWER").keys.as_slice(),
            [IndexKey::Expression { sql, descending: false }, IndexKey::Column { name, descending: true }]
                if sql == "LOWER(\"FIRST_NAME\")" && name == "BORN"
        ),
        "{:?}",
        index("PEOPLE_LOWER")
    );
    assert!(matches!(
        people.foreign_keys.as_slice(),
        [key] if key.name == "PEOPLE_PLACE"
            && key.ref_table == "PLACES"
            && key.on_delete == Some(ReferentialAction::SetNull)
    ));
    let places = definition(connection.as_ref(), "PLACES").await;
    assert_eq!(places.inbound_foreign_keys.len(), 1);

    let info = connection
        .table_info(&owned("PEOPLE"), within(CALL))
        .await
        .expect("the table's info");
    assert_eq!(info.comment.as_deref(), Some("who's who"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_estimate_is_known_once_statistics_are_gathered() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE counted (id NUMBER)",
            "INSERT INTO counted SELECT LEVEL FROM dual CONNECT BY LEVEL <= 500",
        ],
    )
    .await;
    let estimate = async || {
        connection
            .table_estimate(&owned("COUNTED"), within(CALL))
            .await
            .expect("an estimate")
            .rows
    };

    assert_eq!(estimate().await, RowCountEstimate::Unknown);
    run_ok(
        session(connection.as_ref()).await.as_ref(),
        "BEGIN DBMS_STATS.GATHER_TABLE_STATS(USER, 'COUNTED'); END;",
    )
    .await;
    assert_eq!(estimate().await, RowCountEstimate::Approximate(500));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn objects_are_listed_and_their_definitions_run_again() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(
        session.as_ref(),
        "CREATE TABLE audited (id NUMBER, note VARCHAR2(20));\n\
         CREATE VIEW audited_view AS SELECT id FROM audited;\n\
         CREATE MATERIALIZED VIEW audited_copy AS SELECT id FROM audited;\n\
         CREATE SEQUENCE \"Ticket\" START WITH 100 INCREMENT BY 5 MAXVALUE 1000 CYCLE CACHE 10;\n\
         CREATE FUNCTION twice(n NUMBER) RETURN NUMBER IS BEGIN RETURN n * 2; END;\n/\n\
         CREATE PROCEDURE \"Add One\"(n IN OUT NUMBER) AS\n  -- a ; in a comment\nBEGIN\n  n := n + 1;\nEND;\n/\n\
         CREATE TRIGGER audited_note BEFORE INSERT ON audited FOR EACH ROW BEGIN :new.note := 'seen'; END;\n/",
    )
    .await;

    let objects = listed(connection.as_ref()).await;
    let kinds: Vec<(&str, ObjectKind)> = objects
        .iter()
        .filter(|object| object.name != "WORK_FOR")
        .map(|object| (object.name.as_str(), object.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("AUDITED", ObjectKind::Table),
            ("AUDITED_COPY", ObjectKind::MaterializedView),
            ("AUDITED_NOTE", ObjectKind::Trigger),
            ("AUDITED_VIEW", ObjectKind::View),
            ("Add One", ObjectKind::Procedure),
            ("TWICE", ObjectKind::Function),
            ("Ticket", ObjectKind::Sequence),
        ]
    );

    run_ok(session.as_ref(), "ALTER SESSION SET CURRENT_SCHEMA = SYSTEM").await;
    for name in ["TWICE", "Add One", "AUDITED_NOTE"] {
        let object = objects.iter().find(|object| object.name == name).expect("the object");
        let read = connection
            .fetch_object_definition(object, within(CALL))
            .await
            .expect("a definition")
            .expect("its text");
        assert_eq!(read.refusal, None, "{name}: {}", read.sql);
        run_ok(session.as_ref(), &read.sql).await;
        let again = connection
            .fetch_object_definition(object, within(CALL))
            .await
            .expect("a definition")
            .expect("its text");
        assert_eq!(again.sql, read.sql);
    }
    let sequence = objects
        .iter()
        .find(|object| object.name == "Ticket")
        .expect("the sequence");
    let read = connection
        .fetch_object_definition(sequence, within(CALL))
        .await
        .expect("a definition")
        .expect("its text");
    run_ok(session.as_ref(), "DROP SEQUENCE TABLEPRO.\"Ticket\"").await;
    run_ok(session.as_ref(), &read.sql).await;
    assert_eq!(
        text(&scalar(connection.as_ref(), "SELECT \"Ticket\".NEXTVAL FROM dual").await),
        "100"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn the_page_after_a_row_is_found_by_a_key_of_two_columns() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE paired (a NUMBER(5), b TIMESTAMP, PRIMARY KEY (a, b))",
            "INSERT INTO paired SELECT TRUNC(LEVEL / 3), TIMESTAMP '2024-01-01 00:00:00' + MOD(LEVEL, 3)
                FROM dual CONNECT BY LEVEL < 9",
        ],
    )
    .await;
    let dialect = connection.dialect();
    let mut builder = StatementBuilder::new();
    let second: chrono::NaiveDateTime = "2024-01-02T00:00:00".parse().expect("a day");
    let markers: Vec<String> = [
        BoundParam::new(Value::Int(1), ParamType::Int64),
        BoundParam::new(Value::Timestamp(Temporal::Finite(second)), ParamType::Timestamp),
    ]
    .into_iter()
    .map(|param| format!(":{}", builder.push_bound(param.expect("a value of its type"))))
    .collect();
    let keys = ["a".to_owned(), "b".to_owned()];
    let after = dialect.row_value_after(&keys, &markers, KeysetDirection::After);
    builder.push_sql(&format!(
        "SELECT a, EXTRACT(DAY FROM b) FROM paired WHERE {after} ORDER BY a, b"
    ));

    let page = connection
        .query_bound(&builder.finish(), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("a page");

    let next: Vec<String> = page
        .rows
        .iter()
        .map(|row| format!("{},{}", text(&row[0]), text(&row[1])))
        .collect();
    assert_eq!(next, ["1,3", "2,1", "2,2", "2,3"]);
}

/// A compare drops no table on the word of a login that misses some.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_that_misses_tables_says_so() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    setup(
        owner.as_ref(),
        &[
            "CREATE TABLE seen (id NUMBER)",
            "CREATE TABLE hidden (id NUMBER PRIMARY KEY)",
            "CREATE TABLE pointing (id NUMBER DEFAULT 1 REFERENCES hidden)",
            "CREATE TABLE narrow (id NUMBER, secret NUMBER)",
        ],
    )
    .await;
    let settings = || WorkspaceSettings::workspace(false);
    let admin = dial(fixture_options_as(&fixture, &fixture.admin_credentials(), settings()))
        .await
        .expect("an administrator's connection");
    setup(
        admin.as_ref(),
        &[
            "CREATE USER partly IDENTIFIED BY \"p-4rtly\"",
            "GRANT CREATE SESSION TO partly",
            "GRANT SELECT ON tablepro.seen TO partly",
            "GRANT SELECT ON tablepro.pointing TO partly",
            "GRANT UPDATE (id) ON tablepro.narrow TO partly",
        ],
    )
    .await;
    let credentials = FixtureCredentials {
        username: "partly".to_owned(),
        password: "p-4rtly".to_owned(),
    };
    let scope = ObjectScope::Schema("TABLEPRO".to_owned());
    let complete = async |connection: &dyn Connection| {
        connection
            .lists_every_table(&scope, within(CALL))
            .await
            .expect("an answer")
    };
    let partly = dial(fixture_options_as(&fixture, &credentials, settings()))
        .await
        .expect("a login");

    assert!(complete(owner.as_ref()).await);
    assert!(complete(admin.as_ref()).await);
    let listed = partly.list_objects(&scope, within(CALL)).await.expect("the objects");
    let names: Vec<&str> = listed.iter().map(|object| object.name.as_str()).collect();
    assert_eq!(names, ["NARROW", "POINTING", "SEEN"]);
    assert!(!complete(partly.as_ref()).await);
    for (name, hides) in [("SEEN", false), ("POINTING", true)] {
        let table = TableRef::new(Some("TABLEPRO".to_owned()), name);
        let definition = partly.fetch_table_definition(&table, within(CALL)).await;
        let unseen = definition.expect("the definition").unseen;
        assert_eq!(matches!(unseen[..], [UnseenPart::ForeignKey(_)]), hides, "{name}");
    }
    let narrow = TableRef::new(Some("TABLEPRO".to_owned()), "NARROW");
    let columns = partly.fetch_columns(&narrow, within(CALL)).await.expect("the columns");
    assert_eq!(columns.len(), 2, "{columns:?}");
    let pointing = TableRef::new(Some("TABLEPRO".to_owned()), "POINTING");
    let columns = async |connection: &dyn Connection| {
        let definition = connection.fetch_table_definition(&pointing, within(CALL)).await;
        definition.expect("the definition").columns
    };
    assert_eq!(columns(partly.as_ref()).await, columns(owner.as_ref()).await);

    setup(admin.as_ref(), &["GRANT SELECT ANY TABLE TO partly"]).await;
    let partly = dial(fixture_options_as(&fixture, &credentials, settings()))
        .await
        .expect("a login");
    assert!(complete(partly.as_ref()).await);
}
