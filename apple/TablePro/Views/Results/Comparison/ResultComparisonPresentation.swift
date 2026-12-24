//
//  ResultComparisonPresentation.swift
//  TablePro
//

import Foundation

internal struct ResultComparisonNotice: Identifiable, Equatable {
    internal let message: String
    internal let detail: String

    internal var id: String { message }
}

// What a window with nothing to compare says. With another result open, a menu beside it offers the choice.
internal struct ResultComparisonIdleState: Equatable {
    internal let title: String
    internal let systemImage: String
    internal let message: String

    internal init(_ reason: ResultComparisonIdleReason, offersOthers: Bool) {
        switch reason {
        case .noCandidates:
            title = String(localized: "No Result to Compare With")
            systemImage = "tablecells"
            message = String(localized: "Run another query in this tab, or pin a result in another tab.")
        case .notChosen:
            title = String(localized: "Choose a Result")
            systemImage = "arrow.left.arrow.right"
            message = String(localized: "Pick the result to compare this one with.")
        case .rightClosed:
            title = String(localized: "Result Closed")
            systemImage = "xmark.circle"
            message = offersOthers
                ? String(localized: "That result is no longer open. Choose another one.")
                : String(localized: "That result is no longer open. Run another query in this tab, or pin a result in another tab.")
        case .noCommonColumns:
            title = String(localized: "No Columns in Common")
            systemImage = "tablecells"
            message = offersOthers
                ? String(localized: "The two results share no column name. Choose another result.")
                : String(localized: "The two results share no column name. Run a query with the same columns in this tab, or pin a result in another tab.")
        }
    }
}

extension ResultComparisonModel {
    internal var subtitle: String {
        if case .comparing = state { return String(localized: "Comparing…") }
        if isRefreshing { return String(localized: "Comparing…") }
        guard let comparison else { return "" }
        return String(
            format: String(localized: "%1$d only left, %2$d only right, %3$d changed, %4$d same"),
            comparison.count(of: .onlyLeft),
            comparison.count(of: .onlyRight),
            comparison.count(of: .changed),
            comparison.count(of: .same)
        )
    }

    internal var rightTitle: String {
        candidates.first { $0.id == rightId }?.title ?? String(localized: "Choose a Result")
    }

    internal var keySummary: String {
        guard let pairing, !keyPairs.isEmpty else { return String(localized: "Whole Rows") }
        return keyPairs.map { pairing.pairs[$0].name }.joined(separator: ", ")
    }

    internal var notices: [ResultComparisonNotice] {
        [truncationNotice, columnsNotice].compactMap { $0 }
    }

    private var truncationNotice: ResultComparisonNotice? {
        switch (left.isTruncated, right?.isTruncated ?? false) {
        case (true, true):
            return ResultComparisonNotice(
                message: String(localized: "Both Results Stopped at the Row Cap"),
                detail: String(localized: "They're compared on the rows they hold. A row past the cap can show as only on one side.")
            )
        case (true, false):
            return ResultComparisonNotice(
                message: String(localized: "The Left Result Stopped at the Row Cap"),
                detail: String(
                    format: String(localized: "It's compared on the %@ rows it holds. A row past the cap can show as only on the right."),
                    left.rows.count.formatted()
                )
            )
        case (false, true):
            return ResultComparisonNotice(
                message: String(localized: "The Right Result Stopped at the Row Cap"),
                detail: String(
                    format: String(localized: "It's compared on the %@ rows it holds. A row past the cap can show as only on the left."),
                    (right?.rows.count ?? 0).formatted()
                )
            )
        case (false, false):
            return nil
        }
    }

    private var columnsNotice: ResultComparisonNotice? {
        guard let pairing, !pairing.pairs.isEmpty else { return nil }
        var lines: [String] = []
        if !pairing.leftOnly.isEmpty {
            lines.append(String(
                format: String(localized: "Only in the left result: %@"), pairing.leftOnly.joined(separator: ", ")
            ))
        }
        if !pairing.rightOnly.isEmpty {
            lines.append(String(
                format: String(localized: "Only in the right result: %@"), pairing.rightOnly.joined(separator: ", ")
            ))
        }
        guard !lines.isEmpty else { return nil }
        return ResultComparisonNotice(
            message: String(localized: "Some Columns Aren't Compared"),
            detail: lines.joined(separator: "\n")
        )
    }
}
