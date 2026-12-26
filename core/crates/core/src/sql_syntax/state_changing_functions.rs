//! Functions, built in or from a common extension, that change state
//! from inside a SELECT, by family, matched by name whatever schema
//! qualifies the call.
//!
//! A read-only transaction stops none of the built-ins on PostgreSQL 15
//! and earlier: they signal other sessions, take locks, run SQL text, or
//! write large objects, files or catalog rows. A function the user wrote
//! is beyond what the words show. The Apple apps list the same families,
//! and `tests/fixtures/state_changing_functions.json` holds them for both
//! test suites.

use std::borrow::Cow;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::unicode_blank::is_blank;

const SERVER_SIGNALS: &[&str] = &[
    "pg_cancel_backend",
    "pg_terminate_backend",
    "pg_reload_conf",
    "pg_rotate_logfile",
    "pg_log_backend_memory_contexts",
];

const SESSION_CONTROL: &[&str] = &[
    "system$abort_session",
    "system$cancel_query",
    "system$cancel_all_queries",
    "system$abort_transaction",
    "abortsessions",
    // dblink_close commits the remote transaction dblink_open began, with
    // whatever dblink_exec ran in it.
    "dblink_cancel_query",
    "dblink_close",
    "pg_background_cancel",
    "pg_background_cancel_v2",
    "pg_background_cancel_all",
    "pg_background_cancel_all_v2",
    "pg_background_cancel_by_label",
    "pg_background_cancel_by_label_v2",
    "pg_background_cancel_v2_grace",
];

const RECOVERY_AND_BACKUP: &[&str] = &[
    "pg_promote",
    "pg_wal_replay_pause",
    "pg_wal_replay_resume",
    "pg_backup_start",
    "pg_backup_stop",
    "pg_switch_wal",
    "pg_create_restore_point",
    "pg_log_standby_snapshot",
    "pg_start_backup",
    "pg_stop_backup",
    "pg_switch_xlog",
    "pg_xlog_replay_pause",
    "pg_xlog_replay_resume",
    "timescaledb_pre_restore",
    "timescaledb_post_restore",
];

const REPLICATION: &[&str] = &[
    "pg_create_physical_replication_slot",
    "pg_create_logical_replication_slot",
    "pg_copy_physical_replication_slot",
    "pg_copy_logical_replication_slot",
    "pg_drop_replication_slot",
    "pg_replication_slot_advance",
    "pg_sync_replication_slots",
    "pg_logical_slot_get_changes",
    "pg_logical_slot_get_binary_changes",
    "pg_logical_emit_message",
    "pg_replication_origin_create",
    "pg_replication_origin_drop",
    "pg_replication_origin_advance",
    "pg_replication_origin_session_setup",
    "pg_replication_origin_session_reset",
    "pg_replication_origin_xact_setup",
    "pg_replication_origin_xact_reset",
];

const SEQUENCES: &[&str] = &["nextval", "setval"];

const ADVISORY_LOCKS: &[&str] = &[
    "pg_advisory_lock",
    "pg_advisory_lock_shared",
    "pg_advisory_unlock",
    "pg_advisory_unlock_shared",
    "pg_advisory_unlock_all",
    "pg_advisory_xact_lock",
    "pg_advisory_xact_lock_shared",
    "pg_try_advisory_lock",
    "pg_try_advisory_lock_shared",
    "pg_try_advisory_xact_lock",
    "pg_try_advisory_xact_lock_shared",
    "get_lock",
    "release_lock",
    "release_all_locks",
];

const SETTINGS_AND_STATISTICS: &[&str] = &[
    "set_config",
    "pg_notify",
    "pg_stat_reset",
    "pg_stat_reset_shared",
    "pg_stat_reset_single_table_counters",
    "pg_stat_reset_single_function_counters",
    "pg_stat_reset_slru",
    "pg_stat_reset_replication_slot",
    "pg_stat_reset_subscription_stats",
    "pg_stat_statements_reset",
    "pg_stat_reset_backend_stats",
    "pg_restore_relation_stats",
    "pg_restore_attribute_stats",
    "pg_clear_relation_stats",
    "pg_clear_attribute_stats",
];

