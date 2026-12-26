// The fixtures keep the shape SQL Server 2022 (16.0.4135) returned for a three-table join, trimmed to the elements the
// parser reads, as the macOS app's parser tests do.

use super::*;
use crate::plan::ExplainPlanFormat;

const NS: &str =
    r#"xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan" Version="1.564" Build="16.0.4135.4""#;

fn actual() -> String {
    [
        &format!(r#"<ShowPlanXML {NS}><BatchSequence><Batch><Statements>"#),
        r#"<StmtSimple StatementText="SELECT c.name FROM customers c JOIN orders o ON o.customer_id = c.id" StatementType="SELECT" StatementSubTreeCost="0.104866">"#,
        r#"<QueryPlan DegreeOfParallelism="1" CompileTime="249">"#,
        r#"<Warnings><PlanAffectingConvert ConvertIssue="Seek Plan" Expression="CONVERT_IMPLICIT(nvarchar(50),[c].[city],0)=N'city7'"/></Warnings>"#,
        r#"<QueryTimeStats ElapsedTime="114" CpuTime="114"/>"#,
        r#"<RelOp NodeId="0" PhysicalOp="Hash Match" LogicalOp="Inner Join" EstimateRows="213.12" EstimateIO="0" EstimateCPU="0.0405522" AvgRowSize="132" EstimatedTotalSubtreeCost="0.104866" Parallel="0" EstimateRebinds="0" EstimateRewinds="0" EstimatedExecutionMode="Row">"#,
        r#"<RunTimeInformation><RunTimeCountersPerThread Thread="0" ActualRows="14" ActualElapsedms="33" ActualEndOfScans="1" ActualExecutions="1"/></RunTimeInformation>"#,
        r#"<Hash><DefinedValues/>"#,
        r#"<RelOp NodeId="1" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan" EstimateRows="80" AvgRowSize="122" EstimatedTotalSubtreeCost="0.0114079" Parallel="0" EstimateRebinds="0" EstimateRewinds="0">"#,
        r#"<Warnings NoJoinPredicate="1"/>"#,
        r#"<RunTimeInformation>"#,
        r#"<RunTimeCountersPerThread Thread="1" ActualRows="30" ActualElapsedms="2" ActualLogicalReads="5" ActualExecutions="2"/>"#,
        r#"<RunTimeCountersPerThread Thread="2" ActualRows="10" ActualElapsedms="3" ActualLogicalReads="6" ActualExecutions="2"/>"#,
        r#"</RunTimeInformation>"#,
        r#"<IndexScan Ordered="0"><DefinedValues/>"#,
        r#"<Object Database="[probe]" Schema="[dbo]" Table="[customers]" Index="[PK__customer]" Alias="[c]" IndexKind="Clustered"/>"#,
        r#"<Predicate><ScalarOperator ScalarString="[probe].[dbo].[customers].[city] as [c].[city]='city7'"><Const ConstValue="'city7'"/></ScalarOperator></Predicate>"#,
        r#"</IndexScan></RelOp>"#,
        r#"<RelOp NodeId="2" PhysicalOp="Sort" LogicalOp="Sort" EstimateRows="40" AvgRowSize="20" EstimatedTotalSubtreeCost="0.05" Parallel="0" EstimateRebinds="0" EstimateRewinds="0">"#,
        r#"<Warnings><SpillToTempDb SpillLevel="1" SpilledThreadCount="1"/></Warnings>"#,
        r#"<RunTimeInformation><RunTimeCountersPerThread Thread="0" ActualRows="0" ActualExecutions="0"/></RunTimeInformation>"#,
        r#"<Sort Distinct="0"><RelOp NodeId="3" PhysicalOp="Table Scan" LogicalOp="Table Scan" EstimateRows="40" AvgRowSize="20" EstimatedTotalSubtreeCost="0.01" Parallel="0" EstimateRebinds="0" EstimateRewinds="0">"#,
        r#"<TableScan><Object Database="[probe]" Schema="[dbo]" Table="[orders]" Alias="[o]"/></TableScan></RelOp></Sort>"#,
        r#"</RelOp>"#,
        r#"</Hash></RelOp>"#,
        r#"</QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#,
    ]
    .concat()
}

fn missing_index() -> String {
    [
        &format!(r#"<ShowPlanXML {NS}><BatchSequence><Batch><Statements>"#),
        r#"<StmtSimple StatementText="SELECT id FROM orders WHERE status = 'open' AND total &gt; 10" StatementType="SELECT">"#,
        r#"<QueryPlan CompileTime="2">"#,
        r#"<MissingIndexes><MissingIndexGroup Impact="93.5"><MissingIndex Database="[probe]" Schema="[dbo]" Table="[orders]">"#,
        r#"<ColumnGroup Usage="EQUALITY"><Column Name="[status]" ColumnId="4"/></ColumnGroup>"#,
        r#"<ColumnGroup Usage="INEQUALITY"><Column Name="[total]" ColumnId="3"/></ColumnGroup>"#,
        r#"<ColumnGroup Usage="INCLUDE"><Column Name="[id]" ColumnId="1"/></ColumnGroup>"#,
        r#"</MissingIndex></MissingIndexGroup></MissingIndexes>"#,
        r#"<RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan" EstimateRows="12" AvgRowSize="11" EstimatedTotalSubtreeCost="0.0114" Parallel="0" EstimateRebinds="0" EstimateRewinds="0">"#,
        r#"<IndexScan><Object Database="[probe]" Schema="[dbo]" Table="[orders]" Index="[PK_orders]"/></IndexScan></RelOp>"#,
        r#"</QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#,
    ]
    .concat()
}

fn parsed(text: &str) -> QueryPlan {
    parse(text).expect("a plan")
}

fn property<'a>(node: &'a QueryPlanNode, key: &str) -> Option<&'a str> {
    node.properties.get(key).map(String::as_str)
}

