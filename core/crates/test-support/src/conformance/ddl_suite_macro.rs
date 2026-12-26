/// Emit the DDL conformance cases for one engine adapter, which
/// implements `ConformanceDdlEngine`. `docker: true` marks every case
/// `#[ignore = "requires docker"]`.
///
/// Each case but the last plans through the connection's own
/// `DdlDialect` and runs the plan with `write_batch`, so what it checks
/// is the SQL the structure tab or the sidebar would send. The last runs
/// the SQL editor's built-in snippets through an editor session.
#[macro_export]
macro_rules! ddl_conformance_suite {
    (engine: $engine:ty, docker: $docker:tt $(,)?) => {
        $crate::__conformance_case! {
            $docker,
            $engine as ConformanceEngine,
            ddl_plans_apply_and_read_back,
            $crate::conformance::cases::ddl::ddl_plans_apply_and_read_back::<$engine>
        }
        $crate::__conformance_case! {
            $docker,
            $engine as ConformanceEngine,
            failed_ddl_batch_outcome_matches_ddl_atomicity,
            $crate::conformance::cases::ddl::failed_ddl_batch_outcome_matches_ddl_atomicity::<$engine>
        }
        $crate::__conformance_case! {
            $docker,
            $engine as ConformanceEngine,
            create_table_script_recreates_the_table,
            $crate::conformance::cases::ddl::create_table_script_recreates_the_table::<$engine>
        }
        $crate::__conformance_case! {
            $docker,
            $engine as ConformanceEngine,
            structure_changes_keep_rows_and_indexes,
            $crate::conformance::cases::ddl::structure_changes_keep_rows_and_indexes::<$engine>
        }
        $crate::__conformance_case! {
            $docker,
            $engine as ConformanceEngine,
            index_statement_recreates_the_index,
            $crate::conformance::cases::ddl::index_statement_recreates_the_index::<$engine>
        }
        $crate::__conformance_case! {
            $docker,
            $engine as ConformanceEngine,
            a_schema_sync_undoes_drift,
            $crate::conformance::cases::ddl::a_schema_sync_undoes_drift::<$engine>
        }
        $crate::__conformance_case! {
            $docker,
            $engine as ConformanceEngine,
            truncate_empties_the_table_and_keeps_it,
            $crate::conformance::cases::ddl::truncate_empties_the_table_and_keeps_it::<$engine>
        }
        $crate::__conformance_case! {
            $docker,
            $engine as ConformanceEngine,
            created_schema_is_listed_until_dropped,
            $crate::conformance::cases::ddl::created_schema_is_listed_until_dropped::<$engine>
        }
        $crate::__conformance_case! {
            $docker,
            $engine as ConformanceEngine,
            created_database_is_listed_until_dropped,
            $crate::conformance::cases::ddl::created_database_is_listed_until_dropped::<$engine>
        }
        $crate::__conformance_case! {
            $docker,
            $engine as ConformanceEngine,
            builtin_snippets_run_as_written,
            $crate::conformance::cases::snippets::builtin_snippets_run_as_written::<$engine>
        }
    };
}
