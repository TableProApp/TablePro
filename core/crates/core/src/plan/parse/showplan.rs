use std::collections::{BTreeMap, HashMap};

use roxmltree::{Document, Node, ParsingOptions};

use super::tree;
use crate::plan::{QueryPlan, QueryPlanMissingIndex, QueryPlanNode};
use crate::xml_nesting::nests_deeper_than;

// A plan over this many bytes is left to the raw view.
const MAX_INPUT_BYTES: usize = 16_000_000;
const DOCUMENT_START: &str = "<ShowPlanXML";
// Each level of the document is a level of the walk, as it was for Foundation's XMLParser on macOS.
const MAXIMUM_DEPTH: usize = 512;
const MAX_INDEX_NAME_CHARS: usize = 128;

pub(super) fn parse(raw_text: &str) -> Option<QueryPlan> {
    if raw_text.len() > MAX_INPUT_BYTES {
        return None;
    }
    let mut statements = Vec::new();
    for document in documents(raw_text) {
        // `walk` drops a document this deep, and the parse would overflow the stack on a deeper one.
        if nests_deeper_than(document, MAXIMUM_DEPTH) {
            continue;
        }
        let options = ParsingOptions {
            allow_dtd: false,
            ..ParsingOptions::default()
        };
        let Ok(parsed) = Document::parse_with_options(document, options) else {
            continue;
        };
        let mut reader = Reader::default();
        if reader.walk(parsed.root_element(), None, 1) {
            statements.append(&mut reader.statements);
        }
    }
    let compile: Vec<f64> = statements
        .iter()
        .filter_map(|statement| statement.compile_time)
        .collect();
    let elapsed: Vec<f64> = statements
        .iter()
        .filter_map(|statement| statement.elapsed_time)
        .collect();
    let root = tree::root(statements.into_iter().map(|statement| statement.root).collect())?;
    let mut plan = QueryPlan {
        root,
        planning_time: (!compile.is_empty()).then(|| compile.iter().sum()),
        execution_time: (!elapsed.is_empty()).then(|| elapsed.iter().sum()),
        raw_text: raw_text.to_owned(),
    };
    plan.compute_cost_fractions();
    Some(plan)
}

// The plan's result holds one `<ShowPlanXML` document per row, and the rows arrive joined into one text.
pub(super) fn documents(raw_text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut remaining = raw_text;
    while let Some(start) = remaining.find(DOCUMENT_START) {
        let rest = &remaining[start..];
        let end = rest[DOCUMENT_START.len()..]
            .find(DOCUMENT_START)
            .map_or(rest.len(), |at| at + DOCUMENT_START.len());
        found.push(rest[..end].trim());
        remaining = &rest[end..];
    }
    found
}

struct Statement {
    root: QueryPlanNode,
    compile_time: Option<f64>,
    elapsed_time: Option<f64>,
}

#[derive(Default)]
struct Counters {
    rows: f64,
    executions: f64,
    elapsed_ms: Option<f64>,
    logical_reads: Option<f64>,
}

struct Operator {
    attributes: HashMap<String, String>,
    object: Option<HashMap<String, String>>,
    counters: Option<Counters>,
    predicate: Option<String>,
    warnings: Vec<String>,
    children: Vec<QueryPlanNode>,
}

#[derive(Default)]
struct PendingStatement {
    compile_time: Option<f64>,
    elapsed_time: Option<f64>,
    warnings: Vec<String>,
    missing_indexes: Vec<QueryPlanMissingIndex>,
    roots: Vec<QueryPlanNode>,
}

struct PendingMissingIndex {
    impact: Option<f64>,
    table: HashMap<String, String>,
    columns: HashMap<String, Vec<String>>,
    usage: Option<String>,
}

// A RelOp's children sit inside its operator element, so the innermost open RelOp is the parent of the next one.
#[derive(Default)]
struct Reader {
    statements: Vec<Statement>,
    operators: Vec<Operator>,
    statement: Option<PendingStatement>,
    missing_index_impact: Option<f64>,
    missing_index: Option<PendingMissingIndex>,
}

fn attributes(node: Node<'_, '_>) -> HashMap<String, String> {
    node.attributes()
        .map(|attribute| (attribute.name().to_owned(), attribute.value().to_owned()))
        .collect()
}

