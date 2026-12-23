use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tablepro_core::ddl::{
    self, BuildDdlError, CatalogCapabilities, DatabaseChoices, DatabaseDraft, DatabaseNoun, DdlPlan,
    DropDatabaseOptions, DropSchemaOptions, DropTableOptions, DroppableObject, KeyspaceReplication, SchemaDraft,
    TruncateTableOptions,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::TableRef;
use tablepro_core::sql_syntax::StatementAccess;
use tablepro_core::statement::SqlBuildError;
use tablepro_core::{
    CommitResolution, CommitToken, DriverError, ErrorCategory, ForeignKeyMode, SafeModeLevel, WriteBatch, WriteGate,
    WriteKind, WriteReport,
};
use tablepro_session::runtime::Tasks;
use tablepro_session::{OperationError, OperationKind, Session};

use crate::cancel_token::{CancelToken, token};
use crate::catalog::TableName;
use crate::error::{BoxedErrorInfo, CoreError};
use crate::row_edits::{SaveGate, resolve_commit};
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

// What the engine does to whole tables, schemas and databases, so a menu offers only those.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Record)]
pub struct CatalogAbilities {
    pub truncate_table: bool,
    pub truncate_cascade: bool,
    pub truncate_restart_identity: bool,
    // The server refuses to empty a table another table's foreign key points at, whatever its rows.
    pub truncate_refused_when_referenced: bool,
    pub drop_table: bool,
    pub drop_table_cascade: bool,
    pub drop_view: bool,
    pub drop_materialized_view: bool,
    pub drop_foreign_table: bool,
    pub drop_sequence: bool,
    // A view, foreign table or sequence can be dropped with what depends on it.
    pub drop_object_cascade: bool,
    pub create_schema: bool,
    pub drop_schema: bool,
    pub drop_schema_cascade: bool,
    pub schema_owner: bool,
    pub create_database: bool,
    pub drop_database: bool,
    pub drop_database_force: bool,
    pub database_fields: DatabaseFieldsInfo,
    // The engine calls a database a keyspace.
    pub keyspaces: bool,
    // A statement can run on every server of a cluster.
    pub on_cluster: bool,
    // The engine writes CREATE TABLE, so the designer opens on a new table.
    pub create_table: bool,
}

// The options a new database takes beside its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Record)]
pub struct DatabaseFieldsInfo {
    pub owner: bool,
    pub template: bool,
    pub encoding: bool,
    pub locale: bool,
    pub character_set: bool,
    pub collation: bool,
    pub replication: bool,
    pub tablets: bool,
    // MongoDB keeps a database only once it holds a collection.
    pub first_collection: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CharacterSetInfo {
    pub name: String,
    pub default_collation: String,
    pub collations: Vec<String>,
}

// What the server offers for a new database's options; an empty list leaves only the server's default.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct DatabaseChoicesInfo {
    pub owners: Vec<String>,
    pub templates: Vec<String>,
    pub encodings: Vec<String>,
    pub locales: Vec<String>,
    pub character_sets: Vec<CharacterSetInfo>,
    pub collations: Vec<String>,
    pub clusters: Vec<String>,
    pub data_centers: Vec<String>,
    pub default_owner: Option<String>,
    pub default_encoding: Option<String>,
    pub default_locale: Option<String>,
    pub default_character_set: Option<String>,
    pub default_collation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DataCenterReplicas {
    pub data_center: String,
    pub replicas: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ReplicationArg {
    Simple { factor: u32 },
    NetworkTopology { factors: Vec<DataCenterReplicas> },
}

// A new database or keyspace. None leaves an option to the server.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DatabaseDraftArg {
    pub name: String,
    pub owner: Option<String>,
    pub template: Option<String>,
    pub encoding: Option<String>,
    pub locale: Option<String>,
    pub character_set: Option<String>,
    pub collation: Option<String>,
    pub cluster: Option<String>,
    pub replication: Option<ReplicationArg>,
    pub durable_writes: bool,
    pub tablets: Option<bool>,
    pub first_collection: Option<String>,
}

// An object a drop names by a keyword of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DroppableObjectTag {
    View,
    MaterializedView,
    ForeignTable,
    Sequence,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CatalogOperation {
    TruncateTable {
        table: TableName,
        cascade: bool,
        restart_identity: bool,
        cluster: Option<String>,
    },
    DropTable {
        table: TableName,
        cascade: bool,
    },
    DropObject {
        object: DroppableObjectTag,
        table: TableName,
        cascade: bool,
    },
    CreateSchema {
        name: String,
        owner: Option<String>,
    },
    DropSchema {
        name: String,
        cascade: bool,
    },
    CreateDatabase {
        draft: DatabaseDraftArg,
    },
    DropDatabase {
        name: String,
        force: bool,
        cluster: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CatalogChangeOutcome {
    Done,
    // Nothing changed.
    Failed { error: BoxedErrorInfo },
    // The change may have landed in part or in full. The first `landed` operations, in the order they run, did land:
    // an engine without transactional DDL reports how far it got.
    Unknown { error: BoxedErrorInfo, landed: u32 },
}

#[uniffi::export]
impl DatabaseSession {
    // From the connection's dialect now; nothing while there is no connection to ask.
    pub fn catalog_abilities(&self) -> CatalogAbilities {
        self.session()
            .current_dialect()
            .map(|dialect| abilities(&*dialect))
            .unwrap_or_default()
    }

    // The engine keeps the database for itself, so it is never offered for a drop.
    pub fn protects_database(&self, name: String) -> bool {
        self.session()
            .current_dialect()
            .is_some_and(|dialect| ddl::protects_database(&*dialect, &name))
    }

    pub fn protects_schema(&self, name: String) -> bool {
        self.session()
            .current_dialect()
            .is_some_and(|dialect| ddl::protects_schema(&*dialect, &name))
    }

    pub async fn database_choices(&self, cancel: Option<Arc<CancelToken>>) -> Result<DatabaseChoicesInfo, CoreError> {
        let session = self.session().clone();
        let cancel = token(cancel);
        on_runtime(self.tasks(), async move {
            let choices = session
                .run_cancellable(OperationKind::Metadata, &cancel, |lease, options| async move {
                    Ok(lease.fetch_database_choices(options).await?)
                })
                .await?;
            Ok(choices.into())
        })
        .await
    }

    // The statements the operation runs, at the session's Safe Mode level now. An option the engine has no syntax
    // for, or a name it cannot take, is refused here, before anything is shown.
    pub fn plan_catalog_change(&self, operation: CatalogOperation) -> Result<Arc<CatalogChange>, CoreError> {
        self.plan_changes(vec![operation], vec![0])
    }

    // Emptying and dropping held until Save: every empty first, then the views and foreign tables that can read a
    // table, then the tables, then the sequences a table's default can use, then the schemas that held them, as one
    // write an engine with transactional DDL runs whole or not at all. The databases go last, each on its own, since
    // PostgreSQL and SQL Server drop none inside a transaction; they run only once everything before them landed.
    pub fn plan_catalog_changes(&self, operations: Vec<CatalogOperation>) -> Result<Arc<CatalogChange>, CoreError> {
        if operations.is_empty() {
            return Err(CoreError::failed("catalog.nothing_to_run", "no change was given"));
        }
        let mut ordered = operations
            .into_iter()
            .zip(0_u32..)
            .map(|(operation, given)| operation.batch_rank().map(|rank| (rank, given, operation)))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(not_batchable)?;
        ordered.sort_by_key(|(rank, _, _)| *rank);
        let (order, operations) = ordered
            .into_iter()
            .map(|(_, given, operation)| (given, operation))
            .unzip();
        self.plan_changes(operations, order)
    }

    // Read the schemas again, as after one was created or dropped.
    pub async fn refresh_schemas(
        &self,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<crate::catalog::SchemaEntry>, CoreError> {
        let session = self.session().clone();
        let cancel = token(cancel);
        on_runtime(self.tasks(), async move {
            let schemas = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(CoreError::Cancelled),
                schemas = session.refresh_schemas() => schemas?,
            };
            Ok(schemas.iter().map(crate::catalog::SchemaEntry::from).collect())
        })
        .await
    }
}

impl DatabaseSession {
    fn plan_changes(
        &self,
        operations: Vec<CatalogOperation>,
        order: Vec<u32>,
    ) -> Result<Arc<CatalogChange>, CoreError> {
        let session = self.session().clone();
        let dialect = session
            .current_dialect()
            .ok_or_else(|| CoreError::failed("ffi.not_connected", "the session has no connection"))?;
        let plans = plan_all(&operations, &*dialect).map_err(build_error)?;
        let writes = writes(&operations, &plans).ok_or_else(not_batchable)?;
        let access = match operations
            .iter()
            .any(|operation| operation.access() == StatementAccess::Destructive)
        {
            true => StatementAccess::Destructive,
            false => StatementAccess::Write,
        };
        let level = session.safe_mode();
        Ok(Arc::new(CatalogChange {
            session,
            tasks: self.tasks().clone(),
            access,
            operations,
            order,
            plans,
            writes,
            level,
            started: AtomicBool::new(false),
        }))
    }
}

// One catalog change, which runs only the statements it was planned with.
#[derive(uniffi::Object)]
pub struct CatalogChange {
    session: Arc<Session>,
    tasks: Tasks,
    // In the order they run.
    operations: Vec<CatalogOperation>,
    // Where each of them was in the list given.
    order: Vec<u32>,
    access: StatementAccess,
    plans: Vec<DdlPlan>,
    writes: Vec<PlannedWrite>,
    level: SafeModeLevel,
    started: AtomicBool,
}

#[uniffi::export]
impl CatalogChange {
    pub fn statements(&self) -> Vec<String> {
        self.plans.iter().flat_map(DdlPlan::sql).map(str::to_owned).collect()
    }

    // What runs, in the order it runs.
    pub fn operations(&self) -> Vec<CatalogOperation> {
        self.operations.clone()
    }

    // The place in the list given of each operation, in the order they run, so an app maps them back by position.
    pub fn order(&self) -> Vec<u32> {
        self.order.clone()
    }

    // Emptying or dropping asks at every level but Read-only, which refuses; creating asks only where Safe Mode asks
    // before every write.
    pub fn gate(&self) -> SaveGate {
        catalog_gate(self.level, self.access, self.session.read_only())
    }

    pub fn destructive(&self) -> bool {
        self.access == StatementAccess::Destructive
    }

    // Runs the statements shown, planned again on the connection that writes them. `confirmed` says the user answered
    // the question the gate asks. Another level than the one planned at, or another plan, refuses before anything is
    // sent.
    pub async fn run(
        &self,
        confirmed: bool,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<CatalogChangeOutcome, CoreError> {
        let planned_gate = self.gate();
        match planned_gate {
            SaveGate::Refuse => {
                return Err(CoreError::failed(
                    "edit.read_only_connection",
                    "the connection is read-only",
                ));
            }
            SaveGate::Confirm if !confirmed => {
                return Err(CoreError::failed(
                    "catalog.not_confirmed",
                    "Safe Mode asks before this change and it was not answered",
                ));
            }
            _ => {}
        }
        if self.gate_now() != planned_gate {
            return Err(safe_mode_changed());
        }
        if self.started.swap(true, Ordering::AcqRel) {
            return Err(CoreError::failed("catalog.already_run", "this change already ran"));
        }
        let session = self.session.clone();
        let cancel = token(cancel);
        let operations = self.operations.clone();
        let shown = self.plans.clone();
        let writes = self.writes.clone();
        let (access, level) = (self.access, planned_gate);
        on_runtime(&self.tasks, async move {
            let mut finished = CatalogChangeOutcome::Done;
            for write in writes {
                let before = write.span.start;
                let sizes = shown[write.span.clone()]
                    .iter()
                    .map(|plan| plan.statements.len())
                    .collect::<Vec<_>>();
                let kind = write.kind;
                let (operations, shown, gated) = (operations.clone(), shown.clone(), session.clone());
                let written = session
                    .run_cancellable(OperationKind::Save(kind), &cancel, move |lease, options| {
                        let (operations, write, shown, gated) =
                            (operations.clone(), write.clone(), shown.clone(), gated.clone());
                        async move {
                            // Checked again on the lease, so a level saved while the change waited for it holds.
                            if catalog_gate(gated.safe_mode(), access, gated.read_only()) != level {
                                return Ok(Err(safe_mode_changed()));
                            }
                            let plans = plan_all(&operations, &*lease.dialect()).map_err(SqlBuildError::from)?;
                            // A connection replaced since the plan can write other SQL than the user was shown.
                            if plans != shown {
                                return Ok(Err(CoreError::failed(
                                    "catalog.not_as_planned",
                                    "the connection would run other statements than the ones planned",
                                )));
                            }
                            Ok(Ok(lease.write_batch(&write.batch(plans), options).await?))
                        }
                    })
                    .await;
                let written = match written {
                    Ok(Err(refused)) if before == 0 => return Err(refused),
                    // An earlier write landed, so the change as a whole was not refused.
                    Ok(Err(refused)) => {
                        let refused = CatalogChangeOutcome::Failed {
                            error: refused.into_info(),
                        };
                        finished = after_landed(refused, before);
                        break;
                    }
                    Ok(Ok(report)) => Ok(report),
                    Err(error) => Err(error),
                };
                let resolution = resolve_commit(&session, &written).await;
                finished = after_landed(outcome(written, resolution, &sizes), before);
                if finished != CatalogChangeOutcome::Done {
                    break;
                }
            }
            if !matches!(finished, CatalogChangeOutcome::Failed { .. }) {
                session.invalidate_columns();
            }
            Ok(finished)
        })
        .await
    }
}

impl CatalogChange {
    fn gate_now(&self) -> SaveGate {
        catalog_gate(self.session.safe_mode(), self.access, self.session.read_only())
    }
}

impl CatalogOperation {
    // `after_drop`: an earlier drop in the same write can take this object with it.
    fn plan(&self, dialect: &dyn SqlDialect, after_drop: bool) -> Result<DdlPlan, BuildDdlError> {
        match self {
            Self::TruncateTable {
                table,
                cascade,
                restart_identity,
                cluster,
            } => {
                let options = TruncateTableOptions {
                    cascade: *cascade,
                    restart_identity: *restart_identity,
                    cluster: cluster.clone(),
                };
                ddl::plan_truncate_table(dialect, &table.clone().into(), &options)
            }
            Self::DropTable { table, cascade } => {
                let options = DropTableOptions {
                    if_exists: after_drop,
                    cascade: *cascade,
                };
                dialect
                    .ddl()
                    .ok_or(BuildDdlError::Unsupported(ddl::DdlOperation::DropTable))?
                    .plan_drop_table(&table.clone().into(), options)
            }
            Self::DropObject { object, table, cascade } => {
                let options = DropTableOptions {
                    if_exists: after_drop,
                    cascade: *cascade,
                };
                ddl::plan_drop_object(dialect, (*object).into(), &table.clone().into(), options)
            }
            Self::CreateSchema { name, owner } => ddl::plan_create_schema(
                dialect,
                &SchemaDraft {
                    name: name.clone(),
                    owner: owner.clone(),
                },
            ),
            Self::DropSchema { name, cascade } => {
                ddl::plan_drop_schema(dialect, name, DropSchemaOptions { cascade: *cascade })
            }
            Self::CreateDatabase { draft } => ddl::plan_create_database(dialect, &draft.clone().into()),
            Self::DropDatabase { name, force, cluster } => ddl::plan_drop_database(
                dialect,
                name,
                &DropDatabaseOptions {
                    force: *force,
                    cluster: cluster.clone(),
                },
            ),
        }
    }

    // What the write batch names: the table, or a schema or database as a schema with no table.
    fn target(&self) -> TableRef {
        match self {
            Self::TruncateTable { table, .. } | Self::DropTable { table, .. } | Self::DropObject { table, .. } => {
                table.clone().into()
            }
            Self::CreateSchema { name, .. } | Self::DropSchema { name, .. } | Self::DropDatabase { name, .. } => {
                TableRef::new(Some(name.clone()), "")
            }
            Self::CreateDatabase { draft } => TableRef::new(Some(draft.name.clone()), ""),
        }
    }

    fn access(&self) -> StatementAccess {
        match self {
            Self::CreateSchema { .. } | Self::CreateDatabase { .. } => StatementAccess::Write,
            Self::TruncateTable { .. }
            | Self::DropTable { .. }
            | Self::DropObject { .. }
            | Self::DropSchema { .. }
            | Self::DropDatabase { .. } => StatementAccess::Destructive,
        }
    }

    // Where it runs among changes held until Save; None for a change that runs on its own.
    fn batch_rank(&self) -> Option<u8> {
        match self {
            Self::TruncateTable { .. } => Some(0),
            Self::DropObject {
                object:
                    DroppableObjectTag::View | DroppableObjectTag::MaterializedView | DroppableObjectTag::ForeignTable,
                ..
            } => Some(1),
            Self::DropTable { .. } => Some(2),
            Self::DropObject {
                object: DroppableObjectTag::Sequence,
                ..
            } => Some(3),
            Self::DropSchema { .. } => Some(4),
            Self::DropDatabase { .. } => Some(5),
            Self::CreateSchema { .. } | Self::CreateDatabase { .. } => None,
        }
    }
}

impl From<DroppableObjectTag> for DroppableObject {
    fn from(tag: DroppableObjectTag) -> Self {
        match tag {
            DroppableObjectTag::View => Self::View,
            DroppableObjectTag::MaterializedView => Self::MaterializedView,
            DroppableObjectTag::ForeignTable => Self::ForeignTable,
            DroppableObjectTag::Sequence => Self::Sequence,
        }
    }
}

// A drop after another one says IF EXISTS: PostgreSQL drops a table's owned sequence with it, and CASCADE what depends
// on the object, so a drop the person also held would otherwise fail the whole write.
fn plan_all(operations: &[CatalogOperation], dialect: &dyn SqlDialect) -> Result<Vec<DdlPlan>, BuildDdlError> {
    let mut dropped = false;
    operations
        .iter()
        .map(|operation| {
            let drops = matches!(
                operation,
                CatalogOperation::DropTable { .. } | CatalogOperation::DropObject { .. }
            );
            let plan = operation.plan(dialect, dropped && drops);
            dropped |= drops;
            plan
        })
        .collect()
}

// The operations, by their place in the order they run, that go to the server as one write.
#[derive(Debug, Clone, PartialEq)]
struct PlannedWrite {
    kind: WriteKind,
    target: TableRef,
    foreign_keys: ForeignKeyMode,
    span: Range<usize>,
}

impl PlannedWrite {
    // Each plan keeps its own precondition on its own first statement.
    fn batch(&self, mut plans: Vec<DdlPlan>) -> WriteBatch {
        let steps = plans.drain(self.span.clone()).flat_map(DdlPlan::into_steps).collect();
        WriteBatch::new(self.kind, self.target.clone(), steps, self.foreign_keys.clone())
    }
}

// Plans share a write while they are wrapped alike. None when plans of one write do different things to foreign keys.
fn writes(operations: &[CatalogOperation], plans: &[DdlPlan]) -> Option<Vec<PlannedWrite>> {
    let mut writes: Vec<PlannedWrite> = Vec::new();
    for (place, (operation, plan)) in operations.iter().zip(plans).enumerate() {
        match writes.last_mut() {
            Some(write) if write.kind == plan.kind => {
                if write.foreign_keys != plan.foreign_keys {
                    return None;
                }
                write.span.end = place + 1;
            }
            _ => writes.push(PlannedWrite {
                kind: plan.kind,
                target: operation.target(),
                foreign_keys: plan.foreign_keys.clone(),
                span: place..place + 1,
            }),
        }
    }
    Some(writes)
}

fn not_batchable() -> CoreError {
    CoreError::failed("catalog.not_batchable", "only emptying and dropping run together")
}

pub(crate) fn catalog_gate(level: SafeModeLevel, access: StatementAccess, read_only: bool) -> SaveGate {
    if read_only {
        return SaveGate::Refuse;
    }
    match level.gate(access) {
        WriteGate::Run => SaveGate::Run,
        WriteGate::Confirm => SaveGate::Confirm,
        WriteGate::Refuse => SaveGate::Refuse,
    }
}

fn abilities(dialect: &dyn SqlDialect) -> CatalogAbilities {
    let catalog: CatalogCapabilities = ddl::catalog_capabilities(dialect);
    let fields = catalog.database_fields;
    let ddl = dialect.ddl();
    CatalogAbilities {
        truncate_table: catalog.truncate_table,
        truncate_cascade: catalog.truncate_cascade,
        truncate_restart_identity: catalog.truncate_restart_identity,
        truncate_refused_when_referenced: catalog.truncate_refused_when_referenced,
        drop_table: ddl.is_some(),
        drop_table_cascade: ddl.is_some_and(|ddl| ddl.capabilities().drop_table_cascade),
        drop_view: catalog.drop_view,
        drop_materialized_view: catalog.drop_materialized_view,
        drop_foreign_table: catalog.drop_foreign_table,
        drop_sequence: catalog.drop_sequence,
        drop_object_cascade: catalog.drop_object_cascade,
        create_schema: catalog.create_schema,
        drop_schema: catalog.drop_schema,
        drop_schema_cascade: catalog.drop_schema_cascade,
        schema_owner: catalog.schema_owner,
        create_database: catalog.create_database,
        drop_database: catalog.drop_database,
        drop_database_force: catalog.drop_database_force,
        database_fields: DatabaseFieldsInfo {
            owner: fields.owner,
            template: fields.template,
            encoding: fields.encoding,
            locale: fields.locale,
            character_set: fields.character_set,
            collation: fields.collation,
            replication: fields.replication,
            tablets: fields.tablets,
            first_collection: fields.first_collection,
        },
        keyspaces: catalog.database_noun == DatabaseNoun::Keyspace,
        on_cluster: catalog.on_cluster,
        create_table: ddl.is_some_and(|ddl| ddl.capabilities().create_table),
    }
}

impl From<DatabaseDraftArg> for DatabaseDraft {
    fn from(draft: DatabaseDraftArg) -> Self {
        Self {
            name: draft.name,
            owner: draft.owner,
            template: draft.template,
            encoding: draft.encoding,
            locale: draft.locale,
            character_set: draft.character_set,
            collation: draft.collation,
            cluster: draft.cluster,
            replication: draft.replication.map(|replication| match replication {
                ReplicationArg::Simple { factor } => KeyspaceReplication::Simple { factor },
                ReplicationArg::NetworkTopology { factors } => KeyspaceReplication::NetworkTopology {
                    factors: factors
                        .into_iter()
                        .map(|factor| (factor.data_center, factor.replicas))
                        .collect(),
                },
            }),
            durable_writes: draft.durable_writes,
            tablets: draft.tablets,
            first_collection: draft.first_collection,
        }
    }
}

impl From<DatabaseChoices> for DatabaseChoicesInfo {
    fn from(choices: DatabaseChoices) -> Self {
        Self {
            owners: choices.owners,
            templates: choices.templates,
            encodings: choices.encodings,
            locales: choices.locales,
            character_sets: choices
                .character_sets
                .into_iter()
                .map(|set| CharacterSetInfo {
                    name: set.name,
                    default_collation: set.default_collation,
                    collations: set.collations,
                })
                .collect(),
            collations: choices.collations,
            clusters: choices.clusters,
            data_centers: choices.data_centers,
            default_owner: choices.defaults.owner,
            default_encoding: choices.defaults.encoding,
            default_locale: choices.defaults.locale,
            default_character_set: choices.defaults.character_set,
            default_collation: choices.defaults.collation,
        }
    }
}

// What the server holds now decides, as a row save reads it.
// `sizes` is how many statements each operation's plan sent, in the order they ran.
fn outcome(
    written: Result<WriteReport, OperationError>,
    resolution: Option<Result<CommitResolution, OperationError>>,
    sizes: &[usize],
) -> CatalogChangeOutcome {
    let error = match written {
        Ok(_) => return CatalogChangeOutcome::Done,
        Err(error) => error,
    };
    let info = || CoreError::from(&error).into_info();
    let unknown = |landed| CatalogChangeOutcome::Unknown { error: info(), landed };
    match &error {
        OperationError::Driver(DriverError::CommitOutcomeUnknown { token, .. }) => {
            // ClickHouse has no transaction: what it confirmed before the loss landed, whatever the rest did.
            let confirmed = match token {
                Some(CommitToken::ClickHouseQuery { first_unconfirmed, .. }) => *first_unconfirmed,
                _ => 0,
            };
            match resolution {
                Some(Ok(CommitResolution::Applied)) => CatalogChangeOutcome::Done,
                Some(Ok(CommitResolution::NotApplied)) if confirmed == 0 => {
                    CatalogChangeOutcome::Failed { error: info() }
                }
                _ => unknown(landed(sizes, confirmed)),
            }
        }
        OperationError::Driver(DriverError::PartiallyApplied { applied, .. }) => unknown(landed(sizes, *applied)),
        OperationError::Driver(driver)
            if matches!(
                driver.category(),
                ErrorCategory::Interrupted | ErrorCategory::Timeout | ErrorCategory::ConnectionLost
            ) =>
        {
            unknown(0)
        }
        OperationError::Cancelled | OperationError::Panicked(_) | OperationError::Closed => unknown(0),
        _ => CatalogChangeOutcome::Failed { error: info() },
    }
}

// What a write came to once the `before` operations of the writes ahead of it had landed: those stay landed.
fn after_landed(outcome: CatalogChangeOutcome, before: usize) -> CatalogChangeOutcome {
    let before = u32::try_from(before).unwrap_or(u32::MAX);
    match outcome {
        CatalogChangeOutcome::Failed { error } if before > 0 => CatalogChangeOutcome::Unknown { error, landed: before },
        CatalogChangeOutcome::Unknown { error, landed } => CatalogChangeOutcome::Unknown {
            error,
            landed: before.saturating_add(landed),
        },
        outcome => outcome,
    }
}

// The operations whose every statement is among the first `applied`.
fn landed(sizes: &[usize], applied: usize) -> u32 {
    let mut sent = 0;
    let count = sizes
        .iter()
        .take_while(|size| {
            sent += **size;
            sent <= applied
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn safe_mode_changed() -> CoreError {
    CoreError::failed(
        "catalog.safe_mode_changed",
        "the connection's Safe Mode changed after the change was planned",
    )
}

// The engine's refusal, before any SQL: an operation it has no syntax for, or a name or option it cannot take.
fn build_error(error: BuildDdlError) -> CoreError {
    let code = match &error {
        BuildDdlError::Unsupported(_) => "catalog.unsupported",
        BuildDdlError::InvalidOption {
            option: ddl::CatalogOption::Name,
            ..
        } => "catalog.invalid_name",
        BuildDdlError::InvalidOption { .. } => "catalog.invalid_option",
        _ => "catalog.refused",
    };
    CoreError::failed(code, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(name: &str) -> TableName {
        TableName {
            schema: None,
            name: name.to_owned(),
        }
    }

    #[test]
    fn emptying_or_dropping_asks_at_every_level_but_read_only_and_creating_asks_only_when_writes_ask() {
        let drop = CatalogOperation::DropTable {
            table: table("t"),
            cascade: false,
        };
        let create = CatalogOperation::CreateSchema {
            name: "s".to_owned(),
            owner: None,
        };
        let gates = |operation: &CatalogOperation| {
            SafeModeLevel::ALL.map(|level| catalog_gate(level, operation.access(), false))
        };

        use SaveGate::{Confirm, Refuse, Run};
        assert_eq!(gates(&drop), [Confirm, Confirm, Confirm, Confirm, Confirm, Refuse]);
        assert_eq!(gates(&create), [Run, Confirm, Confirm, Confirm, Confirm, Refuse]);
        assert_eq!(
            catalog_gate(SafeModeLevel::Silent, create.access(), true),
            SaveGate::Refuse
        );
    }

    #[test]
    fn a_write_that_stopped_part_way_names_the_operations_that_landed_whole() {
        let stopped = |applied| {
            Err(OperationError::Driver(DriverError::PartiallyApplied {
                applied,
                statement_index: applied,
                failed_outcome: tablepro_core::StatementOutcome::Failed,
                source: Box::new(DriverError::Cancelled),
            }))
        };
        let landed_after = |applied| match outcome(stopped(applied), None, &[1, 2, 1]) {
            CatalogChangeOutcome::Unknown { landed, .. } => Some(landed),
            _ => None,
        };

        assert_eq!([0, 1, 2, 3, 4].map(landed_after), [0, 1, 1, 2, 3].map(Some));
        assert!(matches!(
            outcome(Err(OperationError::Cancelled), None, &[1]),
            CatalogChangeOutcome::Unknown { landed: 0, .. }
        ));
    }

    #[test]
    fn a_clickhouse_write_lost_part_way_keeps_the_statements_it_confirmed() {
        let lost = || {
            Err(OperationError::Driver(DriverError::CommitOutcomeUnknown {
                token: Some(CommitToken::ClickHouseQuery {
                    query_ids: vec![uuid::Uuid::nil(); 3],
                    first_unconfirmed: 1,
                    table: TableRef::new(Some("shop".to_owned()), "orders"),
                }),
                source: Box::new(DriverError::Cancelled),
            }))
        };
        let landed_when = |resolution| match outcome(lost(), Some(Ok(resolution)), &[1, 1, 1]) {
            CatalogChangeOutcome::Unknown { landed, .. } => Some(landed),
            _ => None,
        };

        assert_eq!(landed_when(CommitResolution::NotApplied), Some(1));
        assert_eq!(landed_when(CommitResolution::PartiallyApplied), Some(1));
        assert_eq!(landed_when(CommitResolution::Applied), None);
    }

    #[test]
    fn a_dropped_database_is_a_write_of_its_own_after_everything_else_held_until_save() {
        let schema = CatalogOperation::DropSchema {
            name: "sales".to_owned(),
            cascade: false,
        };
        let database = CatalogOperation::DropDatabase {
            name: "shop".to_owned(),
            force: false,
            cluster: None,
        };
        let orders = CatalogOperation::DropTable {
            table: table("orders"),
            cascade: false,
        };
        let create = CatalogOperation::CreateSchema {
            name: "sales".to_owned(),
            owner: None,
        };
        let objects = DdlPlan::from_sql(["DROP TABLE orders".to_owned()]);
        let databases = DdlPlan::for_databases(["DROP DATABASE shop".to_owned()]);

        let planned = writes(
            &[orders.clone(), schema.clone(), database.clone(), database.clone()],
            &[objects.clone(), objects.clone(), databases.clone(), databases],
        )
        .expect("the plans split into writes");
        let suspended = DdlPlan {
            foreign_keys: ForeignKeyMode::SuspendedThenVerified { checks: Vec::new() },
            ..objects.clone()
        };

        assert!(orders.batch_rank() < schema.batch_rank() && schema.batch_rank() < database.batch_rank());
        assert_eq!(create.batch_rank(), None);
        assert_eq!(
            planned
                .iter()
                .map(|write| (write.kind, write.span.clone()))
                .collect::<Vec<_>>(),
            [(WriteKind::SchemaChanges, 0..2), (WriteKind::DatabaseChanges, 2..4)]
        );
        assert_eq!(writes(&[orders.clone(), orders], &[objects, suspended]), None);
    }

    #[test]
    fn a_write_refused_after_another_landed_says_what_landed() {
        let error = || CoreError::failed("server", "refused").into_info();
        let failed = || CatalogChangeOutcome::Failed { error: error() };

        assert_eq!(after_landed(failed(), 0), failed());
        assert_eq!(
            after_landed(failed(), 2),
            CatalogChangeOutcome::Unknown {
                error: error(),
                landed: 2
            }
        );
        assert_eq!(
            after_landed(
                CatalogChangeOutcome::Unknown {
                    error: error(),
                    landed: 1
                },
                2
            ),
            CatalogChangeOutcome::Unknown {
                error: error(),
                landed: 3
            }
        );
        assert_eq!(after_landed(CatalogChangeOutcome::Done, 2), CatalogChangeOutcome::Done);
    }

    #[test]
    fn a_database_names_itself_as_a_schema_with_no_table() {
        let drop = CatalogOperation::DropDatabase {
            name: "shop".to_owned(),
            force: false,
            cluster: None,
        };

        assert_eq!(drop.target(), TableRef::new(Some("shop".to_owned()), ""));
    }

    #[test]
    fn a_refusal_carries_the_code_the_app_words() {
        assert_eq!(
            build_error(BuildDdlError::Unsupported(ddl::DdlOperation::CreateSchema)).code(),
            "catalog.unsupported"
        );
        assert_eq!(
            build_error(BuildDdlError::InvalidOption {
                option: ddl::CatalogOption::Name,
                value: " ".to_owned(),
            })
            .code(),
            "catalog.invalid_name"
        );
    }
}
