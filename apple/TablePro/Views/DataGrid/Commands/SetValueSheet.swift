//
//  SetValueSheet.swift
//  TablePro
//

import AppKit
import SwiftUI

// What Set Value can write: a value typed in the column's own editor, or one of the commands the cells take.
enum SetValueChoice: Hashable {
    case value
    case null
    case defaultValue
    case uuid(UUIDVersion)

    var title: String {
        switch self {
        case .value: String(localized: "A Value")
        case .null: SetValueOptions.title(for: .null)
        case .defaultValue: SetValueOptions.title(for: .defaultValue)
        case .uuid(let version): SetValueOptions.title(for: .uuid(version))
        }
    }

    var command: SetValueCommand? {
        switch self {
        case .value: nil
        case .null: .null
        case .defaultValue: .defaultValue
        case .uuid(let version): .uuid(version)
        }
    }
}

// The editor Value gets: the column's typed control when every cell is in one column, plain text otherwise.
enum SetValueEditor: Equatable {
    case text
    case date(ColumnType)
    case options([String])

    static func resolve(for columnType: ColumnType?, enumValues: [String]) -> SetValueEditor {
        guard let columnType else { return .text }
        // An array takes a literal, which only text spells.
        if case .array = columnType { return .text }
        if columnType.isBooleanType { return .options(["true", "false"]) }
        if !enumValues.isEmpty, !columnType.isSetType { return .options(enumValues) }
        if columnType.isDateType { return .date(columnType) }
        return .text
    }
}

// The one sheet for setting many cells: Data > Set Value… over a selection, and Fill Column… over a column's loaded rows.
struct SetValueRequest: Equatable {
    let lead: String
    let detail: String?
    let choices: [SetValueChoice]
    let editor: SetValueEditor
}

extension DataGridCommands {
    // Nil when nothing in the selection can take a value.
    func setValueRequest(cells: [DataGridCommandCell], targetCount: Int) -> SetValueRequest? {
        guard !cells.isEmpty else { return nil }
        var choices: [SetValueChoice] = [.value]
        for choice in [SetValueChoice.null, .defaultValue, .uuid(.v4), .uuid(.v7)] {
            if let command = choice.command, isSetValueOffered(command, for: cells) {
                choices.append(choice)
            }
        }
        let columns = Set(cells.map(\.column.id))
        let column = columns.count == 1 ? cells.first?.column : nil
        return SetValueRequest(
            lead: Self.setValueLead(cells: cells.count, column: column?.name),
            detail: cells.count < targetCount
                ? Self.setCellsToValueImpact(cells: cells.count, targets: targetCount)
                : nil,
            choices: choices,
            editor: column.map(setValueEditor(for:)) ?? .text
        )
    }

    // A key column takes no fill: every row would collide.
    func fillRequest(column: DataGridColumn) -> SetValueRequest? {
        guard canFillColumn(column) else { return nil }
        let rowCount = fillTargetRowIDs().count
        guard rowCount > 0 else { return nil }
        let choices: [SetValueChoice] = fillColumnChoices(for: column).map { choice in
            switch choice {
            case .value: .value
            case .null: .null
            case .uuid(let version): .uuid(version)
            }
        }
        return SetValueRequest(
            lead: Self.fillLead(rows: rowCount, column: column.name),
            detail: String(localized: "Review and Save to apply."),
            choices: choices,
            editor: setValueEditor(for: column)
        )
    }

    func setValueEditor(for column: DataGridColumn) -> SetValueEditor {
        let rows = model.rows
        let type = rows.columns.indices.contains(column.dataIndex) ? rows.editingColumnType(at: column.dataIndex) : column.type
        return SetValueEditor.resolve(for: type ?? column.type, enumValues: rows.columnEnumValues[column.name] ?? [])
    }

    static func setValueLead(cells: Int, column: String?) -> String {
        switch (cells, column) {
        case (1, let column?):
            return String(format: String(localized: "1 cell in “%@”"), column)
        case (let count, let column?):
            return String.localizedStringWithFormat(String(localized: "%1$lld cells in “%2$@”"), Int64(count), column)
        case (1, nil):
            return String(localized: "1 cell")
        case (let count, nil):
            return String.localizedStringWithFormat(String(localized: "%lld cells"), Int64(count))
        }
    }

