mod suite {
    use crate::conformance_engine::OracleEngine;

    tablepro_test_support::round_trip_suite! {
        engine: OracleEngine,
        docker: true,
        near_limit: true,
    }
}
