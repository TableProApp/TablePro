use tablepro_core::server_settings::ServerSettingsDialect;

use crate::dialect::PgDialect;

const VARIABLES_SQL: &str = "\
SELECT name AS setting_name,
       setting AS setting_value,
       COALESCE(category,'') AS setting_category,
       COALESCE(short_desc,'') AS setting_description,
       COALESCE(unit,'') AS setting_unit
FROM pg_catalog.pg_settings
ORDER BY category, name";

const DATABASE_STATUS_SQL: &str = "\
SELECT d.datname || '.' || v.name AS setting_name,
       v.value::text AS setting_value,
       'Database' AS setting_category,
       v.description AS setting_description,
       v.unit AS setting_unit
FROM pg_catalog.pg_stat_database AS d
CROSS JOIN LATERAL (VALUES
    ('numbackends', d.numbackends::text, 'Backends currently connected to this database', ''),
    ('xact_commit', d.xact_commit::text, 'Transactions committed in this database', ''),
    ('xact_rollback', d.xact_rollback::text, 'Transactions rolled back in this database', ''),
    ('blks_read', d.blks_read::text, 'Disk blocks read in this database', ''),
    ('blks_hit', d.blks_hit::text, 'Disk blocks found in the buffer cache', ''),
    ('tup_returned', d.tup_returned::text, 'Live rows fetched by sequential scans and index entries returned', ''),
    ('tup_fetched', d.tup_fetched::text, 'Live rows fetched by index scans', ''),
    ('temp_files', d.temp_files::text, 'Temporary files created by queries in this database', ''),
    ('temp_bytes', d.temp_bytes::text, 'Data written to temporary files by queries', 'bytes'),
    ('deadlocks', d.deadlocks::text, 'Deadlocks detected in this database', ''),
    ('blk_read_time', d.blk_read_time::text, 'Time spent reading data file blocks', 'ms'),
    ('blk_write_time', d.blk_write_time::text, 'Time spent writing data file blocks', 'ms')
) AS v(name,value,description,unit)
WHERE d.datname = pg_catalog.current_database()";

const BGWRITER_STATUS_SQL: &str = "\
UNION ALL
SELECT v.name AS setting_name,
       v.value::text AS setting_value,
       'Background writer' AS setting_category,
       v.description AS setting_description,
       v.unit AS setting_unit
FROM pg_catalog.pg_stat_bgwriter AS b
CROSS JOIN LATERAL (VALUES
    ('checkpoints_timed', b.checkpoints_timed::text, 'Scheduled checkpoints performed', ''),
    ('checkpoints_req', b.checkpoints_req::text, 'Requested checkpoints performed', ''),
    ('checkpoint_write_time', b.checkpoint_write_time::text, 'Time spent writing checkpoint files', 'ms'),
    ('checkpoint_sync_time', b.checkpoint_sync_time::text, 'Time spent synchronizing checkpoint files', 'ms'),
    ('buffers_checkpoint', b.buffers_checkpoint::text, 'Buffers written during checkpoints', ''),
    ('buffers_clean', b.buffers_clean::text, 'Buffers written by the background writer', ''),
    ('maxwritten_clean', b.maxwritten_clean::text, 'Cleaning scans stopped after writing too many buffers', ''),
    ('buffers_backend', b.buffers_backend::text, 'Buffers written directly by a backend', ''),
    ('buffers_backend_fsync', b.buffers_backend_fsync::text, 'Times a backend executed its own fsync', ''),
    ('buffers_alloc', b.buffers_alloc::text, 'Buffers allocated', '')
) AS v(name,value,description,unit)";

const BGWRITER_STATUS_17_SQL: &str = "\
UNION ALL
SELECT v.name AS setting_name,
       v.value::text AS setting_value,
       'Background writer' AS setting_category,
       v.description AS setting_description,
       v.unit AS setting_unit
FROM pg_catalog.pg_stat_bgwriter AS b
CROSS JOIN LATERAL (VALUES
    ('buffers_clean', b.buffers_clean::text, 'Buffers written by the background writer', ''),
    ('maxwritten_clean', b.maxwritten_clean::text, 'Cleaning scans stopped after writing too many buffers', ''),
    ('buffers_alloc', b.buffers_alloc::text, 'Buffers allocated', '')
) AS v(name,value,description,unit)";

