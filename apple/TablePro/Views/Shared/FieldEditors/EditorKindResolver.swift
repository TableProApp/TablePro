//
//  EditorKindResolver.swift
//  TablePro

import Foundation
import TableProGeometry
import TableProPluginKit
import TableProTextEngine

// Which editor a value opens, for an inspector field and for a grid cell, so the two read a value the same way.
@MainActor
internal enum EditorKindResolver {
    nonisolated static let inlineLengthLimit = 256

    nonisolated static func editsInPopover(_ text: String) -> Bool {
        (text as NSString).length > inlineLengthLimit || text.containsLineBreak
    }

    // MARK: - Inspector fields

    // A field built before `MultiRowEditState` resolved it pays the detectors here.
    static func resolve(field: FieldEditState) -> FieldEditorKind {
        if let resolved = field.resolvedEditor { return resolved }
        return resolve(
            for: field.columnTypeEnum,
            isLongText: field.isLongText,
            originalValue: field.originalValue,
            isBinaryValue: field.isBinaryValue
        )
    }

    static func resolve(context: FieldEditorContext) -> FieldEditorKind {
        if let editor = context.editor { return editor }
        return resolve(
            for: context.columnType,
            isLongText: context.isLongText,
            originalValue: context.originalValue
        )
    }

    static func resolve(
        for type: ColumnType,
        isLongText: Bool,
        originalValue: String?,
        displayFormatOverride: ValueDisplayFormat? = nil,
        isBinaryValue: Bool = false,
        revealsInvisibleCharacters: Bool = false
    ) -> FieldEditorKind {
        // Ahead of the display format: a vector column offers none to choose. MySQL sends a vector as bytes.
        if type.isVectorType, isBinaryValue { return .blobHex }
        if opensVectorEditor(columnType: type, value: originalValue) {
            return .vector
        }
        let structuredAllowed: Bool
        if let override = displayFormatOverride {
            switch override {
            case .raw:
                structuredAllowed = false
            case .phpSerialized:
                return .phpSerialized
            case .json:
                return .json
            case .messagePack, .protobuf, .igbinary, .avro, .protobufSchema, .schemaRegistry:
                if let format = binaryValueFormat(
                    override,
                    columnType: type,
                    hasValue: originalValue != nil,
                    holdsBytes: type.isBlobType || isBinaryValue
                ) {
                    return .binaryValue(format)
                }
                structuredAllowed = true
            case .text, .uuid, .uuidSwappedTime, .unixTimestamp, .unixTimestampMillis:
                structuredAllowed = true
            }
        } else {
            structuredAllowed = true
        }

        if structuredAllowed {
            if let elementEditor = arrayElementEditor(for: type, originalValue: originalValue) {
                return .arrayElements(element: elementEditor, values: type.enumValues ?? [])
            }
            if let geometryEditor = geometryEditor(
                for: type,
                originalValue: originalValue,
                isBinaryValue: isBinaryValue
            ) {
                return geometryEditor
            }
            if type.isJsonType || (originalValue ?? "").looksLikeJson {
                return .json
            }
            switch CellValueContentDetector.detect(originalValue ?? "") {
            case .phpSerialized:
                return .phpSerialized
            case .image(let format):
                return .image(format)
            case .json, .plain:
                break
            }
        }
        if type.isEnumType, let values = type.enumValues, !values.isEmpty {
            return .enumPicker(values: values)
        }
        if type.isSetType, let values = type.enumValues, !values.isEmpty {
            return .setPicker(values: values)
        }
        if type.isBooleanType {
            return .boolean
        }
        if BlobFormattingService.shared.requiresFormatting(columnType: type) {
            return .blobHex
        }
        if isLongText || needsMultiLineEditor(originalValue, revealsInvisibleCharacters: revealsInvisibleCharacters) {
            return .multiLine
        }
        return .singleLine
    }

    // MARK: - Grid cells

