//
//  ChangeReviewText.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// A value as Review Changes writes it: NULL, Empty, DEFAULT and bytes read as they do in the grid. Dates and numbers
// keep the text the save sends, since a display format can make an old and a new value read the same.
struct ReviewedValueText: Equatable {
    // What a value takes in the detail pane before Show All, and in a line of the list.
    static let detailLimit = 300
    static let detailLineLimit = 8
    static let lineLimit = 60

    let text: String
    let spoken: String
    let isCut: Bool
    let isPlaceholder: Bool

    init(_ reviewed: ReviewedValue, nullDisplay: String, limit: Int = Self.detailLimit) {
        let placeholder = Self.placeholder(for: reviewed)
        if let placeholder {
            text = DataGridCellContent.resolvedDisplayText(
                Self.cut(reviewed.unloaded?.head ?? "", to: limit).text,
                placeholder: placeholder,
                nullDisplayString: nullDisplay
            )
            isCut = false
        } else if let hex = Self.hex(of: reviewed, for: .grid) {
            text = hex
            isCut = hex.hasSuffix("…")
        } else {
            let cut = Self.cut(reviewed.value.asText ?? "", to: limit)
            text = cut.isCut ? cut.text + "…" : cut.text
            isCut = cut.isCut
        }
        switch placeholder {
        case .null:
            spoken = String(localized: "No value (NULL)")
        case .unloaded(let byteCount):
            spoken = DataGridCellContent.unloadedSpokenText(byteCount: byteCount)
        default:
            spoken = text
        }
        // A default is SQL the save sends, and the grid draws it as the value it is about to be.
        isPlaceholder = placeholder != nil && placeholder != .defaultMarker
    }

    // The whole value, for the popover behind Show All.
    static func full(_ reviewed: ReviewedValue) -> String {
        hex(of: reviewed, for: .detail) ?? reviewed.value.asText ?? ""
    }

    private static func placeholder(for reviewed: ReviewedValue) -> DataGridCellPlaceholder? {
        if case .bytes(let data) = reviewed.value, data.isEmpty { return .empty }
        return DataGridCellContent.placeholder(
            for: reviewed.value,
            isAbsent: reviewed.isAbsent,
            isExpression: reviewed.isExpression,
            unloadedByteCount: reviewed.unloaded?.byteCount
        )
    }

    private static func hex(of reviewed: ReviewedValue, for context: BlobDisplayContext) -> String? {
        switch reviewed.value {
        case .null:
            return nil
        case .bytes(let data):
            return BlobFormattingService.shared.format(data, for: context)
        case .text(let text):
            guard reviewed.isBlob, !reviewed.isExpression else { return nil }
            return BlobFormattingService.shared.format(text, for: context)
        }
    }

    // Stops at the limit, so a value of many megabytes costs no more than a short one.
    private static func cut(_ text: String, to limit: Int) -> (text: String, isCut: Bool) {
        var end = text.startIndex
        var characters = 0
        var lines = 1
        while end < text.endIndex {
            if text[end].isNewline { lines += 1 }
            guard characters < limit, lines <= detailLineLimit else { return (String(text[..<end]), true) }
            characters += 1
            end = text.index(after: end)
        }
        return (text, false)
    }
}

// The two lines of a row in the list, and what VoiceOver reads for them.
struct ChangeReviewRowText: Equatable {
    // Nil for a row with nothing to name it, such as a new one left to its defaults.
    let name: AttributedString?
    let detail: AttributedString?
    let spoken: String

    init(_ row: ChangeReviewRow, nullDisplay: String) {
        func text(_ value: ReviewedValue) -> ReviewedValueText {
            ReviewedValueText(value, nullDisplay: nullDisplay, limit: ReviewedValueText.lineLimit)
        }
        func pair(_ cell: ReviewedCell) -> AttributedString {
            AttributedString("\(cell.column) = ") + text(cell.value).line
        }

        name = Self.joined(row.namingCells.map(pair))
        let start = [row.kind.reviewLabel, name.map { String($0.characters) }].compactMap { $0 }
        guard row.kind == .update else {
            let described = row.describingCells
            detail = Self.joined(described.map(pair))
            spoken = (start + described.map { "\($0.column) = \(text($0.value).spoken)" }).joined(separator: ", ")
            return
        }

        let changes = row.changedCells
        let shown = changes.prefix(ChangeReviewRow.namedValueCount)
        let rest = changes.count - shown.count
        let more = rest > 0 ? [String.localizedStringWithFormat(String(localized: "%lld more"), Int64(rest))] : []
        detail = Self.joined(shown.map { change in
            AttributedString("\(change.column) = ") + text(change.old).line + AttributedString(" → ") + text(change.new).line
        } + more.map { AttributedString($0) })
        spoken = (start + shown.map { change in
            String(
                format: String(localized: "%1$@ from %2$@ to %3$@"),
                change.column, text(change.old).spoken, text(change.new).spoken
            )
        } + more).joined(separator: ", ")
    }

    private static func joined(_ parts: [AttributedString]) -> AttributedString? {
        guard var line = parts.first else { return nil }
        for part in parts.dropFirst() {
            line += AttributedString(", ") + part
        }
        return line
    }
}

private extension ReviewedValueText {
    // One line, with NULL and the other stand-ins in italics as the grid has them, so the text "NULL" reads as text.
    var line: AttributedString {
        var line = AttributedString(text.sanitizedForCellDisplay)
        if isPlaceholder { line.inlinePresentationIntent = .emphasized }
        return line
    }
}

extension RowWriteKind {
    // The words of the bar that opens the review.
    var reviewLabel: String {
        switch self {
        case .insert: String(localized: "Added")
        case .update: String(localized: "Edited")
        case .delete: String(localized: "Deleted")
        }
    }

    var reviewSymbol: String {
        switch self {
        case .insert: "plus.circle"
        case .update: "pencil.circle"
        case .delete: "minus.circle"
        }
    }
}
