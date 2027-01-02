//! The catalogue as browse and the structure tab read it.

use std::sync::Arc;

use secrecy::SecretString;
use tablepro_core::column::{ColumnDefault, ColumnKind, ReadForm, TextLength};
use tablepro_core::ddl::{DdlDialect, IdentityStyle, TableDraft, UnseenPart, diff_table};
use tablepro_core::dialect::{BindTarget, LikeForm};
use tablepro_core::dump::{DumpCatalog, DumpObjectKind, DumpScope, DumpSection, DumpSkipReason};
use tablepro_core::meta::{EditorRefusal, ObjectInfo, ObjectKind, ObjectScope, RowIdentity, TableInfo, TableRef};
use tablepro_core::statement::StatementBuilder;
use tablepro_core::{Connection, Credentials, DriverError, RowLimit, UnsupportedFeature, Value, WorkspaceSettings};
use tablepro_driver_mssql::MssqlDialect;
use tablepro_test_fixtures::MssqlFixture;
use tablepro_test_support::conformance::test_liveness;

use crate::support::{
    CALL, columns, connect, dbo, dial, direct, options_over, require, rows, run_ok, scalar, session, setup, start,
    statement, within,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn catalog_classifies_money_alias_hierarchyid() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TYPE dbo.Phone FROM nvarchar(20) NOT NULL",
            "CREATE TABLE dbo.mixed (id int PRIMARY KEY, price money, phone dbo.Phone, node hierarchyid, \
             spot geography, v sql_variant, stamp rowversion)",
        ],
    )
    .await;

    let columns = columns(connection.as_ref(), &dbo("mixed")).await;
    let kind = |name: &str| {
        columns
            .iter()
            .find(|column| column.name == name)
            .map(|column| (column.column_type.kind.clone(), column.column_type.read_form))
            .expect("the column")
    };

    assert_eq!(
        kind("price"),
        (ColumnKind::Money { scale: Some(4) }, ReadForm::ServerNumeric)
    );
    assert_eq!(
        kind("phone"),
        (
            ColumnKind::Text {
                length: TextLength::Varying(20)
            },
            ReadForm::Native
        )
    );
    assert_eq!(kind("node"), (ColumnKind::Other, ReadForm::ServerText));
    assert_eq!(kind("spot"), (ColumnKind::Spatial, ReadForm::ServerText));
    assert_eq!(kind("v"), (ColumnKind::Variant, ReadForm::Native));
    assert!(
        columns
            .iter()
            .any(|column| column.name == "stamp" && column.is_generated)
    );
    assert_eq!(
        columns
            .iter()
            .find(|column| column.name == "id")
            .map(|column| column.primary_key),
        Some(true)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn lists_objects_and_names_rows_by_key() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE dbo.keyed (tenant int NOT NULL, id int NOT NULL, CONSTRAINT PK_keyed PRIMARY KEY (tenant, id))",
            "CREATE TABLE dbo.heap (v int)",
            "CREATE VIEW dbo.keyed_view AS SELECT tenant, id FROM dbo.keyed",
        ],
    )
    .await;

    let objects = connection
        .list_objects(&ObjectScope::DefaultSchema, within(CALL))
        .await
        .expect("the objects");
    let identity = connection
        .row_identity(&dbo("keyed"), within(CALL))
        .await
        .expect("an identity");
    let heap = connection
        .row_identity(&dbo("heap"), within(CALL))
        .await
        .expect("an identity");

    assert!(
        objects
            .iter()
            .any(|object| object.name == "keyed" && object.kind == ObjectKind::Table)
    );
    assert!(
        objects
            .iter()
            .any(|object| object.name == "keyed_view" && object.kind == ObjectKind::View)
    );
    assert_eq!(
        identity,
        RowIdentity::UniqueKey {
            columns: vec!["tenant".to_owned(), "id".to_owned()]
        }
    );
    assert_eq!(heap, RowIdentity::Unordered);
    let schemas = connection.list_schemas(within(CALL)).await.expect("the schemas");
    assert!(schemas.iter().any(|schema| schema.name == "dbo" && schema.is_default));
    assert!(schemas.iter().any(|schema| schema.name == "sys" && schema.is_system));
}

/// The databases a query tab can move to: the login's own marked as the
/// default and the server's four as system ones.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn the_servers_databases_are_listed_for_a_query_tab() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;

    let databases = connection.list_databases(within(CALL)).await.expect("the databases");

    let find = |name: &str| databases.iter().find(|database| database.name == name);
    assert!(
        databases.iter().filter(|database| database.is_default).count() == 1,
        "{databases:?}"
    );
    let master = find("master").expect("master");
    assert!(master.is_system, "{master:?}");
    let own = databases
        .iter()
        .find(|database| database.is_default)
        .expect("the login's database");
    assert!(!own.is_system || own.name == "master", "{own:?}");
}

