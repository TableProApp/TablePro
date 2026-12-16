use tablepro_core::server_settings::ServerSettingsDialect;

use crate::dialect::MssqlDialect;

// sys.configurations describes each option; whether it is advanced is a flag the app words.
const VARIABLES_SQL: &str = "\
SELECT name AS setting_name,
       CONVERT(nvarchar(4000), value_in_use) AS setting_value,
       CASE WHEN is_advanced = 1 THEN N'mssql.advanced' ELSE N'mssql.general' END AS setting_category_key,
       description AS setting_description
FROM sys.configurations
ORDER BY name";

// A counter is read by its type (sys.dm_os_performance_counters): 65792 is the value now; 272696320 and 272696576,
// named per second, hold a count since the server started, whose rate takes two readings; 537003264 is a ratio over
// its base counter, type 1073939712 under the same object and instance, as Performance Monitor shows it.
// sys.dm_os_sys_info names its columns and describes none, so each of its rows carries keys the app words.
const STATUS_SQL: &str = "\
SELECT RTRIM(c.object_name) + N'.' + RTRIM(c.counter_name)
       + CASE WHEN NULLIF(RTRIM(c.instance_name), N'') IS NULL THEN N''
              ELSE N' [' + RTRIM(c.instance_name) + N']' END AS setting_name,
       CASE WHEN c.cntr_type = 537003264
            THEN CONVERT(nvarchar(64), CONVERT(decimal(18, 2), 100.0 * c.cntr_value / NULLIF(b.cntr_value, 0)))
            ELSE CONVERT(nvarchar(64), c.cntr_value) END AS setting_value,
       CASE WHEN c.cntr_type = 537003264 THEN N'%' END AS setting_unit,
       RTRIM(c.object_name) AS setting_category,
       CONVERT(nvarchar(64), NULL) AS setting_category_key,
       CONVERT(nvarchar(64), NULL) AS setting_description_key,
       CASE WHEN c.cntr_type IN (272696320, 272696576) THEN N'total' END AS setting_measure
FROM sys.dm_os_performance_counters AS c
LEFT JOIN sys.dm_os_performance_counters AS b
    ON c.cntr_type = 537003264
   AND b.cntr_type = 1073939712
   AND b.object_name = c.object_name
   AND b.instance_name = c.instance_name
   AND UPPER(RTRIM(b.counter_name)) = UPPER(RTRIM(c.counter_name)) + N' BASE'
WHERE c.cntr_type IN (65792, 272696320, 272696576, 537003264)
  AND RTRIM(c.counter_name) IN (
    N'Batch Requests/sec', N'SQL Compilations/sec', N'SQL Re-Compilations/sec',
    N'User Connections', N'Processes blocked', N'Buffer cache hit ratio',
    N'Page life expectancy', N'Lazy writes/sec', N'Checkpoint pages/sec',
    N'Logins/sec', N'Logouts/sec', N'Transactions', N'Lock Waits/sec',
    N'Number of Deadlocks/sec', N'Target Server Memory (KB)', N'Total Server Memory (KB)'
)
UNION ALL
SELECT v.name, v.value, v.unit, CONVERT(nvarchar(128), NULL), v.category_key, N'mssql.' + v.name,
       CONVERT(nvarchar(8), NULL)
FROM sys.dm_os_sys_info
CROSS APPLY (VALUES
    (N'cpu_count', CONVERT(nvarchar(64), cpu_count), N'', N'mssql.cpu'),
    (N'physical_memory_kb', CONVERT(nvarchar(64), physical_memory_kb), N'KB', N'mssql.memory'),
    (N'virtual_memory_kb', CONVERT(nvarchar(64), virtual_memory_kb), N'KB', N'mssql.memory'),
    (N'committed_kb', CONVERT(nvarchar(64), committed_kb), N'KB', N'mssql.memory'),
    (N'committed_target_kb', CONVERT(nvarchar(64), committed_target_kb), N'KB', N'mssql.memory'),
    (N'max_workers_count', CONVERT(nvarchar(64), max_workers_count), N'', N'mssql.workers'),
    (N'scheduler_count', CONVERT(nvarchar(64), scheduler_count), N'', N'mssql.workers'),
    (N'sqlserver_start_time', CONVERT(nvarchar(64), sqlserver_start_time, 126), N'', N'mssql.server'),
    (N'uptime_seconds', CONVERT(nvarchar(64), DATEDIFF(SECOND, sqlserver_start_time, GETDATE())), N's',
     N'mssql.server')
) AS v(name, value, unit, category_key)
ORDER BY setting_name";

impl ServerSettingsDialect for MssqlDialect {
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

    fn dialect() -> MssqlDialect {
        MssqlDialect::new(16)
    }

    #[test]
    fn variables_and_status_are_both_available() {
        let dialect = dialect();

        assert!(dialect.variables_sql().is_some());
        assert!(dialect.status_sql().is_some());
    }

    #[test]
    fn both_reads_use_the_default_column_names() {
        let dialect = dialect();

        assert_eq!(dialect.variables_names(), ServerSettingNames::aliased());
        assert_eq!(dialect.status_names(), ServerSettingNames::aliased());
    }

    #[test]
    fn the_variables_read_converts_the_sql_variant_value() {
        let sql = dialect().variables_sql().expect("variables");

        assert!(sql.contains("sys.configurations"));
        assert!(sql.contains("CONVERT(nvarchar(4000), value_in_use) AS setting_value"));
    }

    #[test]
    fn the_variables_word_their_kind_by_key() {
        let sql = dialect().variables_sql().expect("variables");

        assert!(sql.contains("N'mssql.advanced' ELSE N'mssql.general' END AS setting_category_key"));
        assert!(sql.contains("description AS setting_description"));
    }

    #[test]
    fn a_counter_named_per_second_reads_as_a_total() {
        let sql = dialect().status_sql().expect("status");

        assert!(sql.contains("CASE WHEN c.cntr_type IN (272696320, 272696576) THEN N'total' END AS setting_measure"));
    }

    #[test]
    fn a_ratio_reads_over_its_base_as_a_percentage() {
        let sql = dialect().status_sql().expect("status");

        assert!(sql.contains("100.0 * c.cntr_value / NULLIF(b.cntr_value, 0)"));
        assert!(sql.contains("b.cntr_type = 1073939712"));
        assert!(sql.contains("THEN N'%' END AS setting_unit"));
    }

    #[test]
    fn a_counter_that_takes_two_readings_of_its_base_is_left_out() {
        let sql = dialect().status_sql().expect("status");

        assert!(sql.contains("WHERE c.cntr_type IN (65792, 272696320, 272696576, 537003264)"));
    }

    #[test]
    fn the_system_rows_word_nothing_themselves() {
        let sql = dialect().status_sql().expect("status");

        assert!(sql.contains("sys.dm_os_sys_info"));
        assert!(sql.contains("N'mssql.' + v.name"));
        assert!(sql.contains("CONVERT(nvarchar(64), sqlserver_start_time, 126)"));
        assert!(sql.contains("DATEDIFF(SECOND, sqlserver_start_time, GETDATE())"));
    }

    #[test]
    fn status_is_not_limited_to_one_object_name_prefix() {
        let sql = dialect().status_sql().expect("status");

        assert!(!sql.contains("SQLServer:"));
    }
}
