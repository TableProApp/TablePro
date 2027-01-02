use std::sync::Arc;
use std::time::Duration;

use tablepro_core::column::ColumnDefault;
use tablepro_core::ddl::{ColumnAttributes, ColumnDefinition, UnseenPart};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{ObjectInfo, ObjectKind};
use tablepro_core::schema_diff::{SyncAction, SyncRefusal, TableDiffStatus, UnreadableSide};
use tablepro_core::{
    ColumnInfo, LivenessPolicy, LossPhase, SafeModeLevel, ServerCode, ServerDiagnostics, ServerInfo, TimeoutPhase,
    UnsupportedFeature, WorkspaceSettings,
};
use tablepro_driver_postgres::PgDialect;
use tablepro_test_support::{CallCounters, ConnectionScript, FakeConnection, FakeReply};

use super::*;
use crate::SessionDeps;
use crate::fakes::{FakeConnector, FakeCredentialSource};
use crate::operation::DefaultDeadlines;
use crate::test_support::paused_tasks;

fn postgres_dialect() -> PgDialect {
    PgDialect::new(&ServerInfo::new("PostgreSQL", "17.0", 17, 0, 0))
}

fn table(schema: &str, name: &str, columns: &[&str]) -> TableDefinition {
    let integer = postgres_dialect().parse_type("integer").unwrap();
    TableDefinition {
        table: TableRef::new(Some(schema.to_owned()), name),
        columns: columns
            .iter()
            .map(|column| {
                ColumnDefinition::new(
                    ColumnInfo {
                        name: (*column).to_owned(),
                        column_type: integer.clone(),
                        nullable: true,
                        primary_key: false,
                        is_auto_increment: false,
                        is_generated: false,
                        partition_scoped: false,
                        default: ColumnDefault::None,
                        comment: None,
                    },
                    ColumnAttributes::default(),
                )
            })
            .collect(),
        primary_key: None,
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        inbound_foreign_keys: Vec::new(),
        source: None,
        options: None,
        partitioning: None,
        unseen: Vec::new(),
    }
}

fn server(product: &str) -> ConnectionScript {
    ConnectionScript {
        dialect: Arc::new(postgres_dialect()),
        server_info: ServerInfo::new(product, "17.0", 17, 0, 0),
        ..ConnectionScript::default()
    }
}

fn listing(schema: &str, names: &[&str]) -> ConnectionScript {
    let mut script = server("PostgreSQL");
    let objects = names
        .iter()
        .map(|name| ObjectInfo::new(Some(schema.to_owned()), *name, ObjectKind::Table))
        .collect();
    script.list_objects.always(FakeReply::ok(objects));
    script
}

fn holding(schema: &str, tables: &[(&str, &[&str])]) -> ConnectionScript {
    let names: Vec<&str> = tables.iter().map(|(name, _)| *name).collect();
    let mut script = listing(schema, &names);
    for (name, columns) in tables {
        script
            .fetch_table_definition
            .when_sql_contains(*name, FakeReply::ok(table(schema, name, columns)));
    }
    script
}

fn start(script: ConnectionScript) -> (Arc<Session>, Arc<FakeConnection>) {
    let mut request = FakeConnector::request().unwrap();
    if script.read_only {
        request.workspace_settings = WorkspaceSettings::workspace(true);
        request.safe_mode = SafeModeLevel::ReadOnly;
    }
    let (pending, connection) = FakeConnector::pending_session(request, script);
    let session = Session::start(
        pending,
        SessionDeps {
            connector: Arc::new(FakeConnector::new([])),
            credentials: Arc::new(FakeCredentialSource::new()),
            deadlines: Arc::new(DefaultDeadlines::new(LivenessPolicy::DESKTOP)),
            tasks: paused_tasks(),
            prompter: None,
        },
    );
    (session, connection)
}

fn definition_reads(connection: &FakeConnection) -> usize {
    CallCounters::get(&connection.counters().fetch_table_definition)
}

async fn load(session: &Session) -> Result<LoadedSchema, OperationError> {
    load_schema(session, Some("sales"), &CancellationToken::new()).await
}

async fn compare(source: &Session, target: &Session) -> Result<SchemaComparison, SchemaDiffError> {
    compare_schemas(
        source,
        target,
        Some("staging"),
        Some("live"),
        &SchemaDiffOptions::default(),
        &CancellationToken::new(),
    )
    .await
}

fn names(loaded: &LoadedSchema) -> (Vec<&str>, Vec<&str>) {
    (
        loaded.tables.iter().map(|table| table.table.name.as_str()).collect(),
        loaded.unreadable.iter().map(|table| table.name.as_str()).collect(),
    )
}

fn statuses(compared: &SchemaComparison) -> Vec<(&str, TableDiffStatus)> {
    let tables = compared.diff.tables.iter();
    tables
        .map(|table| (table.table().unwrap().name.as_str(), table.status))
        .collect()
}