const LARGE_OBJECTS: &[&str] = &[
    "lo_create",
    "lo_creat",
    "lo_unlink",
    "lo_from_bytea",
    "lo_put",
    "lowrite",
    "lo_truncate",
    "lo_truncate64",
];

const FILES_AND_EXTENSIONS: &[&str] = &[
    "lo_import",
    "lo_export",
    "pg_file_write",
    "pg_file_rename",
    "pg_file_unlink",
    "writefile",
    "load_extension",
    // SQLCipher fills an attached database from inside a SELECT, which SQLite still counts as a read.
    "sqlcipher_export",
];

/// Writes to the catalog, or straight to a table's pages.
const CATALOG_AND_STORAGE: &[&str] = &[
    "pg_import_system_collations",
    "heap_force_kill",
    "heap_force_freeze",
    "pg_truncate_visibility_map",
];

const INDEX_MAINTENANCE: &[&str] = &[
    "brin_summarize_new_values",
    "brin_summarize_range",
    "brin_desummarize_range",
    "gin_clean_pending_list",
    // SQLite's table function runs ANALYZE.
    "pragma_optimize",
];

/// Functions that run SQL text: what that text does is not in the words.
/// crosstab, connectby and xpath_table paste their text arguments into
/// the SQL they run. pg_background runs its text in a worker that
/// commits on its own, and pg_cron's worker runs a stored command later.
const SQL_TEXT_RUNNERS: &[&str] = &[
    "query_to_xml",
    "query_to_xml_and_xmlschema",
    "ts_stat",
    "ts_rewrite",
    "dblink",
    "dblink_exec",
    "dblink_send_query",
    "dblink_open",
    "openquery",
    "openrowset",
    "crosstab",
    "crosstab2",
    "crosstab3",
    "crosstab4",
    "connectby",
    "xpath_table",
    "pg_background_launch",
    "pg_background_launch_v2",
    "pg_background_submit",
    "pg_background_submit_v2",
    "pg_background_run",
    "pg_background_run_v2",
    "pg_background_run_query",
    "pg_background_run_query_v2",
    // TimescaleDB's alter_job shares the name.
    "schedule",
    "schedule_in_database",
    "alter_job",
    "subscription_exec",
];

/// pg_cron's unschedule, and TimescaleDB's jobs and the policies that add
/// or remove one.
const SCHEDULED_JOBS: &[&str] = &[
    "unschedule",
    "add_job",
    "delete_job",
    "add_retention_policy",
    "remove_retention_policy",
    "add_reorder_policy",
    "remove_reorder_policy",
    "add_compaction_policy",
    "remove_compaction_policy",
    "add_compression_policy",
    "remove_compression_policy",
    "add_continuous_aggregate_policy",
    "remove_continuous_aggregate_policy",
    "add_policies",
    "alter_policies",
    "remove_policies",
    "remove_all_policies",
];

/// TimescaleDB's functions that change a hypertable, or drop, move or
/// rewrite its chunks. The data node ones are gone since 2.14, and
/// set_adaptive_chunking since 2.28, but older servers still have them.
const HYPERTABLES_AND_CHUNKS: &[&str] = &[
    "create_hypertable",
    "add_dimension",
    "set_chunk_time_interval",
    "set_partitioning_interval",
    "set_number_partitions",
    "set_integer_now_func",
    "set_adaptive_chunking",
    "enable_chunk_skipping",
    "disable_chunk_skipping",
    "attach_tablespace",
    "detach_tablespace",
    "detach_tablespaces",
    "drop_chunks",
    "drop_chunk",
    "create_chunk",
    "compress_chunk",
    "decompress_chunk",
    "reorder_chunk",
    "move_chunk",
    "block_new_chunks",
    "allow_new_chunks",
    "create_distributed_hypertable",
    "add_data_node",
    "attach_data_node",
    "detach_data_node",
    "delete_data_node",
    "alter_data_node",
    "set_replication_factor",
    "create_distributed_restore_point",
];

