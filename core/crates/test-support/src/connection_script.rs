use std::sync::Arc;

use tablepro_core::ddl::{CharacterSet, DatabaseChoices, InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::keyspace::{KeyListing, KeyPage};
use tablepro_core::meta::{ObjectDefinition, ObjectInfo, RowIdentity, SchemaInfo, TableEstimate, TableStorage};
use tablepro_core::{
    ColumnInfo, CommitResolution, ConnectionWarning, DriverError, EditorSession, ForeignKeyInfo, IndexInfo,
    QueryResult, ResultEvent, ServerInfo, WriteReport,
};

use crate::{CloseBehaviour, FakeDialect, FakeReply, Replies, StreamEnd};

/// Everything a `FakeConnection` answers, set up before the code under
/// test gets the connection.
///
/// Each call that has no scripted answer fails with a protocol error
/// naming the method, so a test that forgot one fails rather than
/// hanging.
#[derive(Debug, Clone)]
pub struct ConnectionScript {
    pub server_info: ServerInfo,
    pub dialect: Arc<dyn SqlDialect>,
    pub read_only: bool,
    // What `default_database` answers, as a driver that picks one the request left out.
    pub default_database: Option<String>,
    pub warnings: Vec<ConnectionWarning>,
    pub close: CloseBehaviour,
    pub probe: Replies<FakeReply<()>>,
    pub list_schemas: Replies<FakeReply<Vec<SchemaInfo>>>,
    pub list_databases: Replies<FakeReply<Vec<SchemaInfo>>>,
    pub list_objects: Replies<FakeReply<Vec<ObjectInfo>>>,
    /// What `lists_every_table` answers.
    pub lists_every_table: Result<bool, DriverError>,
    /// What `hides_parts_of` answers.
    pub hides_parts: Result<bool, DriverError>,
    pub fetch_columns: Replies<FakeReply<Vec<ColumnInfo>>>,
    pub fetch_indexes: Replies<FakeReply<Vec<IndexInfo>>>,
    pub fetch_foreign_keys: Replies<FakeReply<Vec<ForeignKeyInfo>>>,
    pub fetch_outbound_foreign_keys: Replies<FakeReply<Vec<OutboundForeignKey>>>,
    pub fetch_inbound_foreign_keys: Replies<FakeReply<Vec<InboundForeignKey>>>,
    pub fetch_table_definition: Replies<FakeReply<TableDefinition>>,
    pub fetch_character_sets: Replies<FakeReply<Vec<CharacterSet>>>,
    pub fetch_database_choices: Replies<FakeReply<DatabaseChoices>>,
    /// Keyed by the object's name.
    pub fetch_object_definition: Replies<FakeReply<Option<ObjectDefinition>>>,
    pub row_identity: Replies<FakeReply<RowIdentity>>,
    pub table_estimate: Replies<FakeReply<TableEstimate>>,
    pub table_storage: Replies<FakeReply<TableStorage>>,
    /// The read `stream_bound` sends, and so what `query_bound` returns.
    pub query_bound: Replies<FakeReply<QueryResult>>,
    pub count_rows: Replies<FakeReply<u64>>,
    /// The events each read sends to its sink, in order.
    pub stream_read: Replies<FakeReply<Vec<ResultEvent>>>,
    /// How each read ends once its events are sent.
    pub stream_end: StreamEnd,
    pub backup_to_file: Replies<FakeReply<()>>,
    pub write_batch: Replies<FakeReply<WriteReport>>,
    pub resolve_commit: Replies<FakeReply<CommitResolution>>,
    pub open_editor_session: Replies<FakeReply<Arc<dyn EditorSession>>>,
    /// Keyed by the pattern asked for, `None` for every key.
    pub scan_keys: Replies<FakeReply<KeyListing>>,
    /// Keyed by the key's name.
    pub read_key: Replies<FakeReply<Option<KeyPage>>>,
}

impl Default for ConnectionScript {
    fn default() -> Self {
        Self {
            server_info: ServerInfo::new("Fake", "1.0", 1, 0, 0),
            dialect: Arc::new(FakeDialect),
            read_only: false,
            default_database: None,
            warnings: Vec::new(),
            close: CloseBehaviour::Immediate,
            probe: Replies::default(),
            list_schemas: Replies::default(),
            list_databases: Replies::default(),
            list_objects: Replies::default(),
            lists_every_table: Ok(true),
            hides_parts: Ok(false),
            fetch_columns: Replies::default(),
            fetch_indexes: Replies::default(),
            fetch_foreign_keys: Replies::default(),
            fetch_outbound_foreign_keys: Replies::default(),
            fetch_inbound_foreign_keys: Replies::default(),
            fetch_table_definition: Replies::default(),
            fetch_character_sets: Replies::default(),
            fetch_database_choices: Replies::default(),
            fetch_object_definition: Replies::default(),
            row_identity: Replies::default(),
            table_estimate: Replies::default(),
            table_storage: Replies::default(),
            query_bound: Replies::default(),
            count_rows: Replies::default(),
            stream_read: Replies::default(),
            stream_end: StreamEnd::default(),
            backup_to_file: Replies::default(),
            write_batch: Replies::default(),
            resolve_commit: Replies::default(),
            open_editor_session: Replies::default(),
            scan_keys: Replies::default(),
            read_key: Replies::default(),
        }
    }
}