fn reported(sqlstate: &str) -> DriverError {
    DriverError::reported(ServerDiagnostics::new(
        Some(ServerCode::SqlState(sqlstate.to_owned())),
        "refused",
    ))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_tables_are_read_and_they_come_back_in_name_order() {
    let mut script = holding("sales", &[("orders", &["id"]), ("customers", &["id"])]);
    let object = |name, kind| ObjectInfo::new(Some("sales".to_owned()), name, kind);
    script.list_objects.always(FakeReply::ok(vec![
        object("orders", ObjectKind::Table),
        object("order_totals", ObjectKind::View),
        object("order_ids", ObjectKind::Sequence),
        object("customers", ObjectKind::PartitionedTable),
    ]));
    let (session, connection) = start(script);

    let loaded = load(&session).await.unwrap();

    assert_eq!(loaded.schema.as_deref(), Some("sales"));
    assert_eq!(names(&loaded), (vec!["customers", "orders"], vec![]));
    assert_eq!(definition_reads(&connection), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_table_that_cannot_be_read_does_not_hide_the_others() {
    let mut script = listing("sales", &["denied", "dropped", "odd", "readable"]);
    let undecodable = DriverError::Decode {
        column: "pg_attribute".to_owned(),
        detail: "unknown type".to_owned(),
    };
    script
        .fetch_table_definition
        .when_sql_contains("denied", FakeReply::err(reported("42501")))
        .when_sql_contains("dropped", FakeReply::err(reported("42P01")))
        .when_sql_contains("odd", FakeReply::err(undecodable))
        .when_sql_contains("readable", FakeReply::ok(table("sales", "readable", &["id"])));
    let (session, _) = start(script);

    let loaded = load(&session).await.unwrap();

    assert_eq!(names(&loaded), (vec!["readable"], vec!["denied", "dropped", "odd"]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_error_that_is_not_about_one_table_ends_the_load() {
    let errors = [
        DriverError::Unsupported {
            feature: UnsupportedFeature::Tables,
        },
        DriverError::ConnectionLost {
            during: LossPhase::Statement,
        },
        DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: true,
        },
        reported("57014"),
        reported("08006"),
    ];
    for error in errors {
        let mut script = listing("sales", &["orders"]);
        script.fetch_table_definition.always(FakeReply::err(error.clone()));
        let (session, _) = start(script);

        assert_eq!(load(&session).await, Err(OperationError::Driver(error)));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_the_server_refuses_ends_the_load() {
    let mut script = server("PostgreSQL");
    script.list_objects.always(FakeReply::err(reported("42501")));
    let (session, _) = start(script);

    assert_eq!(load(&session).await, Err(OperationError::Driver(reported("42501"))));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_stops_the_reads_under_way() {
    let mut script = listing("sales", &["a", "b", "c", "d"]);
    script.fetch_table_definition.always(FakeReply::UntilStopped);
    let (session, connection) = start(script);
    let cancel = CancellationToken::new();
    let running = paused_tasks().spawn_task({
        let (session, cancel) = (session.clone(), cancel.clone());
        async move { load_schema(&session, Some("sales"), &cancel).await }
    });
    tokio::time::timeout(Duration::from_secs(10), async {
        while definition_reads(&connection) < READS_AT_ONCE {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the reads start");

    cancel.cancel();

    let ended = tokio::time::timeout(Duration::from_secs(10), running).await;
    assert_eq!(ended.expect("the load ends").unwrap(), Err(OperationError::Cancelled));
    assert_eq!(definition_reads(&connection), READS_AT_ONCE);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_only_target_gets_a_plan() {
    let (source, _) = start(holding(
        "staging",
        &[("both", &["id", "email"]), ("new", &["id"]), ("same", &["id"])],
    ));
    let mut target = holding("live", &[("both", &["id"]), ("old", &["id"]), ("same", &["id"])]);
    target.read_only = true;
    let (target, _) = start(target);

    let compared = compare(&source, &target).await.unwrap();

    assert_eq!(
        statuses(&compared),
        [
            ("both", TableDiffStatus::Differs),
            ("new", TableDiffStatus::OnlyInSource),
            ("old", TableDiffStatus::OnlyInTarget),
            ("same", TableDiffStatus::Identical),
        ]
    );
    let actions: Vec<SyncAction> = compared.plan.steps.iter().map(|step| step.action).collect();
    assert_eq!(actions, [SyncAction::Drop, SyncAction::Alter, SyncAction::Create]);
    assert_eq!(compared.step_scripts.join("\n\n"), compared.script);
    assert!(!compared.script.contains("staging"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_table_the_source_could_not_read_is_not_dropped_from_the_target() {
    let mut source = listing("staging", &["secret"]);
    source.fetch_table_definition.always(FakeReply::err(reported("42501")));
    let (source, _) = start(source);
    let (target, _) = start(holding("live", &[("secret", &["id"])]));

    let compared = compare(&source, &target).await.unwrap();

    assert_eq!(
        statuses(&compared),
        [("secret", TableDiffStatus::Unreadable(UnreadableSide::Source))]
    );
    assert!(compared.plan.steps.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_table_a_login_sees_in_part_is_left_as_it_is_on_either_side() {
    for (complete, hides) in [
        (Ok(false), Ok(true)),
        (Ok(false), Err(reported("42501"))),
        (Err(reported("42501")), Ok(true)),
    ] {
        for side in [UnreadableSide::Source, UnreadableSide::Target] {
            let (mut source, mut target) = (
                holding("staging", &[("orders", &["id"])]),
                holding("live", &[("orders", &["id", "total"])]),
            );
            let partly = match side {
                UnreadableSide::Source => &mut source,
                _ => &mut target,
            };
            partly.lists_every_table = complete.clone();
            partly.hides_parts = hides.clone();
            let ((source, _), (target, _)) = (start(source), start(target));

            let compared = compare(&source, &target).await.unwrap();

            assert_eq!(statuses(&compared), [("orders", TableDiffStatus::Unreadable(side))]);
            assert!(compared.plan.steps.is_empty());
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_table_that_names_a_hidden_part_is_left_as_it_is() {
    let mut partly = listing("staging", &["orders"]);
    let mut orders = table("staging", "orders", &["id"]);
    orders.unseen = vec![UnseenPart::ColumnDefault("id".to_owned())];
    partly
        .fetch_table_definition
        .when_sql_contains("orders", FakeReply::ok(orders));
    let (source, _) = start(partly);
    let (target, _) = start(holding("live", &[("orders", &["id", "total"])]));

    let compared = compare(&source, &target).await.unwrap();

    assert_eq!(
        statuses(&compared),
        [("orders", TableDiffStatus::Unreadable(UnreadableSide::Source))]
    );
    assert!(compared.plan.steps.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_table_the_target_may_hide_is_not_created() {
    let (source, _) = start(holding("staging", &[("orders", &["id"])]));
    for answer in [Ok(false), Err(reported("42501"))] {
        let mut target = listing("live", &[]);
        target.lists_every_table = answer;
        let (target, _) = start(target);

        let compared = compare(&source, &target).await.unwrap();

        assert!(compared.plan.steps.is_empty());
        assert_eq!(compared.plan.refused[0].refusal, SyncRefusal::MayExist);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_table_the_source_may_hide_or_holds_as_a_view_is_not_dropped_from_the_target() {
    let mut hiding = listing("staging", &[]);
    hiding.lists_every_table = Ok(false);
    let mut with_view = server("PostgreSQL");
    let view = ObjectInfo::new(Some("staging".to_owned()), "orders", ObjectKind::View);
    with_view.list_objects.always(FakeReply::ok(vec![view]));
    let (target, _) = start(holding("live", &[("orders", &["id"])]));

    for (source, status, refused) in [
        (hiding, TableDiffStatus::OnlyInTarget, vec![SyncRefusal::MayBeHidden]),
        (with_view, TableDiffStatus::OtherKind { in_source: true }, vec![]),
    ] {
        let (source, _) = start(source);

        let compared = compare(&source, &target).await.unwrap();

        assert_eq!(statuses(&compared), [("orders", status)]);
        assert!(compared.plan.steps.is_empty());
        let reasons: Vec<SyncRefusal> = compared.plan.refused.into_iter().map(|table| table.refusal).collect();
        assert_eq!(reasons, refused);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn servers_that_cannot_be_compared_are_refused_before_any_read() {
    let (postgres, postgres_connection) = start(server("PostgreSQL"));
    let (cockroach, _) = start(server("CockroachDB"));
    let (without_ddl, _) = start(ConnectionScript::default());
    let (closed, _) = start(server("PostgreSQL"));
    closed.begin_shutdown().await.expect("the close task");

    assert_eq!(
        compare(&postgres, &cockroach).await,
        Err(SchemaDiffError::EngineMismatch {
            source_engine: "PostgreSQL".to_owned(),
            target_engine: "CockroachDB".to_owned(),
        })
    );
    assert_eq!(
        compare(&without_ddl, &without_ddl).await,
        Err(SchemaDiffError::UnsupportedEngine("Fake".to_owned()))
    );
    assert_eq!(
        compare(&postgres, &closed).await,
        Err(SchemaDiffError::Operation(OperationError::Closed))
    );
    assert_eq!(CallCounters::get(&postgres_connection.counters().list_objects), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_read_says_which_side_it_was() {
    let refusing = || {
        let mut script = server("PostgreSQL");
        script.list_objects.always(FakeReply::err(reported("42501")));
        start(script).0
    };
    let fine = || start(listing("sales", &[])).0;
    let refused = || OperationError::Driver(reported("42501"));

    assert_eq!(
        compare(&refusing(), &fine()).await.unwrap_err(),
        SchemaDiffError::Source(refused())
    );
    assert_eq!(
        compare(&fine(), &refusing()).await.unwrap_err(),
        SchemaDiffError::Target(refused())
    );
}