fn number(attributes: &HashMap<String, String>, name: &str) -> Option<f64> {
    attributes.get(name)?.trim().parse().ok()
}

impl Reader {
    // False when the document nests deeper than a plan does, which drops the whole document.
    fn walk(&mut self, node: Node<'_, '_>, parent: Option<&str>, depth: usize) -> bool {
        if depth >= MAXIMUM_DEPTH {
            return false;
        }
        let name = node.tag_name().name();
        let attributes = attributes(node);
        self.start(name, parent, &attributes);
        for child in node.children().filter(Node::is_element) {
            if !self.walk(child, Some(name), depth + 1) {
                return false;
            }
        }
        self.end(name);
        true
    }

    fn start(&mut self, name: &str, parent: Option<&str>, attributes: &HashMap<String, String>) {
        match name {
            "QueryPlan" if self.operators.is_empty() => {
                self.statement = Some(PendingStatement {
                    compile_time: number(attributes, "CompileTime"),
                    ..PendingStatement::default()
                });
            }
            "QueryTimeStats" if self.operators.is_empty() => {
                if let Some(statement) = &mut self.statement {
                    statement.elapsed_time = number(attributes, "ElapsedTime");
                }
            }
            "RelOp" => self.operators.push(Operator {
                attributes: attributes.clone(),
                object: None,
                counters: None,
                predicate: None,
                warnings: Vec::new(),
                children: Vec::new(),
            }),
            "Object" => {
                if let Some(current) = self.operators.last_mut()
                    && current.object.is_none()
                {
                    current.object = Some(attributes.clone());
                }
            }
            "RunTimeCountersPerThread" => {
                if let Some(current) = self.operators.last_mut() {
                    add_counters(attributes, current);
                }
            }
            "ScalarOperator" if parent == Some("Predicate") => {
                if let Some(current) = self.operators.last_mut()
                    && current.predicate.is_none()
                {
                    current.predicate = attributes.get("ScalarString").cloned();
                }
            }
            "MissingIndexGroup" => self.missing_index_impact = number(attributes, "Impact"),
            "MissingIndex" => {
                self.missing_index = Some(PendingMissingIndex {
                    impact: self.missing_index_impact,
                    table: attributes.clone(),
                    columns: HashMap::new(),
                    usage: None,
                });
            }
            "ColumnGroup" => {
                if let Some(pending) = &mut self.missing_index {
                    pending.usage = attributes.get("Usage").cloned();
                }
            }
            "Column" if parent == Some("ColumnGroup") => {
                if let Some(pending) = &mut self.missing_index
                    && let (Some(usage), Some(column)) = (pending.usage.clone(), attributes.get("Name"))
                {
                    pending.columns.entry(usage).or_default().push(column.clone());
                }
            }
            _ => {}
        }
        if parent == Some("Warnings") || name == "Warnings" {
            self.record_warning(name, attributes);
        }
    }

    fn end(&mut self, name: &str) {
        match name {
            "RelOp" => {
                let Some(finished) = self.operators.pop() else {
                    return;
                };
                let node = node(finished);
                if let Some(parent) = self.operators.last_mut() {
                    parent.children.push(node);
                } else if let Some(statement) = &mut self.statement {
                    statement.roots.push(node);
                }
            }
            "MissingIndex" => {
                if let Some(created) = self.missing_index.take().and_then(missing_index)
                    && let Some(statement) = &mut self.statement
                {
                    statement.missing_indexes.push(created);
                }
            }
            "QueryPlan" if self.operators.is_empty() => self.finish_statement(),
            _ => {}
        }
    }

    fn finish_statement(&mut self) {
        let Some(pending) = self.statement.take() else {
            return;
        };
        let Some(mut root) = tree::root(pending.roots) else {
            return;
        };
        root.warnings.extend(pending.warnings);
        root.missing_indexes.extend(pending.missing_indexes);
        self.statements.push(Statement {
            root,
            compile_time: pending.compile_time,
            elapsed_time: pending.elapsed_time,
        });
    }