#[test]
fn a_rel_op_nested_in_its_parents_operator_element_is_that_parents_child() {
    let plan = parsed(&actual());

    assert_eq!(plan.root.operation, "Hash Match");
    assert_eq!(property(&plan.root, "Logical Operation"), Some("Inner Join"));
    let children: Vec<&str> = plan
        .root
        .children
        .iter()
        .map(|child| child.operation.as_str())
        .collect();
    assert_eq!(children, ["Clustered Index Scan", "Sort"]);
    assert_eq!(plan.root.children[1].children[0].operation, "Table Scan");
}

#[test]
fn object_index_estimates_and_the_predicate_land_where_the_plan_view_reads_them() {
    let plan = parsed(&actual());
    let scan = &plan.root.children[0];

    assert_eq!(scan.relation.as_deref(), Some("customers"));
    assert_eq!(scan.schema.as_deref(), Some("dbo"));
    assert_eq!(scan.alias.as_deref(), Some("c"));
    assert_eq!(property(scan, "Index Name"), Some("PK__customer"));
    assert_eq!(
        property(scan, "Predicate"),
        Some("[probe].[dbo].[customers].[city] as [c].[city]='city7'")
    );
    assert_eq!(scan.estimated_total_cost, Some(0.0114079));
    assert_eq!(scan.estimated_rows, Some(80));
    assert_eq!(scan.estimated_width, Some(122));
    assert_eq!(plan.root.estimated_rows, Some(213));
    assert_eq!(plan.planning_time, Some(249.0));
    assert_eq!(plan.execution_time, Some(114.0));
    assert!(plan.root.cost_fraction.is_some());
}

#[test]
fn run_time_counters_total_every_thread_and_read_back_per_execution() {
    let plan = parsed(&actual());
    let scan = &plan.root.children[0];
    let sort = &plan.root.children[1];

    assert_eq!(scan.actual_loops, Some(4));
    assert_eq!(scan.actual_rows, Some(10));
    assert_eq!(scan.actual_total_time, Some(0.75));
    assert_eq!(scan.reported_total_actual_rows, Some(40));
    assert_eq!(sort.reported_total_actual_rows, Some(0));
    assert_eq!(property(scan, "Logical Reads"), Some("11"));
    assert_eq!(plan.root.actual_rows, Some(14));
    assert_eq!(plan.root.actual_total_time, Some(33.0));
    assert_eq!(property(sort, "Execution"), Some("Never executed"));
}

