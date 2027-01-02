use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::admin::PrincipalManagement;
use crate::call_options::CallOptions;
use crate::catalog_details::CatalogDetails;
use crate::column::ColumnInfo;
use crate::commit::{CommitResolution, CommitToken};
use crate::connection_warning::ConnectionWarning;
use crate::ddl::{CharacterSet, DatabaseChoices, InboundForeignKey, OutboundForeignKey, TableDefinition};
use crate::debug::RoutineDebugger;
use crate::dialect::SqlDialect;
use crate::dump::{DumpCatalog, DumpScope, TableScript};
use crate::editor_session::{EditorSession, EditorSessionOptions};
use crate::error::DriverError;
use crate::foreign_key_info::ForeignKeyInfo;
use crate::keyspace::{KeyListing, KeyPage, KeyScan, KeyWindow};
use crate::link_watch::LinkState;
use crate::meta::{
    IndexInfo, ObjectDefinition, ObjectInfo, ObjectScope, RowIdentity, SchemaInfo, TableEstimate, TableInfo, TableRef,
    TableStorage,
};
use crate::query_result::{QueryResult, QueryResultSink};
use crate::read_statement::ReadStatement;
use crate::result_sink::ResultSink;
use crate::row_limit::RowLimit;
use crate::server_info::ServerInfo;
use crate::server_page::{ServerPage, ServerPageRequest};
use crate::statement::Statement;
use crate::stream_summary::StreamSummary;
use crate::unsupported_feature::UnsupportedFeature;
use crate::write_batch::WriteBatch;
use crate::write_report::WriteReport;

/// A workspace's link to one server: the pool behind the sidebar, the
/// grid and every save.
///
/// Each call runs on a task the connection owns, not on the caller's
/// future, so dropping the caller cancels the call instead of leaving
/// the server working for nobody (`OwnedCalls`). A call returns within
/// its deadline plus the liveness policy's cancel grace.
#[async_trait]
pub trait Connection: Send + Sync {
    fn server_info(&self) -> &ServerInfo;

    // Users, roles and grants, where the driver manages them.
    fn principals(&self) -> Option<&dyn PrincipalManagement> {
        None
    }

    /// Built from the server version at connect, so generated SQL
    /// matches what this server accepts.
    fn dialect(&self) -> Arc<dyn SqlDialect>;

    fn read_only(&self) -> bool;

    // The database the connection opened in where its driver picked one the request left out, which a client
    // started for the session must open too. None where the server alone decides.
    fn default_database(&self) -> Option<&str> {
        None
    }

    /// What the user should know about how the connection opened.
    fn warnings(&self) -> Vec<ConnectionWarning> {
        Vec::new()
    }

    /// None on a driver that cannot debug routines, so a menu can ask
    /// without a call.
    fn routine_debugger(&self) -> Option<&dyn RoutineDebugger> {
        None
    }

    fn link_state(&self) -> LinkState;

    /// Resolves once the link is lost, for a monitor that waits on it
    /// without holding the connection busy.
    fn lost(&self) -> WaitForCancellationFutureOwned;

    fn catalog_details(&self) -> Option<&dyn CatalogDetails> {
        None
    }

    /// Whether the server answers. Never waits for a pool slot: a busy
    /// pool is not a dead server, so with every slot taken the probe
    /// opens a connection of its own.
    async fn probe(&self, options: CallOptions) -> Result<(), DriverError>;

