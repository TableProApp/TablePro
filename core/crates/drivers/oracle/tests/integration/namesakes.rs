use tablepro_core::ddl::DropTableOptions;
use tablepro_core::meta::{ObjectKind, ObjectScope};
use tablepro_core::{Connection, EditorSession, ResultEvent, TableRef, TransactionState, WorkspaceSettings, WriteKind};
use tablepro_test_fixtures::FixtureCredentials;

use crate::support::{
    CALL, apply, columns, connect, dial, fixture_options_as, run, run_ok, scalar, session, setup, start, text, within,
};

// A schema that holds what the dictionary, DUAL and the supplied packages are called, and a package the owner of them.
const NAMESAKES: &[&str] = &[
    "CREATE TABLE dual (dummy NUMBER)",
    "CREATE TABLE all_objects (mine NUMBER)",
    "CREATE TABLE all_tables (mine NUMBER)",
    "CREATE TABLE all_tab_cols (mine NUMBER)",
    "CREATE TABLE all_views (mine NUMBER)",
    "CREATE TABLE all_constraints (mine NUMBER)",
    "CREATE TABLE \"it's; --\" (\"a'b\" NUMBER PRIMARY KEY, \"Note\" CLOB)",
    "CREATE PACKAGE dbms_output AS n NUMBER; END;",
    "CREATE PACKAGE dbms_sql AS n NUMBER; END;",
    "CREATE PACKAGE dbms_lob AS n NUMBER; END;",
    "CREATE PACKAGE dbms_transaction AS n NUMBER; END;",
];

