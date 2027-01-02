use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};

use tablepro_core::ForeignKeyInfo;
use tablepro_core::column::ColumnDefault;
use tablepro_core::ddl::{
    BuildDdlError, ChangeReview, CharacterSet, DdlOperation, DdlPlan, DefaultRefusal, DestructiveChange, DraftColumn,
    DraftProblem, DraftTableOptions, DraftType, ForeignKeyDetails, PendingStructure, Permission, ReferentialAction,
    RefusalReason, SaveBlocker, StructureAbilities, TableChanges, TableDefinition, TableDraft, diff_table,
    parse_next_auto_increment,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{IndexInfo, IndexKey, TableRef};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, StatementAccess, TypeSyntaxError};
use tablepro_core::statement::SqlBuildError;
use tablepro_core::{
    CommitResolution, DriverError, ErrorCategory, SafeModeLevel, WriteAtomicity, WriteGate, WriteReport,
};
use tablepro_session::runtime::Tasks;
use tablepro_session::{OperationError, OperationKind, Session};

use crate::cancel_token::{CancelToken, token};
use crate::catalog::TableName;
use crate::error::{CoreError, ErrorInfo};
use crate::row_edits::{SaveGate, resolve_commit};
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

// A column as the table designer edits it. `type_text` and `default_text` are what the user typed; the core resolves
// them with the connection's dialect. `original_name` names the column this one started from, None for a new one.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DraftColumnInput {
    pub original_name: Option<String>,
    pub name: String,
    pub type_text: String,
    pub nullable: bool,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub default_text: String,
    pub comment: Option<String>,
    pub character_set: Option<String>,
    pub collation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum IndexKeyInput {
    Column { name: String, descending: bool },
    Expression { sql: String, descending: bool },
}

impl From<IndexKeyInput> for IndexKey {
    fn from(key: IndexKeyInput) -> Self {
        match key {
            IndexKeyInput::Column { name, descending } => Self::Column { name, descending },
            IndexKeyInput::Expression { sql, descending } => Self::Expression { sql, descending },
        }
    }
}

impl From<IndexKey> for IndexKeyInput {
    fn from(key: IndexKey) -> Self {
        match key {
            IndexKey::Column { name, descending } => Self::Column { name, descending },
            IndexKey::Expression { sql, descending } => Self::Expression { sql, descending },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct IndexInput {
    pub name: String,
    pub keys: Vec<IndexKeyInput>,
    pub unique: bool,
    pub primary: bool,
    pub predicate: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReferentialActionTag {
    NoAction,
    Restrict,
    Cascade,
    SetNull,
    SetDefault,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ForeignKeyInput {
    pub name: String,
    pub columns: Vec<String>,
    pub ref_schema: Option<String>,
    pub ref_table: String,
    pub ref_columns: Vec<String>,
    pub on_delete: Option<ReferentialActionTag>,
    pub on_update: Option<ReferentialActionTag>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TableOptionsInput {
    pub character_set: Option<String>,
    pub collation: Option<String>,
    pub converts_columns: bool,
    pub next_auto_increment: Option<u64>,
    // The Next Auto Increment field as typed, read against the draft's numbered column; None keeps
    // `next_auto_increment`.
    #[uniffi(default = None)]
    pub next_auto_increment_text: Option<String>,
}

// The whole draft the designer plans. For an existing table the app starts from `starting_draft` and edits it; for a
// new one it builds the columns from scratch.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TableDraftInput {
    pub schema: Option<String>,
    pub name: String,
    pub columns: Vec<DraftColumnInput>,
    pub indexes: Vec<IndexInput>,
    pub foreign_keys: Vec<ForeignKeyInput>,
    pub options: Option<TableOptionsInput>,
}

// A part of a save, or of a schema compare's script, that loses data or drops something it has to make again, named before it runs.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum DestructiveChangeTag {
    // Only a schema compare's script drops a table.
    DropTable {
        table: String,
    },
    // The rows are copied into a new table and the old one dropped. `recreated` names the objects made again.
    RebuildTable {
        recreated: Vec<String>,
        renumbers_rowids: bool,
    },
    DropColumn {
        column: String,
    },
    ChangeColumnType {
        column: String,
        from: String,
        to: String,
    },
    SetNotNull {
        column: String,
    },
    ConvertCharacterSet,
    ChangeColumnCharacterSet {
        column: String,
    },
    DropIndex {
        index: String,
    },
    DropForeignKey {
        key: String,
    },
}

// Why the engine refuses one change, which the app words beside the control it turns off.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RefusalTag {
    EngineUnsupported,
    // A sorting or partition key column, which only a table rebuild can change.
    KeyColumn,
    GeneratedColumn,
    IdentityColumn,
    NotAnInteger,
    // The engine numbers the column while it is the table's integer key.
    AlwaysNumbered,
    UnmodeledAttribute { attribute: String },
    ColumnInUse { users: Vec<String> },
    ReferencedByForeignKeys { keys: Vec<String> },
    UnreadableDefinition,
    // The login may not read the column's default, which restating the column would drop.
    UnseenDefault,
    ConflictingAttribute { attribute: String },
    NamesRenamedColumn { column: String },
    InsertedByPosition { triggers: Vec<String> },
    ColumnsConverted,
}

// Why the engine's parser does not read a typed type or default as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyntaxProblemTag {
    Empty,
    TooLong { max: u64 },
    Comment,
    Invalid,
    // A backslash, which the engine reads differently per session.
    SessionDependentBackslash,
}

// Why a draft cannot be saved as it stands, for the app to word. A plan carrying one is a preview only, with no
// statements when the engine could not write the draft at all.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SaveBlockerTag {
    // The draft itself is invalid; `code` is the DraftProblem's, `subject` the column, index or key it names, and
    // `used_by` what still uses a column the draft dropped.
    Draft {
        code: String,
        subject: Option<String>,
        used_by: Vec<String>,
    },
    // A column's typed default the engine's parser refused.
    UnparsedDefault {
        column: String,
    },
    // The typed Next Auto Increment is no whole number from 1 to `maximum`.
    InvalidNextAutoIncrement {
        maximum: u64,
    },
    // `operation` is the DdlOperation's code.
    Unsupported {
        operation: String,
    },
    Refused {
        column: String,
        operation: String,
        reason: RefusalTag,
    },
    InvalidType {
        column: String,
        problem: SyntaxProblemTag,
    },
    // An expression key or the predicate of a new index the engine's parser does not read as one expression.
    InvalidIndexExpression {
        index: String,
        problem: SyntaxProblemTag,
    },
    // A default that has no SQL form in this engine.
    UnwritableDefault {
        column: String,
    },
    // An existing column whose type the catalogue did not spell.
    MissingCatalogDeclaration {
        column: String,
    },
    UnsupportedReferentialAction {
        action: ReferentialActionTag,
    },
    // The server keeps no CREATE statement the rebuild needs.
    NoTableSource,
    // A view, trigger or index the rebuild makes again whose stored statement cannot run as it is.
    UnreplayableDependent {
        object: String,
    },
}

// One column's row: each change it takes, None where allowed, and how the typed type and default read.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ColumnAbilities {
    pub rename: Option<RefusalTag>,
    pub drop: Option<RefusalTag>,
    pub alter_type: Option<RefusalTag>,
    pub alter_nullability: Option<RefusalTag>,
    pub alter_default: Option<RefusalTag>,
    pub alter_primary_key: Option<RefusalTag>,
    pub alter_auto_increment: Option<RefusalTag>,
    pub alter_comment: Option<RefusalTag>,
    pub alter_collation: Option<RefusalTag>,
    // Whether the type holds text, the only kind a character set and collation apply to.
    pub takes_character_set: bool,
    pub type_problem: Option<SyntaxProblemTag>,
    pub default_problem: Option<SyntaxProblemTag>,
}

