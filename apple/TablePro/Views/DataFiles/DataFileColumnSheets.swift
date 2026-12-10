//
//  DataFileColumnSheets.swift
//  TablePro
//

import SwiftUI
import TableProTabular

// Add Column, Insert Column and Rename Column: one name, so a columns form with a colon label (design.md, Controls).
struct DataFileColumnNameSheet: View {
    let title: String
    let lead: String?
    let confirmTitle: String
    // A new column may stay unnamed, as a file without a header row has; a rename needs a name.
    let requiresName: Bool
    let onConfirm: (String) -> Void
    let onCancel: () -> Void

    @State private var name: String

    init(
        title: String,
        lead: String? = nil,
        confirmTitle: String,
        initial: String = "",
        requiresName: Bool = true,
        onConfirm: @escaping (String) -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.title = title
        self.lead = lead
        self.confirmTitle = confirmTitle
        self.requiresName = requiresName
        self.onConfirm = onConfirm
        self.onCancel = onCancel
        _name = State(initialValue: initial)
    }

    private var trimmed: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var body: some View {
        DialogScaffold(
            title,
            lead: lead,
            primary: DialogAction(confirmTitle, isEnabled: !requiresName || !trimmed.isEmpty, identifier: "data-file-column-name-confirm") {
                guard !requiresName || !trimmed.isEmpty else { return }
                onConfirm(trimmed)
            },
            cancel: DialogAction(String(localized: "Cancel")) { onCancel() }
        ) {
            Form {
                TextField(
                    String(localized: "Name:"),
                    text: $name,
                    prompt: Text(requiresName ? String(localized: "Required") : String(localized: "Optional"))
                )
                    .accessibilityIdentifier("data-file-column-name")
            }
            .formStyle(.columns)
        }
        .frame(minWidth: 360, idealWidth: 400)
    }
}

struct DataFileSplitSheet: View {
    let columnName: String
    let samples: [DataFileColumnSample]
    let onSplit: (TabularSplitSeparator) -> Void
    let onCancel: () -> Void

    @State private var separatorText = ","
    @State private var isRegularExpression = false

    private var parsed: Result<TabularSplitSeparator, DataFileColumnPreview.SplitInputError> {
        DataFileColumnPreview.splitSeparator(separatorText, isRegularExpression: isRegularExpression)
    }

    private var separator: TabularSplitSeparator? {
        if case .success(let separator) = parsed { return separator }
        return nil
    }

    private var isInvalidExpression: Bool {
        if case .failure(.invalidExpression) = parsed { return true }
        return false
    }

    var body: some View {
        DialogScaffold(
            String(format: String(localized: "Split “%@”"), columnName),
            lead: String(localized: "Each value is split at every match. Rows with fewer pieces get empty cells."),
            primary: DialogAction(String(localized: "Split"), isEnabled: separator != nil, identifier: "data-file-split-confirm") {
                guard let separator else { return }
                onSplit(separator)
            },
            cancel: DialogAction(String(localized: "Cancel")) { onCancel() }
        ) {
            VStack(alignment: .leading) {
                Form {
                    TextField(String(localized: "Separator:"), text: $separatorText, prompt: Text(verbatim: ","))
                        .accessibilityIdentifier("data-file-split-separator")
                    Toggle(String(localized: "Regular expression"), isOn: $isRegularExpression)
                        .accessibilityIdentifier("data-file-split-regex")
                    if isInvalidExpression {
                        NoticeLabel(String(localized: "This isn't a valid regular expression."), severity: .error)
                            .accessibilityIdentifier("data-file-split-invalid")
                    }
                }
                .formStyle(.columns)
                DataFileColumnPreviewSection {
                    preview
                }
            }
        }
        .frame(minWidth: 420, idealWidth: 480)
    }

    @ViewBuilder
    private var preview: some View {
        if let separator, !samples.isEmpty {
            let rows = DataFileColumnPreview.split(samples, by: separator)
            let width = rows.first?.count ?? 1
            VStack(alignment: .leading, spacing: 6) {
                DataFileColumnPreviewGrid(
                    columns: DataFileColumnPreview.splitColumnNames(base: columnName, count: width),
                    rows: rows
                )
                if width == 1 {
                    Text(String(localized: "None of these values contain the separator."))
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
            }
        } else {
            Text(String(localized: "No values to preview."))
                .foregroundStyle(.secondary)
        }
    }
}

struct DataFileMergeSheet: View {
    let leftName: String
    let rightName: String
    let samples: [[DataFileColumnSample]]
    let onMerge: (String) -> Void
    let onCancel: () -> Void

