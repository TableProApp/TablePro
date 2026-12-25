//
//  ColumnMappingEditor.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// The one column-mapping editor: row import, a batch's edit step and Copy To. Match Columns holds one-shot commands
// rather than a mode, which would stop describing the mapping after one manual edit.
internal struct ColumnMappingEditor: View {
    @ObservedObject internal var mapping: ColumnMapping
    internal let tableName: String
    internal let sourceTitle: String
    internal let fieldsFollowSourceOrder: Bool

    internal static var mapsOneColumnTwiceMessage: String {
        String(localized: "Each column can be mapped from only one field.")
    }

    internal var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            toolbar
            table
            if mapping.mapsOneColumnTwice {
                NoticeLabel(Self.mapsOneColumnTwiceMessage, severity: .error)
                    .font(.callout)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("column-mapping")
    }

    private var toolbar: some View {
        HStack(spacing: 8) {
            Toggle(String(localized: "Include All"), isOn: allIncluded)
                .toggleStyle(.checkbox)
                .disabled(mapping.rows.isEmpty)
            if mapping.showsSavedMapping {
                Text(String(format: String(localized: "Restored the mapping saved for %@."), tableName))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            Spacer(minLength: 0)
            Menu(String(localized: "Match Columns")) {
                Button(String(localized: "Match by Name"), action: mapping.matchByName)
                Button(String(localized: "Match by Position"), action: mapping.matchByPosition)
                    .disabled(!fieldsFollowSourceOrder)
                Divider()
                Button(String(localized: "Use Saved Mapping"), action: mapping.useSavedMapping)
                    .disabled(!mapping.canUseSavedMapping)
            }
            .fixedSize()
            .accessibilityIdentifier("row-import-match-columns")
        }
    }

    private var table: some View {
        Table(mapping.rows) {
            TableColumn("") { row in
                Toggle(row.field.name, isOn: includeBinding(row.id))
                    .labelsHidden()
                    .accessibilityLabel(Text(String(format: String(localized: "Include %@"), row.field.name)))
            }
            .width(20)
            TableColumn(sourceTitle) { row in
                VStack(alignment: .leading, spacing: 1) {
                    Text(row.field.name)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    if let sample = row.field.sampleValue, !sample.isEmpty {
                        Text(sample)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                }
                .help(row.field.name)
            }
            .width(min: 140, ideal: 220)
            TableColumn(String(localized: "Column")) { row in
                Picker(
                    String(format: String(localized: "Column for %@"), row.field.name),
                    selection: columnBinding(row.id)
                ) {
                    Text("Skip").tag(String?.none)
                    ForEach(mapping.columns, id: \.self) { column in
                        Text(column).tag(String?.some(column))
                    }
                }
                .labelsHidden()
                .disabled(!row.choice.include)
            }
            .width(min: 160, ideal: 240)
        }
        .tableStyle(.bordered(alternatesRowBackgrounds: true))
        .accessibilityLabel(String(localized: "Fields"))
    }

    private var allIncluded: Binding<Bool> {
        Binding(
            get: { mapping.allIncluded },
            set: { mapping.setAllIncluded($0) }
        )
    }

    private func includeBinding(_ field: String) -> Binding<Bool> {
        Binding(
            get: { mapping.rows.first { $0.id == field }?.choice.include ?? false },
            set: { include in
                guard var choice = mapping.rows.first(where: { $0.id == field })?.choice else { return }
                choice.include = include
                mapping.setChoice(choice, for: field)
            }
        )
    }

    // Picking a column ticks the field too: a column chosen for a field left out would write nothing.
    private func columnBinding(_ field: String) -> Binding<String?> {
        Binding(
            get: { mapping.rows.first { $0.id == field }?.choice.column },
            set: { column in
                mapping.setChoice(ImportFieldChoice(include: column != nil, column: column), for: field)
            }
        )
    }
}

// One table's mapping between two tables, for Copy To: seeded with the pairs the run would write, and applied only on
// Apply, since applying reads the tables again. The saved mapping for the target stays one Use Saved Mapping away.
internal struct ColumnMappingPopover: View {
    private let title: String
    private let tableName: String
    private let sourceTitle: String
    private let fields: [String]
    private let columns: [String]
    private let scope: TableScope
    private let onApply: ([String: String]) -> Void
    private let onCancel: () -> Void
    @StateObject private var mapping: ColumnMapping

    internal init(
        title: String,
        tableName: String,
        sourceTitle: String,
        fields: [String],
        columns: [String],
        current: [String: String],
        scope: TableScope,
        onApply: @escaping ([String: String]) -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.title = title
        self.tableName = tableName
        self.sourceTitle = sourceTitle
        self.fields = fields
        self.columns = columns
        self.scope = scope
        self.onApply = onApply
        self.onCancel = onCancel
        let seeded = Dictionary(fields.map { field in
            (field, current[field].map { ImportFieldChoice(include: true, column: $0) } ?? .skipped)
        }, uniquingKeysWith: { first, _ in first })
        _mapping = StateObject(wrappedValue: ColumnMapping(seed: (table: scope, choices: seeded)))
    }

    internal var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(title)
                .font(.headline)
                .lineLimit(1)
                .truncationMode(.middle)
            ColumnMappingEditor(
                mapping: mapping,
                tableName: tableName,
                sourceTitle: sourceTitle,
                fieldsFollowSourceOrder: true
            )
            .frame(minHeight: 220, idealHeight: 300)
            HStack {
                Spacer()
                Button(String(localized: "Cancel"), action: onCancel)
                    .keyboardShortcut(.cancelAction)
                Button(String(localized: "Apply")) { onApply(mapping.columnMapping) }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!mapping.hasMappedField || mapping.mapsOneColumnTwice)
            }
        }
        .padding(16)
        .frame(width: 540)
        .onAppear {
            guard mapping.table == nil else { return }
            mapping.load(
                fields: fields.map { PluginImportField(name: $0, sampleValue: nil, inferredType: .text) },
                columns: columns,
                for: scope,
                appliesSavedMapping: false
            )
        }
    }
}
