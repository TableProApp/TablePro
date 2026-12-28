//
//  InspectorFieldRow.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// A field's jump to the row its foreign key names.
internal struct ForeignKeyJump {
    internal let title: String
    internal let perform: () -> Void

    // `fields` hold the constraint's other columns. One of them NULL references nothing, and one with no single value
    // names no row.
    internal init?(field: FieldEditState, among fields: [FieldEditState], follow: ((String, JSONForeignKeyRef) -> Void)?) {
        guard let follow, let info = field.foreignKey, let value = field.followedForeignKeyValue else { return nil }
        let siblings = fields.filter { sibling in info.siblings.contains { $0.column == sibling.columnName } }
        guard siblings.allSatisfy({ $0.heldKeyValue.map { $0 != .null } ?? false }) else { return nil }
        let reference = JSONForeignKeyRef(info) { name in
            siblings.first { $0.columnName == name }?.heldKeyValue
        }
        title = String(format: String(localized: "Go to %1$@ %2$@"), info.referencedTable, value)
        perform = { follow(value, reference) }
    }
}

// The value menu is always drawn: it is the only keyboard route to Set NULL, Set DEFAULT, Generate UUID and SQL functions.
internal struct InspectorFieldRow: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    internal let context: FieldEditorContext
    internal let kind: FieldEditorKind
    internal let isModified: Bool
    internal let isPrimaryKey: Bool
    internal let isForeignKey: Bool
    internal let isExpanded: Bool
    internal let commands: [SetValueCommand]
    internal var isPendingExpression = false
    internal var foreignKeyJump: ForeignKeyJump?
    internal let onSetValue: (SetValueCommand) -> Void
    internal var onRemoveField: (() -> Void)?
    internal var onToggleExpand: (() -> Void)?
    internal var onPopOut: ((String) -> Void)?
    internal var onTabStopChange: ((Bool) -> Void)?

    @FocusState.Binding internal var focusedField: UUID?
    internal let fieldID: FieldEditID
    internal let editorID: UUID

    @State private var heldDraft: String?

    var body: some View {
        row
            .contentShape(Rectangle())
            .contextMenu { menuContent }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(accessibilityLabel)
    }

    // MARK: - Layout

    // Always stacked: a column name has no length bound, so a label lane beside the value truncated both.
    private var row: some View {
        VStack(alignment: .leading, spacing: InspectorMetrics.labelToValue) {
            HStack(spacing: 4) {
                statusGlyphs
                fieldLabel
                Spacer(minLength: 4)
                modifiedGlyph
                typeName
                valueMenu
            }
            editor
            if let foreignKeyJump {
                Button(action: foreignKeyJump.perform) {
                    Label(foreignKeyJump.title, systemImage: "arrow.up.forward")
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                .buttonStyle(.link)
                .controlSize(.small)
                .help(foreignKeyJump.title)
                .accessibilityIdentifier("inspector-foreign-key-jump")
            }
        }
        .padding(.vertical, InspectorMetrics.betweenFields / 2)
    }

    // The full name as a tooltip, as the HIG asks of a clipped label.
    private var fieldLabel: some View {
        Text(context.columnName)
            .font(.subheadline)
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .truncationMode(.middle)
            .help(context.columnName)
    }

    // MARK: - Header pieces

    // The server's own word for the type ("timestamptz", not "date"), as the grid header's tooltip says it.
    private var typeName: some View {
        Text(context.columnType.serverName)
            .font(.caption)
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .truncationMode(.middle)
            .help(context.columnType.serverName)
            .accessibilityIdentifier("inspector-field-type")
    }

    // The row's label says what they mean. A row with neither takes no width, so its name lines up with its value.
    @ViewBuilder
    private var statusGlyphs: some View {
        if isPrimaryKey {
            Image(systemName: "key.fill")
                .foregroundStyle(.orange)
                .font(.caption2)
                .accessibilityHidden(true)
        } else if isForeignKey {
            Image(systemName: "arrow.up.forward")
                .foregroundStyle(.secondary)
                .font(.caption2)
                .accessibilityHidden(true)
        }
    }

    // Trailing, so recording an edit cannot shift the name; the same glyph as Show edited fields only.
    @ViewBuilder
    private var modifiedGlyph: some View {
        if isModified {
            Image(systemName: "pencil.line")
                .font(.caption2)
                .foregroundStyle(Color.accentColor)
                .accessibilityHidden(true)
        }
    }

    private var accessibilityLabel: String {
        var parts = [context.columnName]
        if isPrimaryKey { parts.append(String(localized: "Primary key")) }
        if isForeignKey { parts.append(String(localized: "Foreign key")) }
        parts.append(context.columnType.serverName)
        if isModified { parts.append(String(localized: "Modified")) }
        return parts.joined(separator: ", ")
    }

    // MARK: - Value menu

    // The menu's own chevron is the control. The title-only `Label` names it: `.accessibilityLabel` on a `Menu` blanks it.
    private var valueMenu: some View {
        Menu {
            menuContent
        } label: {
            Label { Text("Value Options") } icon: { EmptyView() }
        }
        .labelStyle(.iconOnly)
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .menuIndicator(.visible)
        .fixedSize()
        .help(String(localized: "Value Options"))
        .accessibilityIdentifier("inspector-value-menu")
    }

    @ViewBuilder
    private var menuContent: some View {
        if let onToggleExpand {
            Button(isExpanded ? String(localized: "Collapse") : String(localized: "Expand"), action: onToggleExpand)
        }
        let opensWindow = onPopOut != nil && FieldEditorContent.opensWindow(kind: kind) && !context.valueState.isPending
        if opensWindow, let onPopOut {
            Button(String(localized: "Open in Window")) { onPopOut(heldDraft ?? context.value.wrappedValue) }
        }
        if onToggleExpand != nil || opensWindow {
            Divider()
        }
        FieldMenuContent(
            value: context.copyableValue,
            columnType: context.columnType,
            commands: commands,
            canMutate: context.canMutate,
            isPendingNull: context.valueState == .pendingNull,
            isPendingDefault: context.valueState == .pendingDefault,
            isPendingRemoval: context.valueState == .pendingRemoval,
            isPendingExpression: isPendingExpression,
            onSetValue: onSetValue,
            onRemoveField: context.valueState == .absent || context.valueState == .pendingRemoval
                ? nil : onRemoveField,
            onClear: { context.value.wrappedValue = context.originalValue ?? "" }
        )
        if let foreignKeyJump {
            Divider()
            Button(foreignKeyJump.title, action: foreignKeyJump.perform)
        }
    }

    // MARK: - Editor

    private var editor: some View {
        FieldEditorContent(
            context: context,
            kind: kind,
            onSetNull: context.canMutate && commands.contains(.null) ? { onSetValue(.null) } : nil,
            onSetDefault: context.canMutate && commands.contains(.defaultValue) ? { onSetValue(.defaultValue) } : nil,
            isExpanded: isExpanded,
            onTabStopChange: onTabStopChange
        )
            .id(editorIdentity)
            .onPreferenceChange(FieldHeldDraftKey.self) { heldDraft = $0 }
            .font(Self.valueFont(for: kind))
            .focused($focusedField, equals: editorID)
            .accessibilityValue(context.valueState.placeholder ?? context.value.wrappedValue)
    }

    // These follow a new row in place and start over through the context's `documentID`. The others hold a popover
    // or a viewer seeded from the value, so they are built again with it.
    private var editorIdentity: AnyHashable {
        switch kind {
        case .singleLine, .boolean, .enumPicker, .multiLine, .json, .blobHex, .image, .geometry:
            return AnyHashable(fieldID)
        case .phpSerialized, .binaryValue, .setPicker, .arrayElements, .vector:
            return AnyHashable(editorID)
        }
    }

    // Exhaustive, so a new kind is classified. Structured editors set the value font on their own text.
    private static func valueFont(for kind: FieldEditorKind) -> Font? {
        switch kind {
        case .json, .phpSerialized, .binaryValue, .image:
            return nil
        case .geometry:
            return nil
        case .blobHex, .boolean, .enumPicker, .setPicker, .arrayElements, .vector, .multiLine, .singleLine:
            return ThemeEngine.shared.valueFontSwiftUI
        }
    }
}

// A draft an editor holds without staging it, such as JSON that does not parse yet.
internal struct FieldHeldDraftKey: PreferenceKey {
    static let defaultValue: String? = nil

    static func reduce(value: inout String?, nextValue: () -> String?) {
        value = nextValue() ?? value
    }
}
