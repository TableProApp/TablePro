//! What makes a transaction the driver opens for reading refuse a write.
//!
//! On PostgreSQL that is READ ONLY alone: nothing makes such a transaction
//! writable once a query has run in it. CockroachDB lets a function call
//! do that at any time, and it commits the open transaction before a
//! schema change, which then runs in one of its own. Both are settings of
//! the transaction here, so nothing is left on a server connection a
//! pooler shares, and no startup option is needed, which a pooler refuses.

use crate::server_product::ServerProduct;

pub(crate) const START: &str = "START TRANSACTION READ ONLY";

/// Keeps a schema change in the transaction it is sent in, where READ ONLY
/// refuses it. A release before the setting needs nothing.
macro_rules! keep_schema_changes_inside {
    () => {
        "SELECT pg_catalog.set_config('autocommit_before_ddl', 'off', true) \
         WHERE pg_catalog.current_setting('autocommit_before_ddl', true) IS NOT NULL"
    };
}

/// Opens a transaction that refuses a write of any kind.
pub(crate) fn start(product: ServerProduct) -> &'static str {
    match product {
        ServerProduct::PostgreSql | ServerProduct::KingbaseEs => START,
        ServerProduct::CockroachDb => concat!("START TRANSACTION READ ONLY; ", keep_schema_changes_inside!()),
    }
}

/// Goes before each of the user's statements in a transaction of their
/// own, since the one before it may have made the transaction writable.
pub(crate) fn hold(product: ServerProduct) -> Option<&'static str> {
    match product {
        ServerProduct::PostgreSql | ServerProduct::KingbaseEs => None,
        ServerProduct::CockroachDb => Some(concat!(
            "SET LOCAL transaction_read_only = on; ",
            keep_schema_changes_inside!()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgresql_opens_and_holds_nothing_more_than_read_only() {
        assert_eq!(start(ServerProduct::PostgreSql), START);
        assert_eq!(hold(ServerProduct::PostgreSql), None);
    }

    #[test]
    fn cockroachdb_starts_read_only_and_sets_nothing_past_the_transaction() {
        let start = start(ServerProduct::CockroachDb);
        let hold = hold(ServerProduct::CockroachDb).expect("a statement");

        assert!(start.starts_with(START), "{start}");
        assert!(hold.starts_with("SET LOCAL transaction_read_only = on;"), "{hold}");
        for sql in [start, hold] {
            assert!(
                sql.contains("set_config('autocommit_before_ddl', 'off', true)"),
                "{sql}"
            );
        }
    }
}
