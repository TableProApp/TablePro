import AppKit
import SwiftUI
import TableProPluginKit

// A PostgreSQL array: its elements as a list to reorder by dragging, with + and − under it, and the literal as text
// one segment away. An element's NULL is in its context menu and in the menu beside + and −.
struct ArrayValueEditorView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let heading: PopoverEditorHeading
    let allowedValues: [String]
    let isNullable: Bool
    let delimiter: Character
    let elementEditor: ArrayElementEditor
    let isReadOnly: Bool
    let onEditedChange: (Bool) -> Void
    let onCommit: (String?) -> Void
    let onDismiss: () -> Void

    private let openingValue: String?

    private enum Mode: Hashable {
        case list
        case text
    }

    @State private var rows: [ArrayEditorRow]
    @State private var isNull: Bool
    @State private var mode: Mode
    @State private var rawText: String
    @State private var selection: UUID?

    // Takes the stored literal rather than parsed elements, so the editor is total over what a
    // column can hold. A literal the list cannot represent, a multi-dimensional one or one
    // carrying explicit bounds, opens in text mode over its own text instead of silently
    // becoming an empty array that the next Done would write over the user's value.
    init(
        literal: String?,
        heading: PopoverEditorHeading,
        allowedValues: [String],
        isNullable: Bool,
        delimiter: Character = PostgresArrayLiteralCodec.defaultDelimiter,
        elementEditor: ArrayElementEditor = .scalar,
        isReadOnly: Bool = false,
        onEditedChange: @escaping (Bool) -> Void = { _ in },
        onCommit: @escaping (String?) -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.heading = heading
        self.allowedValues = allowedValues
        self.isNullable = isNullable
        self.delimiter = delimiter
        self.elementEditor = elementEditor
        self.isReadOnly = isReadOnly
        self.onEditedChange = onEditedChange
        self.onCommit = onCommit
        self.onDismiss = onDismiss

        let stored = literal ?? ""
        let parsed = stored.isEmpty ? [] : PostgresArrayLiteralCodec.parse(stored, delimiter: delimiter)
        let openingRows = ArrayValueEditorModel.rows(from: parsed ?? [])
        openingValue = literal.map { _ in
            parsed == nil
                ? stored
                : ArrayValueEditorModel.literal(from: openingRows, delimiter: delimiter, elementEditor: elementEditor)
        }
        _rows = State(initialValue: openingRows)
        _isNull = State(initialValue: literal == nil)
        _mode = State(initialValue: parsed == nil ? .text : .list)
        _rawText = State(
            initialValue: parsed.map { PostgresArrayLiteralCodec.serialize($0, delimiter: delimiter) } ?? stored
        )
        _selection = State(initialValue: nil)
    }

    private var isJsonEditor: Bool { elementEditor == .json }

    private var rawTextParses: Bool {
        PostgresArrayLiteralCodec.parse(rawText, delimiter: delimiter) != nil
    }

    var body: some View {
        PopoverEditorShell(
            PopoverEditorHeading(column: heading.title, detail: detail),
            notice: mode == .text && !isNull && !rawTextParses
                ? String(localized: "The list cannot read this text back.")
                : nil,
            actions: isReadOnly ? nil : PopoverEditorActions(onCancel: onDismiss, onDone: commitAndDismiss)
        ) {
            Picker(String(localized: "View Mode"), selection: modeSelection) {
                Text(String(localized: "List")).tag(Mode.list)
                Text(String(localized: "Text")).tag(Mode.text)
            }
            .viewSwitcherStyle()
            .labelsHidden()
            .fixedSize()
            .accessibilityIdentifier("array-editor-mode")
        } content: {
            VStack(alignment: .leading, spacing: 8) {
                if isNullable {
                    Toggle(String(localized: "NULL"), isOn: $isNull)
                        .toggleStyle(.checkbox)
                        .disabled(isReadOnly)
                        .accessibilityIdentifier("array-editor-null")
                }
                Group {
                    switch mode {
                    case .text:
                        rawTextEditor
                            .disabled(isNull || isReadOnly)
                    case .list where isJsonEditor:
                        // Stays enabled when read-only, so elements can still be picked, read and searched.
                        VStack(alignment: .leading, spacing: 0) {
                            ArrayJsonElementEditor(rows: $rows, selection: $selection, isReadOnly: isReadOnly)
                                .disabled(isNull)
                            listEditingBar(reorders: true)
                                .disabled(isNull || isReadOnly)
                        }
                    case .list:
                        elementList
                    }
                }
                .opacity(isNull ? 0.4 : 1)
            }
        }
        .modifier(ArrayEditorSizing(isJsonEditor: isJsonEditor))
        .onExitCommand(perform: onDismiss)
        .onChange(of: editedValue != openingValue, perform: onEditedChange)
    }

    // The type, then how many elements the value holds.
    private var detail: String? {
        [heading.detail, elementCountLabel].compactMap { $0 }.joined(separator: ", ")
    }

    // Leaving text mode reads the literal back, and only a literal the list can read leaves it.
    private var modeSelection: Binding<Mode> {
        Binding(
            get: { mode },
            set: { chosen in
                guard chosen != mode else { return }
                if chosen == .list {
                    guard let parsed = PostgresArrayLiteralCodec.parse(rawText, delimiter: delimiter) else {
                        NSSound.beep()
                        return
                    }
                    rows = ArrayValueEditorModel.rows(from: parsed)
                    selection = rows.first?.id
                } else {
                    rawText = committedLiteral
                }
                mode = chosen
            }
        )
    }

    private var elementList: some View {
        VStack(alignment: .leading, spacing: 0) {
            List(selection: $selection) {
                ForEach(rows) { row in
                    elementRow(for: row)
                        .tag(row.id)
                        .contextMenu { elementMenu(for: row) }
                }
                .onMove { offsets, destination in
                    rows = ArrayValueEditorModel.moving(rows, fromOffsets: offsets, toOffset: destination)
                }
            }
            .listStyle(.bordered(alternatesRowBackgrounds: false))
            .accessibilityLabel(String(localized: "Values"))
            .overlay {
                if rows.isEmpty {
                    Text(String(localized: "No Elements"))
                        .foregroundStyle(.secondary)
                }
            }
            .accessibilityIdentifier("array-editor-list")
            .disabled(isNull || isReadOnly)
            listEditingBar(reorders: false)
                .disabled(isNull || isReadOnly)
        }
    }

    // The system's list editing pair under a list, as Settings draws it. The JSON list has no drag, so it moves by step.
    private func listEditingBar(reorders: Bool) -> some View {
        HStack(spacing: 0) {
            Button(String(localized: "Add Element"), systemImage: "plus", action: addElement)
                .accessibilityIdentifier("array-editor-add")
            Divider().frame(height: 14)
            Button(String(localized: "Remove Element"), systemImage: "minus", action: removeSelected)
                .disabled(selection == nil)
                .accessibilityIdentifier("array-editor-remove")
            if reorders {
                Button(String(localized: "Move Up"), systemImage: "chevron.up") { moveSelected(by: -1) }
                    .disabled(selectedIndex == nil || selectedIndex == 0)
                    .help(String(localized: "Move Up"))
                Button(String(localized: "Move Down"), systemImage: "chevron.down") { moveSelected(by: 1) }
                    .disabled(selectedIndex == nil || selectedIndex == rows.count - 1)
                    .help(String(localized: "Move Down"))
            } else {
                Divider().frame(height: 14)
                selectedElementMenu
            }
            Spacer()
        }
        .labelStyle(.iconControl)
        .buttonStyle(.borderless)
        .padding(.vertical, 4)
    }

    private func moveSelected(by offset: Int) {
        guard let selection else { return }
        rows = ArrayValueEditorModel.moved(rows, id: selection, by: offset)
    }

    // The action menu macOS puts beside + and −. A JSON element has a NULL checkbox over its document instead.
    private var selectedElementMenu: some View {
        Menu {
            if let selectedRow {
                nullCommand(for: selectedRow)
            }
        } label: {
            Label(String(localized: "Actions"), systemImage: "ellipsis.circle")
        }
        .menuStyle(.button)
        .menuIndicator(.hidden)
        .fixedSize()
        .disabled(selectedRow == nil)
        .help(String(localized: "Actions"))
        .accessibilityLabel(String(localized: "Actions"))
        .accessibilityIdentifier("array-editor-actions")
    }

    @ViewBuilder
    private func elementMenu(for row: ArrayEditorRow) -> some View {
        nullCommand(for: row)
        Divider()
        Button(String(localized: "Remove Element")) {
            rows = ArrayValueEditorModel.removing(rows, id: row.id)
        }
    }

    @ViewBuilder
    private func nullCommand(for row: ArrayEditorRow) -> some View {
        if row.element == .null {
            Button(String(localized: "Set Empty Text")) {
                rows = ArrayValueEditorModel.settingNull(rows, id: row.id, isNull: false)
            }
        } else {
            Button(String(localized: "Set NULL")) {
                rows = ArrayValueEditorModel.settingNull(rows, id: row.id, isNull: true)
            }
        }
    }

    @ViewBuilder
    private func elementRow(for row: ArrayEditorRow) -> some View {
        HStack(spacing: 6) {
            if allowedValues.isEmpty {
                scalarField(for: row)
            } else {
                labelPicker(for: row)
            }
        }
    }

    @ViewBuilder
    private func scalarField(for row: ArrayEditorRow) -> some View {
        let element = binding(for: row.id)
        if element.wrappedValue == .null {
            Text(String(localized: "NULL"))
                .font(themeEngine.valueFontSwiftUI)
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            ValueTextField(
                text: Binding(
                    get: {
                        guard case .value(let value) = element.wrappedValue else { return "" }
                        return value
                    },
                    set: { element.wrappedValue = .value($0) }
                ),
                font: themeEngine.valueFont
            )
        }
    }

    @ViewBuilder
    private func labelPicker(for row: ArrayEditorRow) -> some View {
        let element = binding(for: row.id)
        let options = ArrayValueEditorModel.pickerOptions(for: row.element, allowedValues: allowedValues)
        Picker(
            "",
            selection: Binding(
                get: { ArrayValueEditorModel.selectionIndex(for: element.wrappedValue, in: options) },
                set: { element.wrappedValue = ArrayValueEditorModel.element(atSelectionIndex: $0, in: options) }
            )
        ) {
            ForEach(Array(options.enumerated()), id: \.offset) { optionIndex, option in
                Text(option)
                    .font(themeEngine.valueFontSwiftUI)
                    .tag(optionIndex)
            }
            Divider()
            Text("NULL").tag(options.count)
        }
        .labelsHidden()
        .pickerStyle(.menu)
        if ArrayValueEditorModel.isDriftedValue(row.element, allowedValues: allowedValues) {
            Image(systemName: "exclamationmark.triangle")
                .foregroundStyle(NoticeSeverity.warning.tint)
                .help(Text("This value is not one of the type's current labels"))
                .accessibilityLabel(Text("This value is not one of the type's current labels"))
        }
    }

    private func binding(for id: UUID) -> Binding<PostgresArrayElement> {
        Binding(
            get: { rows.first(where: { $0.id == id })?.element ?? .null },
            set: { newValue in
                guard let index = rows.firstIndex(where: { $0.id == id }) else { return }
                rows[index].element = newValue
            }
        )
    }

    // `TextEditor` left quote and dash substitution on, which rewrote the literal. No inset, as
    // `TextEditor` laid it out.
    private var rawTextEditor: some View {
        TextValueEditor(
            text: $rawText,
            isEditable: !(isNull || isReadOnly),
            font: themeEngine.valueFont,
            textContainerInset: .zero,
            style: .code
        )
        .frame(minHeight: 90)
        .accessibilityIdentifier("array-editor-text")
    }

    private var selectedIndex: Int? {
        guard let selection else { return nil }
        return rows.firstIndex { $0.id == selection }
    }

    private var selectedRow: ArrayEditorRow? {
        selectedIndex.map { rows[$0] }
    }

    private func addElement() {
        let row = ArrayEditorRow(element: defaultNewElement)
        rows.append(row)
        selection = row.id
    }

    private func removeSelected() {
        guard let selection else { return }
        let index = selectedIndex
        rows = ArrayValueEditorModel.removing(rows, id: selection)
        self.selection = index.map { min($0, rows.count - 1) }.flatMap { $0 >= 0 ? rows[$0].id : nil }
    }

    private var defaultNewElement: PostgresArrayElement {
        if isJsonEditor { return .value("{}") }
        guard let first = allowedValues.first else { return .value("") }
        return .value(first)
    }

    private var elementCountLabel: String {
        guard !isNull else { return String(localized: "NULL") }
        let count = mode == .text
            ? (PostgresArrayLiteralCodec.parse(rawText, delimiter: delimiter)?.count ?? rows.count)
            : rows.count
        guard count > 0 else { return String(localized: "Empty array") }
        return ItemCountPhrase.elements(count)
    }

    private func commitAndDismiss() {
        onCommit(editedValue)
        onDismiss()
    }

    private var editedValue: String? {
        guard !isNull else { return nil }
        return mode == .text ? rawText : committedLiteral
    }

    private var committedLiteral: String {
        ArrayValueEditorModel.literal(from: rows, delimiter: delimiter, elementEditor: elementEditor)
    }
}

// A list of one-line fields can size itself to its rows; a list with a document editor under it
// cannot, because the editor has no height of its own to offer. The JSON editor therefore takes a
// definite range, the way the JSON cell popover already does, and only the scalar list sizes to
// fit.
private struct ArrayEditorSizing: ViewModifier {
    let isJsonEditor: Bool

    func body(content: Content) -> some View {
        if isJsonEditor {
            content
                .frame(width: 620)
                .frame(minHeight: 420, maxHeight: 560)
        } else {
            content
                .frame(width: 340)
                .frame(minHeight: 240, idealHeight: 320, maxHeight: 440)
        }
    }
}
