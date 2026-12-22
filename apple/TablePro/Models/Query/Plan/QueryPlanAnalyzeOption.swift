//
//  QueryPlanAnalyzeOption.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension ExplainVariant {
    // ANALYZE runs the statement it plans, so the execution gate has to see the statement, not a plain EXPLAIN.
    var runsStatement: Bool {
        switch step {
        case .sqlPrefix:
            return sqlPrefix.uppercased().contains("ANALYZE")
        case .driver(let runsStatement):
            return runsStatement
        @unknown default:
            return false
        }
    }
}

// The plan bar's Analyze switch: the plan the engine estimates and the one it measures by running the statement.
// Offered only for a plan run from a declared variant whose engine declares the other kind too.
struct QueryPlanAnalyzeOption {
    let isAnalyzed: Bool
    let counterpart: ExplainVariant

    static func resolve(variants: [ExplainVariant], planVariant: QueryPlanVariantKey?) -> QueryPlanAnalyzeOption? {
        guard let planVariant,
              let current = variants.first(where: { QueryPlanVariantKey.declared($0.id) == planVariant }) else {
            return nil
        }
        let others = variants.filter { $0.runsStatement != current.runsStatement }
        guard let counterpart = others.first(where: { $0.format == current.format }) ?? others.first else {
            return nil
        }
        return QueryPlanAnalyzeOption(isAnalyzed: current.runsStatement, counterpart: counterpart)
    }

    // A rerun has to reach what the plan described: the database and schema it ran in, and no bind values, which
    // the plan's own text no longer carries.
    static func resolve(
        variants: [ExplainVariant],
        context: QueryPlanContext?,
        currentScope: QueryPlanScope
    ) -> QueryPlanAnalyzeOption? {
        guard let context, context.skipReason != .parameterized, context.identity.scope == currentScope else {
            return nil
        }
        return resolve(variants: variants, planVariant: context.identity.variantKey)
    }
}
