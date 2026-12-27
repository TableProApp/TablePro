//
//  QueryPlanTreeBuilder.swift
//  TablePro
//
//  Shared tree assembly for the text-based EXPLAIN parsers.
//

import Foundation

enum QueryPlanTreeBuilder {
    /// Returns the single root, or wraps several roots in one synthetic node whose cost is the
    /// sum of the roots that report one, so cost fractions stay relative to a real total.
    static func root(from roots: [QueryPlanNode]) -> QueryPlanNode? {
        if roots.count == 1 { return roots[0] }
        guard !roots.isEmpty else { return nil }

        let costs = roots.compactMap(\.estimatedTotalCost)
        return QueryPlanNode(
            operation: "Query Plan",
            relation: nil, schema: nil, alias: nil,
            estimatedStartupCost: nil,
            estimatedTotalCost: costs.isEmpty ? nil : costs.reduce(0, +),
            estimatedRows: nil, estimatedWidth: nil,
            actualStartupTime: nil, actualTotalTime: nil,
            actualRows: nil, actualLoops: nil,
            properties: [:],
            children: roots
        )
    }
}