    nonisolated static func interaction(for context: CellContext) -> CellInteractionMode {
        guard !context.isRowDeleted else { return .blocked }

        let isReadOnly = !context.isTableEditable || context.isImmutableColumn
        let holdsBytes = context.columnType?.isBlobType == true || context.isBinaryValue

        if let format = binaryValueFormat(
            context.displayFormatOverride,
            columnType: context.columnType,
            hasValue: context.isBinaryValue || context.value != nil,
            holdsBytes: holdsBytes
        ) {
            return .viewBinaryValue(format)
        }

        if holdsBytes {
            return isReadOnly ? .viewBlob : .editBlob
        }

        // Ahead of the display format: a vector column offers none, so an override is one left from its text days.
        if opensVectorEditor(columnType: context.columnType, value: context.value) {
            return isReadOnly ? .viewVector : .editVector
        }

        // An explicit structured format wins over content detection, as it does for a field; Raw opts out of detection.
        switch context.displayFormatOverride {
        case .json:
            return isReadOnly ? .viewJson : .editJson
        case .phpSerialized:
            return .viewPhpSerialized
        case .raw:
            return plainText(for: context, isReadOnly: isReadOnly)
        case .text, .uuid, .uuidSwappedTime, .unixTimestamp, .unixTimestampMillis, .messagePack, .protobuf,
             .igbinary, .avro, .protobufSchema, .schemaRegistry, .none:
            break
        }

        // The PHP viewer is read-only and detection can misfire, so it opens on its own only where the cell is read-only
        // already. Display As > PHP Serialized still opts an editable column in. JSON keeps its inline edit and viewer.
        switch context.detectedContent {
        case .image(.svg):
            return isReadOnly ? .viewSvg : .editSvg
        case .phpSerialized where isReadOnly:
            return .viewPhpSerialized
        case .phpSerialized, .json, .image, .plain:
            break
        }

        return plainText(for: context, isReadOnly: isReadOnly)
    }

    // Last, so a foreign key holding a blob or JSON keeps the editor its content needs.
    nonisolated private static func plainText(for context: CellContext, isReadOnly: Bool) -> CellInteractionMode {
        if isReadOnly {
            return .viewText(value: context.value ?? "NULL")
        }
        if context.isForeignKey { return .editForeignKey }
        let value = context.value ?? ""
        if editsInPopover(value) { return .editText(value: value) }
        return .editInline(value: value)
    }

    // MARK: - Rules both share

    // Read-only, since nothing writes a decoded tree back. A NULL keeps the hex editor, the way bytes get into it.
    nonisolated static func binaryValueFormat(
        _ override: ValueDisplayFormat?,
        columnType: ColumnType?,
        hasValue: Bool,
        holdsBytes: Bool
    ) -> BinaryValueFormat? {
        guard hasValue, let override, let format = override.binaryValueFormat,
              holdsBytes || override.isApplicable(to: columnType) else { return nil }
        return format
    }

    // The value decides, as it does for an array: NULL and text the viewer cannot list keep the text editor.
    nonisolated static func opensVectorEditor(columnType: ColumnType?, value: String?) -> Bool {
        guard columnType?.isVectorType == true, let value else { return false }
        return VectorLiteral.isVectorText(value)
    }

    // MARK: - Field detectors

    // The element editor an array column's value opens on, or nil where the list cannot represent
    // it and the plain text editor stays.
    //
    // The value is parsed, not the type alone: `jsonb[]` and `jsonb[][]` are one type in
    // PostgreSQL's catalog, and a dimension-prefixed literal such as `[0:2]={a,b,c}` is legal in
    // any array column, so the declared type cannot rule either out on a given row. This is the
    // same gate the grid applies before opening the popover.
    //
    // It is also what scopes the editor to the engines whose arrays are written this way. The
    // classifier's `[]` rule takes no engine, and a document store's `object[]` classifies the
    // same, so a field with no literal to read keeps the plain editor rather than being offered a
    // list that commits PostgreSQL `{…}` syntax. That leaves a stored NULL and a multi-row
    // selection on the plain editor, which is where they already were.
    private static func arrayElementEditor(for type: ColumnType, originalValue: String?) -> ArrayElementEditor? {
        guard let elementEditor = type.arrayElementEditor,
              let originalValue,
              PostgresArrayLiteralCodec.parse(
                  originalValue,
                  delimiter: PostgresArrayDelimiter.forColumn(type)
              ) != nil
        else { return nil }
        return elementEditor
    }

