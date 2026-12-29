use std::sync::Arc;
use std::time::Duration;

use tablepro_core::column::{ColumnDefault, ColumnInfo, ColumnType, SqlExpression};
use tablepro_core::ddl::{
    BuildDdlError, ColumnAttributes, ColumnDefinition, DdlCapabilities, DdlDialect, DdlPlan, TableChanges,
    TableDefinition, TableDraft,
};
use tablepro_core::dialect::{
    BindError, BindTarget, DialectCapabilities, KeysetDirection, LiteralError, Placeholder, SqlDialect,
};
use tablepro_core::meta::{EngineRowId, EngineRowIdPart, ObjectInfo, ObjectKind, TableRef};
use tablepro_core::schema_diff::{SchemaDiffOptions, SyncAction, TableDiffStatus, UnreadableSide};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError};
use tablepro_core::value::Value;
use tablepro_core::{
    DriverError, LivenessPolicy, LossPhase, SafeModeLevel, ServerCode, ServerDiagnostics, ServerInfo, TimeoutPhase,
    UnsupportedFeature, WorkspaceSettings,
};
use tablepro_test_support::{CallCounters, ConnectionScript, FakeConnection, FakeDialect, FakeDriver, FakeReply};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::SessionDeps;
use crate::fakes::{FakeConnector, FakeCredentialSource};
use crate::operation::DefaultDeadlines;
use crate::test_support::paused_tasks;

#[derive(Debug, Clone, Copy)]
struct BaseSqlDialect(SqlGrammar);

impl SqlDialect for BaseSqlDialect {
    fn capabilities(&self) -> DialectCapabilities {
        FakeDialect.capabilities()
    }

    fn grammar(&self) -> SqlGrammar {
        self.0
    }

    fn quote_identifier(&self, name: &str) -> String {
        FakeDialect.quote_identifier(name)
    }

    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        FakeDialect.placeholder(ordinal, value, target)
    }

    fn literal(&self, value: &Value, column: &ColumnType) -> Result<String, LiteralError> {
        FakeDialect.literal(value, column)
    }

    fn escape_like_text(&self, text: &str) -> String {
        FakeDialect.escape_like_text(text)
    }

    fn row_window(&self, order_by: Option<&str>, limit: u64, offset: u64) -> String {
        FakeDialect.row_window(order_by, limit, offset)
    }

    fn row_value_after(&self, key_sql: &[String], markers: &[String], direction: KeysetDirection) -> String {
        FakeDialect.row_value_after(key_sql, markers, direction)
    }

    fn engine_row_id(&self, id: EngineRowId) -> Option<String> {
        FakeDialect.engine_row_id(id)
    }

    fn engine_row_id_column(&self, part: EngineRowIdPart) -> Option<String> {
        FakeDialect.engine_row_id_column(part)
    }

    fn parse_type(&self, text: &str) -> Result<ColumnType, TypeSyntaxError> {
        FakeDialect.parse_type(text)
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        FakeDialect.parse_expression(text)
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        FakeDialect.history_recording(sql)
    }
}

#[derive(Debug)]
struct TestDdlDialect {
    capabilities: DdlCapabilities,
    sql: BaseSqlDialect,
}

impl TestDdlDialect {
    fn new(grammar: SqlGrammar) -> Self {
        Self {
            capabilities: DdlCapabilities {
                create_table: true,
                add_column: true,
                drop_column: true,
                alter_column_type: true,
                alter_column_nullability: true,
                alter_column_default: true,
                alter_primary_key: true,
                create_index: true,
                drop_index: true,
                add_foreign_key: true,
                drop_foreign_key: true,
                ..DdlCapabilities::default()
            },
            sql: BaseSqlDialect(grammar),
        }
    }
}

impl DdlDialect for TestDdlDialect {
    fn capabilities(&self) -> &DdlCapabilities {
        &self.capabilities
    }

    fn sql_dialect(&self) -> &dyn SqlDialect {
        &self.sql
    }

