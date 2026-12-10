//
//  DataGridCellContent.swift
//  TablePro
//

import Foundation
import TableProPluginKit

enum DataGridCellPlaceholder: Equatable {
    case null
    case empty
    case defaultMarker
    // A new row's NULL in a column the table refuses NULL for, so the save would fail without a value.
    case required
    // The row has no field for the column, which a document store tells apart from NULL.
    case absent
    case unloaded(byteCount: Int)
}

struct DataGridCellContent {
    let displayText: String
    let rawValue: String?
    let placeholder: DataGridCellPlaceholder?

    static func placeholder(
        for rawValue: PluginCellValue,
        isAbsent: Bool = false,
        isExpression: Bool = false,
        unloadedByteCount: Int? = nil,
        marksEmptyText: Bool = true,
        isRequired: Bool = false
    ) -> DataGridCellPlaceholder? {
        if let unloadedByteCount { return .unloaded(byteCount: unloadedByteCount) }
        guard !isAbsent else { return isRequired ? .required : .absent }
        if rawValue.isColumnDefault(isExpression: isExpression) { return .defaultMarker }
        switch rawValue {
        case .null:
            return isRequired ? .required : .null
        case .text(let value):
            return value.isEmpty && marksEmptyText ? .empty : nil
        case .bytes:
            return nil
        }
    }

    static func resolvedDisplayText(
        _ displayText: String,
        placeholder: DataGridCellPlaceholder?,
        nullDisplayString: String
    ) -> String {
        switch placeholder {
        case .none:
            return displayText
        case .null:
            return nullDisplayString
        case .empty:
            return String(localized: "Empty")
        case .defaultMarker:
            return String(localized: "DEFAULT")
        case .required:
            return requiredText
        case .absent:
            return absentFieldText
        case .unloaded(let byteCount):
            // A text value left on the server arrives with its first characters, shown as the start of a longer value.
            return displayText.isEmpty ? unloadedText(byteCount: byteCount) : displayText + "…"
        }
    }

    static var requiredText: String {
        String(localized: "Required")
    }

    static var absentFieldText: String {
        String(localized: "No Field")
    }

    static func unloadedText(byteCount: Int) -> String {
        UnloadedValueText.size(byteCount: byteCount)
    }

    static func unloadedSpokenText(byteCount: Int) -> String {
        UnloadedValueText.notLoaded(byteCount: byteCount)
    }
}

struct DataGridCellState {
    let visualState: RowVisualState
    let isEditable: Bool
    let isCurrentFindMatch: Bool
    let row: Int
    let columnIndex: Int

    init(
        visualState: RowVisualState,
        isEditable: Bool,
        isCurrentFindMatch: Bool = false,
        row: Int,
        columnIndex: Int
    ) {
        self.visualState = visualState
        self.isEditable = isEditable
        self.isCurrentFindMatch = isCurrentFindMatch
        self.row = row
        self.columnIndex = columnIndex
    }
}