    // Runs ahead of the JSON rule, which would claim GeoJSON in a spatial column. The readers are
    // the ones `GeometryFieldPreview` draws with, so the kind and the Map segment cannot disagree.
    //
    // This runs on every selection change, so a value too long for the preview to read on the main
    // actor is classified by how it opens instead.
    private static func geometryEditor(
        for type: ColumnType,
        originalValue: String?,
        isBinaryValue: Bool
    ) -> FieldEditorKind? {
        switch type {
        case .spatial:
            return isBinaryValue ? binaryGeometryEditor(originalValue) : spatialTextEditor(originalValue)
        case .json:
            guard let originalValue, isGeoJSON(originalValue) else { return nil }
            return .geometry(GeometryFieldDescriptor(textEditor: .json, source: .jsonColumn))
        case .text, .integer, .decimal, .date, .timestamp, .datetime, .boolean, .blob, .enumType, .set, .vector, .array:
            return nil
        }
    }

    // GeoJSON only: the sniffing reader takes any pair of numbers, and any document with `lat` and
    // `lon`, for a point. The parse goes first because on a large document it is cheaper.
    private static func isGeoJSON(_ value: String) -> Bool {
        guard GeometryFieldPreview.readsSynchronously(value) else {
            return GeometryValueSniffer.opensGeoJSON(value)
        }
        guard case .success = GeometryFieldPreview.read(value, source: .jsonColumn) else { return false }
        return GeoJSONGeometryReader.looksLikeGeoJSON(value)
    }

    // Bytes never fall through to a text editor: they arrive as one character per byte, and one
    // keystroke in a text field would stage that string over the blob. A type the map names but
    // cannot draw is still a geometry field, as it is for text.
    private static func binaryGeometryEditor(_ originalValue: String?) -> FieldEditorKind {
        guard let originalValue else { return .blobHex }
        let geometry = FieldEditorKind.geometry(GeometryFieldDescriptor(textEditor: .hex, source: .binary))
        guard GeometryFieldPreview.readsSynchronously(originalValue) else {
            return GeometryValueSniffer.opensWKB(binary: originalValue) ? geometry : .blobHex
        }
        switch GeometryFieldPreview.read(originalValue, source: .binary) {
        case .success, .failure(.unsupportedGeometryType):
            return geometry
        case .failure(.notGeometry), .failure(.malformed):
            return .blobHex
        }
    }

    // A value with nothing to read yet is still a geometry field, and so is a type the map names
    // but cannot draw. Text no reader takes, as SQL Server, Oracle and Teradata send, is not.
    private static func spatialTextEditor(_ originalValue: String?) -> FieldEditorKind? {
        guard let originalValue, !originalValue.isEmpty else {
            return .geometry(GeometryFieldDescriptor(textEditor: .multiLine, source: .spatialColumn))
        }
        guard GeometryFieldPreview.readsSynchronously(originalValue) else {
            return GeometryValueSniffer.spatialTextEditor(originalValue).map {
                FieldEditorKind.geometry(GeometryFieldDescriptor(textEditor: $0, source: .spatialColumn))
            }
        }
        switch GeometryFieldPreview.read(originalValue, source: .spatialColumn) {
        case .success, .failure(.unsupportedGeometryType):
            return .geometry(GeometryFieldDescriptor(
                textEditor: originalValue.looksLikeJson ? .json : .multiLine,
                source: .spatialColumn
            ))
        case .failure(.notGeometry), .failure(.malformed):
            return nil
        }
    }

    // `isLongText` only matches six exact type names, so a large value in `VARCHAR(MAX)`,
    // `NCLOB` or ClickHouse's `Nullable(String)` never reached the multi-line editor. Whether a
    // value belongs on one line is a property of the value, so ask the value as well.
    // A one-line field cannot mark an invisible character, so a value holding one takes the text
    // view that can, while the marks are on.
    static func needsMultiLineEditor(_ value: String?, revealsInvisibleCharacters: Bool = false) -> Bool {
        guard let value, !value.isEmpty else { return false }
        let text = value as NSString
        if text.length > multiLineValueThreshold { return true }
        if text.rangeOfCharacter(from: .newlines).location != NSNotFound { return true }
        return revealsInvisibleCharacters && holdsInvisibleCharacter(text)
    }

    private static func holdsInvisibleCharacter(_ text: NSString) -> Bool {
        (0 ..< text.length).contains { SpecialCharacter.classify(in: text, at: $0) != nil }
    }

    // Two lines' worth at the inspector's minimum width. The value font is user-configurable, so how
    // many characters actually fit a line moves with it; the threshold stays a fixed count on purpose,
    // because which editor a value gets must not change under the user when they resize the font.
    static let multiLineValueThreshold = 80
}