    fn type_suggestions(&self) -> &'static [&'static str] {
        &["integer", "text"]
    }

    fn default_column_type(&self) -> &'static str {
        "text"
    }

    fn plan_create_table(&self, draft: &TableDraft) -> Result<DdlPlan, BuildDdlError> {
        let cols: Vec<String> = draft
            .columns
            .iter()
            .map(|col| format!("{} {}", self.sql.quote_identifier(&col.name), col.column_type.text()))
            .collect();
        Ok(DdlPlan::from_sql([format!(
            "CREATE TABLE {} ({})",
            self.sql.qualify(&draft.table),
            cols.join(", ")
        )]))
    }

    fn plan_alter_table(&self, original: &TableDefinition, changes: &TableChanges) -> Result<DdlPlan, BuildDdlError> {
        let table = self.sql.qualify(&original.table);
        let mut stmts = Vec::new();
        for column in &changes.dropped_columns {
            stmts.push(format!(
                "ALTER TABLE {table} DROP COLUMN {}",
                self.sql.quote_identifier(column.name())
            ));
        }
        for column in &changes.added_columns {
            stmts.push(format!(
                "ALTER TABLE {table} ADD COLUMN {} {}",
                self.sql.quote_identifier(&column.name),
                column.column_type.text()
            ));
        }
        Ok(DdlPlan::from_sql(stmts))
    }
}

#[derive(Debug)]
struct TestSqlDialect {
    sql: BaseSqlDialect,
    ddl: Option<TestDdlDialect>,
}

impl TestSqlDialect {
    fn with_ddl(grammar: SqlGrammar) -> Arc<Self> {
        Arc::new(Self {
            sql: BaseSqlDialect(grammar),
            ddl: Some(TestDdlDialect::new(grammar)),
        })
    }

    fn without_ddl(grammar: SqlGrammar) -> Arc<Self> {
        Arc::new(Self {
            sql: BaseSqlDialect(grammar),
            ddl: None,
        })
    }
}

impl SqlDialect for TestSqlDialect {
    fn capabilities(&self) -> DialectCapabilities {
        self.sql.capabilities()
    }

    fn grammar(&self) -> SqlGrammar {
        self.sql.grammar()
    }

    fn quote_identifier(&self, name: &str) -> String {
        self.sql.quote_identifier(name)
    }

    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        self.sql.placeholder(ordinal, value, target)
    }

    fn literal(&self, value: &Value, column: &ColumnType) -> Result<String, LiteralError> {
        self.sql.literal(value, column)
    }

    fn escape_like_text(&self, text: &str) -> String {
        self.sql.escape_like_text(text)
    }

    fn row_window(&self, order_by: Option<&str>, limit: u64, offset: u64) -> String {
        self.sql.row_window(order_by, limit, offset)
    }

    fn row_value_after(&self, key_sql: &[String], markers: &[String], direction: KeysetDirection) -> String {
        self.sql.row_value_after(key_sql, markers, direction)
    }

    fn engine_row_id(&self, id: EngineRowId) -> Option<String> {
        self.sql.engine_row_id(id)
    }

    fn engine_row_id_column(&self, part: EngineRowIdPart) -> Option<String> {
        self.sql.engine_row_id_column(part)
    }

    fn parse_type(&self, text: &str) -> Result<ColumnType, TypeSyntaxError> {
        self.sql.parse_type(text)
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        self.sql.parse_expression(text)
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        self.sql.history_recording(sql)
    }

    fn ddl(&self) -> Option<&dyn DdlDialect> {
        self.ddl.as_ref().map(|ddl| ddl as &dyn DdlDialect)
    }
}

fn object(schema: Option<&str>, name: &str, kind: ObjectKind) -> ObjectInfo {
    ObjectInfo::new(schema.map(str::to_owned), name, kind)
}

fn column(name: &str, data_type: &str, primary_key: bool) -> ColumnDefinition {
    ColumnDefinition::new(
        ColumnInfo {
            name: name.to_owned(),
            column_type: ColumnType::untyped_text(data_type),
            nullable: !primary_key,
            primary_key,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        },
        ColumnAttributes::default(),
    )
}

fn table_def(schema: Option<&str>, name: &str, columns: Vec<ColumnDefinition>) -> TableDefinition {
    TableDefinition {
        table: TableRef::new(schema.map(str::to_owned), name),
        columns,
        primary_key: None,
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        inbound_foreign_keys: Vec::new(),
        source: None,
        options: None,
        partitioning: None,
    }
}

