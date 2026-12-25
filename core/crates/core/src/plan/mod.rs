//! Parsed EXPLAIN query plans: the engine-agnostic model, the per-engine EXPLAIN
//! options a driver offers, and the parsers that turn an engine's EXPLAIN output
//! into the model. The app words and draws it; the core parses it (ROADMAP S-17).

mod gate;
mod model;
mod parse;
mod rows;
mod variant;

pub use gate::{RunGate, gate_explain, gate_sql};
pub use model::{QueryPlan, QueryPlanMissingIndex, QueryPlanNode};
pub use parse::{parse, parse_then};
pub use rows::{PlanMetric, PlanRow, collect_plan_text, flatten_plan, metrics_for};
pub use variant::{ExplainPlanFormat, ExplainStep, ExplainVariant};
