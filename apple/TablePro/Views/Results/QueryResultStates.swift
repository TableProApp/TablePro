//
//  QueryResultStates.swift
//  TablePro
//

import Foundation
import TableProUtilities

// The query results pane's settled states, worded here so the strings are tested without mounting a view.
enum QueryResultStates {
    static var previousResult: String {
        String(localized: "Showing the previous result.")
    }

    static func beforeFirstRun(run: PaneAction?) -> PaneState {
        .empty(PaneState.Empty(
            title: String(localized: "Run a Query to See Results"),
            // A new tab is always this editor, so it is where someone who doesn't write SQL learns they need none.
            message: String(localized: "To browse a table without writing a query, click it in the sidebar."),
            systemImage: "play",
            // Never prominent: the toolbar's Run is the window's one prominent button.
            secondary: run.map { [$0] } ?? []
        ))
    }

    static func notLoaded(tableName: String?, load: PaneAction) -> PaneState {
        .empty(PaneState.Empty(
            title: String(localized: "Table Not Loaded"),
            message: tableName.map { String(format: String(localized: "Loading “%@” was canceled."), $0) },
            systemImage: "tablecells",
            primary: load
        ))
    }

    static func noRows(executionTime: TimeInterval?) -> PaneState {
        .empty(PaneState.Empty(
            title: String(localized: "No Rows"),
            message: statementRanMessage(rowsAffected: 0, executionTime: executionTime),
            systemImage: "tablecells"
        ))
    }

    static func failed(_ failure: QueryFailure, steps: QueryFailureSteps) -> PaneState {
        .failed(PaneState.Failure(
            title: failure.title,
            message: failure.primary,
            systemImage: failure.symbolName,
            primary: steps.primary,
            secondary: steps.secondary,
            messageIdentifier: "query-error-message"
        ))
    }

    static var statementRanTitle: String {
        String(localized: "Statement Ran")
    }

    // Explicit keys: `String(localized:)` ignores inflection markup in a string built in code.
    static func statementRanMessage(rowsAffected: Int, executionTime: TimeInterval?) -> String? {
        let duration = executionTime.map(QueryDurationFormatter.string(from:))
        switch (rowsAffected, duration) {
        case (...0, nil):
            return nil
        case (...0, let duration?):
            return String(format: String(localized: "Ran in %@."), duration)
        case (1, nil):
            return String(localized: "1 row changed.")
        case (1, let duration?):
            return String(format: String(localized: "1 row changed in %@."), duration)
        case (_, nil):
            return String.localizedStringWithFormat(String(localized: "%lld rows changed."), Int64(rowsAffected))
        case (_, let duration?):
            return String.localizedStringWithFormat(String(localized: "%1$lld rows changed in %2$@."), Int64(rowsAffected), duration)
        }
    }
}
