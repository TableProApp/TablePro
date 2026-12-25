//
//  QueryPlanStepCommandTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
struct QueryPlanStepCommandTests {
    private func node(_ operation: String, children: [QueryPlanNode] = []) -> QueryPlanNode {
        QueryPlanNode(
            operation: operation,
            relation: nil, schema: nil, alias: nil,
            estimatedStartupCost: nil,
            estimatedTotalCost: nil,
            estimatedRows: nil,
            estimatedWidth: nil,
            actualStartupTime: nil,
            actualTotalTime: nil,
            actualRows: nil,
            actualLoops: nil,
            properties: [:],
            children: children
        )
    }

    private func plan(_ root: QueryPlanNode) -> QueryPlan {
        QueryPlan(rootNode: root, planningTime: nil, executionTime: nil, rawText: "")
    }

    private func mount(_ plan: QueryPlan) -> (outline: QueryPlanOutline, coordinator: QueryPlanOutlineCoordinator) {
        let outline = QueryPlanOutline()
        let coordinator = QueryPlanOutlineCoordinator()
        outline.dataSource = coordinator
        outline.delegate = coordinator
        coordinator.configureColumns(on: outline)
        outline.outlineTableColumn = outline.tableColumns.first
        coordinator.outlineView = outline
        outline.coordinator = coordinator
        coordinator.update(plan: plan, metric: nil, differentiateWithoutColor: false)
        return (outline, coordinator)
    }

    private func item(_ action: Selector) -> NSMenuItem {
        NSMenuItem(title: "", action: action, keyEquivalent: "")
    }

    @Test("View > Collapse All and Expand All close and open the focused plan")
    func menuBarOpensAndClosesThePlan() {
        let mounted = mount(plan(node("Hash Join", children: [node("Sort", children: [node("Seq Scan")])])))
        #expect(mounted.outline.numberOfRows == 3)
        #expect(mounted.outline.validateUserInterfaceItem(
            item(#selector(OutlineExpansionCommandResponding.collapseAllRows(_:)))
        ))

        mounted.outline.collapseAllRows(nil)
        #expect(mounted.outline.numberOfRows == 1)

        mounted.outline.expandAllRows(nil)
        #expect(mounted.outline.numberOfRows == 3)
    }

    @Test("A plan of one step dims both")
    func oneStepHasNothingToOpen() {
        let mounted = mount(plan(node("Seq Scan")))
        #expect(!mounted.outline.validateUserInterfaceItem(
            item(#selector(OutlineExpansionCommandResponding.expandAllRows(_:)))
        ))
        #expect(!mounted.outline.validateUserInterfaceItem(
            item(#selector(OutlineExpansionCommandResponding.collapseAllRows(_:)))
        ))
    }

    @Test("The inspector's menu copies the selected step, and has none without a selection")
    func selectedStep() {
        let child = node("Seq Scan")
        let plan = plan(node("Hash Join", children: [child]))
        let state = QueryPlanViewState()
        #expect(state.selectedNode(in: plan) == nil)

        state.selectedNodeId = child.id
        #expect(state.selectedNode(in: plan)?.operation == "Seq Scan")
    }
}
