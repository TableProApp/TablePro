//
//  FieldEditorContext.swift
//  TablePro

import SwiftUI

internal struct FieldEditorContext {
    internal let columnName: String
    internal let columnType: ColumnType
    internal let isLongText: Bool
    internal let value: Binding<String>
    internal let originalValue: String?

    // Resolved once: an editor re-deriving it from `originalValue` reported NULL over a value just chosen.
    internal let valueState: FieldValueState

    internal let isReadOnly: Bool
    internal let commitBytes: ((Data) -> Void)?

    // Nil makes `EditorKindResolver` parse the value again.
    internal let editor: FieldEditorKind?

    // False where the store has no NULL or DEFAULT to write, as in a data file.
    internal let allowsNullAndDefault: Bool
    internal let isBinaryValue: Bool

    // The field's editor id: a new one is another row or a new read, so an editor seeded from the value starts over.
    internal let documentID: UUID?

    internal init(
        columnName: String,
        columnType: ColumnType,
        isLongText: Bool,
        value: Binding<String>,
        originalValue: String?,
        valueState: FieldValueState,
        isReadOnly: Bool,
        commitBytes: ((Data) -> Void)? = nil,
        editor: FieldEditorKind? = nil,
        allowsNullAndDefault: Bool = true,
        isBinaryValue: Bool = false,
        documentID: UUID? = nil
    ) {
        self.columnName = columnName
        self.columnType = columnType
        self.isLongText = isLongText
        self.value = value
        self.originalValue = originalValue
        self.valueState = valueState
        self.isReadOnly = isReadOnly
        self.commitBytes = commitBytes
        self.editor = editor
        self.allowsNullAndDefault = allowsNullAndDefault
        self.isBinaryValue = isBinaryValue
        self.documentID = documentID
    }

    internal var hasMultipleValues: Bool { valueState == .multipleValues }

    // A named state says itself; a value echoes the stored one; an emptied date, number or boolean stages NULL.
    internal var placeholderText: String {
        if let placeholder = valueState.placeholder { return placeholder }
        if valueState == .value(""), originalValue != "", !columnType.hasEmptyValue { return "NULL" }
        return originalValue ?? "NULL"
    }

    // The stored value while NULL or DEFAULT is only staged, since the editor's own text is empty then.
    internal var copyableValue: String {
        valueState.placeholder == nil ? value.wrappedValue : (originalValue ?? "")
    }

    // Copy stays available where no edit can be recorded, so this is its own flag.
    internal var canMutate: Bool {
        !isReadOnly && allowsNullAndDefault
    }

    // Only state placeholders: an echoed long value draws twice, and an empty string is never reported as NULL.
    internal var emptyStatePlaceholder: String? {
        valueState.placeholder
    }
}
