use tablepro_core::server_settings::ServerSettingsDialect;

use crate::dialect::MssqlDialect;

const VARIABLES_SQL: &str = "\
SELECT name AS setting_name,
       CONVERT(nvarchar(4000), value_in_use) AS setting_value,
       CASE WHEN is_advanced = 1 THEN N'Advanced' ELSE N'General' END AS setting_category,
       COALESCE(description, N'') AS setting_description,
       N'' AS setting_unit
FROM sys.configurations
ORDER BY name";

const STATUS_SQL: &str = "\
SELECT RTRIM(c.object_name) + N'.' + RTRIM(c.counter_name)
       + CASE WHEN NULLIF(RTRIM(c.instance_name), N'') IS NULL THEN N''
              ELSE N' [' + RTRIM(c.instance_name) + N']' END AS setting_name,
       CONVERT(nvarchar(64), c.cntr_value) AS setting_value,
       RTRIM(c.object_name) AS setting_category,
       RTRIM(c.counter_name)
       + CASE WHEN NULLIF(RTRIM(c.instance_name), N'') IS NULL THEN N''
              ELSE N' [' + RTRIM(c.instance_name) + N']' END AS setting_description,
       N'' AS setting_unit
FROM sys.dm_os_performance_counters AS c
WHERE RTRIM(c.counter_name) IN (
    N'Batch Requests/sec', N'SQL Compilations/sec', N'SQL Re-Compilations/sec',
    N'User Connections', N'Processes blocked', N'Buffer cache hit ratio',
    N'Page life expectancy', N'Lazy writes/sec', N'Checkpoint pages/sec',
    N'Logins/sec', N'Logouts/sec', N'Transactions', N'Lock Waits/sec',
    N'Number of Deadlocks/sec', N'Target Server Memory (KB)', N'Total Server Memory (KB)'
)
UNION ALL
SELECT v.setting_name,
       v.setting_value,
       v.setting_category,
       v.setting_description,
       v.setting_unit
FROM sys.dm_os_sys_info
CROSS APPLY (VALUES
    (N'cpu_count', CONVERT(nvarchar(64), cpu_count), N'CPU',
     N'Logical CPUs available to the server.', N''),
    (N'physical_memory_kb', CONVERT(nvarchar(64), physical_memory_kb), N'Memory',
     N'Physical memory available to the server.', N'KB'),
    (N'virtual_memory_kb', CONVERT(nvarchar(64), virtual_memory_kb), N'Memory',
     N'Virtual address space available to the server.', N'KB'),
    (N'committed_kb', CONVERT(nvarchar(64), committed_kb), N'Memory',
     N'Memory currently committed by the server.', N'KB'),
    (N'committed_target_kb', CONVERT(nvarchar(64), committed_target_kb), N'Memory',
     N'Memory the server aims to commit.', N'KB'),
    (N'max_workers_count', CONVERT(nvarchar(64), max_workers_count), N'Workers',
     N'Maximum number of worker threads.', N''),
    (N'scheduler_count', CONVERT(nvarchar(64), scheduler_count), N'Workers',
     N'Schedulers visible to the server.', N''),
    (N'sqlserver_start_time', CONVERT(nvarchar(64), sqlserver_start_time, 126), N'Server',
     N'When the SQL Server instance started.', N''),
    (N'uptime_seconds', CONVERT(nvarchar(64), DATEDIFF(SECOND, sqlserver_start_time, GETDATE())), N'Server',
     N'Seconds since the SQL Server instance started.', N's')
) AS v(setting_name, setting_value, setting_category, setting_description, setting_unit)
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

    const ALIASES: [&str; 5] = [
        "setting_name",
        "setting_value",
        "setting_category",
        "setting_description",
        "setting_unit",
    ];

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
    fn every_statement_aliases_the_setting_columns() {
        let dialect = dialect();

        for sql in [
            dialect.variables_sql().expect("variables"),
            dialect.status_sql().expect("status"),
        ] {
            for alias in ALIASES {
                assert!(sql.contains(alias), "missing {alias} in {sql}");
            }
        }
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
    fn status_reads_performance_counters_and_system_info() {
        let sql = dialect().status_sql().expect("status");

        assert!(sql.contains("sys.dm_os_performance_counters"));
        assert!(sql.contains("sys.dm_os_sys_info"));
        assert!(sql.contains("CONVERT(nvarchar(64), c.cntr_value) AS setting_value"));
        assert!(sql.contains("CONVERT(nvarchar(64), sqlserver_start_time, 126)"));
        assert!(sql.contains("DATEDIFF(SECOND, sqlserver_start_time, GETDATE())"));
    }

    #[test]
    fn status_is_not_limited_to_one_object_name_prefix() {
        let sql = dialect().status_sql().expect("status");

        assert!(!sql.contains("SQLServer:"));
    }
}
