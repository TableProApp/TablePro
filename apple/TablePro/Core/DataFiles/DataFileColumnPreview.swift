//
//  DataFileColumnPreview.swift
//  TablePro
//

import Foundation
import TableProTabular

struct DataFileColumnSample: Equatable {
    let text: String
    let isNull: Bool
}

// What a column command will make of the first rows, through the same functions the command runs.
enum DataFileColumnPreview {
    static let rowLimit = 5

    enum SplitInputError: Error, Equatable {
        case emptySeparator
        case invalidExpression
    }

    static func splitSeparator(_ text: String, isRegularExpression: Bool) -> Result<TabularSplitSeparator, SplitInputError> {
        guard !text.isEmpty else { return .failure(.emptySeparator) }
        guard isRegularExpression else { return .success(.literal(text)) }
        guard let expression = try? NSRegularExpression(pattern: text) else { return .failure(.invalidExpression) }
        return .success(.regularExpression(expression))
    }

    // Every row padded to the widest one, as the split fills short rows with empty cells; a null splits to one empty piece.
    static func split(_ samples: [DataFileColumnSample], by separator: TabularSplitSeparator) -> [[String]] {
        split(samples.map { $0.isNull ? nil : $0.text }, by: separator)
    }

    static func split(_ values: [String?], by separator: TabularSplitSeparator) -> [[String]] {
        let pieces = values.map { $0.map { separator.pieces(of: $0) } ?? [""] }
        let width = max(1, pieces.map(\.count).max() ?? 1)
        return pieces.map { $0 + Array(repeating: "", count: width - $0.count) }
    }

    static func splitColumnNames(base: String, count: Int) -> [String] {
        (0..<count).map { "\(base) \($0 + 1)" }
    }

    // Merge reads each cell's text, a null's included, as `TabularColumnSplit.merge` does.
    static func merge(_ rows: [[DataFileColumnSample]], separator: String) -> [String] {
        rows.map { row in
            TabularColumnSplit.mergedText(row.first?.text ?? "", row.dropFirst().first?.text ?? "", separator: separator)
        }
    }
}

// The separators Merge offers by name, so a single space is never an invisible field.
enum DataFileMergeSeparator: String, CaseIterable, Identifiable {
    case space
    case comma
    case commaAndSpace
    case hyphen
    case none
    case custom

    var id: String { rawValue }

    var title: String {
        switch self {
        case .space: String(localized: "Space")
        case .comma: String(localized: "Comma")
        case .commaAndSpace: String(localized: "Comma and Space")
        case .hyphen: String(localized: "Hyphen")
        case .none: String(localized: "None")
        case .custom: String(localized: "Other")
        }
    }

    func text(custom: String) -> String {
        switch self {
        case .space: " "
        case .comma: ","
        case .commaAndSpace: ", "
        case .hyphen: "-"
        case .none: ""
        case .custom: custom
        }
    }
}
