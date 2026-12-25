//
//  SetPickerView.swift
//  TablePro
//

import SwiftUI

internal struct SetPickerView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    internal let context: FieldEditorContext
    internal let values: [String]
    internal var onSetNull: (() -> Void)?
    internal var onSetDefault: (() -> Void)?

    @State private var isSetPopoverPresented = false

    var body: some View {
        Menu {
            Button {
                isSetPopoverPresented = true
            } label: {
                Text("Edit Values…")
            }
            if context.canMutate, onSetNull != nil || onSetDefault != nil {
                Divider()
                if let onSetNull {
                    Button("Set NULL", action: onSetNull)
                }
                if let onSetDefault {
                    Button("Set DEFAULT", action: onSetDefault)
                }
            }
        } label: {
            // The label is the value alone. A borderless menu draws its own trailing chevron, and
            // a second one in the label does not land beside it: measured, the label's chevron
            // renders at the *leading* edge, so the field read `⌄ a,b ⌄`.
            Text(displayLabel)
                .font(themeEngine.valueFontSwiftUI)
                .foregroundStyle(context.valueState.placeholder == nil ? .primary : .secondary)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .padding(.horizontal, 4)
        .frame(maxWidth: .infinity, minHeight: 22, alignment: .leading)
        .valueWell()
        .disabled(context.isReadOnly)
        .popover(isPresented: $isSetPopoverPresented) {
            SetPopoverContentView(
                heading: PopoverEditorHeading(column: context.columnName, detail: context.columnType.serverName),
                allowedValues: values,
                value: context.valueState.editableText,
                onCommit: { context.value.wrappedValue = $0 },
                onDismiss: { isSetPopoverPresented = false }
            )
        }
    }

    // Follows `valueState`, so a set the user has just edited on a NULL column shows what they
    // chose, and a multi-row selection that disagrees says so instead of reporting NULL.
    private var displayLabel: String {
        if let placeholder = context.valueState.placeholder { return placeholder }
        let text = context.valueState.editableText
        return text.isEmpty ? String(localized: "No selection") : text
    }
}