    static func fillLead(rows: Int, column: String) -> String {
        if rows == 1 {
            return String(format: String(localized: "The loaded row of “%@”"), column)
        }
        return String.localizedStringWithFormat(String(localized: "All %1$lld loaded rows of “%2$@”"), Int64(rows), column)
    }
}

struct SetValueSheet: View {
    let request: SetValueRequest
    let onSet: @MainActor (SetValueChoice, String) -> Void
    let onCancel: @MainActor () -> Void

    @State private var choice: SetValueChoice = .value
    @State private var text = ""
    @State private var date = Date()
    @State private var option: String

    init(
        request: SetValueRequest,
        onSet: @escaping @MainActor (SetValueChoice, String) -> Void,
        onCancel: @escaping @MainActor () -> Void
    ) {
        self.request = request
        self.onSet = onSet
        self.onCancel = onCancel
        if case .options(let values) = request.editor {
            _option = State(initialValue: values.first ?? "")
        } else {
            _option = State(initialValue: "")
        }
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Set Value"),
            lead: request.lead,
            primary: DialogAction(String(localized: "Set"), identifier: "set-value-set") { onSet(choice, enteredText) },
            cancel: DialogAction(String(localized: "Cancel"), identifier: "set-value-cancel", perform: onCancel)
        ) {
            Form {
                if request.choices.count > 1 {
                    Picker(String(localized: "Set to:"), selection: $choice) {
                        ForEach(request.choices, id: \.self) { choice in
                            Text(choice.title).tag(choice)
                        }
                    }
                    .accessibilityIdentifier("set-value-choice")
                }
                if choice == .value {
                    LabeledContent(String(localized: "Value:")) {
                        valueEditor
                    }
                }
                if let detail = request.detail {
                    Text(detail)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .formStyle(.columns)
        }
        .frame(minWidth: 380, idealWidth: 420)
    }

    @ViewBuilder
    private var valueEditor: some View {
        switch request.editor {
        case .text:
            TextField(String(localized: "Value"), text: $text, prompt: Text(String(localized: "Value")))
                .labelsHidden()
                .accessibilityIdentifier("set-value-text")
        case .date(let columnType):
            // The text keeps exact entry and functions such as NOW(); the picker writes its pick into it.
            VStack(alignment: .leading, spacing: 6) {
                TextField(String(localized: "Value"), text: $text, prompt: Text(String(localized: "Value")))
                    .labelsHidden()
                    .accessibilityIdentifier("set-value-text")
                SystemDatePicker(
                    date: $date,
                    components: DateEditingService.components(for: columnType),
                    timeZone: DateEditingService.defaultTimeZone
                )
                .fixedSize()
                .accessibilityIdentifier("set-value-date")
            }
            .onChange(of: date) { picked in
                text = DateEditingService.defaultString(from: picked, columnType: columnType)
            }
        case .options(let values):
            Picker(String(localized: "Value"), selection: $option) {
                ForEach(values, id: \.self) { Text($0).tag($0) }
            }
            .labelsHidden()
            .fixedSize()
            .accessibilityIdentifier("set-value-option")
        }
    }

    // The text a typed cell would take: the date in the column's own spelling, a label as it is declared.
    private var enteredText: String {
        switch request.editor {
        case .text: text
        case .date: text
        case .options: option
        }
    }
}

// A sheet on the grid's window, sized by its content.
@MainActor
enum SetValueSheetPresenter {
    static func present(
        _ request: SetValueRequest,
        on parent: NSWindow,
        onSet: @escaping @MainActor (SetValueChoice, String) -> Void
    ) {
        guard parent.attachedSheet == nil else {
            NSSound.beep()
            return
        }
        let reference = SheetReference()
        let host = NSHostingController(rootView: SetValueSheet(
            request: request,
            onSet: { choice, text in
                reference.close()
                onSet(choice, text)
            },
            onCancel: { reference.close() }
        ))
        host.sizingOptions = [.preferredContentSize]
        let sheet = NSWindow(contentViewController: host)
        sheet.isReleasedWhenClosed = false
        reference.sheet = sheet
        reference.parent = parent
        parent.beginSheet(sheet)
    }

    @MainActor
    private final class SheetReference {
        weak var sheet: NSWindow?
        weak var parent: NSWindow?

        func close() {
            guard let sheet else { return }
            if let parent {
                parent.endSheet(sheet)
            }
            sheet.orderOut(nil)
        }
    }
}
