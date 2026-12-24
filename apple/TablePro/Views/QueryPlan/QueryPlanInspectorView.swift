//
//  QueryPlanInspectorView.swift
//  TablePro
//

import SwiftUI

// The window's inspector while a plan is on screen: the step selected in the diagram or the outline.
struct QueryPlanInspectorView: View {
    let plan: QueryPlan
    @ObservedObject var state: QueryPlanViewState

    init(source: QueryPlanInspectorSource) {
        plan = source.plan
        state = source.state
    }

    var body: some View {
        QueryPlanDetailPane(node: state.selectedNode(in: plan))
    }
}

// The step menu's copies in the inspector's header menu. Its own view so it observes the selected step.
struct QueryPlanStepCommands: View {
    let plan: QueryPlan
    @ObservedObject var state: QueryPlanViewState

    init(source: QueryPlanInspectorSource) {
        plan = source.plan
        state = source.state
    }

    var body: some View {
        let node = state.selectedNode(in: plan)
        Button(String(localized: "Copy Node Details")) {
            guard let node else { return }
            ClipboardService.shared.writeText(QueryPlanNodeSummary.text(for: node))
        }
        .disabled(node == nil)
        Button(String(localized: "Copy Operation")) {
            guard let node else { return }
            ClipboardService.shared.writeText(node.operation)
        }
        .disabled(node == nil)
    }
}

extension QueryPlanViewState {
    func selectedNode(in plan: QueryPlan) -> QueryPlanNode? {
        selectedNodeId.flatMap { QueryPlanTreeView.find($0, in: plan.rootNode) }
    }
}
