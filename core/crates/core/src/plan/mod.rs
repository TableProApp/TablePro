//! Parsed EXPLAIN query plans: the engine-agnostic model, the per-engine EXPLAIN
//! options a driver offers, and the parsers that turn an engine's EXPLAIN output
//! into the model. The app words and draws it; the core parses it (ROADMAP S-17).

mod diff;
mod fingerprint;
mod gate;
mod model;
mod parse;
mod scale;
mod variant;

pub use diff::{
    NOISE_RATIO, PlanField, PlanFieldChange, PlanFieldValue, PlanNodeChange, PlanNodeChangeKind, PlanNodeMetric,
    PlanSummaryMetric, PlanUnit, PlanVerdict, QueryPlanDiff,
};
pub use fingerprint::{
    MAX_FINGERPRINT_SOURCE_BYTES, MAX_VARIANT_KEY_CHARS, PLAN_VARIANT_KEY_DRIVER, normalize_preamble,
    normalize_sql_shape, plan_variant_key_declared, plan_variant_key_typed, shape_digest, sql_shape_hash,
};
pub use gate::{RunGate, first_statement, gate_explain, gate_sql};
pub use model::{QueryPlan, QueryPlanMissingIndex, QueryPlanNode};
pub use parse::{parse, parse_then};
pub use scale::{PlanMetric, PlanScale, plan_text};
pub use variant::{ExplainPlanFormat, ExplainStep, ExplainVariant};
