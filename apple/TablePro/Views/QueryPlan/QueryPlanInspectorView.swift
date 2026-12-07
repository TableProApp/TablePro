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
        QueryPlanDetailPane(node: state.selectedNodeId.flatMap { QueryPlanTreeView.find($0, in: plan.rootNode) })
    }
}