    async fn list_schemas(&self, options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError>;

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError>;

    /// Whether `list_objects` shows every table of the scope, even one
    /// the login may not read. False where the server leaves that open.
    async fn lists_every_table(&self, _scope: &ObjectScope, _options: CallOptions) -> Result<bool, DriverError> {
        Ok(false)
    }

    /// Whether `fetch_table_definition` leaves out parts of the table
    /// because the login may not see them, such as a column's default.
    /// Asked where `lists_every_table` is false, and true where the
    /// driver cannot tell.
    async fn hides_parts_of(&self, _table: &TableRef, _options: CallOptions) -> Result<bool, DriverError> {
        Ok(true)
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError>;

    async fn fetch_indexes(&self, table: &TableRef, options: CallOptions) -> Result<Vec<IndexInfo>, DriverError>;

    async fn fetch_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<ForeignKeyInfo>, DriverError>;

    /// The table's own foreign keys as `fetch_foreign_keys` lists them,
    /// each with whether its two sides compare alike.
    async fn fetch_outbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<OutboundForeignKey>, DriverError>;

    /// The foreign keys of other tables that point at this one, as
    /// `fetch_table_definition` lists them, without the rest of the
    /// definition.
    async fn fetch_inbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<InboundForeignKey>, DriverError>;

    /// The table as structure changes plan against it, read in one call
    /// so its columns, keys and dependents come from the same moment.
    async fn fetch_table_definition(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<TableDefinition, DriverError>;

    /// The character sets the server offers, each with its collations,
    /// for the structure tab's pickers. The list is the server's, not one
    /// table's, and is a read of its own: a failure leaves the definition
    /// as it was read.
    async fn fetch_character_sets(&self, _options: CallOptions) -> Result<Vec<CharacterSet>, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::CharacterSets,
        })
    }

