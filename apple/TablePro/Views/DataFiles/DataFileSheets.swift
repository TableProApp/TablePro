//
//  DataFileSheets.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProTabular
import TableProTabularIO

enum DataFilePropertyOptions {
    static let delimiters: [(label: String, byte: UInt8)] = [
        (String(localized: "Comma  ,"), 0x2C),
        (String(localized: "Semicolon  ;"), 0x3B),
        (String(localized: "Tab"), 0x09),
        (String(localized: "Pipe  |"), 0x7C),
        (String(localized: "Colon  :"), 0x3A),
        (String(localized: "Space"), 0x20)
    ]

    static let quotes: [(label: String, byte: UInt8)] = [
        (String(localized: "Double Quote  \""), 0x22),
        (String(localized: "Single Quote  '"), 0x27)
    ]

    static let escapesByDoubling = 0
    static let escapesWithBackslash = 1

    static let encodings: [TabularTextEncoding] = TabularTextEncoding.allCases

    static let lineEndings = DelimitedDialect.LineEnding.allCases

    static func dialect(
        base: DelimitedDialect,
        delimiter: UInt8,
        quote: UInt8,
        escapeIndex: Int,
        encoding: TabularTextEncoding,
        lineEnding: DelimitedDialect.LineEnding,
        hasHeaderRow: Bool
    ) -> DelimitedDialect {
        DelimitedDialect(
            delimiter: delimiter,
            quote: quote,
            escape: escapeIndex == escapesWithBackslash ? DelimitedDialect.backslash : quote,
            encoding: encoding,
            lineEnding: lineEnding,
            hasByteOrderMark: encoding == base.encoding ? base.hasByteOrderMark : false,
            hasHeaderRow: hasHeaderRow
        )
    }
}

struct DataFilePropertiesSheet: View {
    private let base: DelimitedDialect
    private let discardsEdits: Bool
    private let onReload: (DelimitedDialect) -> Void
    private let onCancel: () -> Void

    @State private var delimiter: UInt8
    @State private var quote: UInt8
    @State private var escapeIndex: Int
    @State private var encoding: TabularTextEncoding
    @State private var lineEnding: DelimitedDialect.LineEnding
    @State private var hasHeaderRow: Bool

    init(
        dialect: DelimitedDialect,
        discardsEdits: Bool,
        onReload: @escaping (DelimitedDialect) -> Void,
        onCancel: @escaping () -> Void
    ) {
        base = dialect
        self.discardsEdits = discardsEdits
        self.onReload = onReload
        self.onCancel = onCancel
        _delimiter = State(initialValue: dialect.delimiter)
        _quote = State(initialValue: dialect.quote)
        _escapeIndex = State(initialValue: dialect.escapesByDoubling
            ? DataFilePropertyOptions.escapesByDoubling
            : DataFilePropertyOptions.escapesWithBackslash)
        _encoding = State(initialValue: dialect.encoding)
        _lineEnding = State(initialValue: dialect.lineEnding)
        _hasHeaderRow = State(initialValue: dialect.hasHeaderRow)
    }

    // Said once, here, and only when there is something to lose: the reload is the command the person chose.
    static func lead(discardsEdits: Bool) -> String {
        discardsEdits
            ? String(localized: "The file is read again with these settings. Your unsaved changes are discarded.")
            : String(localized: "The file is read again with these settings.")
    }

    var body: some View {
        DialogScaffold(
            String(localized: "File Properties"),
            lead: Self.lead(discardsEdits: discardsEdits),
            primary: DialogAction(String(localized: "Reload"), identifier: "data-file-properties-reload") {
                onReload(DataFilePropertyOptions.dialect(
                    base: base,
                    delimiter: delimiter,
                    quote: quote,
                    escapeIndex: escapeIndex,
                    encoding: encoding,
                    lineEnding: lineEnding,
                    hasHeaderRow: hasHeaderRow
                ))
            },
            cancel: DialogAction(String(localized: "Cancel")) { onCancel() }
        ) {
            Form {
                Section(String(localized: "Fields")) {
                    Picker(String(localized: "Delimiter"), selection: $delimiter) {
                        ForEach(DataFilePropertyOptions.delimiters, id: \.byte) { option in
                            Text(option.label).tag(option.byte)
                        }
                    }
                    Picker(String(localized: "Quote character"), selection: $quote) {
                        ForEach(DataFilePropertyOptions.quotes, id: \.byte) { option in
                            Text(option.label).tag(option.byte)
                        }
                    }
                    Picker(String(localized: "Escape character"), selection: $escapeIndex) {
                        Text(String(localized: "Doubled Quote")).tag(DataFilePropertyOptions.escapesByDoubling)
                        Text(String(localized: "Backslash  \\")).tag(DataFilePropertyOptions.escapesWithBackslash)
                    }
                    Toggle(String(localized: "First row is a header"), isOn: $hasHeaderRow)
                }
                Section(String(localized: "Text")) {
                    Picker(String(localized: "Encoding"), selection: $encoding) {
                        ForEach(DataFilePropertyOptions.encodings, id: \.self) { option in
                            Text(option.displayName).tag(option)
                        }
                    }
                    Picker(String(localized: "Line ending"), selection: $lineEnding) {
                        ForEach(DataFilePropertyOptions.lineEndings, id: \.self) { option in
                            Text(DataFileDialectDescription.lineEndingName(option)).tag(option)
                        }
                    }
                }
            }
            .formStyle(.grouped)
            .scrollDisabled(true)
        }
        .frame(minWidth: 420, idealWidth: 460)
    }
}

