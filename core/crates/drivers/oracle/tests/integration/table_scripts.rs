use std::sync::Arc;

use tablepro_core::ddl::{TableChanges, TableDefinition};
use tablepro_core::{Connection, TableRef, WorkspaceSettings, WriteKind};
use tablepro_test_fixtures::OracleFixture;

use crate::support::{CALL, OWNER, apply, dial, fixture_options_as, owned, scalar, setup, start, text, within};

const OTHER: &str = "LANE_AUDIT";

async fn administrator(fixture: &OracleFixture) -> Arc<dyn Connection> {
    dial(fixture_options_as(
        fixture,
        &fixture.admin_credentials(),
        WorkspaceSettings::workspace(false),
    ))
    .await
    .expect("an administrator's connection")
}

async fn definition(connection: &dyn Connection, table: &TableRef) -> TableDefinition {
    connection
        .fetch_table_definition(table, within(CALL))
        .await
        .expect("a definition")
}

async fn count(connection: &dyn Connection, sql: &str) -> String {
    text(&scalar(connection, sql).await)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_index_of_another_schema_is_dropped_there() {
    let fixture = start().await;
    let admin = administrator(&fixture).await;
    let admin = admin.as_ref();
    setup(
        admin,
        &[
            "CREATE USER lane_audit IDENTIFIED BY \"Not_used1\" DEFAULT TABLESPACE users QUOTA UNLIMITED ON users",
            "CREATE TABLE tablepro.lane_t (x NUMBER, y NUMBER)",
            "CREATE TABLE tablepro.lane_u (x NUMBER)",
            "CREATE INDEX lane_audit.lane_ix ON tablepro.lane_t (x)",
            "CREATE UNIQUE INDEX tablepro.lane_ix ON tablepro.lane_u (x)",
            "CREATE INDEX lane_audit.lane_y ON tablepro.lane_t (y)",
            "ALTER TABLE tablepro.lane_t ADD CONSTRAINT lane_uy UNIQUE (y) USING INDEX lane_audit.lane_y",
        ],
    )
    .await;
    let table = definition(admin, &owned("LANE_T")).await;
    let named = |name: &str| {
        let index = table.indexes.iter().find(|index| index.name == name);
        index.cloned().expect("the index")
    };
    let elsewhere = named("LANE_IX");
    assert_eq!(elsewhere.schema.as_deref(), Some(OTHER));
    assert!(named("LANE_UY").constraint.is_some());

    let changes = TableChanges {
        dropped_indexes: vec![elsewhere],
        ..TableChanges::default()
    };
    let dialect = admin.dialect();
    let plan = dialect
        .ddl()
        .expect("a DDL dialect")
        .plan_alter_table(&table, &changes)
        .expect("a plan");
    apply(admin, WriteKind::SchemaChanges, &plan.sql())
        .await
        .expect("the drop");

    let left = "SELECT owner FROM all_indexes WHERE index_name = 'LANE_IX'";
    assert_eq!(count(admin, left).await, OWNER);
}