/// A login that may read the table but not the DMV its sizes come from
/// still gets its comment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn table_info_reports_comment_and_sizes() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE dbo.sized (id int PRIMARY KEY, label nvarchar(100))",
            "CREATE INDEX sized_label ON dbo.sized (label)",
            "INSERT INTO dbo.sized VALUES (1, N'a'), (2, N'b'), (3, N'c')",
            "EXEC sp_addextendedproperty @name = N'MS_Description', @value = N'the sized one', \
             @level0type = N'SCHEMA', @level0name = N'dbo', @level1type = N'TABLE', @level1name = N'sized'",
            "CREATE VIEW dbo.sized_view AS SELECT id FROM dbo.sized",
        ],
    )
    .await;
    let admin = session(connection.as_ref()).await;
    for sql in [
        "CREATE LOGIN sizer WITH PASSWORD = N'Sizer-Pass-2026!', CHECK_POLICY = OFF",
        "CREATE USER sizer FOR LOGIN sizer",
        "GRANT SELECT ON dbo.sized TO sizer",
    ] {
        run_ok(admin.as_ref(), sql).await;
    }
    let liveness = test_liveness();
    let sizer = dial(options_over(
        direct(fixture.host(), fixture.port(), &liveness),
        Credentials::Password {
            username: "sizer".to_owned(),
            password: SecretString::from("Sizer-Pass-2026!".to_owned()),
        },
        require(),
        WorkspaceSettings::workspace(false),
        liveness,
    ))
    .await
    .expect("the sizer's connection");

    let sized = connection
        .table_info(&dbo("sized"), within(CALL))
        .await
        .expect("the table's info");
    let view = connection
        .table_info(&dbo("sized_view"), within(CALL))
        .await
        .expect("the view's info");
    let missing = connection
        .table_info(&dbo("missing"), within(CALL))
        .await
        .expect("no info");
    let refused = sizer
        .table_info(&dbo("sized"), within(CALL))
        .await
        .expect("the comment without the sizes");

    assert_eq!(sized.comment.as_deref(), Some("the sized one"));
    let (data, index, total) = (
        sized.data_bytes.expect("data"),
        sized.index_bytes.expect("indexes"),
        sized.total_bytes.expect("total"),
    );
    assert!(data > 0 && index > 0, "{sized:?}");
    assert!(total >= data + index, "{sized:?}");
    assert_eq!(view, TableInfo::default());
    assert_eq!(missing, TableInfo::default());
    assert_eq!(
        refused,
        TableInfo {
            comment: Some("the sized one".to_owned()),
            ..TableInfo::default()
        }
    );
    sizer.close().await.expect("a close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn fetch_table_definition_reports_pk_name_collation_comment() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE dbo.people (id int IDENTITY(1,1) CONSTRAINT PK_people PRIMARY KEY, \
             name nvarchar(100) COLLATE Latin1_General_CS_AS NOT NULL, \
             note nvarchar(max) SPARSE NULL, \
             total AS (id * 2) PERSISTED)",
            "EXEC sp_addextendedproperty @name = N'MS_Description', @value = N'what to call them', \
             @level0type = N'SCHEMA', @level0name = N'dbo', @level1type = N'TABLE', @level1name = N'people', \
             @level2type = N'COLUMN', @level2name = N'name'",
        ],
    )
    .await;

    let definition = connection
        .fetch_table_definition(&dbo("people"), within(CALL))
        .await
        .expect("the definition");

    let primary = definition.primary_key.as_ref().expect("a primary key");
    assert_eq!(primary.name.as_deref(), Some("PK_people"));
    assert_eq!(primary.columns, ["id"]);
    let id = definition.column("id").expect("id");
    assert_eq!(id.attributes.identity, IdentityStyle::MssqlIdentity);
    let name = definition.column("name").expect("name");
    assert_eq!(
        name.attributes
            .collation
            .as_ref()
            .map(|collation| collation.name.as_str()),
        Some("Latin1_General_CS_AS")
    );
    assert_eq!(name.info.comment.as_deref(), Some("what to call them"));
    assert!(definition.column("note").expect("note").attributes.sparse);
    assert!(
        definition
            .column("total")
            .expect("total")
            .attributes
            .generated
            .is_some()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn fetch_table_definition_lists_inbound_foreign_keys() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE dbo.orders (id int PRIMARY KEY)",
            "CREATE TABLE dbo.lines (id int PRIMARY KEY, order_id int \
             CONSTRAINT FK_lines_orders REFERENCES dbo.orders (id) ON DELETE CASCADE)",
        ],
    )
    .await;

    let orders = connection
        .fetch_table_definition(&dbo("orders"), within(CALL))
        .await
        .expect("the definition");
    let lines = connection
        .fetch_foreign_keys(&dbo("lines"), within(CALL))
        .await
        .expect("the foreign keys");
    let alone = connection
        .fetch_inbound_foreign_keys(&dbo("orders"), within(CALL))
        .await
        .expect("the keys pointing at orders");

    assert_eq!(alone, orders.inbound_foreign_keys);
    assert_eq!(orders.inbound_foreign_keys.len(), 1);
    let inbound = &orders.inbound_foreign_keys[0];
    assert_eq!(inbound.name, "FK_lines_orders");
    assert_eq!(inbound.table, dbo("lines"));
    assert_eq!(inbound.columns, ["order_id"]);
    assert_eq!(inbound.referenced_columns, ["id"]);
    assert!(lines[0].references(Some("dbo"), "orders"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn default_constraint_name_is_read() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &["CREATE TABLE dbo.jobs (id int PRIMARY KEY, state int CONSTRAINT [DF]]state] DEFAULT ((0)))"],
    )
    .await;

    let definition = connection
        .fetch_table_definition(&dbo("jobs"), within(CALL))
        .await
        .expect("the definition");

    let state = definition.column("state").expect("state");
    assert_eq!(state.attributes.default_constraint_name.as_deref(), Some("DF]state"));
    assert_eq!(state.info.default, ColumnDefault::Literal(Value::Int(0)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn alter_default_on_column_with_named_constraint() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &["CREATE TABLE dbo.jobs (id int PRIMARY KEY, state int CONSTRAINT [DF]]state] DEFAULT ((0)))"],
    )
    .await;
    let table = dbo("jobs");
    let definition = connection
        .fetch_table_definition(&table, within(CALL))
        .await
        .expect("the definition");
    let dialect = MssqlDialect::new(connection.server_info().major);
    let mut draft = TableDraft::from_definition(&definition);
    if let Some(state) = draft.columns.iter_mut().find(|column| column.name == "state") {
        state.default = ColumnDefault::Literal(Value::Int(1));
    }

    let plan = dialect
        .plan_alter_table(&definition, &diff_table(&definition, &draft))
        .expect("the default change plans");
    setup(connection.as_ref(), &plan.sql()).await;

    let state = connection
        .fetch_table_definition(&table, within(CALL))
        .await
        .expect("the definition");
    let state = state.column("state").expect("state");
    // The new default goes back under the old constraint's name, so a
    // named constraint keeps its name through the change.
    assert_eq!(state.attributes.default_constraint_name.as_deref(), Some("DF]state"));
    assert_eq!(state.info.default, ColumnDefault::Literal(Value::Int(1)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn like_escape_matches_literal_underscore_and_percent() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE dbo.names (name nvarchar(20) NOT NULL)",
            "INSERT INTO dbo.names VALUES (N'user_id'), (N'userXid'), (N'50%'), (N'[a]')",
        ],
    )
    .await;
    let dialect = connection.dialect();
    let table = TableRef::new(Some("dbo".to_owned()), "names");
    let contains = |needle: &str| {
        let mut builder = StatementBuilder::new();
        builder.push_sql(&format!("SELECT name FROM {} WHERE ", dialect.qualify(&table)));
        let pattern = format!("%{}%", dialect.escape_like_text(needle));
        let marker = builder
            .bind(dialect.as_ref(), Value::Text(pattern), BindTarget::Pattern)
            .expect("a pattern");
        builder.push_sql(&dialect.like_predicate("[name]", &marker, LikeForm::contains()));
        builder.finish()
    };

    for (needle, expected) in [("user_id", "user_id"), ("50%", "50%"), ("[a]", "[a]")] {
        let found = connection
            .query_bound(&contains(needle), RowLimit::EDITOR_DEFAULT, within(CALL))
            .await
            .expect("a filtered read")
            .rows;
        assert_eq!(found, vec![vec![Value::Text(expected.to_owned())]], "{needle}");
    }
    let estimate = connection
        .table_estimate(&table, within(CALL))
        .await
        .expect("an estimate");
    assert!(estimate.rows.value().is_some());
    assert_eq!(
        connection
            .count_rows(&statement("SELECT COUNT_BIG(*) FROM dbo.names"), within(CALL))
            .await
            .expect("a count"),
        4
    );
    assert_eq!(
        rows(connection.as_ref(), "SELECT 1 WHERE 1 = 0").await,
        Vec::<Vec<Value>>::new()
    );
    assert_eq!(
        scalar(connection.as_ref(), "SELECT N'x'").await,
        Value::Text("x".to_owned())
    );
}

const ROUTINES: [&str; 10] = [
    "CREATE TABLE dbo.orders (id int PRIMARY KEY, total int)",
    "CREATE TABLE dbo.audit (id int PRIMARY KEY)",
    "CREATE FUNCTION dbo.add_tax(@amount int) RETURNS int AS BEGIN RETURN @amount * 2 END",
    "CREATE PROCEDURE clear_audit AS DELETE FROM dbo.audit",
    "CREATE PROCEDURE dbo.hidden WITH ENCRYPTION AS SELECT 1",
    "CREATE TRIGGER orders_total ON orders AFTER INSERT AS UPDATE dbo.orders SET total = total + 1000",
    "CREATE SEQUENCE dbo.invoice_numbers AS bigint START WITH 100 INCREMENT BY 5 CYCLE CACHE 20",
    // `GO` is a column alias to the server, and a batch's end to the editor.
    "CREATE PROCEDURE dbo.go_line AS SELECT 1\nGO\nSELECT 2",
    "CREATE TYPE dbo.InvoiceId FROM bigint NOT NULL",
    "CREATE SEQUENCE dbo.typed AS dbo.InvoiceId START WITH 1",
];

async fn listed(connection: &dyn tablepro_core::Connection) -> Vec<ObjectInfo> {
    connection
        .list_objects(&ObjectScope::DefaultSchema, within(CALL))
        .await
        .expect("the objects")
}

async fn definition(connection: &dyn tablepro_core::Connection, object: &ObjectInfo) -> String {
    let found = connection
        .fetch_object_definition(object, within(CALL))
        .await
        .expect("the definition")
        .expect("a definition");
    assert_eq!(found.database, None);
    assert_eq!(found.refusal, None, "{}", found.sql);
    found.sql
}

fn named<'a>(objects: &'a [ObjectInfo], name: &str) -> &'a ObjectInfo {
    objects
        .iter()
        .find(|object| object.name == name)
        .expect("the object listed")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn routines_sequences_and_triggers_are_listed_with_their_definitions() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &ROUTINES).await;

    let objects = listed(connection.as_ref()).await;
    let find = |name: &str| named(&objects, name);
    assert_eq!(find("add_tax").kind, ObjectKind::Function);
    assert_eq!(find("clear_audit").kind, ObjectKind::Procedure);
    assert_eq!(find("invoice_numbers").kind, ObjectKind::Sequence);
    assert_eq!(
        find("orders_total"),
        &ObjectInfo::trigger(Some("dbo".to_owned()), "orders_total", "orders")
    );
    assert!(
        objects
            .iter()
            .filter(|object| object.kind != ObjectKind::Trigger)
            .all(|object| object.parent_table.is_none())
    );
    for (name, body) in [
        ("add_tax", "@amount * 2"),
        ("clear_audit", "DELETE FROM dbo.audit"),
        ("orders_total", "total + 1000"),
        ("invoice_numbers", "START WITH 100 INCREMENT BY 5"),
    ] {
        let sql = definition(connection.as_ref(), find(name)).await;
        assert!(sql.contains(body), "{name}: {sql}");
    }
    let typed = definition(connection.as_ref(), find("typed")).await;
    assert!(
        typed.contains(" AS [dbo].[InvoiceId] "),
        "the alias type as declared: {typed}"
    );
    let sequence = definition(connection.as_ref(), find("invoice_numbers")).await;
    assert!(
        sequence.starts_with("CREATE SEQUENCE [dbo].[invoice_numbers] AS bigint")
            && sequence.contains(" CYCLE CACHE 20;"),
        "{sequence}"
    );
    let go_line = connection
        .fetch_object_definition(find("go_line"), within(CALL))
        .await
        .expect("the definition")
        .expect("a definition");
    assert_eq!(
        go_line.refusal,
        Some(EditorRefusal::SplitsApart),
        "the editor would run SELECT 2 on its own"
    );
    let hidden = connection.fetch_object_definition(find("hidden"), within(CALL)).await;
    assert!(
        matches!(
            hidden,
            Err(DriverError::Unsupported {
                feature: UnsupportedFeature::EncryptedDefinition
            })
        ),
        "{hidden:?}"
    );
    let table_object = ObjectInfo::new(Some("dbo".to_owned()), "orders", ObjectKind::Table);
    assert!(matches!(
        connection.fetch_object_definition(&table_object, within(CALL)).await,
        Err(DriverError::Unsupported { .. })
    ));
    connection.close().await.expect("a close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_module_written_without_its_schema_is_given_it_and_runs_again() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &ROUTINES).await;
    let objects = listed(connection.as_ref()).await;
    let trigger = named(&objects, "orders_total");

    let procedure = definition(connection.as_ref(), named(&objects, "clear_audit")).await;
    assert!(
        procedure.starts_with("CREATE PROCEDURE [dbo].clear_audit AS"),
        "a name written without its schema is given it: {procedure}"
    );
    setup(
        connection.as_ref(),
        &["ALTER PROCEDURE clear_audit AS DELETE FROM dbo.audit WHERE id > 0"],
    )
    .await;
    let altered = definition(connection.as_ref(), named(&objects, "clear_audit")).await;
    assert!(
        altered.contains("PROCEDURE [dbo].clear_audit AS DELETE FROM dbo.audit WHERE id > 0"),
        "the stored text after an ALTER is qualified too: {altered}"
    );
    let on_orders = definition(connection.as_ref(), trigger).await;
    assert!(
        on_orders.starts_with("CREATE TRIGGER [dbo].orders_total ON [dbo].orders AFTER INSERT"),
        "{on_orders}"
    );
    setup(connection.as_ref(), &["DROP TRIGGER dbo.orders_total"]).await;
    run_ok(session(connection.as_ref()).await.as_ref(), &on_orders).await;
    assert!(
        listed(connection.as_ref()).await.contains(trigger),
        "the text made the trigger again where it was"
    );

    let mut elsewhere = trigger.clone();
    elsewhere.parent_table = Some("audit".to_owned());
    let missing = connection
        .fetch_object_definition(&elsewhere, within(CALL))
        .await
        .expect("an answer");
    assert_eq!(missing, None, "a trigger on another table is not this trigger");
    connection.close().await.expect("a close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_module_made_under_other_set_options_does_not_open_in_the_editor() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let quoted = scalar(
        connection.as_ref(),
        "SELECT CAST(SESSIONPROPERTY('QUOTED_IDENTIFIER') AS int)",
    )
    .await;
    let other = if quoted == Value::Int(1) { "OFF" } else { "ON" };
    let editor = session(connection.as_ref()).await;

    run_ok(
        editor.as_ref(),
        &format!("SET QUOTED_IDENTIFIER {other}\nGO\nCREATE PROCEDURE dbo.made_elsewhere AS SELECT 1"),
    )
    .await;

    let procedure = ObjectInfo::new(Some("dbo".to_owned()), "made_elsewhere", ObjectKind::Procedure);
    let found = connection
        .fetch_object_definition(&procedure, within(CALL))
        .await
        .expect("the definition")
        .expect("a definition");
    assert_eq!(
        found.refusal,
        Some(EditorRefusal::OtherSettings),
        "made with QUOTED_IDENTIFIER {other}"
    );
    connection.close().await.expect("a close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn index_statements_recreate_their_indexes() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE dbo.ledger (id int NOT NULL CONSTRAINT ledger_pk PRIMARY KEY NONCLUSTERED, \
             code nvarchar(20) NOT NULL CONSTRAINT ledger_code UNIQUE, [a&b] int, amount int, note nvarchar(50))",
            "CREATE CLUSTERED INDEX ledger_amount ON dbo.ledger (amount DESC)",
            "CREATE NONCLUSTERED INDEX ledger_open ON dbo.ledger (code, id DESC) INCLUDE ([a&b], note) \
             WHERE amount > 0",
            "CREATE UNIQUE INDEX ledger_note ON dbo.ledger (note) WITH (FILLFACTOR = 80, IGNORE_DUP_KEY = ON, \
             ALLOW_PAGE_LOCKS = OFF, DATA_COMPRESSION = PAGE)",
            "CREATE INDEX ledger_idle ON dbo.ledger ([a&b])",
            "ALTER INDEX ledger_idle ON dbo.ledger DISABLE",
            "CREATE PARTITION FUNCTION ledger_pf (int) AS RANGE LEFT FOR VALUES (10, 20)",
            "CREATE PARTITION SCHEME ledger_ps AS PARTITION ledger_pf ALL TO ([PRIMARY])",
            "CREATE TABLE dbo.parted (k int NOT NULL, v int)",
            "CREATE CLUSTERED INDEX parted_k ON dbo.parted (k) ON ledger_ps (k)",
            "CREATE INDEX parted_v ON dbo.parted (v) WITH (DATA_COMPRESSION = PAGE ON PARTITIONS (1))",
        ],
    )
    .await;

    let read = |name: &'static str| {
        let connection = connection.as_ref();
        async move {
            connection
                .fetch_table_definition(&dbo(name), within(CALL))
                .await
                .expect("the table")
                .indexes
        }
    };
    let ledger = read("ledger").await;
    let statement = |indexes: &[tablepro_core::IndexInfo], name: &str| {
        indexes
            .iter()
            .find(|index| index.name == name)
            .and_then(|index| index.definition.clone())
    };
    assert_eq!(statement(&ledger, "ledger_pk"), None);
    assert_eq!(statement(&ledger, "ledger_code"), None);
    assert_eq!(
        statement(&ledger, "ledger_open").as_deref(),
        Some(
            "CREATE NONCLUSTERED INDEX [ledger_open] ON [dbo].[ledger] ([code], [id] DESC) \
             INCLUDE ([a&b], [note]) WHERE ([amount]>(0)) ON [PRIMARY]"
        )
    );
    let parted = read("parted").await;
    assert_eq!(
        statement(&parted, "parted_k").as_deref(),
        Some("CREATE CLUSTERED INDEX [parted_k] ON [dbo].[parted] ([k]) ON [ledger_ps]([k])")
    );

    for (table, indexes) in [("ledger", &ledger), ("parted", &parted)] {
        for index in indexes.iter().filter(|index| index.definition.is_some()) {
            let statement = index.definition.clone().unwrap_or_default();
            let drop = format!("DROP INDEX [{}] ON dbo.{table}", index.name);
            setup(connection.as_ref(), &[drop.as_str(), statement.as_str()]).await;
            let remade = read(table).await;
            assert_eq!(
                remade.iter().find(|remade| remade.name == index.name),
                Some(index),
                "{statement}"
            );
        }
    }

    let definition = connection
        .fetch_table_definition(&dbo("ledger"), within(CALL))
        .await
        .expect("the table");
    let dialect = connection.dialect();
    let script = dialect
        .ddl()
        .expect("SQL Server plans DDL")
        .create_table_script(&definition)
        .expect("the script");
    let mut statements = vec!["DROP TABLE dbo.ledger"];
    statements.extend(script.sql());
    setup(connection.as_ref(), &statements).await;
    let remade = read("ledger").await;
    for index in definition.indexes.iter().filter(|index| index.definition.is_some()) {
        assert_eq!(
            remade.iter().find(|remade| remade.name == index.name),
            Some(index),
            "{script:?}"
        );
    }
    connection.close().await.expect("a close");
}