// What the designer may change in a draft, from the engine's DDL rules and the table as it was read.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DesignerAbilities {
    pub new_table: bool,
    pub add_column: bool,
    pub add_index: bool,
    pub add_foreign_key: bool,
    // One per draft column and per draft index, in the draft's order.
    pub columns: Vec<ColumnAbilities>,
    pub index_removals: Vec<Option<RefusalTag>>,
    pub foreign_key_removal: Option<RefusalTag>,
    pub expression_index_keys: bool,
    pub descending_index_keys: bool,
    pub partial_indexes: bool,
    // Whether a column's character set and collation are picked from the server's list.
    pub column_collations: bool,
    // Whether the table's character set, collation and next AUTO_INCREMENT can change.
    pub table_options: bool,
    // Whether the designer needs `character_sets`.
    pub character_sets: bool,
    pub column_comments: bool,
    pub column_defaults: bool,
    // Whether a column outside the primary key can refuse NULL.
    pub required_columns: bool,
    // Whether numbering stays on a column that leaves the primary key; where not, it goes off with the key.
    pub auto_increment_outside_primary_key: bool,
    // Whether the table keeps its columns in the order the draft lists them.
    pub declared_column_order: bool,
    pub referential_actions: Vec<ReferentialActionTag>,
    // What ON UPDATE takes: `referential_actions` but where an engine has no such clause.
    pub update_actions: Vec<ReferentialActionTag>,
    // Whether a foreign key can reference a table in another schema.
    pub references_other_schemas: bool,
    pub default_column_type: String,
    pub type_suggestions: Vec<String>,
    // The largest Next Auto Increment the draft's numbered column takes; None while the field has nothing to number.
    pub next_auto_increment_maximum: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CharacterSetRecord {
    pub name: String,
    // Always one of `collations`: the one a column naming only the set takes.
    pub default_collation: String,
    pub collations: Vec<String>,
}

// The statements a plan runs, what it loses, and whether it can be saved now.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TableDesignerPlan {
    // Names the plan to `run`, so a plan replaced since is never the one written.
    pub plan_id: u64,
    pub statements: Vec<String>,
    // The edits the action bar counts.
    pub operations: u64,
    pub destructive: Vec<DestructiveChangeTag>,
    // The name the tab follows once the save lands, when that differs from the one it shows now.
    pub saved_table_name: Option<String>,
    // Set when the draft cannot be saved; the plan is a preview only.
    pub blocked: Option<SaveBlockerTag>,
    // Confirm where Safe Mode asks, something is lost, or a failure halfway would leave part of the change applied.
    pub gate: SaveGate,
    // Whether the draft differs from the table as read, a typed value the draft could not hold included.
    pub has_changes: bool,
    // Whether the engine runs the statements one by one, so a failure leaves the ones before it applied.
    pub statement_by_statement: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum TableSaveOutcome {
    Done,
    // Nothing changed.
    Failed { error: Box<ErrorInfo> },
    // The change may have landed in part or in full.
    Unknown { error: Box<ErrorInfo> },
}

