//
//  SetPopoverContentView.swift
//  TablePro
//

import SwiftUI

// What a set value holds against its declaration. The declared order first, then any value outside it, so the stored
// list reads the same each time.
struct SetValueSelection: Equatable {
    let declaredValues: [String]
    let undeclaredValues: [String]
    private let storedText: String
    private let storedValues: Set<String>
    private(set) var selectedValues: Set<String>

    init(declaredValues: [String], text: String?) {
        let stored = Set(
            (text ?? "")
                .split(separator: ",")
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty }
        )
        self.declaredValues = declaredValues
        undeclaredValues = stored.subtracting(declaredValues).sorted()
        storedText = text ?? ""
        storedValues = stored
        selectedValues = stored
    }

    var isEdited: Bool { selectedValues != storedValues }

    // The stored spelling until something is picked, so closing over an untouched value writes nothing.
    var text: String {
        guard isEdited else { return storedText }
        return (declaredValues + undeclaredValues).filter(selectedValues.contains).joined(separator: ",")
    }

    func contains(_ value: String) -> Bool {
        selectedValues.contains(value)
    }

    mutating func set(_ value: String, isSelected: Bool) {
        if isSelected {
            selectedValues.insert(value)
        } else {
            selectedValues.remove(value)
        }
    }
}

// The set popover of a cell and of an inspector field: a checkbox per value, as many picks as it takes, then Done.
struct SetPopoverContentView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let heading: PopoverEditorHeading
    let onCommit: (String) -> Void
    let onDismiss: () -> Void
    let onDraftChange: ((String) -> Void)?

    @State private var selection: SetValueSelection

    init(
        heading: PopoverEditorHeading,
        allowedValues: [String],
        value: String?,
        onCommit: @escaping (String) -> Void,
        onDismiss: @escaping () -> Void,
        onDraftChange: ((String) -> Void)? = nil
    ) {
        self.heading = heading
        self.onCommit = onCommit
        self.onDismiss = onDismiss
        self.onDraftChange = onDraftChange
        self._selection = State(initialValue: SetValueSelection(declaredValues: allowedValues, text: value))
    }

    var body: some View {
        PopoverEditorShell(heading, actions: PopoverEditorActions(onCancel: onDismiss, onDone: commitAndDismiss)) {
            ScrollView {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(selection.declaredValues, id: \.self) { value in
                        checkbox(for: value)
                    }
                    ForEach(selection.undeclaredValues, id: \.self) { value in
                        HStack(spacing: 6) {
                            checkbox(for: value)
                            Image(systemName: NoticeSeverity.warning.symbolName)
                                .foregroundStyle(NoticeSeverity.warning.tint)
                                .help(String(localized: "Value is not in the declared set."))
                                .accessibilityLabel(String(localized: "Value is not in the declared set."))
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxHeight: 300)
            .fixedSize(horizontal: false, vertical: true)
        }
        .frame(width: 280)
        .onChange(of: selection) { edited in onDraftChange?(edited.text) }
    }

    private func checkbox(for value: String) -> some View {
        Toggle(
            value,
            isOn: Binding(
                get: { selection.contains(value) },
                set: { selection.set(value, isSelected: $0) }
            )
        )
        .toggleStyle(.checkbox)
        .font(themeEngine.valueFontSwiftUI)
    }

    // An untouched value is not written back, so Done over NULL keeps it NULL.
    private func commitAndDismiss() {
        if selection.isEdited {
            onCommit(selection.text)
        }
        onDismiss()
    }
}
