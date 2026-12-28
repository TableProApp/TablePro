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
    @Published var reference: JSONForeignKeyRef

    init(cellValue: String?, reference: JSONForeignKeyRef) {
        self.cellValue = cellValue
        self.reference = reference
    }
}

private struct FKPreviewTaskKey: Equatable {
    let reference: JSONForeignKeyRef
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

    private var reference: JSONForeignKeyRef { model.reference }
    // Nil where the key references nothing: NULL in this cell, or in another column of the same constraint.
    private var keyValue: String? { reference.nullSibling == nil ? model.cellValue : nil }
    private var referencedTableDisplay: String { reference.qualifiedTable }

    // Sized by its rows: the popover was given a fixed 400 pt, which left a band above and below a short row.
    var body: some View {
        PopoverEditorShell(PopoverEditorHeading(column: referencedTableDisplay, detail: referenceDetail)) {
            Button(String(localized: "Open")) { onNavigate() }
                .secondaryActionStyle()
                .disabled(keyValue == nil || isLoading || values.isEmpty)
                .help(String(format: String(localized: "Open %@"), referencedTableDisplay))
                .accessibilityIdentifier("fk-preview-open")
        } content: {
            content
        }
        .frame(width: 380)
        .fixedSize(horizontal: false, vertical: true)
        .task(id: FKPreviewTaskKey(reference: reference, cellValue: model.cellValue, attempt: attempt)) {
            await reloadReferencedRow()
        }
    }

    // "tenant_id = 7, product_id = 1": the key this row holds, which is the row shown.
    private var referenceDetail: String {
        let siblings = reference.siblings.compactMap { sibling -> String? in
            guard let value = sibling.value, value.asBytes == nil else { return nil }
            return "\(sibling.column) = \(value.asText ?? "NULL")"
        }
        return (["\(reference.column) = \(model.cellValue ?? "NULL")"] + siblings).joined(separator: ", ")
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
        if keyValue == nil {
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
        guard let value = keyValue else {
            isLoading = false
            return
        }

        do {
            let fetched = try await ForeignKeyRowFetcher.fetch(
                origin: scope,
                databaseType: databaseType,
                reference: reference,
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
            failure = ForeignKeyReadFailure(table: reference.referencedTable, error: error)
        }

        isLoading = false
    }
}