    fn record_warning(&mut self, name: &str, attributes: &HashMap<String, String>) {
        let texts: Vec<String> = if name == "Warnings" {
            let mut flagged: Vec<&String> = attributes
                .iter()
                .filter(|(_, value)| value.as_str() == "true" || value.as_str() == "1")
                .map(|(key, _)| key)
                .collect();
            flagged.sort();
            flagged.into_iter().map(|key| words(key)).collect()
        } else {
            vec![warning_text(name, attributes)]
        };
        if texts.is_empty() {
            return;
        }
        if let Some(current) = self.operators.last_mut() {
            current.warnings.extend(texts);
        } else if let Some(statement) = &mut self.statement {
            statement.warnings.extend(texts);
        }
    }
}

fn warning_text(name: &str, attributes: &HashMap<String, String>) -> String {
    match name {
        "PlanAffectingConvert" => {
            let issue = attributes
                .get("ConvertIssue")
                .map(|issue| format!(" ({issue})"))
                .unwrap_or_default();
            let expression = attributes.get("Expression").map(String::as_str).unwrap_or_default();
            format!("Implicit conversion{issue}: {expression}")
        }
        "SpillToTempDb" => {
            let level = attributes
                .get("SpillLevel")
                .map(|level| format!(", level {level}"))
                .unwrap_or_default();
            format!("Spill to tempdb{level}")
        }
        "ColumnsWithNoStatistics" => "Columns with no statistics".to_owned(),
        _ => words(name),
    }
}

// "NoJoinPredicate" reads "No join predicate".
fn words(identifier: &str) -> String {
    let mut result = String::with_capacity(identifier.len() + 4);
    for (index, character) in identifier.chars().enumerate() {
        if index == 0 {
            result.push(character);
            continue;
        }
        if character.is_uppercase() {
            result.push(' ');
        }
        result.extend(character.to_lowercase());
    }
    result
}

fn add_counters(attributes: &HashMap<String, String>, target: &mut Operator) {
    let counters = target.counters.get_or_insert_with(Counters::default);
    counters.rows += number(attributes, "ActualRows").unwrap_or(0.0);
    counters.executions += number(attributes, "ActualExecutions").unwrap_or(0.0);
    if let Some(elapsed) = number(attributes, "ActualElapsedms") {
        counters.elapsed_ms = Some(counters.elapsed_ms.unwrap_or(0.0).max(elapsed));
    }
    if let Some(reads) = number(attributes, "ActualLogicalReads") {
        counters.logical_reads = Some(counters.logical_reads.unwrap_or(0.0) + reads);
    }
}

fn node(source: Operator) -> QueryPlanNode {
    let attributes = &source.attributes;
    let object = source.object.as_ref();
    let mut properties = BTreeMap::new();
    let physical = attributes
        .get("PhysicalOp")
        .cloned()
        .unwrap_or_else(|| "Unknown".to_owned());
    if let Some(logical) = attributes.get("LogicalOp").filter(|logical| **logical != physical) {
        properties.insert("Logical Operation".to_owned(), logical.clone());
    }
    let mut put = |key: &str, value: Option<String>| {
        if let Some(value) = value {
            properties.insert(key.to_owned(), value);
        }
    };
    put(
        "Index Name",
        object
            .and_then(|object| object.get("Index"))
            .map(|index| unbracketed(index)),
    );
    put("Index Kind", object.and_then(|object| object.get("IndexKind")).cloned());
    put("Predicate", source.predicate.clone());
    put("Execution Mode", attributes.get("EstimatedExecutionMode").cloned());
    if matches!(attributes.get("Parallel").map(String::as_str), Some("1" | "true")) {
        put("Parallel", Some("true".to_owned()));
    }
    put("Estimated I/O", attributes.get("EstimateIO").cloned());
    put("Estimated CPU", attributes.get("EstimateCPU").cloned());
    let repeats =
        number(attributes, "EstimateRebinds").unwrap_or(0.0) + number(attributes, "EstimateRewinds").unwrap_or(0.0);
    if repeats > 0.0 {
        put("Estimated Executions", Some(general(1.0 + repeats)));
    }
    // The counters total every execution and thread; the plan model holds per-execution values.
    let (mut actual_rows, mut actual_time, mut actual_loops) = (None, None, None);
    if let Some(counters) = &source.counters {
        actual_loops = bounded(counters.executions);
        if counters.executions > 0.0 {
            actual_rows = bounded(counters.rows / counters.executions);
            actual_time = counters.elapsed_ms.map(|elapsed| elapsed / counters.executions);
        } else {
            put("Execution", Some("Never executed".to_owned()));
        }
        put(
            "Logical Reads",
            counters.logical_reads.and_then(bounded).map(|reads| reads.to_string()),
        );
    }
    QueryPlanNode {
        operation: physical,
        relation: object
            .and_then(|object| object.get("Table"))
            .map(|name| unbracketed(name)),
        schema: object
            .and_then(|object| object.get("Schema"))
            .map(|name| unbracketed(name)),
        alias: object
            .and_then(|object| object.get("Alias"))
            .map(|name| unbracketed(name)),
        estimated_total_cost: number(attributes, "EstimatedTotalSubtreeCost"),
        estimated_rows: number(attributes, "EstimateRows").and_then(bounded),
        estimated_width: attributes.get("AvgRowSize").and_then(|width| width.trim().parse().ok()),
        actual_total_time: actual_time,
        actual_rows,
        actual_loops,
        properties,
        warnings: source.warnings,
        reported_total_actual_rows: source.counters.as_ref().and_then(|counters| bounded(counters.rows)),
        children: source.children,
        ..QueryPlanNode::default()
    }
}