const ROLES_AND_GRANTS: &[&str] = &[
    "pg_background_grant_privileges",
    "pg_background_revoke_privileges",
    "grant_pg_background_privileges",
    "revoke_pg_background_privileges",
    "pg_background_drop_executor_role",
];

// What MySQL's plugins and components add: the keyring, the locking service, Version Tokens, Enterprise Audit,
// Firewall and Data Masking, Group Replication, connection failover and the Rewriter. A read-only transaction stops
// changes to tables only, and none of a key, a lock, the token list, the audit log or the group's primary is one. The
// names are the reference manual's; none was run against a server.
const MYSQL_LOADABLE_FUNCTIONS: &[&str] = &[
    "keyring_key_generate",
    "keyring_key_store",
    "keyring_key_remove",
    "keyring_aws_rotate_cmk",
    "keyring_aws_rotate_keys",
    "keyring_hashicorp_update_config",
    "service_get_read_locks",
    "service_get_write_locks",
    "service_release_locks",
    "version_tokens_set",
    "version_tokens_edit",
    "version_tokens_delete",
    "version_tokens_lock_shared",
    "version_tokens_lock_exclusive",
    "version_tokens_unlock",
    "audit_log_rotate",
    "audit_log_encryption_password_set",
    "audit_log_filter_set_filter",
    "audit_log_filter_remove_filter",
    "audit_log_filter_set_user",
    "audit_log_filter_remove_user",
    "audit_log_filter_flush",
    "audit_api_message_emit_udf",
    "set_firewall_mode",
    "set_firewall_group_mode",
    "firewall_group_enlist",
    "firewall_group_delist",
    "mysql_firewall_flush_status",
    "read_firewall_whitelist",
    "read_firewall_users",
    "read_firewall_groups",
    "read_firewall_group_allowlist",
    "gen_dictionary_load",
    "gen_dictionary_drop",
    "masking_dictionary_term_add",
    "masking_dictionary_term_remove",
    "masking_dictionary_remove",
    "masking_dictionaries_flush",
    "group_replication_set_as_primary",
    "group_replication_switch_to_single_primary_mode",
    "group_replication_switch_to_multi_primary_mode",
    "group_replication_set_write_concurrency",
    "group_replication_set_communication_protocol",
    "group_replication_enable_member_action",
    "group_replication_disable_member_action",
    "group_replication_reset_member_actions",
    "asynchronous_connection_failover_add_source",
    "asynchronous_connection_failover_delete_source",
    "asynchronous_connection_failover_add_managed",
    "asynchronous_connection_failover_delete_managed",
    "asynchronous_connection_failover_reset",
    "load_rewrite_rules",
];

/// DuckDB's own calls. `query` and `json_execute_serialized_sql` run the
/// SELECT in their text, the postgres, mysql and sqlite extensions'
/// query and execute functions run any statement on an attached
/// database, and dbgen and dsdgen create and fill tables. Elsewhere
/// `query` is any function's name.
const DUCKDB_CALLS: &[&str] = &[
    "query",
    "json_execute_serialized_sql",
    "postgres_query",
    "postgres_execute",
    "mysql_query",
    "mysql_execute",
    "sqlite_query",
    "dbgen",
    "dsdgen",
];

// MotherDuck adds writers between TablePro releases, and a read-only transaction stops none (measured on 1.5.6).
const DUCKDB_CALL_FAMILIES: &[&str] = &["md_", "__md_"];

// MotherDuck's drop and delete calls remove a database, share or dive on the service.
const DUCKDB_DESTRUCTIVE_CALL_FAMILIES: &[&str] = &["md_drop_", "md_delete_"];