#[uniffi::export]
impl DatabaseSession {
    // Opens the designer for an existing table, read as the server defines it now; `table` None opens a new table in
    // `schema` (the connection's default schema when None).
    pub async fn open_table_designer(
        &self,
        table: Option<TableName>,
        schema: Option<String>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<TableDesigner>, CoreError> {
        let session = self.session().clone();
        let tasks = self.tasks().clone();
        let cancel = token(cancel);
        let ddl_writes = session_ddl_writes(&session);
        on_runtime(self.tasks(), async move {
            let original = match table {
                Some(table) => {
                    let table: TableRef = table.into();
                    let definition = session
                        .run_cancellable(OperationKind::Metadata, &cancel, |lease, options| {
                            let table = table.clone();
                            async move { Ok(lease.fetch_table_definition(&table, options).await?) }
                        })
                        .await?;
                    Some(definition)
                }
                None => None,
            };
            Ok(Arc::new(TableDesigner {
                session,
                tasks,
                original,
                new_schema: schema,
                ddl_writes,
                planned: Mutex::new(None),
                last: AtomicBool::new(false),
                next_id: Mutex::new(0),
            }))
        })
        .await
    }
}

// One table's designer: the table as it was read and the plan ready to run.
#[derive(uniffi::Object)]
pub struct TableDesigner {
    session: Arc<Session>,
    tasks: Tasks,
    original: Option<TableDefinition>,
    new_schema: Option<String>,
    ddl_writes: WriteAtomicity,
    planned: Mutex<Option<Planned>>,
    // Whether the ready plan has already run.
    last: AtomicBool,
    next_id: Mutex<u64>,
}

struct Planned {
    id: u64,
    pending: PendingStructure,
    // None when the engine could not write the draft, which then never runs.
    shown: Option<DdlPlan>,
    gate: SaveGate,
    access: StatementAccess,
    confirms: bool,
}

// The draft as the core reads it, with what the user typed that it could not hold.
struct ReadDraft {
    draft: TableDraft,
    // One per column, in order: why its typed default was refused.
    default_problems: Vec<Option<DefaultRefusal>>,
    unparsed: Vec<String>,
    // The maximum the typed Next Auto Increment missed.
    invalid_next: Option<u64>,
}

#[uniffi::export]
impl TableDesigner {
    // The draft the app starts from: the table's columns, indexes, keys and options as the server defines them, with
    // each column's type and default as text. Empty for a new table.
    pub fn starting_draft(&self) -> Result<TableDraftInput, CoreError> {
        let dialect = self.session.current_dialect().ok_or_else(not_connected)?;
        let (schema, name, draft) = match &self.original {
            Some(original) => {
                let draft = TableDraft::from_definition(original);
                (draft.table.schema.clone(), draft.table.name.clone(), Some(draft))
            }
            None => (self.new_schema.clone(), String::new(), None),
        };
        let draft = draft.unwrap_or_else(|| TableDraft::new(TableRef::new(schema.clone(), name.clone())));
        Ok(draft_record(&draft, &*dialect))
    }

    // Suggested column types the engine offers, for the type field's completion.
    pub fn type_suggestions(&self) -> Vec<String> {
        self.session
            .current_dialect()
            .and_then(|dialect| dialect.ddl().map(|ddl| ddl.type_suggestions().to_vec()))
            .unwrap_or_default()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    // What each row and section of the draft may change now. Cheap and read on every edit, since a column's abilities
    // follow its type and the key it is in.
    pub fn abilities(&self, draft: TableDraftInput) -> Result<DesignerAbilities, CoreError> {
        let dialect = self.session.current_dialect().ok_or_else(not_connected)?;
        let abilities = self.abilities_of(&*dialect);
        let read = self.read_draft(draft, &abilities);
        let capabilities = abilities.capabilities();
        let ddl = abilities.ddl();
        let columns = read
            .draft
            .columns
            .iter()
            .zip(&read.default_problems)
            .map(|(column, default_problem)| {
                let permissions = abilities.column(column);
                ColumnAbilities {
                    rename: refusal(&permissions.rename),
                    drop: refusal(&permissions.drop),
                    alter_type: refusal(&permissions.alter_type),
                    alter_nullability: refusal(&permissions.alter_nullability),
                    alter_default: refusal(&permissions.alter_default),
                    alter_primary_key: refusal(&permissions.alter_primary_key),
                    alter_auto_increment: refusal(&permissions.alter_auto_increment),
                    alter_comment: refusal(&permissions.alter_comment),
                    alter_collation: refusal(&permissions.alter_collation),
                    takes_character_set: abilities.takes_character_set(column),
                    type_problem: abilities.type_problem(column).map(type_problem_tag),
                    default_problem: default_problem.as_ref().map(default_problem_tag),
                }
            })
            .collect();
        Ok(DesignerAbilities {
            new_table: abilities.is_new_table(),
            add_column: abilities.can_add_column(),
            add_index: abilities.can_add_index(),
            add_foreign_key: abilities.can_add_foreign_key(),
            columns,
            index_removals: read
                .draft
                .indexes
                .iter()
                .map(|index| refusal(&abilities.remove_index(index)))
                .collect(),
            foreign_key_removal: refusal(&abilities.remove_foreign_key()),
            expression_index_keys: capabilities.expression_index_keys,
            descending_index_keys: capabilities.descending_index_keys,
            partial_indexes: capabilities.partial_indexes,
            column_collations: capabilities.column_collations,
            table_options: abilities.offers_table_options(),
            character_sets: abilities.offers_character_sets(),
            column_comments: capabilities.column_comments,
            column_defaults: capabilities.column_defaults,
            required_columns: capabilities.required_columns,
            auto_increment_outside_primary_key: capabilities.auto_increment_outside_primary_key,
            declared_column_order: capabilities.declared_column_order,
            referential_actions: ddl
                .map(|ddl| ddl.referential_actions().iter().copied().map(action_tag).collect())
                .unwrap_or_default(),
            update_actions: ddl
                .map(|ddl| ddl.update_actions().iter().copied().map(action_tag).collect())
                .unwrap_or_default(),
            references_other_schemas: ddl.is_some_and(|ddl| ddl.references_other_schemas()),
            default_column_type: abilities.default_column_type().to_owned(),
            type_suggestions: abilities
                .type_suggestions()
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            next_auto_increment_maximum: abilities
                .offers_table_options()
                .then(|| abilities.numbered_column_maximum(&read.draft))
                .flatten(),
        })
    }

    // Why the engine's parser does not read `text` as one expression, for an index's expression key or predicate as it is
    // typed; None where it does. The plan refuses the same text.
    pub fn expression_problem(&self, text: String) -> Result<Option<SyntaxProblemTag>, CoreError> {
        let dialect = self.session.current_dialect().ok_or_else(not_connected)?;
        Ok(dialect
            .parse_expression(&text)
            .err()
            .as_ref()
            .map(expression_problem_tag))
    }

    // The server's character sets with their collations, a read of its own: a table whose list cannot be read is
    // still edited, without the pickers.
    pub async fn character_sets(&self, cancel: Option<Arc<CancelToken>>) -> Result<Vec<CharacterSetRecord>, CoreError> {
        let session = self.session.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let sets: Vec<CharacterSet> = session
                .run_cancellable(OperationKind::Metadata, &cancel, |lease, options| async move {
                    Ok(lease.fetch_character_sets(options).await?)
                })
                .await?;
            Ok(sets
                .into_iter()
                .map(|set| CharacterSetRecord {
                    name: set.name,
                    default_collation: set.default_collation,
                    collations: set.collations,
                })
                .collect())
        })
        .await
    }