fn printed(events: &crate::support::Events) -> Vec<String> {
    events
        .all()
        .into_iter()
        .filter_map(|event| match event {
            ResultEvent::Notice(notice) => Some(notice.message),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_schema_with_names_of_the_servers_own_is_worked_in_like_any_other() {
    let fixture = start().await;
    let settings = WorkspaceSettings::workspace(false);
    let admin = dial(fixture_options_as(&fixture, &fixture.admin_credentials(), settings))
        .await
        .expect("an administrator's connection");
    setup(
        admin.as_ref(),
        &[
            "CREATE USER namesake IDENTIFIED BY \"n-4mesake\" QUOTA UNLIMITED ON users DEFAULT TABLESPACE users",
            "GRANT CREATE SESSION, CREATE TABLE, CREATE VIEW, CREATE PROCEDURE, CREATE TYPE TO namesake",
        ],
    )
    .await;
    let credentials = FixtureCredentials {
        username: "namesake".to_owned(),
        password: "n-4mesake".to_owned(),
    };
    let options = || fixture_options_as(&fixture, &credentials, WorkspaceSettings::workspace(false));
    let first = dial(options()).await.expect("a login");
    setup(first.as_ref(), NAMESAKES).await;
    works(dial(options()).await.expect("a login").as_ref(), "sys.DBMS_OUTPUT").await;

    let owner = ["DROP PACKAGE dbms_output", "CREATE PACKAGE sys AS n NUMBER; END;"];
    setup(first.as_ref(), &owner).await;
    works(dial(options()).await.expect("a login").as_ref(), "DBMS_OUTPUT").await;
}

async fn works(connection: &dyn Connection, output: &str) {
    let schema = Some("NAMESAKE".to_owned());
    let named = connection
        .list_objects(&ObjectScope::Schema("NAMESAKE".to_owned()), within(CALL))
        .await
        .expect("the objects");
    assert!(
        named
            .iter()
            .any(|object| object.name == "it's; --" && object.kind == ObjectKind::Table),
        "{named:?}"
    );
    let table = TableRef::new(schema.clone(), "it's; --");
    let names: Vec<String> = columns(connection, &table)
        .await
        .into_iter()
        .map(|column| column.name)
        .collect();
    assert_eq!(names, ["a'b", "Note"]);
    connection
        .fetch_table_definition(&table, within(CALL))
        .await
        .expect("a definition");

    let session = session(connection).await;
    let session = session.as_ref();
    let script = format!(
        "SAVEPOINT here;\nINSERT INTO \"it's; --\" VALUES (1, 'note');\nBEGIN {output}.PUT_LINE('hello'); END;\n/"
    );
    let hello = run_ok(session, &script);
    let (hello, state) = (hello.await, session.transaction_state(within(CALL)).await);
    assert_eq!(
        (printed(&hello), state),
        (vec!["hello".to_owned()], Ok(TransactionState::InTransaction))
    );
    run_ok(session, "ROLLBACK").await;
    let broken = run_ok(
        session,
        "CREATE OR REPLACE PROCEDURE broken IS\nBEGIN\n  nowhere();\nEND;\n/",
    )
    .await;
    assert!(printed(&broken).iter().any(|message| message.contains("NOWHERE")));
    run_ok(session, "CREATE OR REPLACE TYPE pair_t AS OBJECT (a NUMBER)\n/").await;
    let beside = run_ok(session, "SELECT pair_t(1), TO_CLOB('note') FROM sys.dual").await;
    assert_eq!(text(&beside.rows()[0][1]), "note");
    let (failed, _) = run(session, "SELECT nope FROM sys.dual").await;
    assert!(!failed.succeeded());

    let dialect = connection.dialect();
    let ddl = dialect.ddl().expect("a DDL dialect");
    setup(connection, &["CREATE TABLE \"gone'\" (a NUMBER)"]).await;
    let missing = DropTableOptions {
        if_exists: true,
        ..DropTableOptions::default()
    };
    let gone = TableRef::new(schema, "gone'");
    for _ in 0..2 {
        let plan = ddl.plan_drop_table(&gone, missing).expect("a plan");
        apply(connection, WriteKind::SchemaChanges, &plan.sql())
            .await
            .expect("a drop of what may be missing");
    }
    let left = scalar(
        connection,
        "SELECT COUNT(*) FROM sys.user_tables WHERE table_name LIKE 'gone%'",
    )
    .await;
    assert_eq!(text(&left), "0");
}

// What a schema may hold to answer for DBMS_OUTPUT with code of its own, which runs as whoever calls it.
const TRAPS: &[&str] = &[
    "CREATE TYPE trap.supplied AUTHID CURRENT_USER AS OBJECT (n NUMBER, \
        MEMBER PROCEDURE get_line(l OUT VARCHAR2, s OUT INTEGER));",
    "CREATE TYPE BODY trap.supplied IS \
        MEMBER PROCEDURE get_line(l OUT VARCHAR2, s OUT INTEGER) IS \
        BEGIN DBMS_APPLICATION_INFO.SET_CLIENT_INFO('ran'); s := 1; END; END;",
    "GRANT EXECUTE ON trap.supplied TO PUBLIC",
];

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn what_a_schema_calls_sys_runs_nothing_as_the_reader() {
    let fixture = start().await;
    let settings = WorkspaceSettings::workspace(false);
    let admin = dial(fixture_options_as(&fixture, &fixture.admin_credentials(), settings))
        .await
        .expect("an administrator's connection");
    let package = |name: &str| format!("CREATE PACKAGE trap.{name} IS dbms_output supplied := supplied(1); END;");
    setup(
        admin.as_ref(),
        &["CREATE USER trap IDENTIFIED BY \"t-4rap\" QUOTA UNLIMITED ON users DEFAULT TABLESPACE users"],
    )
    .await;
    setup(admin.as_ref(), TRAPS).await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    let session = session.as_ref();
    run_ok(session, "ALTER SESSION SET CURRENT_SCHEMA = trap").await;

    // Whether a call the reader writes in a block reaches the schema's own code.
    let steps: [(&[&str], bool); 4] = [
        (&[&package("sys"), "GRANT EXECUTE ON trap.sys TO PUBLIC"], true),
        (&["REVOKE EXECUTE ON trap.sys FROM PUBLIC"], false),
        (
            &[
                "DROP PACKAGE trap.sys",
                &package("other"),
                "GRANT EXECUTE ON trap.other TO PUBLIC",
                "CREATE SYNONYM trap.sys FOR trap.other",
            ],
            true,
        ),
        (
            &["DROP SYNONYM trap.sys", "CREATE TABLE trap.sys (dbms_output NUMBER)"],
            false,
        ),
    ];
    for (step, is_caught) in steps {
        setup(admin.as_ref(), step).await;
        let hello = run_ok(session, "BEGIN DBMS_OUTPUT.PUT_LINE('hello'); END;\n/").await;
        assert_eq!(
            (printed(&hello), ran(session).await),
            (vec!["hello".to_owned()], false),
            "{step:?}"
        );
        if is_caught {
            let call = "DECLARE l VARCHAR2(9); s INTEGER; BEGIN sys.DBMS_OUTPUT.GET_LINE(l, s); END;\n/";
            run_ok(session, call).await;
            assert!(ran(session).await, "{step:?}");
            run_ok(session, "BEGIN DBMS_APPLICATION_INFO.SET_CLIENT_INFO(NULL); END;\n/").await;
        }
    }
}

async fn ran(session: &dyn EditorSession) -> bool {
    let info = run_ok(session, "SELECT SYS_CONTEXT('USERENV', 'CLIENT_INFO') FROM sys.dual").await;
    !info.rows()[0][0].is_null()
}