const CHECKPOINTER_STATUS_SQL: &str = "\
UNION ALL
SELECT v.name AS setting_name,
       v.value::text AS setting_value,
       'Checkpointer' AS setting_category,
       v.description AS setting_description,
       v.unit AS setting_unit
FROM (
    SELECT num_timed AS checkpoints_timed,
           num_requested AS checkpoints_req,
           write_time AS checkpoint_write_time,
           sync_time AS checkpoint_sync_time,
           buffers_written AS buffers_checkpoint,
           restartpoints_timed,
           restartpoints_req,
           restartpoints_done
    FROM pg_catalog.pg_stat_checkpointer
) AS c
CROSS JOIN LATERAL (VALUES
    ('checkpoints_timed', c.checkpoints_timed::text, 'Scheduled checkpoints performed', ''),
    ('checkpoints_req', c.checkpoints_req::text, 'Requested checkpoints performed', ''),
    ('checkpoint_write_time', c.checkpoint_write_time::text, 'Time spent writing checkpoint files', 'ms'),
    ('checkpoint_sync_time', c.checkpoint_sync_time::text, 'Time spent synchronizing checkpoint files', 'ms'),
    ('buffers_checkpoint', c.buffers_checkpoint::text, 'Buffers written during checkpoints', ''),
    ('restartpoints_timed', c.restartpoints_timed::text, 'Scheduled restartpoints performed', ''),
    ('restartpoints_req', c.restartpoints_req::text, 'Requested restartpoints performed', ''),
    ('restartpoints_done', c.restartpoints_done::text, 'Restartpoints completed', '')
) AS v(name,value,description,unit)";

impl ServerSettingsDialect for PgDialect {
    fn variables_sql(&self) -> Option<String> {
        Some(VARIABLES_SQL.to_owned())
    }

    fn status_sql(&self) -> Option<String> {
        let mut sql = DATABASE_STATUS_SQL.to_owned();
        sql.push('\n');
        // PostgreSQL 17 moved the checkpoint counters to their own view.
        if self.server_version_num() < 170_000 {
            sql.push_str(BGWRITER_STATUS_SQL);
        } else {
            sql.push_str(BGWRITER_STATUS_17_SQL);
            sql.push('\n');
            sql.push_str(CHECKPOINTER_STATUS_SQL);
        }
        sql.push_str("\nORDER BY setting_name");
        Some(sql)
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ServerInfo;

    use super::*;

    const ALIASES: [&str; 5] = [
        "setting_name",
        "setting_value",
        "setting_category",
        "setting_description",
        "setting_unit",
    ];

    fn dialect(major: u32, minor: u32) -> PgDialect {
        PgDialect::new(&ServerInfo::new(
            "PostgreSQL",
            format!("{major}.{minor}"),
            major,
            minor,
            0,
        ))
    }

    #[test]
    fn variables_and_status_are_both_available() {
        let dialect = dialect(16, 4);

        assert!(dialect.variables_sql().is_some());
        assert!(dialect.status_sql().is_some());
    }

    #[test]
    fn every_statement_aliases_the_setting_columns() {
        for sql in [
            dialect(16, 4).variables_sql().expect("variables"),
            dialect(16, 4).status_sql().expect("status"),
            dialect(17, 0).status_sql().expect("status"),
        ] {
            for alias in ALIASES {
                assert!(sql.contains(alias), "missing {alias} in {sql}");
            }
        }
    }

    #[test]
    fn a_server_before_17_reads_the_background_writer() {
        let sql = dialect(16, 4).status_sql().expect("status");

        assert!(sql.contains("pg_stat_bgwriter"));
        assert!(!sql.contains("pg_stat_checkpointer"));
    }

    #[test]
    fn a_server_from_17_reads_the_checkpointer() {
        let sql = dialect(17, 0).status_sql().expect("status");

        assert!(sql.contains("pg_stat_checkpointer"));
        assert!(sql.contains("num_timed AS checkpoints_timed"));
        assert!(!sql.contains("buffers_backend_fsync"));
    }
}