async fn dial_partly(fixture: &MssqlFixture) -> Arc<dyn Connection> {
    let liveness = test_liveness();
    dial(options_over(
        direct(fixture.host(), fixture.port(), &liveness),
        Credentials::Password {
            username: "partly".to_owned(),
            password: SecretString::from("Partly-Pass-2026!".to_owned()),
        },
        require(),
        WorkspaceSettings::workspace(false),
        liveness,
    ))
    .await
    .expect("the other login's connection")
}

/// A new row leaves such a column to the server.
async fn a_hidden_default_is_known_to_be_there(partly: &dyn Connection) {
    for (table, default) in [("stated", ColumnDefault::Unseen), ("bound", ColumnDefault::None)] {
        let table = TableRef::new(Some("other".to_owned()), table);
        let columns = partly.fetch_columns(&table, within(CALL)).await.expect("the columns");
        assert_eq!(columns[1].default, default, "{table:?}");
    }
}

async fn dumped_by(partly: &dyn Connection) -> DumpCatalog {
    partly
        .read_dump_catalog(&DumpScope::Schema("other".to_owned()), within(CALL))
        .await
        .expect("the dump's catalogue")
}

fn left_out(dumped: DumpCatalog) -> Vec<(DumpObjectKind, DumpSkipReason, String)> {
    use DumpSkipReason::{DefaultNotCarried, FormulaNotCarried, NotReadable};
    let unread = dumped
        .skipped
        .into_iter()
        .filter(|skip| matches!(skip.reason, NotReadable | DefaultNotCarried | FormulaNotCarried));
    unread.map(|skip| (skip.kind, skip.reason, skip.name)).collect()
}

