//
//  QueryCommandAvailability.swift
//  TablePro
//

import Foundation

// The rules a query command and its tooltip share, pure so the enable matrix is decidable without a window.
enum QueryCommandAvailability {
    // Query > Explain, Explain With and the editor's Explain; an engine explains only through a variant it declares.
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
