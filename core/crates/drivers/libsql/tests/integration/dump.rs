//! The SQL dump round trip on a libSQL server.

use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use tablepro_core::{ConnectOptions, DatabaseDriver, LivenessPolicy, TableRef, WorkspaceSettings};
use tablepro_test_fixtures::LibsqlFixture;
use tablepro_test_support::conformance::{ConformanceEngine, ConformanceFailure, DumpEngine};

use crate::conformance_engine::LibsqlEngine;
use crate::support::fixture_options;

/// The engine, and a server for each empty database a case asks for,
/// since a libSQL server holds one.
struct DumpServers {
    engine: LibsqlEngine,
    empty: Mutex<Vec<LibsqlFixture>>,
}

#[async_trait]
impl ConformanceEngine for DumpServers {
    fn driver() -> std::sync::Arc<dyn DatabaseDriver> {
        LibsqlEngine::driver()
    }

    async fn start() -> Result<Self, ConformanceFailure> {
        Ok(Self {
            engine: LibsqlEngine::start().await?,
            empty: Mutex::default(),
        })
    }

    fn connect_options(&self, settings: WorkspaceSettings, liveness: LivenessPolicy) -> ConnectOptions {
        self.engine.connect_options(settings, liveness)
    }

    fn scratch_table(&self, name: &str) -> TableRef {
        self.engine.scratch_table(name)
    }

    fn create_scratch_table_sql(&self, table: &TableRef) -> String {
        self.engine.create_scratch_table_sql(table)
    }

    fn unbounded_statement_sql(&self, marker: &str) -> String {
        self.engine.unbounded_statement_sql(marker)
    }

    async fn blocking_statement_sql(
        &self,
        marker: &str,
        hold: std::time::Duration,
    ) -> Result<String, ConformanceFailure> {
        self.engine.blocking_statement_sql(marker, hold).await
    }

    fn row_source_sql(&self, rows: u64) -> String {
        self.engine.row_source_sql(rows)
    }
}

#[async_trait]
impl DumpEngine for DumpServers {
    async fn empty_database(&self, _name: &str) -> Result<ConnectOptions, ConformanceFailure> {
        let fixture = LibsqlFixture::start().await.map_err(ConformanceFailure::setup)?;
        let options = fixture_options(&fixture, WorkspaceSettings::workspace(false));
        self.empty.lock().unwrap_or_else(PoisonError::into_inner).push(fixture);
        Ok(options)
    }

    /// SQLite's own sample.
    fn dump_fixture(&self) -> Vec<String> {
        [
            "CREATE TABLE parent (\
                 id INTEGER PRIMARY KEY AUTOINCREMENT, \
                 name TEXT NOT NULL UNIQUE, \
                 score REAL CHECK (score >= 0)\
             )",
            "CREATE TABLE child (\
                 id INTEGER PRIMARY KEY AUTOINCREMENT, \
                 parent_id INTEGER NOT NULL REFERENCES parent (id), \
                 manager_id INTEGER REFERENCES child (id), \
                 note TEXT, \
                 payload BLOB, \
                 note_length INTEGER GENERATED ALWAYS AS (length(note)) VIRTUAL, \
                 touched INTEGER NOT NULL DEFAULT 0\
             )",
            "CREATE TABLE plain (k TEXT, v REAL)",
            "CREATE INDEX child_parent_idx ON child (parent_id)",
            "INSERT INTO parent (name, score) VALUES ('first', 1.5), ('second', 2), ('gone', 0)",
            "INSERT INTO child (parent_id, manager_id, note, payload) VALUES \
             (1, NULL, 'it''s; a \"quote\" \\ back', X'00FF27'), \
             (1, 1, 'line one' || char(10) || 'line two;', NULL), \
             (2, 2, 'Grüße, 東京 ✓', X'FF'), \
             (3, NULL, 'gone', NULL)",
            "DELETE FROM child WHERE id = 4",
            "DELETE FROM parent WHERE id = 3",
            "INSERT INTO plain (k, v) VALUES ('x', 1.5), ('y', NULL)",
            "CREATE VIEW parent_names AS SELECT id, name FROM parent",
            "CREATE VIEW parent_name_lengths AS SELECT id, length(name) AS n FROM parent_names",
            "CREATE TRIGGER child_touch AFTER INSERT ON child BEGIN \
                 UPDATE child SET touched = touched + 1 WHERE id = NEW.id; \
             END",
            "INSERT INTO child (parent_id, manager_id, note) VALUES (2, 3, 'after the trigger')",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    }
}

mod suite {
    use super::DumpServers;

    tablepro_test_support::dump_suite! {
        engine: DumpServers,
        docker: true,
    }
}
