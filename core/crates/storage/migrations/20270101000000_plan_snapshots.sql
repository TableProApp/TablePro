-- Saved EXPLAIN plans, which a later run of the same statement is compared with. They stay on the device.
CREATE TABLE plan_snapshots (
    id TEXT PRIMARY KEY NOT NULL,
    shape_hash INTEGER NOT NULL,
    connection_id TEXT NOT NULL,
    database_name TEXT NOT NULL,
    driver_id TEXT NOT NULL,
    schema_name TEXT,
    variant_key TEXT NOT NULL,
    format TEXT NOT NULL,
    byte_count INTEGER NOT NULL,
    execution_time_us INTEGER NOT NULL,
    captured_at INTEGER NOT NULL,
    is_pinned INTEGER NOT NULL DEFAULT 0,
    -- The long texts come last, so a read of the rest skips them.
    subject_sql TEXT NOT NULL,
    raw_plan TEXT NOT NULL
);

CREATE INDEX plan_snapshots_shape_idx
    ON plan_snapshots(connection_id, shape_hash, database_name, driver_id, variant_key, format, is_pinned DESC, captured_at DESC, id DESC);

CREATE INDEX plan_snapshots_retention_idx
    ON plan_snapshots(is_pinned, captured_at DESC, id DESC, byte_count);