async fn dump_names_what_it_leaves_out(partly: &dyn Connection) {
    let dumped = dumped_by(partly).await;
    let computed = dumped.tables.iter().find(|table| table.table.name == "computed");
    assert_eq!(
        computed.expect("the table").plain_columns,
        ["twice"],
        "its values are kept"
    );
    let create = dumped.objects.iter().find(|object| object.name == "computed");
    let create = &create.expect("the table's object").statements[0].sql;
    assert!(
        create.starts_with("-- This login may not read the formula of column twice"),
        "{create}"
    );
    let (keys, rest): (Vec<_>, Vec<_>) = left_out(dumped)
        .into_iter()
        .partition(|(kind, ..)| *kind == DumpObjectKind::ForeignKey);
    assert_eq!(keys.len(), 1);
    assert_eq!(
        rest,
        [
            (
                DumpObjectKind::Table,
                DumpSkipReason::FormulaNotCarried,
                "computed.twice".to_owned()
            ),
            (DumpObjectKind::Index, DumpSkipReason::NotReadable, "few".to_owned()),
            (
                DumpObjectKind::Table,
                DumpSkipReason::DefaultNotCarried,
                "stated.state".to_owned()
            ),
        ]
    );
}

/// Whether or not the login may read `sys.sql_expression_dependencies`.
async fn a_bound_function_waits_for_its_table(login: &dyn Connection, may_read: i64) {
    let right =
        "SELECT CAST(ISNULL(HAS_PERMS_BY_NAME(N'sys.sql_expression_dependencies', 'OBJECT', 'SELECT'), 0) AS int)";
    assert_eq!(scalar(login, right).await, Value::Int(may_read));
    let dumped = dumped_by(login).await;
    for (function, section) in [("counted", DumpSection::Programs), ("plain", DumpSection::BeforeData)] {
        let object = dumped.objects.iter().find(|object| object.name == function);
        assert_eq!(
            object.expect("the function").section,
            section,
            "{function}, right {may_read}"
        );
    }
}

