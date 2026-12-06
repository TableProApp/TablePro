//
//  QueryCommandAvailability.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// What the query tab's bar can do right now, pure so the enable matrix is decidable without mounting a view. Each hint
// says why a control is dim, since a control that dims without explaining is the one thing a reader cannot act on.
struct QueryCommandAvailability {
    let canExplain: Bool
    let canFormat: Bool
    let canSaveAsFavorite: Bool
    let explainVariants: [ExplainVariant]
    let aiActions: AIQueryActionAvailability

    let explainHint: String
    let formatHint: String
    let favoriteHint: String
    let aiReviewHint: String

    init(
        isConnected: Bool,
        hasQueryText: Bool,
        isExecuting: Bool,
        explainVariants: [ExplainVariant],
        supportsFormatting: Bool = true,
        aiActions: AIQueryActionAvailability = .hidden,
        shortcutHint: (String, ShortcutAction) -> String
    ) {
        self.explainVariants = explainVariants
        self.aiActions = aiActions
        aiReviewHint = aiActions.hint(base: shortcutHint(AIQueryAction.review.menuTitle, .aiReviewQuery))
        canExplain = Self.canExplain(
            isConnected: isConnected,
            hasQueryText: hasQueryText,
            isExecuting: isExecuting,
            supportsExplain: !explainVariants.isEmpty
        )
        // Formatting rewrites text the reader already has, so it does not wait for a server.
        canFormat = hasQueryText && supportsFormatting
        canSaveAsFavorite = hasQueryText

        explainHint = Self.hint(
            base: shortcutHint(String(localized: "Explain"), .explainQuery),
            reason: explainVariants.isEmpty
                ? String(localized: "This database does not explain statements.")
                : Self.blockedReason(isConnected: isConnected, hasQueryText: hasQueryText, isExecuting: isExecuting)
        )
        formatHint = Self.hint(
            base: shortcutHint(String(localized: "Format"), .formatQuery),
            reason: !supportsFormatting
                ? String(localized: "This query language has no formatter.")
                : hasQueryText ? nil : String(localized: "There is nothing to format yet.")
        )
        favoriteHint = Self.hint(
            base: shortcutHint(String(localized: "Save as Favorite"), .saveAsFavorite),
            reason: hasQueryText ? nil : String(localized: "There is nothing to save yet.")
        )
    }

    // Shared by the bar and the Query menu; an engine explains only through a variant it declares.
    static func canExplain(isConnected: Bool, hasQueryText: Bool, isExecuting: Bool, supportsExplain: Bool) -> Bool {
        isConnected && hasQueryText && !isExecuting && supportsExplain
    }

    // The toolbar's Run and Stop tooltips, so a dim one still says why.
    static func runHint(base: String, isConnected: Bool, hasQueryText: Bool, isExecuting: Bool) -> String {
        hint(base: base, reason: blockedReason(isConnected: isConnected, hasQueryText: hasQueryText, isExecuting: isExecuting))
    }

    // A batch whose COMMIT is on the wire is running and nothing can stop it.
    static func stopHint(base: String, isExecuting: Bool, isStoppable: Bool) -> String {
        hint(
            base: base,
            reason: isExecuting && !isStoppable
                ? String(localized: "The batch is committing and cannot be stopped.")
                : nil
        )
    }

    private static func blockedReason(isConnected: Bool, hasQueryText: Bool, isExecuting: Bool) -> String? {
        if isExecuting { return String(localized: "A query is already running.") }
        if !hasQueryText { return String(localized: "There is nothing to run yet.") }
        if !isConnected { return String(localized: "This connection is not available.") }
        return nil
    }

    private static func hint(base: String, reason: String?) -> String {
        guard let reason else { return base }
        return "\(base)\n\(reason)"
    }
}

// The container this tab's SQL runs in, named by the editor bar's leading control.
struct QueryScopeBarModel {
    let containers: [DatabaseMetadata]
    let selectedName: String
    let entityName: String
    let isReadOnly: Bool
    let schemaName: String?
}
