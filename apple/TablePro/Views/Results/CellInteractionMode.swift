//
//  CellInteractionMode.swift
//  TablePro
//

import Foundation

internal struct CellContext: Equatable {
    let columnType: ColumnType?
    let value: String?
    let isTableEditable: Bool
    let isRowDeleted: Bool
    let isImmutableColumn: Bool
    let isBinaryValue: Bool
    let isForeignKey: Bool
    let displayFormatOverride: ValueDisplayFormat?
    // Resolved by the caller that holds the typed cell, so the row inspector and the grid reach one answer.
    let detectedContent: CellValueContent

    init(
        columnType: ColumnType?,
        value: String?,
        isTableEditable: Bool,
        isRowDeleted: Bool,
        isImmutableColumn: Bool,
        isBinaryValue: Bool = false,
        isForeignKey: Bool = false,
        displayFormatOverride: ValueDisplayFormat? = nil,
        detectedContent: CellValueContent = .plain
    ) {
        self.columnType = columnType
        self.value = value
        self.isTableEditable = isTableEditable
        self.isRowDeleted = isRowDeleted
        self.isImmutableColumn = isImmutableColumn
        self.isBinaryValue = isBinaryValue
        self.isForeignKey = isForeignKey
        self.displayFormatOverride = displayFormatOverride
        self.detectedContent = detectedContent
    }
}

internal enum CellInteractionMode: Equatable {
    case viewText(value: String)
    case viewJson
    case viewBlob
    case viewPhpSerialized
    case viewBinaryValue(BinaryValueFormat)

    case viewSvg
    case viewVector

    case editInline(value: String)
    case editText(value: String)
    case editForeignKey
    case editJson
    case editBlob
    case editSvg
    case editVector

    case blocked
}