const FAMILIES: [(&str, &[&str]); 16] = [
    ("server_signals", SERVER_SIGNALS),
    ("session_control", SESSION_CONTROL),
    ("recovery_and_backup", RECOVERY_AND_BACKUP),
    ("replication", REPLICATION),
    ("sequences", SEQUENCES),
    ("advisory_locks", ADVISORY_LOCKS),
    ("settings_and_statistics", SETTINGS_AND_STATISTICS),
    ("large_objects", LARGE_OBJECTS),
    ("files_and_extensions", FILES_AND_EXTENSIONS),
    ("catalog_and_storage", CATALOG_AND_STORAGE),
    ("index_maintenance", INDEX_MAINTENANCE),
    ("sql_text_runners", SQL_TEXT_RUNNERS),
    ("scheduled_jobs", SCHEDULED_JOBS),
    ("hypertables_and_chunks", HYPERTABLES_AND_CHUNKS),
    ("roles_and_grants", ROLES_AND_GRANTS),
    ("mysql_loadable_functions", MYSQL_LOADABLE_FUNCTIONS),
];

// Compared as `folded` reads the name.
pub(crate) fn changes_state(name: &str) -> bool {
    FAMILIES.iter().any(|(_, names)| lists(names, name))
}

// Oracle's packages whose functions only answer, and the members of the others that do. A package this list leaves out
// counts as one that writes: DBMS_LOCK takes locks, DBMS_STATS creates extended statistics from a SELECT, and
// DBMS_XMLGEN runs the query in its text.
const ORACLE_READING_PACKAGES: &[&str] = &[
    "dbms_assert",
    "dbms_crypto",
    "dbms_flashback",
    "dbms_lob",
    "dbms_metadata",
    "dbms_obfuscation_toolkit",
    "dbms_random",
    "dbms_rowid",
    "dbms_utility",
    "dbms_xplan",
    "utl_call_stack",
    "utl_compress",
    "utl_encode",
    "utl_i18n",
    "utl_ident",
    "utl_lms",
    "utl_match",
    "utl_raw",
    "utl_url",
];

const ORACLE_READING_MEMBERS: &[&str] = &["ash_", "awr_", "display", "get_", "report_"];

const ORACLE_PACKAGE_FAMILIES: &[&str] = &["dbms_", "utl_"];

pub(crate) fn oracle_package_writes(package: &str, member: &str) -> bool {
    starts_with_any(ORACLE_PACKAGE_FAMILIES, package)
        && !lists(ORACLE_READING_PACKAGES, package)
        && !starts_with_any(ORACLE_READING_MEMBERS, member)
}

pub(crate) fn duckdb_call(name: &str) -> bool {
    lists(DUCKDB_CALLS, name) || starts_with_any(DUCKDB_CALL_FAMILIES, name)
}

pub(crate) fn duckdb_destroys(name: &str) -> bool {
    starts_with_any(DUCKDB_DESTRUCTIVE_CALL_FAMILIES, name)
}

fn lists(names: &[&str], name: &str) -> bool {
    let folded = folded(name);
    names.iter().any(|known| folded.eq_ignore_ascii_case(known))
}

fn starts_with_any(prefixes: &[&str], name: &str) -> bool {
    let folded = folded(name);
    prefixes.iter().any(|prefix| {
        folded
            .get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    })
}

