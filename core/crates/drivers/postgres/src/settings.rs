use tablepro_core::server_settings::ServerSettingsDialect;

use crate::dialect::PgDialect;

// pg_settings words its categories and descriptions in the server's own language.
const VARIABLES_SQL: &str = "\
SELECT name AS setting_name,
       setting AS setting_value,
       unit AS setting_unit,
       category AS setting_category,
       short_desc AS setting_description
FROM pg_catalog.pg_settings
ORDER BY category, name";

// The statistics views describe nothing, so each counter's description is a key named after it.
const DATABASE_STATUS_SQL: &str = "\
SELECT d.datname || '.' || v.name AS setting_name,
       v.value AS setting_value,
       v.unit AS setting_unit,
       'postgres.database' AS setting_category_key,
       'postgres.' || v.name AS setting_description_key
FROM pg_catalog.pg_stat_database AS d
CROSS JOIN LATERAL (VALUES
    ('numbackends', d.numbackends::text, ''),
    ('xact_commit', d.xact_commit::text, ''),
    ('xact_rollback', d.xact_rollback::text, ''),
    ('blks_read', d.blks_read::text, ''),
    ('blks_hit', d.blks_hit::text, ''),
    ('tup_returned', d.tup_returned::text, ''),
    ('tup_fetched', d.tup_fetched::text, ''),
    ('temp_files', d.temp_files::text, ''),
    ('temp_bytes', d.temp_bytes::text, 'B'),
    ('deadlocks', d.deadlocks::text, ''),
    ('blk_read_time', d.blk_read_time::text, 'ms'),
    ('blk_write_time', d.blk_write_time::text, 'ms')
) AS v(name, value, unit)
WHERE d.datname = pg_catalog.current_database()";

const BGWRITER_STATUS_SQL: &str = "\
UNION ALL
SELECT v.name, v.value, v.unit, 'postgres.background_writer', 'postgres.' || v.name
FROM pg_catalog.pg_stat_bgwriter AS b
CROSS JOIN LATERAL (VALUES
    ('checkpoints_timed', b.checkpoints_timed::text, ''),
    ('checkpoints_req', b.checkpoints_req::text, ''),
    ('checkpoint_write_time', b.checkpoint_write_time::text, 'ms'),
    ('checkpoint_sync_time', b.checkpoint_sync_time::text, 'ms'),
    ('buffers_checkpoint', b.buffers_checkpoint::text, ''),
    ('buffers_clean', b.buffers_clean::text, ''),
    ('maxwritten_clean', b.maxwritten_clean::text, ''),
    ('buffers_backend', b.buffers_backend::text, ''),
    ('buffers_backend_fsync', b.buffers_backend_fsync::text, ''),
    ('buffers_alloc', b.buffers_alloc::text, '')
) AS v(name, value, unit)";

const BGWRITER_STATUS_17_SQL: &str = "\
UNION ALL
SELECT v.name, v.value, v.unit, 'postgres.background_writer', 'postgres.' || v.name
FROM pg_catalog.pg_stat_bgwriter AS b
CROSS JOIN LATERAL (VALUES
    ('buffers_clean', b.buffers_clean::text, ''),
    ('maxwritten_clean', b.maxwritten_clean::text, ''),
    ('buffers_alloc', b.buffers_alloc::text, '')
) AS v(name, value, unit)";

// The counters keep the names they had in pg_stat_bgwriter, so a list reads the same across 17.
const CHECKPOINTER_STATUS_SQL: &str = "\
UNION ALL
SELECT v.name, v.value, v.unit, 'postgres.checkpointer', 'postgres.' || v.name
FROM pg_catalog.pg_stat_checkpointer AS c
CROSS JOIN LATERAL (VALUES
    ('checkpoints_timed', c.num_timed::text, ''),
    ('checkpoints_req', c.num_requested::text, ''),
    ('checkpoint_write_time', c.write_time::text, 'ms'),
    ('checkpoint_sync_time', c.sync_time::text, 'ms'),
    ('buffers_checkpoint', c.buffers_written::text, ''),
    ('restartpoints_timed', c.restartpoints_timed::text, ''),
    ('restartpoints_req', c.restartpoints_req::text, ''),
    ('restartpoints_done', c.restartpoints_done::text, '')
) AS v(name, value, unit)";

impl ServerSettingsDialect for PgDialect {
    fn variables_sql(&self) -> Option<String> {
        Some(VARIABLES_SQL.to_owned())
    }

    fn status_sql(&self) -> Option<String> {
        // CockroachDB has both views and keeps no row in either.
        if self.is_cockroach() {
            return None;
        }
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

    #[test]
    fn cockroachdb_has_settings_and_no_status() {
        let cockroach = PgDialect::new(&ServerInfo::new("CockroachDB", "CockroachDB CCL v26.4.3", 26, 4, 3));

        assert!(cockroach.variables_sql().is_some());
        assert_eq!(cockroach.status_sql(), None);
    }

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
    fn the_variables_keep_the_server_s_own_words() {
        let sql = dialect(16, 4).variables_sql().expect("variables");

        assert!(sql.contains("category AS setting_category"));
        assert!(sql.contains("short_desc AS setting_description"));
        assert!(!sql.contains("setting_category_key"));
    }

    #[test]
    fn the_status_words_nothing_itself() {
        for sql in [
            dialect(16, 4).status_sql().expect("status"),
            dialect(17, 0).status_sql().expect("status"),
        ] {
            assert!(sql.contains("setting_category_key"));
            assert!(sql.contains("'postgres.' || v.name AS setting_description_key"));
            assert!(!sql.contains("AS setting_category,"));
            assert!(!sql.contains("AS setting_description,"));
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
        assert!(sql.contains("('checkpoints_timed', c.num_timed::text, '')"));
        assert!(!sql.contains("buffers_backend_fsync"));
    }
}
