use tablepro_core::server_settings::ServerSettingsDialect;

use crate::dialect::OracleDialect;

// The server words each parameter's description. DISPLAY_VALUE writes a size as 1536M, the way it is set.
const VARIABLES_SQL: &str = "\
SELECT name AS setting_name,
       display_value AS setting_value,
       description AS setting_description
FROM sys.v_$system_parameter
ORDER BY name";

// V$SYSSTAT lists thousands of counters and explains none, so these are the ones a person looks for. It counts time in
// hundredths of a second.
const STATUS_SQL: &str = "\
SELECT s.name AS setting_name,
       CASE WHEN s.name IN ('DB time', 'CPU used by this session')
            THEN TO_CHAR(s.value * 10) ELSE TO_CHAR(s.value) END AS setting_value,
       CASE WHEN s.name IN ('DB time', 'CPU used by this session') THEN 'ms'
            WHEN s.name = 'redo size' OR s.name LIKE '%bytes%' THEN 'B' END AS setting_unit,
       CASE WHEN s.name NOT LIKE '% current' THEN 'total' END AS setting_measure
FROM sys.v_$sysstat s
WHERE s.name IN (
    'DB time', 'CPU used by this session', 'logons current', 'logons cumulative',
    'opened cursors current', 'opened cursors cumulative', 'session cursor cache hits',
    'user calls', 'recursive calls', 'user commits', 'user rollbacks', 'execute count',
    'parse count (total)', 'parse count (hard)', 'parse count (failures)',
    'session logical reads', 'consistent gets', 'db block gets', 'physical reads', 'physical writes',
    'physical read total bytes', 'physical write total bytes',
    'redo size', 'redo writes', 'redo log space requests',
    'sorts (memory)', 'sorts (disk)', 'sorts (rows)',
    'table scans (short tables)', 'table scans (long tables)', 'table fetch by rowid', 'index fast full scans (full)',
    'enqueue waits', 'enqueue timeouts', 'enqueue deadlocks',
    'SQL*Net roundtrips to/from client', 'bytes sent via SQL*Net to client', 'bytes received via SQL*Net from client'
)
UNION ALL
SELECT v.name, v.value, v.unit, NULL
FROM (SELECT instance_name, status, startup_time FROM sys.v_$instance) i
CROSS APPLY (
    SELECT 'instance_name' AS name, i.instance_name AS value, NULL AS unit FROM sys.dual
    UNION ALL SELECT 'instance_status', i.status, NULL FROM sys.dual
    UNION ALL SELECT 'startup_time', TO_CHAR(i.startup_time, 'YYYY-MM-DD\"T\"HH24:MI:SS'), NULL FROM sys.dual
    UNION ALL SELECT 'uptime_seconds', TO_CHAR(ROUND((SYSDATE - i.startup_time) * 86400)), 's' FROM sys.dual
) v
ORDER BY 1";

impl ServerSettingsDialect for OracleDialect {
    fn variables_sql(&self) -> Option<String> {
        Some(VARIABLES_SQL.to_owned())
    }

    fn status_sql(&self) -> Option<String> {
        Some(STATUS_SQL.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::server_settings::ServerSettingNames;

    use super::*;

    #[test]
    fn both_reads_use_the_default_column_names() {
        let dialect = OracleDialect::new(19);

        assert_eq!(dialect.variables_names(), ServerSettingNames::aliased());
        assert_eq!(dialect.status_names(), ServerSettingNames::aliased());
    }

    #[test]
    fn a_counter_is_a_total_and_a_current_figure_is_not() {
        let sql = OracleDialect::new(19).status_sql().unwrap();

        assert!(sql.contains("CASE WHEN s.name NOT LIKE '% current' THEN 'total' END AS setting_measure"));
        assert!(sql.contains("'logons current'"));
    }

    #[test]
    fn a_time_is_shown_in_milliseconds() {
        let sql = OracleDialect::new(19).status_sql().unwrap();

        assert!(sql.contains("THEN TO_CHAR(s.value * 10)"));
        assert!(sql.contains("THEN 'ms'"));
    }
}
