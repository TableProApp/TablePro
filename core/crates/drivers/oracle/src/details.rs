use async_trait::async_trait;
use tablepro_core::ddl::ColumnDefinition;
use tablepro_core::meta::TableRef;
use tablepro_core::{
    CallOptions, CatalogDetails, DriverError, PartitionInfo, RoutineSummary, SchemaSummary, TableColumns,
    TableForeignKeys, TableSummary, TriggerScope, TriggerSummary,
};

use crate::catalog;
use crate::connection::OracleConnection;

#[async_trait]
impl CatalogDetails for OracleConnection {
    async fn schema_summaries(&self, options: CallOptions) -> Result<Vec<SchemaSummary>, DriverError> {
        self.read(options, catalog::schema_summaries).await
    }

    async fn table_summaries(
        &self,
        schemas: &[String],
        options: CallOptions,
    ) -> Result<Vec<TableSummary>, DriverError> {
        let schemas = schemas.to_vec();
        self.read(options, move |session, server| {
            catalog::table_summaries(session, server, &schemas)
        })
        .await
    }

    async fn table_columns(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<ColumnDefinition>, DriverError> {
        let table = table.clone();
        self.read(options, move |session, server| {
            catalog::column_definitions(session, server, &server.relation(&table))
        })
        .await
    }

    async fn schema_columns(&self, schema: &str, options: CallOptions) -> Result<Vec<TableColumns>, DriverError> {
        let schema = schema.to_owned();
        self.read(options, move |session, server| {
            catalog::schema_columns(session, server, &schema)
        })
        .await
    }

    async fn schema_foreign_keys(
        &self,
        schema: &str,
        options: CallOptions,
    ) -> Result<Vec<TableForeignKeys>, DriverError> {
        let schema = schema.to_owned();
        self.read(options, move |session, _| {
            catalog::schema_foreign_keys(session, &schema)
        })
        .await
    }

    async fn routines(&self, schema: &str, options: CallOptions) -> Result<Vec<RoutineSummary>, DriverError> {
        let schema = schema.to_owned();
        self.read(options, move |session, _| catalog::routines(session, &schema))
            .await
    }

    async fn triggers(&self, scope: &TriggerScope, options: CallOptions) -> Result<Vec<TriggerSummary>, DriverError> {
        let scope = scope.clone();
        self.read(options, move |session, server| {
            catalog::triggers(session, server, &scope)
        })
        .await
    }

    async fn partitions(&self, table: &TableRef, options: CallOptions) -> Result<Vec<PartitionInfo>, DriverError> {
        let table = table.clone();
        self.read(options, move |session, server| {
            catalog::partitions(session, &server.relation(&table))
        })
        .await
    }
}