async fn make_partly(connection: &dyn Connection) {
    setup(
        connection,
        &[
            "CREATE TABLE dbo.seen (id int, state int)",
            "CREATE TABLE dbo.hidden (id int)",
            "CREATE TABLE dbo.narrow (id int, secret int)",
            "CREATE SCHEMA other",
            "CREATE TABLE other.stated (id int, state int DEFAULT 1)",
            "CREATE TABLE other.computed (id int, twice AS id * 2)",
            "CREATE TABLE other.filtered (id int, INDEX few (id) WHERE id > 0)",
            "CREATE TABLE dbo.parents (id int PRIMARY KEY)",
            "CREATE TABLE other.pointing (id int REFERENCES dbo.parents (id))",
            "CREATE TABLE other.bound (id int, state int)",
            "CREATE DEFAULT other.one AS 1",
            "CREATE FUNCTION other.counted () RETURNS int WITH SCHEMABINDING \
             AS BEGIN RETURN (SELECT COUNT(*) FROM other.stated); END",
            "CREATE FUNCTION other.plain (@n int) RETURNS int WITH SCHEMABINDING AS BEGIN RETURN @n + 1; END",
            "EXEC sp_bindefault N'other.one', N'other.bound.state'",
        ],
    )
    .await;
    let admin = session(connection).await;
    for sql in [
        "CREATE LOGIN partly WITH PASSWORD = N'Partly-Pass-2026!', CHECK_POLICY = OFF",
        "CREATE USER partly FOR LOGIN partly",
        "GRANT SELECT ON dbo.seen TO partly",
        "GRANT SELECT (id) ON dbo.narrow TO partly",
        "DENY SELECT (id) ON dbo.seen TO partly",
        "GRANT SELECT ON SCHEMA::other TO partly",
    ] {
        run_ok(admin.as_ref(), sql).await;
    }
}