#[test]
fn a_warning_lands_on_its_node_and_a_statement_warning_on_the_statements_root() {
    let plan = parsed(&actual());

    assert_eq!(
        plan.root.warnings,
        ["Implicit conversion (Seek Plan): CONVERT_IMPLICIT(nvarchar(50),[c].[city],0)=N'city7'"]
    );
    assert_eq!(plan.root.children[0].warnings, ["No join predicate"]);
    assert_eq!(plan.root.children[1].warnings, ["Spill to tempdb, level 1"]);
    assert!(plan.root.children[1].children[0].warnings.is_empty());
}

#[test]
fn a_missing_index_is_a_create_index_with_equality_columns_first_and_included_ones_after() {
    let plan = parsed(&missing_index());

    assert_eq!(
        plan.root.missing_indexes,
        [QueryPlanMissingIndex {
            impact: Some(93.5),
            create_statement: "CREATE NONCLUSTERED INDEX [IX_orders_status_total] ON [probe].[dbo].[orders] \
                               ([status], [total]) INCLUDE ([id]);"
                .to_owned(),
        }]
    );
}

#[test]
fn one_document_per_planned_statement_under_one_root() {
    let plan = parsed(&format!("{}\n{}", actual(), missing_index()));

    assert_eq!(plan.root.operation, "Query Plan");
    let children: Vec<&str> = plan
        .root
        .children
        .iter()
        .map(|child| child.operation.as_str())
        .collect();
    assert_eq!(children, ["Hash Match", "Clustered Index Scan"]);
    assert_eq!(plan.planning_time, Some(251.0));
}

#[test]
fn documents_split_on_each_showplan_start() {
    let text = format!("{}\n{}", actual(), missing_index());

    let found = documents(&text);

    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|document| document.starts_with(DOCUMENT_START)));
    assert!(found[0].ends_with("</ShowPlanXML>"));
}

#[test]
fn an_estimate_past_i64_is_left_out() {
    let huge = missing_index().replace(r#"EstimateRows="12""#, r#"EstimateRows="1e20""#);

    let plan = parsed(&huge);

    assert_eq!(plan.root.estimated_rows, None);
    assert_eq!(plan.root.estimated_total_cost, Some(0.0114));
}

#[test]
fn text_that_holds_no_showplan_is_not_a_plan() {
    for text in ["", "not xml", "<ShowPlanXML", "<Other/>"] {
        assert_eq!(parse(text), None, "{text:?}");
    }
}

#[test]
fn a_document_nested_past_the_walk_depth_is_dropped() {
    let mut nested = String::from(r#"<RelOp PhysicalOp="Leaf"/>"#);
    for _ in 0..MAXIMUM_DEPTH {
        nested = format!(r#"<RelOp PhysicalOp="Nested Loops"><NestedLoops>{nested}</NestedLoops></RelOp>"#);
    }
    let text = format!(r#"<ShowPlanXML {NS}><QueryPlan>{nested}</QueryPlan></ShowPlanXML>"#);

    // Through the registry, whose thread has the stack a walk this deep needs.
    let plan = super::super::parse(ExplainPlanFormat::SQL_SERVER_SHOWPLAN_XML.as_str(), &text);

    assert_eq!(plan, None);
}

#[test]
fn estimated_executions_read_as_c_prints_them() {
    assert_eq!(general(1.0), "1");
    assert_eq!(general(3.5), "3.5");
    assert_eq!(general(1_234_567.0), "1.23457e+06");
    assert_eq!(general(0.000_012_5), "1.25e-05");
}

#[test]
fn the_registry_reads_the_sql_server_format() {
    let plan = super::super::parse(ExplainPlanFormat::SQL_SERVER_SHOWPLAN_XML.as_str(), &missing_index());

    assert_eq!(
        plan.map(|plan| plan.root.operation),
        Some("Clustered Index Scan".to_owned())
    );
}

#[test]
fn a_plan_nested_past_the_stack_is_left_to_the_raw_view() {
    let deep = format!("<ShowPlanXML {NS}>{}", "<RelOp>".repeat(500_000));
    assert!(super::super::parse(ExplainPlanFormat::SQL_SERVER_SHOWPLAN_XML.as_str(), &deep).is_none());
}
