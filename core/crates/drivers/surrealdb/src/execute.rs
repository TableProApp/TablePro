//! Run SurrealQL over the RPC and read its results back.

use serde_json::Value as Json;
use tablepro_core::DriverError;
use tablepro_core::statement::{BoundParam, Statement};
use tablepro_net::http::RequestStage;

use crate::endpoint::SurrealEndpoint;
use crate::errors::statement_error;
use crate::rpc::StatementResult;
use crate::scope::Scope;

/// The bound parameters as a `$p<n>` variable object, matching the markers
/// the dialect writes.
pub(crate) fn variables(params: &[BoundParam]) -> Json {
    Json::Object(
        params
            .iter()
            .enumerate()
            .map(|(index, param)| (format!("p{index}"), crate::value::bind(param.value())))
            .collect(),
    )
}

/// Run raw SurrealQL with no bound variables and return its last result.
pub(crate) async fn run_sql(
    endpoint: &SurrealEndpoint,
    scope: &Scope,
    sql: &str,
    stage: RequestStage,
) -> Result<Json, DriverError> {
    let results = endpoint.client().query(stage, scope, sql, variables(&[])).await?;
    last_value(results)
}

/// Run one generated statement and return the value of its last result.
pub(crate) async fn run_statement(
    endpoint: &SurrealEndpoint,
    scope: &Scope,
    statement: &Statement,
    stage: RequestStage,
) -> Result<Json, DriverError> {
    let results = endpoint
        .client()
        .query(stage, scope, statement.sql(), variables(statement.params()))
        .await?;
    last_value(results)
}

/// The value of the last statement, or the first failure if one failed.
pub(crate) fn last_value(results: Vec<StatementResult>) -> Result<Json, DriverError> {
    if let Some(failure) = results.iter().find(|result| result.is_failure()) {
        return Err(statement_error(failure));
    }
    Ok(results
        .into_iter()
        .next_back()
        .map(|result| result.result)
        .unwrap_or(Json::Null))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tablepro_core::statement::ParamType;
    use tablepro_core::value::Value;

    use super::*;

    #[test]
    fn params_become_named_variables_in_order() {
        let params = [
            BoundParam::new(Value::Int(7), ParamType::Int64).expect("a param"),
            BoundParam::new(Value::Text("x".to_owned()), ParamType::Text).expect("a param"),
        ];

        let vars = variables(&params);

        assert_eq!(vars.get("p0"), Some(&json!(7)));
        assert_eq!(vars.get("p1"), Some(&json!("x")));
    }

    #[test]
    fn a_failed_statement_ends_the_run() {
        let results = vec![
            StatementResult {
                status: "OK".to_owned(),
                result: json!(1),
            },
            StatementResult {
                status: "ERR".to_owned(),
                result: json!("boom"),
            },
        ];

        assert!(last_value(results).is_err());
    }
}
