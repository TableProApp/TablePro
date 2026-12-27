//! Explain Query: which engines offer it, and the page that shows a plan.
//! A plan is asked for as a run is (`script_runner`), with the engine's
//! `ExplainVariant` set on it.

mod plan_row;
mod plan_view;

use tablepro_core::plan::ExplainVariant;

pub(crate) use self::plan_view::QueryPlanView;

// Engines whose plans were checked in this app. An engine joins once its plans read well here.
const ENGINES: &[&str] = &["postgres"];

/// How Explain Query asks for a plan: the first of the server's `variants`
/// that does not run the statement.
pub(crate) fn explain_variant(driver_id: &str, variants: &'static [ExplainVariant]) -> Option<&'static ExplainVariant> {
    variants
        .iter()
        .find(|variant| ENGINES.contains(&driver_id) && !variant.runs_statement())
}

#[cfg(test)]
mod tests {
    use tablepro_core::DatabaseDriver;

    use super::*;

    #[test]
    fn an_engine_checked_here_explains_with_its_plan_that_runs_nothing() {
        let postgres = explain_variant("postgres", tablepro_driver_postgres::PgDriver.explain_variants())
            .expect("a way to explain");
        let mysql = explain_variant("mysql", tablepro_driver_mysql::MysqlDriver.explain_variants());

        assert_eq!(postgres.id, "explain");
        assert!(!postgres.runs_statement());
        assert!(mysql.is_none());
    }
}