// Equality columns lead the key, then inequality ones, the order the server builds its own suggestion in.
fn missing_index(pending: PendingMissingIndex) -> Option<QueryPlanMissingIndex> {
    let keys: Vec<&String> = ["EQUALITY", "INEQUALITY"]
        .iter()
        .filter_map(|usage| pending.columns.get(*usage))
        .flatten()
        .collect();
    let table = pending.table.get("Table")?;
    if keys.is_empty() {
        return None;
    }
    let qualified = [pending.table.get("Database"), pending.table.get("Schema"), Some(table)]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(".");
    let parts: Vec<String> = std::iter::once(unbracketed(table))
        .chain(keys.iter().map(|key| unbracketed(key)))
        .collect();
    let name: String = format!("IX_{}", parts.join("_"))
        .chars()
        .map(|character| if character.is_alphanumeric() { character } else { '_' })
        .take(MAX_INDEX_NAME_CHARS)
        .collect();
    let key_list = keys.iter().map(|key| key.as_str()).collect::<Vec<_>>().join(", ");
    let mut statement = format!("CREATE NONCLUSTERED INDEX [{name}] ON {qualified} ({key_list})");
    if let Some(included) = pending.columns.get("INCLUDE").filter(|included| !included.is_empty()) {
        statement.push_str(&format!(" INCLUDE ({})", included.join(", ")));
    }
    statement.push(';');
    Some(QueryPlanMissingIndex {
        impact: pending.impact,
        create_statement: statement,
    })
}

// An estimate past i64, which a large cross join can reach, is left out.
fn bounded(value: f64) -> Option<i64> {
    let rounded = value.round();
    // The casts are exact at these bounds, and the range check makes the conversion below lossless.
    let fits = rounded.is_finite() && rounded >= i64::MIN as f64 && rounded < i64::MAX as f64;
    fits.then_some(rounded as i64)
}

// As C's %g: six significant digits, no trailing zeros.
fn general(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return format!("{value}");
    }
    let exponent = value.abs().log10().floor();
    if !(-4.0..6.0).contains(&exponent) {
        let text = format!("{value:.5e}");
        let (mantissa, power) = text.split_once('e').unwrap_or((&text, "0"));
        let power: i32 = power.parse().unwrap_or(0);
        let sign = if power < 0 { '-' } else { '+' };
        return format!("{}e{sign}{:02}", trim_zeros(mantissa), power.abs());
    }
    // Between -4 and 5, so the cast is exact and never negative.
    let decimals = (5.0 - exponent).max(0.0) as usize;
    trim_zeros(&format!("{value:.decimals$}")).to_owned()
}

fn trim_zeros(text: &str) -> &str {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    }
}

// SQL Server brackets every name; a doubled closing bracket inside is one.
fn unbracketed(name: &str) -> String {
    match name.strip_prefix('[').and_then(|inner| inner.strip_suffix(']')) {
        Some(inner) => inner.replace("]]", "]"),
        None => name.to_owned(),
    }
}

#[cfg(test)]
#[path = "showplan_tests.rs"]
mod tests;