    @State private var choice = DataFileMergeSeparator.space
    @State private var custom = ""

    private var separator: String {
        choice.text(custom: custom)
    }

    var body: some View {
        DialogScaffold(
            String(format: String(localized: "Merge “%1$@” and “%2$@”"), leftName, rightName),
            lead: String(format: String(localized: "Each row's two values join in “%@”."), leftName),
            primary: DialogAction(String(localized: "Merge"), identifier: "data-file-merge-confirm") {
                onMerge(separator)
            },
            cancel: DialogAction(String(localized: "Cancel")) { onCancel() }
        ) {
            VStack(alignment: .leading) {
                Form {
                    Picker(String(localized: "Separator:"), selection: $choice) {
                        ForEach(DataFileMergeSeparator.allCases) { option in
                            Text(option.title).tag(option)
                        }
                    }
                    .accessibilityIdentifier("data-file-merge-separator")
                    if choice == .custom {
                        TextField(String(localized: "Other:"), text: $custom, prompt: Text(String(localized: "Text between the values")))
                            .accessibilityIdentifier("data-file-merge-custom")
                    }
                }
                .formStyle(.columns)
                DataFileColumnPreviewSection {
                    if samples.isEmpty {
                        Text(String(localized: "No values to preview."))
                            .foregroundStyle(.secondary)
                    } else {
                        DataFileColumnPreviewGrid(
                            columns: [leftName],
                            rows: DataFileColumnPreview.merge(samples, separator: separator).map { [$0] }
                        )
                    }
                }
            }
        }
        .frame(minWidth: 420, idealWidth: 460)
    }
}

struct DataFileImportTargetSheet: View {
    let targets: [ConnectedSessionSummary]
    let onContinue: (ConnectedSessionSummary) -> Void
    let onCancel: () -> Void

    @State private var selection: UUID?

    init(
        targets: [ConnectedSessionSummary],
        onContinue: @escaping (ConnectedSessionSummary) -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.targets = targets
        self.onContinue = onContinue
        self.onCancel = onCancel
        _selection = State(initialValue: targets.first?.id)
    }

    private var chosen: ConnectedSessionSummary? {
        targets.first { $0.id == selection }
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Import into Table"),
            lead: String(localized: "The connection's import sheet opens with this file's rows, unsaved edits included."),
            primary: DialogAction(String(localized: "Continue"), isEnabled: chosen != nil, identifier: "data-file-import-continue") {
                guard let chosen else { return }
                onContinue(chosen)
            },
            cancel: DialogAction(String(localized: "Cancel")) { onCancel() }
        ) {
            Form {
                Picker(String(localized: "Connection:"), selection: $selection) {
                    ForEach(targets, id: \.id) { target in
                        Text(Self.title(for: target)).tag(Optional(target.id))
                    }
                }
                .accessibilityIdentifier("data-file-import-connection")
            }
            .formStyle(.columns)
        }
        .frame(minWidth: 400, idealWidth: 440)
    }

    static func title(for target: ConnectedSessionSummary) -> String {
        guard !target.databaseName.isEmpty, target.databaseName != target.name else { return target.name }
        return String(format: String(localized: "%1$@ (%2$@)"), target.name, target.databaseName)
    }
}

// Under the fields, so the grid sits at the sheet's leading edge rather than in the form's value column.
struct DataFileColumnPreviewSection<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(String(localized: "Preview"))
                .foregroundStyle(.secondary)
                .accessibilityAddTraits(.isHeader)
            content
        }
        .padding(.top, 8)
    }
}

// The first rows of what a command makes, as plain text in a grid: a header line, then the values.
struct DataFileColumnPreviewGrid: View {
    let columns: [String]
    let rows: [[String]]

    var body: some View {
        ScrollView(.horizontal) {
            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 4) {
                GridRow {
                    ForEach(columns.indices, id: \.self) { index in
                        Text(verbatim: columns[index])
                            .fontWeight(.semibold)
                            .lineLimit(1)
                    }
                }
                Divider()
                ForEach(rows.indices, id: \.self) { rowIndex in
                    GridRow {
                        ForEach(columns.indices, id: \.self) { index in
                            Text(verbatim: rows[rowIndex].indices.contains(index) ? rows[rowIndex][index] : "")
                                .lineLimit(1)
                                .truncationMode(.tail)
                                .frame(maxWidth: 180, alignment: .leading)
                        }
                    }
                }
            }
            .font(.callout)
            .padding(.vertical, 2)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Text(String(localized: "Preview")))
        .accessibilityIdentifier("data-file-column-preview")
    }
}
