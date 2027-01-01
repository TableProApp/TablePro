-- Local-only saved EXPLAIN plans for Compare mode (ROADMAP S-17).
-- Lives beside query history, never synced, and survives history pruning (`ON DELETE SET NULL`).
CREATE TABLE IF NOT EXISTS plan_snapshots (
    id TEXT PRIMARY KEY NOT NULL,
    history_id INTEGER REFERENCES history(id) ON DELETE SET NULL,
    shape_hash INTEGER NOT NULL,
    subject_sql TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    database_name TEXT NOT NULL,
    driver_id TEXT NOT NULL,
    schema_name TEXT,
    variant_key TEXT NOT NULL,
    format TEXT NOT NULL,
    raw_plan TEXT NOT NULL,
    byte_count INTEGER NOT NULL,
    execution_time_us INTEGER NOT NULL,
    captured_at INTEGER NOT NULL,
    is_pinned INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_plan_snapshots_shape
    ON plan_snapshots(shape_hash, connection_id, database_name, driver_id, variant_key, format, captured_at DESC, id DESC);

CREATE INDEX IF NOT EXISTS idx_plan_snapshots_retention
    ON plan_snapshots(is_pinned, captured_at DESC, id DESC);