fn start(script: ConnectionScript) -> (Arc<Session>, Arc<FakeConnection>) {
    start_with_driver(script, "fake", false)
}

fn start_with_driver(
    mut script: ConnectionScript,
    driver_id: &'static str,
    read_only: bool,
) -> (Arc<Session>, Arc<FakeConnection>) {
    script.read_only = read_only;
    let mut request = FakeConnector::request().unwrap();
    request.metadata.driver_id = driver_id.to_owned();
    let driver = FakeDriver::connecting(&FakeDriver::FILE_CAPABILITIES, ConnectionScript::default()).with_id(driver_id);
    request.driver = Arc::new(driver);
    request.workspace_settings = WorkspaceSettings::workspace(read_only);
    if read_only {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn load_filters_to_tables_sorts_and_deduplicates() {
    let mut script = ConnectionScript::default();
    script.list_objects.always(FakeReply::ok(vec![
        object(Some("sales"), "orders", ObjectKind::Table),
        object(Some("sales"), "order_totals", ObjectKind::View),
        object(Some("sales"), "audit", ObjectKind::PartitionedTable),
        object(Some("sales"), "orders", ObjectKind::Table),
        object(Some("sales"), "customers", ObjectKind::Table),
        object(Some("sales"), "seq_id", ObjectKind::Sequence),
        object(Some("sales"), "recalc", ObjectKind::Function),
    ]));
    script
        .fetch_table_definition
        .once(FakeReply::ok(table_def(
            Some("sales"),
            "audit",
            vec![column("id", "integer", true)],
        )))
        .once(FakeReply::ok(table_def(
            Some("sales"),
            "customers",
            vec![column("id", "integer", true)],
        )))
        .once(FakeReply::ok(table_def(
            Some("sales"),
            "orders",
            vec![column("id", "integer", true)],
        )));
    let (session, connection) = start(script);

    let loaded = load_schema_side(&session, Some("sales"), &CancellationToken::new())
        .await
        .unwrap();

    let names: Vec<&str> = loaded.tables.iter().map(|table| table.table.name.as_str()).collect();
    assert_eq!(loaded.schema.as_deref(), Some("sales"));
    assert_eq!(names, ["audit", "customers", "orders"]);
    assert!(loaded.unreadable.is_empty());
    assert_eq!(CallCounters::get(&connection.counters().fetch_table_definition), 3);
}

fn server_error_with_sqlstate(sqlstate: &str, message: &str) -> DriverError {
    DriverError::reported(ServerDiagnostics::new(
        Some(ServerCode::SqlState(sqlstate.to_owned())),
        message,
    ))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn load_records_unreadable_tables_without_aborting() {
    let mut script = ConnectionScript::default();
    script.list_objects.always(FakeReply::ok(vec![
        object(Some("sales"), "a_denied", ObjectKind::Table),
        object(Some("sales"), "b_ok", ObjectKind::Table),
        object(Some("sales"), "c_dropped", ObjectKind::Table),
        object(Some("sales"), "d_decode", ObjectKind::Table),
    ]));
    script
        .fetch_table_definition
        .once(FakeReply::err(server_error_with_sqlstate("42501", "permission denied")))
        .once(FakeReply::ok(table_def(
            Some("sales"),
            "b_ok",
            vec![column("id", "integer", true)],
        )))
        .once(FakeReply::err(server_error_with_sqlstate(
            "42P01",
            "relation does not exist",
        )))
        .once(FakeReply::err(DriverError::Decode {
            column: "extra".to_owned(),
            detail: "unknown type".to_owned(),
        }));
    let (session, _) = start(script);

    let loaded = load_schema_side(&session, Some("sales"), &CancellationToken::new())
        .await
        .unwrap();

    let read_names: Vec<&str> = loaded.tables.iter().map(|table| table.table.name.as_str()).collect();
    let unreadable_names: Vec<&str> = loaded.unreadable.iter().map(|table| table.name.as_str()).collect();
    assert_eq!(read_names, ["b_ok"]);
    assert_eq!(unreadable_names, ["a_denied", "c_dropped", "d_decode"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn load_aborts_on_unsupported_cancel_sqlstate_and_connection_sqlstate() {
    let cases = [
        DriverError::Unsupported {
            feature: UnsupportedFeature::Tables,
        },
        server_error_with_sqlstate("57014", "canceling statement due to statement timeout"),
        server_error_with_sqlstate("08006", "connection failure"),
    ];
    for expected in cases {
        let mut script = ConnectionScript::default();
        script.list_objects.always(FakeReply::ok(vec![
            object(Some("sales"), "first", ObjectKind::Table),
            object(Some("sales"), "second", ObjectKind::Table),
        ]));
        script.fetch_table_definition.once(FakeReply::err(expected.clone()));
        let (session, conn) = start(script);

        let err = load_schema_side(&session, Some("sales"), &CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(err, SchemaDiffError::Operation(OperationError::Driver(expected)));
        assert_eq!(CallCounters::get(&conn.counters().fetch_table_definition), 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn load_aborts_on_connection_lost_and_timeout() {
    let mut lost_script = ConnectionScript::default();
    lost_script.list_objects.always(FakeReply::ok(vec![
        object(Some("sales"), "first", ObjectKind::Table),
        object(Some("sales"), "second", ObjectKind::Table),
    ]));
    lost_script
        .fetch_table_definition
        .once(FakeReply::err(DriverError::ConnectionLost {
            during: LossPhase::Statement,
        }));
    let (lost_session, lost_conn) = start(lost_script);

    let err = load_schema_side(&lost_session, Some("sales"), &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        SchemaDiffError::Operation(OperationError::Driver(DriverError::ConnectionLost {
            during: LossPhase::Statement,
        }))
    );
    assert_eq!(CallCounters::get(&lost_conn.counters().fetch_table_definition), 1);

    let mut timeout_script = ConnectionScript::default();
    timeout_script.list_objects.always(FakeReply::ok(vec![
        object(Some("sales"), "first", ObjectKind::Table),
        object(Some("sales"), "second", ObjectKind::Table),
    ]));
    timeout_script
        .fetch_table_definition
        .once(FakeReply::err(DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: true,
        }));
    let (timeout_session, _) = start(timeout_script);

    let err = load_schema_side(&timeout_session, Some("sales"), &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        SchemaDiffError::Operation(OperationError::Driver(DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: true,
        }))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn load_stops_when_cancelled_before_or_during_fetch() {
    let mut script = ConnectionScript::default();
    script
        .list_objects
        .always(FakeReply::ok(vec![object(Some("sales"), "orders", ObjectKind::Table)]));
    let (session, conn) = start(script);
    let pre_cancelled = CancellationToken::new();
    pre_cancelled.cancel();

    assert_eq!(
        load_schema_side(&session, Some("sales"), &pre_cancelled).await,
        Err(SchemaDiffError::Cancelled)
    );
    assert_eq!(CallCounters::get(&conn.counters().list_objects), 0);

    let mut in_flight_script = ConnectionScript::default();
    in_flight_script.list_objects.always(FakeReply::ok(vec![
        object(Some("sales"), "first", ObjectKind::Table),
        object(Some("sales"), "second", ObjectKind::Table),
    ]));
    in_flight_script.fetch_table_definition.always(FakeReply::UntilStopped);
    let (in_flight_session, in_flight_conn) = start(in_flight_script);
    let cancel = CancellationToken::new();
    let running = paused_tasks().spawn_task({
        let session = in_flight_session.clone();
        let cancel = cancel.clone();
        async move { load_schema_side(&session, Some("sales"), &cancel).await }
    });
    for _ in 0..500 {
        if CallCounters::get(&in_flight_conn.counters().fetch_table_definition) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(CallCounters::get(&in_flight_conn.counters().fetch_table_definition), 1);

    cancel.cancel();
    let outcome = tokio::time::timeout(Duration::from_secs(10), running)
        .await
        .expect("load ends after cancel")
        .unwrap();
    assert_eq!(outcome, Err(SchemaDiffError::Cancelled));
    let cancels = in_flight_conn.observed_cancels("fetch_table_definition");
    assert!(cancels.last().is_some_and(CancellationToken::is_cancelled));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn load_handles_empty_and_default_schema() {
    let mut empty_script = ConnectionScript::default();
    empty_script.list_objects.always(FakeReply::ok(Vec::new()));
    let (empty_session, empty_conn) = start(empty_script);

    let empty = load_schema_side(&empty_session, Some("empty"), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(empty.schema.as_deref(), Some("empty"));
    assert!(empty.tables.is_empty());
    assert!(empty.unreadable.is_empty());
    assert_eq!(CallCounters::get(&empty_conn.counters().fetch_table_definition), 0);

    let mut default_script = ConnectionScript::default();
    default_script
        .list_objects
        .always(FakeReply::ok(vec![object(None, "items", ObjectKind::Table)]));
    default_script.fetch_table_definition.once(FakeReply::ok(table_def(
        None,
        "items",
        vec![column("id", "integer", true)],
    )));
    let (default_session, _) = start(default_script);

    let default = load_schema_side(&default_session, None, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(default.schema, None);
    assert_eq!(default.tables.len(), 1);
    assert_eq!(default.tables[0].table, TableRef::unqualified("items"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compare_same_session_across_two_schemas_builds_diff_and_plan() {
    let mut script = ConnectionScript::default();
    script.dialect = TestSqlDialect::with_ddl(SqlGrammar::PostgreSql);
    script
        .list_objects
        .once(FakeReply::ok(vec![
            object(Some("staging"), "both", ObjectKind::Table),
            object(Some("staging"), "only_src", ObjectKind::Table),
            object(Some("staging"), "same", ObjectKind::Table),
        ]))
        .once(FakeReply::ok(vec![
            object(Some("live"), "both", ObjectKind::Table),
            object(Some("live"), "only_tgt", ObjectKind::Table),
            object(Some("live"), "same", ObjectKind::Table),
        ]));
    script
        .fetch_table_definition
        .once(FakeReply::ok(table_def(
            Some("staging"),
            "both",
            vec![column("id", "integer", true), column("email", "text", false)],
        )))
        .once(FakeReply::ok(table_def(
            Some("staging"),
            "only_src",
            vec![column("id", "integer", true)],
        )))
        .once(FakeReply::ok(table_def(
            Some("staging"),
            "same",
            vec![column("id", "integer", true)],
        )))
        .once(FakeReply::ok(table_def(
            Some("live"),
            "both",
            vec![column("id", "integer", true)],
        )))
        .once(FakeReply::ok(table_def(
            Some("live"),
            "only_tgt",
            vec![column("id", "integer", true)],
        )))
        .once(FakeReply::ok(table_def(
            Some("live"),
            "same",
            vec![column("id", "integer", true)],
        )));
    let (session, _) = start(script);

    let compared = compare_schemas(
        &session,
        &session,
        Some("staging"),
        Some("live"),
        &SchemaDiffOptions::default(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    let statuses: Vec<(&str, TableDiffStatus)> = compared
        .diff
        .tables
        .iter()
        .map(|table| (table.table().unwrap().name.as_str(), table.status))
        .collect();
    assert_eq!(
        statuses,
        [
            ("both", TableDiffStatus::Differs),
            ("only_src", TableDiffStatus::OnlyInSource),
            ("only_tgt", TableDiffStatus::OnlyInTarget),
            ("same", TableDiffStatus::Identical),
        ]
    );
    let actions: Vec<SyncAction> = compared.plan.steps.iter().map(|step| step.action).collect();
    assert_eq!(actions, [SyncAction::Drop, SyncAction::Alter, SyncAction::Create]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compare_two_connections_same_schema_and_read_only_target() {
    let mut source_script = ConnectionScript::default();
    source_script.dialect = TestSqlDialect::with_ddl(SqlGrammar::PostgreSql);
    source_script
        .list_objects
        .always(FakeReply::ok(vec![object(Some("public"), "users", ObjectKind::Table)]));
    source_script.fetch_table_definition.once(FakeReply::ok(table_def(
        Some("public"),
        "users",
        vec![column("id", "integer", true)],
    )));

    let mut target_script = ConnectionScript::default();
    target_script.dialect = TestSqlDialect::with_ddl(SqlGrammar::PostgreSql);
    target_script.list_objects.always(FakeReply::ok(Vec::new()));

    let (source, _) = start(source_script);
    let (target, _) = start_with_driver(target_script, "fake", true);
    assert!(target.read_only());

    let compared = compare_schemas(
        &source,
        &target,
        Some("public"),
        Some("public"),
        &SchemaDiffOptions::default(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(compared.diff.tables.len(), 1);
    assert_eq!(compared.diff.tables[0].status, TableDiffStatus::OnlyInSource);
    assert_eq!(compared.plan.steps.len(), 1);
    assert_eq!(compared.plan.steps[0].action, SyncAction::Create);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compare_keeps_unreadable_table_out_of_sync_steps() {
    let mut source_script = ConnectionScript::default();
    source_script.dialect = TestSqlDialect::with_ddl(SqlGrammar::PostgreSql);
    source_script
        .list_objects
        .always(FakeReply::ok(vec![object(Some("public"), "secret", ObjectKind::Table)]));
    source_script
        .fetch_table_definition
        .once(FakeReply::err(DriverError::server("permission denied")));

    let mut target_script = ConnectionScript::default();
    target_script.dialect = TestSqlDialect::with_ddl(SqlGrammar::PostgreSql);
    target_script
        .list_objects
        .always(FakeReply::ok(vec![object(Some("public"), "secret", ObjectKind::Table)]));
    target_script.fetch_table_definition.once(FakeReply::ok(table_def(
        Some("public"),
        "secret",
        vec![column("id", "integer", true)],
    )));

    let (source, _) = start(source_script);
    let (target, _) = start(target_script);

    let compared = compare_schemas(
        &source,
        &target,
        Some("public"),
        Some("public"),
        &SchemaDiffOptions::default(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(compared.diff.tables.len(), 1);
    assert_eq!(
        compared.diff.tables[0].status,
        TableDiffStatus::Unreadable(UnreadableSide::Source)
    );
    assert!(compared.plan.steps.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compare_rejects_mismatched_engines_unsupported_ddl_and_closed_session() {
    let mut pg_script = ConnectionScript::default();
    pg_script.dialect = TestSqlDialect::with_ddl(SqlGrammar::PostgreSql);
    let mut mysql_script = ConnectionScript::default();
    mysql_script.dialect = TestSqlDialect::with_ddl(SqlGrammar::MySql);
    let mut no_ddl_script = ConnectionScript::default();
    no_ddl_script.dialect = TestSqlDialect::without_ddl(SqlGrammar::PostgreSql);

    let (pg, _) = start(pg_script.clone());
    let (mysql, _) = start(mysql_script);
    let (other_driver, _) = start_with_driver(pg_script.clone(), "other", false);
    let (no_ddl, _) = start(no_ddl_script);
    let (closed, _) = start(pg_script);
    let _ = closed.begin_shutdown().await;

    let opts = SchemaDiffOptions::default();
    let cancel = CancellationToken::new();

    assert_eq!(
        compare_schemas(&pg, &mysql, Some("a"), Some("b"), &opts, &cancel).await,
        Err(SchemaDiffError::EngineMismatch {
            source_engine: "PostgreSql".to_owned(),
            target_engine: "MySql".to_owned(),
        })
    );
    assert_eq!(
        compare_schemas(&pg, &other_driver, Some("a"), Some("b"), &opts, &cancel).await,
        Err(SchemaDiffError::EngineMismatch {
            source_engine: "fake".to_owned(),
            target_engine: "other".to_owned(),
        })
    );
    assert_eq!(
        compare_schemas(&pg, &no_ddl, Some("a"), Some("b"), &opts, &cancel).await,
        Err(SchemaDiffError::UnsupportedEngine)
    );
    assert_eq!(
        compare_schemas(&closed, &pg, Some("a"), Some("b"), &opts, &cancel).await,
        Err(SchemaDiffError::NotConnected)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compare_rejects_mismatched_product_same_driver_and_grammar() {
    let mut pg_script = ConnectionScript::default();
    pg_script.dialect = TestSqlDialect::with_ddl(SqlGrammar::PostgreSql);
    pg_script.server_info = ServerInfo::new("PostgreSQL", "16.0", 16, 0, 0);

    let mut crdb_script = ConnectionScript::default();
    crdb_script.dialect = TestSqlDialect::with_ddl(SqlGrammar::PostgreSql);
    crdb_script.server_info = ServerInfo::new("CockroachDB", "24.1", 24, 1, 0);

    let (pg, _) = start_with_driver(pg_script, "postgres", false);
    let (crdb, _) = start_with_driver(crdb_script, "postgres", false);

    assert_eq!(
        compare_schemas(
            &pg,
            &crdb,
            Some("public"),
            Some("public"),
            &SchemaDiffOptions::default(),
            &CancellationToken::new(),
        )
        .await,
        Err(SchemaDiffError::EngineMismatch {
            source_engine: "PostgreSQL".to_owned(),
            target_engine: "CockroachDB".to_owned(),
        })
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compare_same_session_same_schema_is_empty() {
    let mut script = ConnectionScript::default();
    script.dialect = TestSqlDialect::with_ddl(SqlGrammar::PostgreSql);
    script
        .list_objects
        .always(FakeReply::ok(vec![object(Some("public"), "users", ObjectKind::Table)]));
    script.fetch_table_definition.always(FakeReply::ok(table_def(
        Some("public"),
        "users",
        vec![column("id", "integer", true)],
    )));
    let (session, _) = start(script);

    let compared = compare_schemas(
        &session,
        &session,
        Some("public"),
        Some("public"),
        &SchemaDiffOptions::default(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert!(!compared.diff.has_changes());
    assert_eq!(compared.diff.tables.len(), 1);
    assert_eq!(compared.diff.tables[0].status, TableDiffStatus::Identical);
    assert!(compared.plan.steps.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn load_propagates_list_objects_failure_and_compare_cancels_during_target_load() {
    let mut fail_script = ConnectionScript::default();
    fail_script
        .list_objects
        .always(FakeReply::err(DriverError::server("permission denied")));
    let (fail_session, _) = start(fail_script);

    let err = load_schema_side(&fail_session, Some("sales"), &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        SchemaDiffError::Operation(OperationError::Driver(DriverError::server("permission denied")))
    );

    let mut source_script = ConnectionScript::default();
    source_script.dialect = TestSqlDialect::with_ddl(SqlGrammar::PostgreSql);
    source_script
        .list_objects
        .always(FakeReply::ok(vec![object(Some("public"), "users", ObjectKind::Table)]));
    source_script.fetch_table_definition.once(FakeReply::ok(table_def(
        Some("public"),
        "users",
        vec![column("id", "integer", true)],
    )));

    let mut target_script = ConnectionScript::default();
    target_script.dialect = TestSqlDialect::with_ddl(SqlGrammar::PostgreSql);
    target_script
        .list_objects
        .always(FakeReply::ok(vec![object(Some("public"), "users", ObjectKind::Table)]));
    target_script.fetch_table_definition.always(FakeReply::UntilStopped);

    let (source, _) = start(source_script);
    let (target, target_conn) = start(target_script);
    let cancel = CancellationToken::new();
    let running = paused_tasks().spawn_task({
        let source = source.clone();
        let target = target.clone();
        let cancel = cancel.clone();
        async move {
            compare_schemas(
                &source,
                &target,
                Some("public"),
                Some("public"),
                &SchemaDiffOptions::default(),
                &cancel,
            )
            .await
        }
    });
    for _ in 0..500 {
        if CallCounters::get(&target_conn.counters().fetch_table_definition) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(CallCounters::get(&target_conn.counters().fetch_table_definition), 1);

    cancel.cancel();
    let outcome = tokio::time::timeout(Duration::from_secs(10), running)
        .await
        .expect("compare ends after cancel")
        .unwrap();
    assert_eq!(outcome, Err(SchemaDiffError::Cancelled));
    let cancels = target_conn.observed_cancels("fetch_table_definition");
    assert!(cancels.last().is_some_and(CancellationToken::is_cancelled));
}

#[test]
fn error_codes_are_stable() {
    assert_eq!(SchemaDiffError::NotConnected.code(), "schema_diff.not_connected");
    assert_eq!(
        SchemaDiffError::UnsupportedEngine.code(),
        "schema_diff.unsupported_engine"
    );
    assert_eq!(
        SchemaDiffError::EngineMismatch {
            source_engine: "a".to_owned(),
            target_engine: "b".to_owned(),
        }
        .code(),
        "schema_diff.engine_mismatch"
    );
    assert_eq!(SchemaDiffError::Cancelled.code(), "schema_diff.cancelled");
    assert_eq!(
        SchemaDiffError::Operation(OperationError::Cancelled).code(),
        "operation.cancelled"
    );
}
