//
//  ForeignKeyPreviewView.swift
//  TablePro
//
//  Read-only popover showing the referenced row for a foreign key cell.
//

import Combine
import os
import SwiftUI
import TableProPluginKit

@MainActor
final class FKPreviewModel: ObservableObject {
    @Published var cellValue: String?
    @Published var fkInfo: ForeignKeyInfo
    let columnTypeName: String?

    init(cellValue: String?, fkInfo: ForeignKeyInfo, columnTypeName: String?) {
        self.cellValue = cellValue
        self.fkInfo = fkInfo
        self.columnTypeName = columnTypeName
    }
}

private struct FKPreviewTaskKey: Equatable {
    let column: String
    let cellValue: String?
    let attempt: Int
}

struct ForeignKeyPreviewView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    @ObservedObject var model: FKPreviewModel
    let scope: DatabaseScope
    let databaseType: DatabaseType
    let onNavigate: () -> Void
    let onDismiss: () -> Void

    @State private var columns: [String] = []
    @State private var values: [String?] = []
    @State private var isLoading = true
    @State private var failure: ForeignKeyReadFailure?
    @State private var attempt = 0

    private static let logger = Logger(subsystem: "com.TablePro", category: "FKPreview")

    private var fkInfo: ForeignKeyInfo { model.fkInfo }
    private var cellValue: String? { model.cellValue }

    private var referencedTableDisplay: String {
        if let schema = fkInfo.referencedSchema {
            return "\(schema).\(fkInfo.referencedTable)"
        }
        return fkInfo.referencedTable
    }

    // Sized by its rows: the popover was given a fixed 400 pt, which left a band above and below a short row.
    var body: some View {
        PopoverEditorShell(PopoverEditorHeading(column: referencedTableDisplay, detail: referenceDetail)) {
            Button(String(localized: "Open")) { onNavigate() }
                .secondaryActionStyle()
                .disabled(cellValue == nil || isLoading || values.isEmpty)
                .help(String(format: String(localized: "Open %@"), referencedTableDisplay))
                .accessibilityIdentifier("fk-preview-open")
        } content: {
            content
        }
        .frame(width: 380)
        .fixedSize(horizontal: false, vertical: true)
        .task(id: FKPreviewTaskKey(column: fkInfo.column, cellValue: cellValue, attempt: attempt)) {
            await reloadReferencedRow()
        }
    }

    // "product_id = 1": the key this cell holds, which is the row shown.
    private var referenceDetail: String {
        "\(fkInfo.column) = \(cellValue ?? "NULL")"
    }

    private func reloadReferencedRow() async {
        columns = []
        values = []
        failure = nil
        isLoading = true
        await fetchReferencedRow()
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        if cellValue == nil {
            Text("NULL, no referenced row")
                .foregroundStyle(.secondary)
                .font(.callout)
                .frame(maxWidth: .infinity, alignment: .center)
                .frame(height: 60)
        } else if isLoading {
            ProgressView()
                .frame(maxWidth: .infinity, alignment: .center)
                .frame(height: 60)
        } else if let failure {
            ForeignKeyReadFailureView(failure: failure) { attempt += 1 }
        } else if values.isEmpty {
            Text("Referenced row not found")
                .foregroundStyle(.secondary)
                .font(.callout)
                .frame(maxWidth: .infinity, alignment: .center)
                .frame(height: 60)
        } else {
            ScrollView {
                Form {
                    ForEach(Array(zip(columns, values).enumerated()), id: \.offset) { _, pair in
                        LabeledContent(pair.0) {
                            Text(pair.1 ?? "NULL")
                                .font(themeEngine.valueFontSwiftUI)
                                .foregroundStyle(pair.1 == nil ? .secondary : .primary)
                                .lineLimit(3)
                                .textSelection(.enabled)
                        }
                    }
                }
                .formStyle(.columns)
            }
            .frame(maxHeight: 300)
            .fixedSize(horizontal: false, vertical: true)
        }
    }

    // MARK: - Data Fetching

    private func fetchReferencedRow() async {
        guard let value = cellValue else {
            isLoading = false
            return
        }

        do {
            let fetched = try await ForeignKeyRowFetcher.fetch(
                origin: scope,
                databaseType: databaseType,
                reference: JSONForeignKeyRef(fkInfo, columnTypeName: model.columnTypeName),
                value: value
            )
            guard !Task.isCancelled else { return }
            if let fetched {
                columns = fetched.columns
                values = fetched.values.map { $0.asText }
            }
        } catch {
            // A preview that moved to another cell has already started that cell's read.
            guard !Task.isCancelled else { return }
            Self.logger.error("FK preview query failed: \(error.localizedDescription)")
            failure = ForeignKeyReadFailure(table: fkInfo.referencedTable, error: error)
        }

        isLoading = false
    }
}
