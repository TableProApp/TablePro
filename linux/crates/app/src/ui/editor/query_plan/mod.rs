//! Explain Query: which engines offer it, and the page that shows a plan.
//! A plan is asked for as a run is (`script_runner`), with the engine's
//! `ExplainVariant` set on it.

mod plan_row;
mod plan_view;

use tablepro_core::DriverRegistry;
use tablepro_core::plan::ExplainVariant;

pub(crate) use self::plan_view::QueryPlanView;

// Engines whose plans were checked in this app. An engine joins once its plans read well here.
const ENGINES: &[&str] = &["postgres"];

/// How Explain Query asks `driver_id` for a plan: the connected dialect's
/// variants when it overrides the driver's, otherwise the driver's own.
/// Returns the first way that does not run the statement.
pub(crate) fn explain_variant(
    drivers: &DriverRegistry,
    driver_id: &str,
    dialect_variants: Option<&'static [ExplainVariant]>,
) -> Option<&'static ExplainVariant> {
    if !ENGINES.contains(&driver_id) {
        return None;
    }
    let variants = match dialect_variants {
        Some(variants) => variants,
        None => drivers.get(driver_id)?.explain_variants(),
    };
    variants.iter().find(|variant| !variant.runs_statement())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tablepro_core::plan::ExplainPlanFormat;

    use super::*;

    #[test]
    fn postgresql_offers_the_plan_that_does_not_run_the_statement() {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(tablepro_driver_postgres::PgDriver));
        drivers.register(Arc::new(tablepro_driver_mysql::MysqlDriver));

        let postgres = explain_variant(&drivers, "postgres", None).expect("a way to explain");

        assert_eq!(postgres.id, "explain");
        assert!(!postgres.runs_statement());
        assert!(explain_variant(&drivers, "mysql", None).is_none());
        assert!(explain_variant(&drivers, "unknown", None).is_none());
    }

    #[test]
    fn dialect_variants_override_the_driver_default() {
        const DIALECT: &[ExplainVariant] = &[
            ExplainVariant::prefix("explain", "EXPLAIN", "EXPLAIN", ExplainPlanFormat::COCKROACH_TEXT),
            ExplainVariant::prefix(
                "analyze",
                "EXPLAIN ANALYZE",
                "EXPLAIN ANALYZE",
                ExplainPlanFormat::COCKROACH_TEXT,
            ),
        ];

        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(tablepro_driver_postgres::PgDriver));

        let variant = explain_variant(&drivers, "postgres", Some(DIALECT)).expect("dialect explain variant");
        assert_eq!(variant.id, "explain");
        assert_eq!(variant.sql_prefix, "EXPLAIN");
        assert_eq!(variant.format, ExplainPlanFormat::COCKROACH_TEXT);
        assert!(!variant.runs_statement());
        assert!(explain_variant(&drivers, "mysql", Some(DIALECT)).is_none());
    }
}