struct DataFileColumnChoice: Identifiable, Hashable {
    let id: TabularColumnID
    let name: String
}

struct DataFileDuplicatesSheet: View {
    let columns: [DataFileColumnChoice]
    let onRemove: ([TabularColumnID], TabularDuplicateOptions) -> Void
    let onCancel: () -> Void

    @State private var selected: Set<TabularColumnID>
    @State private var search = ""
    @State private var ignoresCase = false
    @State private var ignoresWhitespace = false

    init(
        columns: [DataFileColumnChoice],
        onRemove: @escaping ([TabularColumnID], TabularDuplicateOptions) -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.columns = columns
        self.onRemove = onRemove
        self.onCancel = onCancel
        _selected = State(initialValue: Set(columns.map(\.id)))
    }

    private var shown: [DataFileColumnChoice] {
        let query = search.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty else { return columns }
        return columns.filter { $0.name.localizedCaseInsensitiveContains(query) }
    }

    private var allShownChecked: Bool? {
        let checked = shown.filter { selected.contains($0.id) }.count
        if checked == 0 { return false }
        return checked == shown.count ? true : nil
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Remove Duplicate Rows"),
            lead: String(localized: "Keeps the first row of each group of matching rows. Rows hidden by a filter or search are not compared."),
            primary: DialogAction(
                String(localized: "Remove Duplicates"),
                isEnabled: !selected.isEmpty,
                identifier: "data-file-duplicates-remove"
            ) {
                onRemove(
                    columns.map(\.id).filter { selected.contains($0) },
                    TabularDuplicateOptions(ignoresCase: ignoresCase, ignoresSurroundingWhitespace: ignoresWhitespace)
                )
            },
            cancel: DialogAction(String(localized: "Cancel")) { onCancel() }
        ) {
            VStack(alignment: .leading, spacing: 12) {
                Text(String(localized: "Compare these columns:"))
                CheckableObjectList(
                    searchText: $search,
                    searchPrompt: String(localized: "Search Columns"),
                    listLabel: String(localized: "Columns"),
                    items: shown,
                    isChecked: { selected.contains($0.id) },
                    setChecked: { column, isOn in
                        if isOn {
                            selected.insert(column.id)
                        } else {
                            selected.remove(column.id)
                        }
                    },
                    allChecked: allShownChecked,
                    toggleAll: {
                        if allShownChecked == true {
                            selected.subtract(shown.map(\.id))
                        } else {
                            selected.formUnion(shown.map(\.id))
                        }
                    },
                    summary: String.localizedStringWithFormat(
                        String(localized: "%1$lld of %2$lld columns"),
                        Int64(selected.count),
                        Int64(columns.count)
                    ),
                    visibleRows: 6,
                    identifierPrefix: "data-file-duplicates"
                ) { column in
                    Text(verbatim: column.name)
                }
                Toggle(String(localized: "Ignore case"), isOn: $ignoresCase)
                Toggle(String(localized: "Ignore leading and trailing whitespace"), isOn: $ignoresWhitespace)
            }
        }
        .frame(minWidth: 420, idealWidth: 440)
    }
}

extension DataFileSplitViewController {
    func presentPropertiesSheet() {
        guard let dialect = controller.dialect else { return }
        presentDialog(DataFilePropertiesSheet(
            dialect: dialect,
            discardsEdits: dataFileDocument?.isDocumentEdited == true,
            onReload: { [weak self] newDialect in
                self?.dismissSheet()
                self?.dataFileDocument?.reload(with: newDialect)
            },
            onCancel: { [weak self] in self?.dismissSheet() }
        ))
    }

    func presentDuplicatesSheet() {
        let columns = zip(controller.columnNames.ids, controller.columnNames.displayNames).map {
            DataFileColumnChoice(id: $0, name: $1)
        }
        presentDialog(DataFileDuplicatesSheet(
            columns: columns,
            onRemove: { [weak self] ids, options in
                self?.dismissSheet()
                self?.controller.removeDuplicateRows(comparing: ids, options: options)
            },
            onCancel: { [weak self] in self?.dismissSheet() }
        ))
    }

    func presentSheet(_ hosting: NSViewController) {
        sheetController = hosting
        presentAsSheet(hosting)
    }

    func dismissSheet() {
        guard let sheet = sheetController else { return }
        dismiss(sheet)
        sheetController = nil
    }
}