// A name as the loosest server compares it: SQL Server ignores the blanks that close a bracketed name and, under a
// collation without `_WS` or `_AS`, a letter's width and accents, and MariaDB looks `releaſe_lock` up as
// `RELEASE_LOCK`. Compare the result without regard to ASCII case.
pub(crate) fn folded(name: &str) -> Cow<'_, str> {
    if name.bytes().all(|byte| byte > b' ' && byte.is_ascii()) {
        return Cow::Borrowed(name);
    }
    Cow::Owned(
        name.trim_matches(is_blank)
            .nfkd()
            .filter(|c| !is_combining_mark(*c))
            .flat_map(char::to_uppercase)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn every_family_is_matched_whatever_the_case() {
        for name in [
            "PG_TERMINATE_BACKEND",
            "dblink",
            "DBLINK_EXEC",
            "lo_creat",
            "lowrite",
            "query_to_xml",
            "ts_stat",
            "pg_notify",
            "pg_advisory_lock",
            "GET_LOCK",
            "pg_logical_slot_get_changes",
            "pg_replication_origin_create",
            "gin_clean_pending_list",
            "load_extension",
            "SQLCipher_Export",
            "PG_FILE_WRITE",
            "heap_force_kill",
            "CROSSTAB",
            "pragma_optimize",
            "relea\u{17f}e_lock",
            "RELEA\u{17f}E_ALL_LOCK\u{17f}",
            "pg_background_launch",
            "SCHEDULE",
            "unschedule",
            "drop_chunks",
            "create_hypertable",
            "dblink_close",
            "pg_background_grant_privileges",
            "timescaledb_pre_restore",
            "pg_background_submit_v2",
            "alter_job",
            "keyring_key_remove",
            "SERVICE_GET_WRITE_LOCKS",
            "version_tokens_set",
            "group_replication_set_as_primary",
            "pg_terminate_backend ",
            "\u{ff50}g_terminate_backend",
            "pg_t\u{e9}rminate_backend",
            "\u{3000}get_lock",
        ] {
            assert!(changes_state(name), "{name}");
        }
        for name in [
            "QUERY",
            "postgres_execute",
            "sqlite_query",
            "dbgen",
            "md_drop_database",
            "MD_CREATE_DATABASE",
            "__md_force_detach",
            "md_list_databases",
        ] {
            assert!(duckdb_call(name) && !changes_state(name), "{name}");
        }
        for name in ["get_md_token", "cmd_run", "md"] {
            assert!(!duckdb_call(name), "{name}");
        }
        for name in ["md_drop_database", "MD_DROP_DATABASE_SHARE", "md_delete_dive"] {
            assert!(duckdb_destroys(name), "{name}");
        }
        for name in [
            "md_create_database",
            "md_list_databases",
            "md_dropped",
            "__md_force_detach",
        ] {
            assert!(!duckdb_destroys(name), "{name}");
        }
        for name in [
            "currval",
            "pg_backend_pid",
            "lo_get",
            "count",
            "dblink_build_sql_insert",
            "query_to_xmlschema",
            "query",
            "pg_background_result",
            "pg_background_detach",
            "show_chunks",
            "dblink_connect",
            "postgres_scan",
            "keyring_key_fetch",
            "version_tokens_show",
        ] {
            assert!(!changes_state(name), "{name}");
        }
    }

    #[test]
    fn no_name_is_listed_twice() {
        let mut names: Vec<String> = FAMILIES
            .iter()
            .chain([("duckdb_calls", DUCKDB_CALLS)].iter())
            .flat_map(|(_, family)| family.iter())
            .map(|name| name.to_ascii_lowercase())
            .collect();
        let listed = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), listed);
    }

    #[test]
    fn the_names_are_the_ones_both_apps_share() {
        let shared: BTreeMap<String, Vec<String>> =
            serde_json::from_str(include_str!("../../tests/fixtures/state_changing_functions.json")).unwrap();
        let listed: BTreeMap<String, Vec<String>> = FAMILIES
            .iter()
            .chain(
                [
                    ("duckdb_calls", DUCKDB_CALLS),
                    ("duckdb_call_families", DUCKDB_CALL_FAMILIES),
                    ("duckdb_destructive_call_families", DUCKDB_DESTRUCTIVE_CALL_FAMILIES),
                ]
                .iter(),
            )
            .map(|(family, names)| {
                let mut names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
                names.sort();
                (family.to_string(), names)
            })
            .collect();
        assert_eq!(listed, shared);
    }
}
