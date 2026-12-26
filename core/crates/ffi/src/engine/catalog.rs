use std::future::Future;
use std::sync::Arc;

use tablepro_core::meta::{ObjectInfo, TableRef};
use tablepro_core::{CallOptions, Connection};

use super::session::EngineSession;
use crate::cancel_token::CancelToken;
use crate::catalog::{ObjectEntry, ObjectKindTag, ObjectScopeArg, SchemaEntry, TableName};
use crate::definition::ObjectSource;
use crate::error::CoreError;
use crate::session::{RowEstimate, TableInfoRecord};
use crate::structure::{
    StructureColumn, StructureForeignKey, StructureIndex, TableStructure, listed_column, table_structure,
};

// What an open connection reads beyond these waits for the core's catalog details: partitions, schema sizes, triggers
// with their timing and state, and the columns and keys of a whole schema in one read.
#[uniffi::export]
impl EngineSession {
    // The login's own schema is marked default, whatever schema the session has moved to since.
    pub async fn schemas(&self, cancel: Option<Arc<CancelToken>>) -> Result<Vec<SchemaEntry>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let schemas = connection.list_schemas(options).await?;
            Ok(schemas.iter().map(SchemaEntry::from).collect())
        })
        .await
    }

    // Tables, views, sequences, routines and triggers alike, each with its kind.
    pub async fn objects(
        &self,
        scope: ObjectScopeArg,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<ObjectEntry>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let objects = connection.list_objects(&scope.into(), options).await?;
            Ok(objects.iter().map(ObjectEntry::from).collect())
        })
        .await
    }

    pub async fn columns(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<StructureColumn>, CoreError> {
        self.on_table(table, cancel, |connection, table, options| async move {
            let columns = connection.fetch_columns(&table, options).await?;
            let dialect = connection.dialect();
            Ok(columns.iter().map(|column| listed_column(column, &*dialect)).collect())
        })
        .await
    }

    pub async fn indexes(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<StructureIndex>, CoreError> {
        self.on_table(table, cancel, |connection, table, options| async move {
            let indexes = connection.fetch_indexes(&table, options).await?;
            Ok(indexes.iter().map(StructureIndex::from).collect())
        })
        .await
    }

    pub async fn foreign_keys(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<StructureForeignKey>, CoreError> {
        self.on_table(table, cancel, |connection, table, options| async move {
            let keys = connection.fetch_foreign_keys(&table, options).await?;
            Ok(keys.iter().map(StructureForeignKey::from).collect())
        })
        .await
    }

    // All of it from one moment, with the CREATE script of a table. `kind` says whether it is one.
    pub async fn table_structure(
        &self,
        table: TableName,
        kind: ObjectKindTag,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<TableStructure, CoreError> {
        self.on_table(table, cancel, move |connection, table, options| async move {
            let definition = connection.fetch_table_definition(&table, options).await?;
            Ok(table_structure(&definition, &*connection.dialect(), kind))
        })
        .await
    }

    pub async fn row_estimate(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<RowEstimate, CoreError> {
        self.on_table(table, cancel, |connection, table, options| async move {
            Ok(connection.table_estimate(&table, options).await?.rows.into())
        })
        .await
    }

    pub async fn table_info(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<TableInfoRecord, CoreError> {
        self.on_table(table, cancel, |connection, table, options| async move {
            let rows = connection.table_estimate(&table, options.clone()).await?.rows;
            let info = connection.table_info(&table, options).await?;
            Ok(TableInfoRecord::new(rows, info))
        })
        .await
    }

    // None when the object is gone or the login cannot read its text, which servers do not tell apart.
    pub async fn object_definition(
        &self,
        object: ObjectEntry,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Option<ObjectSource>, CoreError> {
        let object = ObjectInfo::try_from(object)?;
        self.on_catalog(cancel, |connection, options| async move {
            let definition = connection.fetch_object_definition(&object, options).await?;
            Ok(definition.map(ObjectSource::from))
        })
        .await
    }
}

impl EngineSession {
    async fn on_table<T, Work, Running>(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
        work: Work,
    ) -> Result<T, CoreError>
    where
        T: Send + 'static,
        Work: FnOnce(Arc<dyn Connection>, TableRef, CallOptions) -> Running + Send + 'static,
        Running: Future<Output = Result<T, CoreError>> + Send + 'static,
    {
        self.on_catalog(cancel, |connection, options| work(connection, table.into(), options))
            .await
    }
}
