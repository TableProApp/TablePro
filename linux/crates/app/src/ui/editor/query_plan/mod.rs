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

/// How Explain Query asks `driver_id` for a plan: the engine's first way that
/// does not run the statement.
pub(crate) fn explain_variant(drivers: &DriverRegistry, driver_id: &str) -> Option<&'static ExplainVariant> {
    let driver = drivers.get(driver_id).filter(|_| ENGINES.contains(&driver_id))?;
    driver
        .explain_variants()
        .iter()
        .find(|variant| !variant.runs_statement())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn postgresql_offers_the_plan_that_does_not_run_the_statement() {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(tablepro_driver_postgres::PgDriver));
        drivers.register(Arc::new(tablepro_driver_mysql::MysqlDriver));

        let postgres = explain_variant(&drivers, "postgres").expect("a way to explain");

        assert_eq!(postgres.id, "explain");
        assert!(!postgres.runs_statement());
        assert!(explain_variant(&drivers, "mysql").is_none());
        assert!(explain_variant(&drivers, "unknown").is_none());
    }
}
