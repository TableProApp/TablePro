//! The export round trip on a libSQL server.

use crate::conformance_engine::LibsqlEngine;

tablepro_test_support::round_trip_suite! {
    engine: LibsqlEngine,
    docker: true,
    near_limit: true,
}