    // The statements the draft would run, planned at the session's Safe Mode level now, with what the save loses. A
    // draft that cannot be saved still returns its plan, with `blocked` saying why and the statements empty when the
    // engine could not write it.
    pub fn plan(&self, draft: TableDraftInput) -> Result<TableDesignerPlan, CoreError> {
        let dialect = self.session.current_dialect().ok_or_else(not_connected)?;
        let ddl = dialect
            .ddl()
            .ok_or_else(|| CoreError::failed("designer.unsupported", "the engine does not edit table structure"))?;
        let abilities = self.abilities_of(&*dialect);
        let read = self.read_draft(draft, &abilities);
        let invalid_next = read.invalid_next;
        let pending = self.pending(read);
        let (shown, review, build_blocker) = match pending.plan(ddl) {
            Ok(plan) => {
                let review = match pending.original {
                    Some(_) => ChangeReview::review(&pending.changes, &plan),
                    None => ChangeReview::create(&plan),
                };
                (Some(plan), Some(review), None)
            }
            Err(error) => (None, None, Some(refused_build(error, pending.operation()))),
        };
        // The draft is checked before the engine's plan, so a draft that cannot be written says why first.
        let blocked = pending
            .check()
            .err()
            .map(|blocker| blocker_tag(blocker, invalid_next))
            .or(build_blocker);
        let access = review.as_ref().map_or(StatementAccess::Write, access_of);
        let confirms = review
            .as_ref()
            .is_some_and(|review| review.requires_confirmation(self.ddl_writes));
        let gate = designer_gate(self.session.safe_mode(), access, self.session.read_only(), confirms);
        let id = {
            let mut next = self.next_id.lock().unwrap_or_else(PoisonError::into_inner);
            *next = next.wrapping_add(1);
            *next
        };
        let statements: Vec<String> = shown.as_ref().map(DdlPlan::script_statements).unwrap_or_default();
        let saved_table_name = pending.saved_table_name().filter(|name| {
            self.original
                .as_ref()
                .is_none_or(|original| original.table.name != *name)
        });
        let record = TableDesignerPlan {
            plan_id: id,
            statement_by_statement: self.ddl_writes == WriteAtomicity::StatementByStatement && statements.len() > 1,
            statements,
            operations: pending.change_count() as u64,
            destructive: review
                .as_ref()
                .map(|review| review.destructive.iter().map(destructive_tag).collect())
                .unwrap_or_default(),
            saved_table_name,
            blocked,
            gate,
            has_changes: pending.has_changes(),
        };
        *self.planned.lock().unwrap_or_else(PoisonError::into_inner) = Some(Planned {
            id,
            pending,
            shown,
            gate,
            access,
            confirms,
        });
        self.last.store(false, Ordering::Release);
        Ok(record)
    }

    // Runs the plan `plan_id` names, once, planned again on the connection that writes it. `confirmed` says the user
    // answered the gate's question. A draft that cannot be saved, another level than the one planned at, or another
    // plan refuses before anything is sent.
    pub async fn run(
        &self,
        plan_id: u64,
        confirmed: bool,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<TableSaveOutcome, CoreError> {
        let (pending, shown, gate, access, confirms) = {
            let planned = self.planned.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(planned) = planned.as_ref().filter(|planned| planned.id == plan_id) else {
                return Err(CoreError::failed("designer.not_planned", "no change is planned"));
            };
            if let Err(blocker) = planned.pending.check() {
                return Err(blocker_error(&blocker));
            }
            let Some(shown) = planned.shown.clone() else {
                return Err(CoreError::failed(
                    "designer.blocked",
                    "the engine cannot write the draft as it stands",
                ));
            };
            if !planned.pending.has_changes() {
                return Err(CoreError::failed(
                    "designer.nothing_to_save",
                    "the draft changes nothing",
                ));
            }
            match planned.gate {
                SaveGate::Refuse => {
                    return Err(CoreError::failed(
                        "edit.read_only_connection",
                        "the connection is read-only",
                    ));
                }
                SaveGate::Confirm if !confirmed => {
                    return Err(CoreError::failed(
                        "designer.not_confirmed",
                        "Safe Mode asks before this change and it was not answered",
                    ));
                }
                _ => {}
            }
            (
                planned.pending.clone(),
                shown,
                planned.gate,
                planned.access,
                planned.confirms,
            )
        };
        if designer_gate(self.session.safe_mode(), access, self.session.read_only(), confirms) != gate {
            return Err(safe_mode_changed());
        }
        if self.last.swap(true, Ordering::AcqRel) {
            return Err(CoreError::failed("designer.already_run", "this change already ran"));
        }
        let session = self.session.clone();
        let cancel = token(cancel);
        let target = pending.table();
        let kind = shown.kind;
        on_runtime(&self.tasks, async move {
            let gated = session.clone();
            let written = session
                .run_cancellable(OperationKind::Save(kind), &cancel, move |lease, options| {
                    let (pending, shown, gated, target) =
                        (pending.clone(), shown.clone(), gated.clone(), target.clone());
                    async move {
                        // Checked again on the lease, so a level saved while the change waited for it holds.
                        if designer_gate(gated.safe_mode(), access, gated.read_only(), confirms) != gate {
                            return Ok(Err(safe_mode_changed()));
                        }
                        let dialect = lease.dialect();
                        let ddl = dialect.ddl().ok_or(SqlBuildError::from(BuildDdlError::Unsupported(
                            tablepro_core::ddl::DdlOperation::AlterTable,
                        )))?;
                        let plan = pending.plan(ddl).map_err(SqlBuildError::from)?;
                        // A connection replaced since the plan can write other SQL than the user was shown.
                        if plan.sql() != shown.sql() {
                            return Ok(Err(CoreError::failed(
                                "designer.not_as_planned",
                                "the connection would run other statements than the ones planned",
                            )));
                        }
                        Ok(Ok(lease.write_batch(&plan.into_write_batch(target), options).await?))
                    }
                })
                .await;
            let written = match written {
                Ok(Err(refused)) => return Err(refused),
                Ok(Ok(report)) => Ok(report),
                Err(error) => Err(error),
            };
            let resolution = resolve_commit(&session, &written).await;
            let outcome = outcome(written, resolution);
            if !matches!(outcome, TableSaveOutcome::Failed { .. }) {
                session.invalidate_columns();
            }
            Ok(outcome)
        })
        .await
    }
}

impl TableDesigner {
    fn abilities_of<'a>(&'a self, dialect: &'a dyn SqlDialect) -> StructureAbilities<'a> {
        StructureAbilities::new(Some(dialect), self.original.as_ref(), self.original.is_none())
    }

