//
//  QueryPlanTreeView.swift
//  TablePro
//
//  The plan as an outline. The selected step's details are in the window's inspector.
//

import SwiftUI

struct QueryPlanTreeView: View {
    let plan: QueryPlan
    let metric: QueryPlanBarMetric?
    @Binding var selectedNodeId: UUID?

    var body: some View {
        QueryPlanOutlineView(plan: plan, metric: metric, selectedNodeId: $selectedNodeId)
    }

    static func find(_ id: UUID, in node: QueryPlanNode) -> QueryPlanNode? {
        if node.id == id { return node }
        for child in node.children {
            if let found = find(id, in: child) { return found }
        }
        return nil
    }
}

extension QueryPlanNode {
    var childrenOrNil: [QueryPlanNode]? {
        children.isEmpty ? nil : children
    }
}