    /// Every overload of a routine's name, one after another, where the
    /// engine lets a name have several. `None` when the object is gone or
    /// the login cannot read its text, which servers do not tell apart.
    async fn fetch_object_definition(
        &self,
        _object: &ObjectInfo,
        _options: CallOptions,
    ) -> Result<Option<ObjectDefinition>, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::ObjectDefinitions,
        })
    }

    /// What the server offers for a new database's options, for the New
    /// Database dialog's pickers.
    async fn fetch_database_choices(&self, _options: CallOptions) -> Result<DatabaseChoices, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::DatabaseOptions,
        })
    }

    /// What a dump of `scope` writes: each object's SQL in the server's
    /// own text where the engine keeps one, and the tables whose rows go
    /// in. Read as one operation, so it has the call's whole deadline.
    async fn read_dump_catalog(&self, _scope: &DumpScope, _options: CallOptions) -> Result<DumpCatalog, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::SqlDump,
        })
    }

    // None for what no file can carry: no table of that name, or one of a kind a dump leaves out. A table the script would
    // change or leave a part of out is an error, so nobody takes it for whole.
    async fn fetch_table_script(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Option<TableScript>, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::SqlDump,
        })
    }

    // Any object but a table, the same way, with its indexes and comments in `after_rows`. An error where the engine's
    // client would run a line of it as a command.
    async fn fetch_object_script(
        &self,
        _object: &ObjectInfo,
        _options: CallOptions,
    ) -> Result<Option<TableScript>, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::SqlDump,
        })
    }

    /// Copy the whole database, as it is at one moment, into the file at
    /// `destination`, which is replaced once the copy is complete and
    /// untouched otherwise. An encrypted database stays encrypted with the
    /// same key. A destination this app has open, the database itself
    /// included, is `FileIo` with `ErrorKind::ResourceBusy`. Offered where
    /// `FileFormat::backs_up_to_file` is set.
    async fn backup_to_file(&self, _destination: &Path, _options: CallOptions) -> Result<(), DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::FileBackup,
        })
    }

    /// Replace everything in the database with what the backup at
    /// `source` holds, in one transaction: a failure or a stop leaves the
    /// database as it was. An encrypted database takes only a backup with
    /// its own key. The database itself as `source` is `FileIo` with
    /// `ErrorKind::ResourceBusy`. Offered where
    /// `FileFormat::backs_up_to_file` is set.
    async fn restore_from_file(&self, _source: &Path, _options: CallOptions) -> Result<(), DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::FileRestore,
        })
    }

    /// The server's databases the login can open, the connection's own
    /// marked as the default and the engine's own as system.
    async fn list_databases(&self, _options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::DatabaseSwitching,
        })
    }

    async fn row_identity(&self, table: &TableRef, options: CallOptions) -> Result<RowIdentity, DriverError>;

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError>;

    /// The table's comment and size, as far as the engine keeps them. An
    /// engine that keeps neither says nothing rather than failing, so a
    /// caller shows what there is.
    async fn table_info(&self, _table: &TableRef, _options: CallOptions) -> Result<TableInfo, DriverError> {
        Ok(TableInfo::default())
    }

    /// How `table` keeps its rows, resolved as the engine resolves the
    /// name: an unqualified one in the session's search order. A table
    /// the engine does not find, or an engine with no storage that limits
    /// a column's type, says nothing.
    async fn table_storage(&self, _table: &TableRef, _options: CallOptions) -> Result<TableStorage, DriverError> {
        Ok(TableStorage::default())
    }

    /// Run a generated read and keep at most `limit` rows, marking the
    /// result truncated when there were more.
    async fn query_bound(
        &self,
        statement: &Statement,
        limit: RowLimit,
        options: CallOptions,
    ) -> Result<QueryResult, DriverError> {
        let mut rows = QueryResultSink::default();
        self.stream_bound(statement, limit, &mut rows, options).await?;
        Ok(rows.into_result())
    }

    /// `query_bound` a batch at a time: `ResultSetStarted`, `Rows` as
    /// they are decoded, then `ResultSetFinished`, whose truncation is
    /// `ReadPastLimit` when the read had more than `limit` rows. Each
    /// batch is accepted before the next is read, so the sink bounds what
    /// a page of large values keeps. A sink that is gone ends the read
    /// with `DriverError::Cancelled`.
    async fn stream_bound(
        &self,
        statement: &Statement,
        limit: RowLimit,
        sink: &mut dyn ResultSink,
        options: CallOptions,
    ) -> Result<(), DriverError>;

    /// Read one page of a generated read the server pages itself, on an
    /// engine whose dialect says it does (`TablePaging::ServerState`).
    async fn query_server_page(
        &self,
        _statement: &Statement,
        _request: ServerPageRequest,
        _options: CallOptions,
    ) -> Result<ServerPage, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::ServerPaging,
        })
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError>;

    /// Stream every row of a read into `sink`, with no row limit.
    ///
    /// It runs on a connection of its own, never a pool slot, because an
    /// export can take minutes. The read is held read-only by the engine
    /// for its whole length, so user SQL that tries to write fails with
    /// a `ReadOnly` error. Each result set arrives as `ResultSetStarted`,
    /// then `Rows`, then `ResultSetFinished`, and each event is accepted
    /// before the next rows are read.
    async fn stream_read(
        &self,
        read: &ReadStatement,
        sink: Box<dyn ResultSink>,
        options: CallOptions,
    ) -> Result<StreamSummary, DriverError>;

    /// Apply a save. On an engine that cannot suspend foreign keys, a
    /// batch that asks for it fails before anything is sent.
    async fn write_batch(&self, batch: &WriteBatch, options: CallOptions) -> Result<WriteReport, DriverError>;

    /// Ask the server what became of a write whose commit was sent and
    /// never answered. A commit the engine keeps no record of is
    /// `Unresolvable`, and an engine whose `commit_resolution` is
    /// `Unavailable` keeps a record of none: neither is an error.
    async fn resolve_commit(&self, token: &CommitToken, options: CallOptions) -> Result<CommitResolution, DriverError>;

    /// Open an editor tab's own connection. It outlives this one: the
    /// tab owns it, and closing the workspace does not close it.
    async fn open_editor_session(
        &self,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, DriverError>;

    /// Stop every call and release the pool. Safe to call more than
    /// once, and it never closes an editor session.
    async fn close(&self) -> Result<(), DriverError>;

    /// A key-value engine's keys: those matching the scan's pattern, up to
    /// its limit, read in steps that never hold the server for long. A
    /// relational engine keeps this default.
    async fn scan_keys(&self, _scan: &KeyScan, _options: CallOptions) -> Result<KeyListing, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::Keys,
        })
    }

    /// One window of a key's value, or `None` when the key does not
    /// exist. `key` is the name `scan_keys` listed.
    async fn read_key(
        &self,
        _key: &str,
        _window: &KeyWindow,
        _options: CallOptions,
    ) -> Result<Option<KeyPage>, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::Keys,
        })
    }
}