/// A compare drops no table on the word of a login that misses some.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_that_misses_tables_says_so() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    make_partly(connection.as_ref()).await;
    let admin = session(connection.as_ref()).await;
    let partly = dial_partly(&fixture).await;
    let scope = ObjectScope::DefaultSchema;
    let tables = async || {
        let listed = partly.list_objects(&scope, within(CALL)).await.expect("the objects");
        let names: Vec<String> = listed.into_iter().map(|object| object.name).collect();
        names
    };
    let complete = async |connection: &dyn Connection| {
        connection
            .lists_every_table(&scope, within(CALL))
            .await
            .expect("an answer")
    };

    assert!(complete(connection.as_ref()).await);
    assert_eq!(tables().await, ["narrow", "seen"]);
    assert!(!complete(partly.as_ref()).await);
    let unseen = async |schema: &str, table: &str| {
        let table = TableRef::new(Some(schema.to_owned()), table);
        let definition = partly.fetch_table_definition(&table, within(CALL)).await;
        definition.expect("the definition").unseen
    };
    assert_eq!(unseen("dbo", "seen").await, []);
    let sees_both_columns = async |name: &str| {
        let table = TableRef::new(Some("dbo".to_owned()), name);
        let columns = partly.fetch_columns(&table, within(CALL)).await;
        columns.expect("the columns").len() == 2
    };
    for table in ["narrow", "seen"] {
        assert!(sees_both_columns(table).await, "{table}");
    }
    assert_eq!(
        unseen("other", "stated").await,
        [UnseenPart::ColumnDefault("state".to_owned())]
    );
    assert_eq!(
        unseen("other", "computed").await,
        [UnseenPart::ComputedColumn("twice".to_owned())]
    );
    assert_eq!(
        unseen("other", "filtered").await,
        [UnseenPart::IndexFilter("few".to_owned())]
    );
    assert!(matches!(
        unseen("other", "pointing").await[..],
        [UnseenPart::ForeignKey(_)]
    ));
    dump_names_what_it_leaves_out(partly.as_ref()).await;
    a_hidden_default_is_known_to_be_there(partly.as_ref()).await;

    run_ok(admin.as_ref(), "GRANT VIEW DEFINITION TO partly").await;
    for table in ["stated", "computed", "filtered", "pointing", "bound"] {
        assert_eq!(unseen("other", table).await, [], "{table}");
    }
    assert_eq!(left_out(dumped_by(partly.as_ref()).await), []);
    for (login, may_read) in [(connection.as_ref(), 1), (partly.as_ref(), 0)] {
        a_bound_function_waits_for_its_table(login, may_read).await;
    }
    for sql in [
        "DENY SELECT (secret) ON dbo.narrow TO partly",
        "DENY SELECT, ALTER ON dbo.seen TO partly",
    ] {
        run_ok(admin.as_ref(), sql).await;
    }
    for table in ["narrow", "seen"] {
        assert!(sees_both_columns(table).await, "{table}");
    }
    assert_eq!(tables().await.len(), 4);
    assert!(complete(partly.as_ref()).await);

    for table in ["hidden", "parents"] {
        run_ok(
            admin.as_ref(),
            &format!("DENY VIEW DEFINITION ON dbo.{table} TO partly"),
        )
        .await;
    }
    assert!(matches!(
        unseen("other", "pointing").await[..],
        [UnseenPart::ForeignKey(_)]
    ));
    assert_eq!(tables().await, ["narrow", "seen"]);
    assert!(!complete(partly.as_ref()).await);
}