    fn read_draft(&self, input: TableDraftInput, abilities: &StructureAbilities<'_>) -> ReadDraft {
        let original = self.original.as_ref();
        let mut default_problems = Vec::with_capacity(input.columns.len());
        let mut unparsed = Vec::new();
        let columns = input
            .columns
            .into_iter()
            .map(|column| {
                let (column, problem) = draft_column(column, original, abilities);
                if problem.is_some() {
                    unparsed.push(column.name.clone());
                }
                default_problems.push(problem);
                column
            })
            .collect();
        let typed_next = input
            .options
            .as_ref()
            .and_then(|options| options.next_auto_increment_text.clone());
        let mut draft = TableDraft {
            table: TableRef::new(input.schema, input.name),
            columns,
            indexes: input
                .indexes
                .into_iter()
                .map(|index| restored_index(index_info(index), original))
                .collect(),
            foreign_keys: input
                .foreign_keys
                .into_iter()
                .map(|key| restored_foreign_key(foreign_key_info(key), original))
                .collect(),
            key_order: original
                .map(|definition| {
                    definition
                        .primary_key_columns()
                        .into_iter()
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
            options: input.options.map(|options| DraftTableOptions {
                character_set: options.character_set,
                collation: options.collation,
                converts_columns: options.converts_columns,
                next_auto_increment: options.next_auto_increment,
                engine: None,
            }),
        };
        let invalid_next = typed_next.and_then(|text| read_next_auto_increment(&mut draft, &text, original, abilities));
        ReadDraft {
            draft,
            default_problems,
            unparsed,
            invalid_next,
        }
    }

    fn pending(&self, read: ReadDraft) -> PendingStructure {
        let changes = match &self.original {
            Some(original) => diff_table(original, &read.draft),
            None => TableChanges::default(),
        };
        PendingStructure {
            original: self.original.clone(),
            draft: read.draft,
            changes,
            unparsed_defaults: read.unparsed,
            invalid_auto_increment: read.invalid_next.is_some(),
        }
    }
}

// The typed Next Auto Increment goes into the draft when the numbered column takes it, as the Linux tab reads it;
// otherwise the table's own value stays. Returns the maximum it missed.
fn read_next_auto_increment(
    draft: &mut TableDraft,
    text: &str,
    original: Option<&TableDefinition>,
    abilities: &StructureAbilities<'_>,
) -> Option<u64> {
    let maximum = abilities.numbered_column_maximum(draft);
    let current = original
        .and_then(|definition| definition.options.as_ref())
        .and_then(|options| options.next_auto_increment);
    let options = draft.options.as_mut()?;
    let Some(maximum) = maximum else {
        options.next_auto_increment = current;
        return None;
    };
    match parse_next_auto_increment(text, maximum, current) {
        Ok(value) => {
            options.next_auto_increment = value.or(current);
            None
        }
        Err(invalid) => {
            options.next_auto_increment = current;
            Some(invalid.maximum)
        }
    }
}

fn draft_column(
    input: DraftColumnInput,
    original: Option<&TableDefinition>,
    abilities: &StructureAbilities<'_>,
) -> (DraftColumn, Option<DefaultRefusal>) {
    let started = input.original_name.as_ref().and_then(|name| {
        original
            .and_then(|original| original.columns.iter().find(|column| column.name() == name))
            .cloned()
    });
    // A type left as the catalogue spelled it is kept so the diff sees no change; typed text goes through the parser.
    let column_type = match &started {
        Some(original) if DraftType::Catalog(original.info.column_type.clone()).text() == input.type_text.trim() => {
            DraftType::Catalog(original.info.column_type.clone())
        }
        _ => DraftType::Typed(input.type_text.clone()),
    };
    let mut column = DraftColumn {
        original: started,
        name: input.name,
        column_type,
        nullable: input.nullable,
        primary_key: input.primary_key,
        auto_increment: input.auto_increment,
        default: ColumnDefault::None,
        comment: input.comment,
        character_set: input.character_set,
        collation: input.collation,
    };
    // The value the user typed is their edit still, so a refused one holds the save rather than dropping it unsaid.
    let problem = match abilities.parse_default(&column, &input.default_text) {
        Ok(default) => {
            column.default = default;
            None
        }
        Err(refusal) => Some(refusal),
    };
    (column, problem)
}

pub(crate) fn index_info(input: IndexInput) -> IndexInfo {
    IndexInfo {
        schema: None,
        name: input.name,
        keys: input.keys.into_iter().map(Into::into).collect(),
        unique: input.unique,
        primary: input.primary,
        predicate: input.predicate,
        definition: None,
        constraint: None,
    }
}

// The record carries no catalogue statement, so an index the draft kept as read takes the table's own back: the diff
// then sees no change, and a rebuild keeps its method, operator classes and storage.
fn restored_index(index: IndexInfo, original: Option<&TableDefinition>) -> IndexInfo {
    original
        .and_then(|definition| {
            definition.indexes.iter().find(|known| {
                known.name == index.name
                    && known.keys == index.keys
                    && known.unique == index.unique
                    && known.primary == index.primary
                    && known.predicate == index.predicate
            })
        })
        .cloned()
        .unwrap_or(index)
}

pub(crate) fn foreign_key_info(input: ForeignKeyInput) -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: input.name,
        columns: input.columns,
        ref_schema: input.ref_schema,
        ref_table: input.ref_table,
        ref_columns: input.ref_columns,
        on_delete: input.on_delete.map(referential_action),
        on_update: input.on_update.map(referential_action),
        details: ForeignKeyDetails::NONE,
    }
}

// As `restored_index`: the record does not carry when a key is checked or whether the server named it. An edited key
// keeps both.
fn restored_foreign_key(key: ForeignKeyInfo, original: Option<&TableDefinition>) -> ForeignKeyInfo {
    let known = original.and_then(|definition| definition.foreign_keys.iter().find(|known| known.name == key.name));
    ForeignKeyInfo {
        details: known.map(|known| known.details.clone()).unwrap_or_default(),
        ..key
    }
}

fn referential_action(action: ReferentialActionTag) -> ReferentialAction {
    match action {
        ReferentialActionTag::NoAction => ReferentialAction::NoAction,
        ReferentialActionTag::Restrict => ReferentialAction::Restrict,
        ReferentialActionTag::Cascade => ReferentialAction::Cascade,
        ReferentialActionTag::SetNull => ReferentialAction::SetNull,
        ReferentialActionTag::SetDefault => ReferentialAction::SetDefault,
    }
}

// The draft as records for the app, each column's type and default as the text the user edits.
fn draft_record(draft: &TableDraft, dialect: &dyn SqlDialect) -> TableDraftInput {
    let abilities = StructureAbilities::new(Some(dialect), None, false);
    TableDraftInput {
        schema: draft.table.schema.clone(),
        name: draft.table.name.clone(),
        columns: draft
            .columns
            .iter()
            .map(|column| column_record(column, &abilities))
            .collect(),
        indexes: draft.indexes.iter().map(index_record).collect(),
        foreign_keys: draft.foreign_keys.iter().map(foreign_key_record).collect(),
        options: draft.options.as_ref().map(|options| TableOptionsInput {
            character_set: options.character_set.clone(),
            collation: options.collation.clone(),
            converts_columns: options.converts_columns,
            next_auto_increment: options.next_auto_increment,
            next_auto_increment_text: None,
        }),
    }
}

fn column_record(column: &DraftColumn, abilities: &StructureAbilities<'_>) -> DraftColumnInput {
    DraftColumnInput {
        original_name: column.original_name().map(str::to_owned),
        name: column.name.clone(),
        type_text: column.column_type.text().to_owned(),
        nullable: column.nullable,
        primary_key: column.primary_key,
        auto_increment: column.auto_increment,
        default_text: abilities.default_text(column),
        comment: column.comment.clone(),
        character_set: column.character_set.clone(),
        collation: column.collation.clone(),
    }
}

fn index_record(index: &IndexInfo) -> IndexInput {
    IndexInput {
        name: index.name.clone(),
        keys: index
            .keys
            .iter()
            .map(|key| match key {
                IndexKey::Column { name, descending } => IndexKeyInput::Column {
                    name: name.clone(),
                    descending: *descending,
                },
                IndexKey::Expression { sql, descending } => IndexKeyInput::Expression {
                    sql: sql.clone(),
                    descending: *descending,
                },
            })
            .collect(),
        unique: index.unique,
        primary: index.primary,
        predicate: index.predicate.clone(),
    }
}

fn foreign_key_record(key: &ForeignKeyInfo) -> ForeignKeyInput {
    ForeignKeyInput {
        name: key.name.clone(),
        columns: key.columns.clone(),
        ref_schema: key.ref_schema.clone(),
        ref_table: key.ref_table.clone(),
        ref_columns: key.ref_columns.clone(),
        on_delete: key.on_delete.map(action_tag),
        on_update: key.on_update.map(action_tag),
    }
}

fn action_tag(action: ReferentialAction) -> ReferentialActionTag {
    match action {
        ReferentialAction::NoAction => ReferentialActionTag::NoAction,
        ReferentialAction::Restrict => ReferentialActionTag::Restrict,
        ReferentialAction::Cascade => ReferentialActionTag::Cascade,
        ReferentialAction::SetNull => ReferentialActionTag::SetNull,
        ReferentialAction::SetDefault => ReferentialActionTag::SetDefault,
    }
}

fn refusal(permission: &Permission) -> Option<RefusalTag> {
    permission.refusal().map(refusal_tag)
}

fn refusal_tag(reason: &RefusalReason) -> RefusalTag {
    match reason {
        RefusalReason::EngineUnsupported => RefusalTag::EngineUnsupported,
        RefusalReason::KeyColumn => RefusalTag::KeyColumn,
        RefusalReason::GeneratedColumn => RefusalTag::GeneratedColumn,
        RefusalReason::IdentityColumn => RefusalTag::IdentityColumn,
        RefusalReason::NotAnInteger => RefusalTag::NotAnInteger,
        RefusalReason::AlwaysNumbered => RefusalTag::AlwaysNumbered,
        RefusalReason::UnmodeledAttribute(attribute) => RefusalTag::UnmodeledAttribute {
            attribute: attribute.clone(),
        },
        RefusalReason::ColumnInUse(users) => RefusalTag::ColumnInUse { users: users.clone() },
        RefusalReason::ReferencedByForeignKeys(keys) => RefusalTag::ReferencedByForeignKeys { keys: keys.clone() },
        RefusalReason::UnreadableDefinition => RefusalTag::UnreadableDefinition,
        RefusalReason::UnseenDefault => RefusalTag::UnseenDefault,
        RefusalReason::ConflictingAttribute(attribute) => RefusalTag::ConflictingAttribute {
            attribute: attribute.clone(),
        },
        RefusalReason::NamesRenamedColumn(column) => RefusalTag::NamesRenamedColumn { column: column.clone() },
        RefusalReason::InsertedByPosition(triggers) => RefusalTag::InsertedByPosition {
            triggers: triggers.clone(),
        },
        RefusalReason::ColumnsConverted => RefusalTag::ColumnsConverted,
    }
}

fn type_problem_tag(error: TypeSyntaxError) -> SyntaxProblemTag {
    match error {
        TypeSyntaxError::Empty => SyntaxProblemTag::Empty,
        TypeSyntaxError::TooLong { max } => SyntaxProblemTag::TooLong { max: max as u64 },
        TypeSyntaxError::Comment => SyntaxProblemTag::Comment,
        TypeSyntaxError::DoesNotEndCleanly => SyntaxProblemTag::Invalid,
        TypeSyntaxError::Invalid => SyntaxProblemTag::Invalid,
        TypeSyntaxError::SessionDependentBackslash => SyntaxProblemTag::SessionDependentBackslash,
    }
}

fn expression_problem_tag(error: &ExpressionSyntaxError) -> SyntaxProblemTag {
    match error {
        ExpressionSyntaxError::Empty => SyntaxProblemTag::Empty,
        ExpressionSyntaxError::TooLong { max } => SyntaxProblemTag::TooLong { max: *max as u64 },
        ExpressionSyntaxError::Comment => SyntaxProblemTag::Comment,
        ExpressionSyntaxError::DoesNotEndCleanly => SyntaxProblemTag::Invalid,
        ExpressionSyntaxError::Invalid => SyntaxProblemTag::Invalid,
        ExpressionSyntaxError::SessionDependentBackslash => SyntaxProblemTag::SessionDependentBackslash,
    }
}

fn default_problem_tag(refusal: &DefaultRefusal) -> SyntaxProblemTag {
    match refusal {
        DefaultRefusal::Syntax(error) => expression_problem_tag(error),
        // The designer reads with the session's dialect, so this is a session that lost it meanwhile.
        DefaultRefusal::NotConnected => SyntaxProblemTag::Invalid,
    }
}

pub(crate) fn session_ddl_writes(session: &Session) -> WriteAtomicity {
    let ddl_writes = crate::drivers::registry()
        .iter()
        .find(|driver| driver.id() == session.metadata().driver_id)
        .map_or(WriteAtomicity::StatementByStatement, |driver| {
            driver.capabilities().ddl_writes
        });
    // The server knows better where a product answers another one's driver, as CockroachDB does PostgreSQL's.
    session
        .current_dialect()
        .and_then(|dialect| Some(dialect.ddl()?.ddl_writes(ddl_writes)))
        .unwrap_or(ddl_writes)
}

pub(crate) fn destructive_tag(change: &DestructiveChange) -> DestructiveChangeTag {
    match change {
        DestructiveChange::DropTable { table } => DestructiveChangeTag::DropTable { table: table.clone() },
        DestructiveChange::RebuildTable(rebuild) => DestructiveChangeTag::RebuildTable {
            recreated: rebuild.recreated.iter().map(|object| object.name.clone()).collect(),
            renumbers_rowids: rebuild.renumbers_rowids,
        },
        DestructiveChange::DropColumn { column } => DestructiveChangeTag::DropColumn { column: column.clone() },
        DestructiveChange::ChangeColumnType { column, from, to } => DestructiveChangeTag::ChangeColumnType {
            column: column.clone(),
            from: from.clone(),
            to: to.clone(),
        },
        DestructiveChange::SetNotNull { column } => DestructiveChangeTag::SetNotNull { column: column.clone() },
        DestructiveChange::ConvertCharacterSet => DestructiveChangeTag::ConvertCharacterSet,
        DestructiveChange::ChangeColumnCharacterSet { column } => {
            DestructiveChangeTag::ChangeColumnCharacterSet { column: column.clone() }
        }
        DestructiveChange::DropIndex { index } => DestructiveChangeTag::DropIndex { index: index.clone() },
        DestructiveChange::DropForeignKey { key } => DestructiveChangeTag::DropForeignKey { key: key.clone() },
    }
}

fn draft_tag(problem: &DraftProblem) -> SaveBlockerTag {
    let (subject, used_by) = match problem {
        DraftProblem::DuplicateColumnName(name)
        | DraftProblem::EmptyColumnType(name)
        | DraftProblem::NullablePrimaryKey(name)
        | DraftProblem::IndexWithoutKeys(name)
        | DraftProblem::ForeignKeyColumnMismatch(name)
        | DraftProblem::NameTooLong(name) => (Some(name.clone()), Vec::new()),
        DraftProblem::ColumnInUse { column, used_by } => (Some(column.clone()), used_by.clone()),
        DraftProblem::EmptyTableName
        | DraftProblem::NoColumns
        | DraftProblem::EmptyColumnName
        | DraftProblem::NoPrimaryKey
        | DraftProblem::EmptyIndexName
        | DraftProblem::EmptyForeignKeyName => (None, Vec::new()),
    };
    SaveBlockerTag::Draft {
        code: problem.code().to_owned(),
        subject,
        used_by,
    }
}

pub(crate) fn blocker_tag(blocker: SaveBlocker, invalid_next: Option<u64>) -> SaveBlockerTag {
    match blocker {
        SaveBlocker::Draft(problem) => draft_tag(&problem),
        SaveBlocker::UnparsedDefault(column) => SaveBlockerTag::UnparsedDefault { column },
        SaveBlocker::InvalidAutoIncrement => SaveBlockerTag::InvalidNextAutoIncrement {
            maximum: invalid_next.unwrap_or(u64::MAX),
        },
    }
}

// What the engine refused while writing the draft, worded by the app as the draft's other problems are.
pub(crate) fn refused_build(error: BuildDdlError, operation: DdlOperation) -> SaveBlockerTag {
    match error {
        BuildDdlError::Draft(problem) => draft_tag(&problem),
        BuildDdlError::Unsupported(operation) => SaveBlockerTag::Unsupported {
            operation: operation.code().to_owned(),
        },
        BuildDdlError::Refused {
            column,
            operation,
            reason,
        } => SaveBlockerTag::Refused {
            column,
            operation: operation.code().to_owned(),
            reason: refusal_tag(&reason),
        },
        BuildDdlError::InvalidType { column, error } => SaveBlockerTag::InvalidType {
            column,
            problem: type_problem_tag(error),
        },
        BuildDdlError::InvalidIndexExpression { index, error } => SaveBlockerTag::InvalidIndexExpression {
            index,
            problem: expression_problem_tag(&error),
        },
        BuildDdlError::Literal { column, .. } => SaveBlockerTag::UnwritableDefault { column },
        BuildDdlError::MissingCatalogDeclaration(column) => SaveBlockerTag::MissingCatalogDeclaration { column },
        BuildDdlError::ReferentialAction(action) => SaveBlockerTag::UnsupportedReferentialAction {
            action: action_tag(action),
        },
        BuildDdlError::NoTableSource => SaveBlockerTag::NoTableSource,
        BuildDdlError::UnreplayableDependent(object) => SaveBlockerTag::UnreplayableDependent { object },
        // Neither comes from a table's plan: a review check, a schema or database option, or a maintenance option.
        BuildDdlError::NotAsReviewed
        | BuildDdlError::InvalidOption { .. }
        | BuildDdlError::InvalidMaintenanceOption { .. } => SaveBlockerTag::Unsupported {
            operation: operation.code().to_owned(),
        },
    }
}

fn blocker_error(blocker: &SaveBlocker) -> CoreError {
    match blocker {
        SaveBlocker::Draft(problem) => CoreError::failed(problem.code(), "the draft cannot be saved as it stands"),
        SaveBlocker::UnparsedDefault(column) => CoreError::failed(
            "designer.unparsed_default",
            format!("the default for {column} is not a value the column takes"),
        ),
        SaveBlocker::InvalidAutoIncrement => {
            CoreError::failed("ddl.invalid_auto_increment", "the next auto-increment is not a value")
        }
    }
}

// A structure change that drops or loses something asks at every level but Read-only; one that only adds asks where
// Safe Mode asks before every write.
fn access_of(review: &ChangeReview) -> StatementAccess {
    match review.destructive.is_empty() {
        true => StatementAccess::Write,
        false => StatementAccess::Destructive,
    }
}

// `confirms` is the review's own question: something is lost, or a failure halfway leaves part of it applied.
fn designer_gate(level: SafeModeLevel, access: StatementAccess, read_only: bool, confirms: bool) -> SaveGate {
    if read_only {
        return SaveGate::Refuse;
    }
    match level.gate(access) {
        WriteGate::Run if confirms => SaveGate::Confirm,
        WriteGate::Run => SaveGate::Run,
        WriteGate::Confirm => SaveGate::Confirm,
        WriteGate::Refuse => SaveGate::Refuse,
    }
}

// What the server holds now decides, as a row save reads it.
fn outcome(
    written: Result<WriteReport, OperationError>,
    resolution: Option<Result<CommitResolution, OperationError>>,
) -> TableSaveOutcome {
    let error = match written {
        Ok(_) => return TableSaveOutcome::Done,
        Err(error) => error,
    };
    let info = || CoreError::from(&error).into_info();
    match &error {
        OperationError::Driver(DriverError::CommitOutcomeUnknown { .. }) => match resolution {
            Some(Ok(CommitResolution::Applied)) => TableSaveOutcome::Done,
            Some(Ok(CommitResolution::NotApplied)) => TableSaveOutcome::Failed { error: info() },
            _ => TableSaveOutcome::Unknown { error: info() },
        },
        OperationError::Driver(DriverError::PartiallyApplied { .. }) => TableSaveOutcome::Unknown { error: info() },
        OperationError::Driver(driver)
            if matches!(
                driver.category(),
                ErrorCategory::Interrupted | ErrorCategory::Timeout | ErrorCategory::ConnectionLost
            ) =>
        {
            TableSaveOutcome::Unknown { error: info() }
        }
        OperationError::Cancelled | OperationError::Panicked(_) | OperationError::Closed => {
            TableSaveOutcome::Unknown { error: info() }
        }
        _ => TableSaveOutcome::Failed { error: info() },
    }
}

fn safe_mode_changed() -> CoreError {
    CoreError::failed(
        "designer.safe_mode_changed",
        "the connection's Safe Mode changed after the change was planned",
    )
}

fn not_connected() -> CoreError {
    CoreError::failed("ffi.not_connected", "the session has no connection")
}

impl std::fmt::Debug for TableDesigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TableDesigner")
            .field("original", &self.original.as_ref().map(|original| &original.table))
            .finish_non_exhaustive()
    }
}