/// `db_datareader` shows every table without showing what is in them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_that_reads_every_table_misses_none() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE dbo.seen (id int, state int DEFAULT 1)",
            "CREATE TABLE dbo.secrets (id int)",
        ],
    )
    .await;
    let admin = session(connection.as_ref()).await;
    for sql in [
        "CREATE LOGIN partly WITH PASSWORD = N'Partly-Pass-2026!', CHECK_POLICY = OFF",
        "CREATE USER partly FOR LOGIN partly",
        "ALTER ROLE db_datareader ADD MEMBER partly",
    ] {
        run_ok(admin.as_ref(), sql).await;
    }
    let partly = dial_partly(&fixture).await;
    let answer = async || {
        let listed = partly.list_objects(&ObjectScope::DefaultSchema, within(CALL)).await;
        let complete = partly
            .lists_every_table(&ObjectScope::DefaultSchema, within(CALL))
            .await;
        (listed.expect("the objects").len(), complete.expect("an answer"))
    };

    assert_eq!(answer().await, (2, true));
    let seen = TableRef::new(Some("dbo".to_owned()), "seen");
    let definition = partly.fetch_table_definition(&seen, within(CALL)).await;
    assert_eq!(
        definition.expect("the definition").unseen,
        [UnseenPart::ColumnDefault("state".to_owned())]
    );

    run_ok(admin.as_ref(), "DENY SELECT ON dbo.secrets TO partly").await;
    assert_eq!(answer().await, (1, false));

    run_ok(admin.as_ref(), "REVOKE SELECT ON dbo.secrets TO partly").await;
    assert_eq!(answer().await, (2, true));
    run_ok(admin.as_ref(), "DENY SELECT ON dbo.secrets TO public").await;
    assert_eq!(answer().await, (1, false));
}
