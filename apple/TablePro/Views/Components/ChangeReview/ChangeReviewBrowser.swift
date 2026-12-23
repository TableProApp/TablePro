//
//  ChangeReviewBrowser.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// The rows a save writes, per table and in its order, beside the values and the SQL of the selected one.
struct ChangeReviewBrowser: View {
    let review: ChangeReview
    let databaseType: DatabaseType
    // The whole script, as the sheet shows and copies it. Nil until it's prepared.
    let script: SQLReviewSheet.Prepared?

    @ObservedObject private var dataGridSettings = AppSettingsManager.shared.dataGridSlice
    @State private var selection: ChangeReview.ItemID? = .everything

    static let minWidth: CGFloat = 640
    static let idealWidth: CGFloat = 780

    var body: some View {
        HSplitView {
            list
                .padding(.trailing, 8)
                .frame(minWidth: 200, idealWidth: 280, maxWidth: 360, maxHeight: .infinity)
            detail
                .padding(.leading, 8)
                .frame(minWidth: 340, maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(minHeight: 220, idealHeight: 380, maxHeight: .infinity)
    }

    private var nullDisplay: String {
        dataGridSettings.value.nullDisplay
    }

    private var list: some View {
        List(selection: $selection) {
            Label(String(localized: "All Changes"), systemImage: "list.bullet")
                .tag(ChangeReview.ItemID.everything)
            ForEach(review.sections) { section in
                Section {
                    // The item's id is the selection. A `.tag` would build every row up front to read it.
                    ForEach(review.items(in: section)) { item in
                        ChangeReviewListRow(item: item, review: review, nullDisplay: nullDisplay)
                    }
                } header: {
                    ChangeReviewSectionHeader(section: section)
                }
            }
        }
        .listStyle(.bordered)
        .accessibilityLabel(String(localized: "Changes"))
        .accessibilityIdentifier("change-review-list")
    }

    // Clicking the empty part of the list selects nothing, which reads as the whole save.
    @ViewBuilder
    private var detail: some View {
        if let item = selection.flatMap(review.item) {
            VStack(alignment: .leading) {
                if let row = item.row {
                    ChangeReviewValues(row: row, nullDisplay: nullDisplay)
                }
                ChangeReviewStatement(
                    statements: review.statements(of: item),
                    databaseType: databaseType,
                    rowsWrittenTogether: item.rowsWrittenTogether
                )
                .frame(minHeight: 110, maxHeight: item.row == nil ? .infinity : ChangeReviewStatement.heightUnderValues)
            }
            .id(item.id)
        } else if let script {
            SQLStatementPreview(prepared: script, databaseType: databaseType)
        } else {
            ProgressView()
                .controlSize(.small)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

private struct ChangeReviewSectionHeader: View {
    let section: ChangeReview.Section

    var body: some View {
        if let table = section.table {
            VStack(alignment: .leading) {
                Text(verbatim: table.target.qualifiedName)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(table.target.qualifiedName)
                Text(section.summary.breakdown())
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
        } else {
            Text("Other Statements")
        }
    }
}

private struct ChangeReviewListRow: View {
    let item: ChangeReview.Item
    let review: ChangeReview
    let nullDisplay: String

    var body: some View {
        if let row = item.row {
            let text = ChangeReviewRowText(row, nullDisplay: nullDisplay)
            HStack(alignment: .firstTextBaseline) {
                Image(systemName: row.kind.reviewSymbol)
                    .foregroundStyle(.secondary)
                    .help(row.kind.reviewLabel)
                VStack(alignment: .leading) {
                    Text(text.name ?? AttributedString(row.kind.reviewLabel))
                        .lineLimit(1)
                    if let detail = text.detail {
                        Text(detail)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(text.spoken)
        } else {
            Text(verbatim: statementLine)
                .lineLimit(1)
        }
    }

    private var statementLine: String {
        guard let statement = review.statements(of: item).first else { return "" }
        return String(statement.prefix(ReviewedValueText.detailLimit)).sanitizedForCellDisplay
    }
}

// The values behind one row: old and new for each cell an update sets, then what names the row.
private struct ChangeReviewValues: View {
    let row: ChangeReviewRow
    let nullDisplay: String

    private static let columnWidth: CGFloat = 110

    var body: some View {
        VStack(alignment: .leading) {
            Label(row.kind.reviewLabel, systemImage: row.kind.reviewSymbol)
                .font(.headline)
                .accessibilityAddTraits(.isHeader)
            ScrollView {
                LazyVStack(alignment: .leading) {
                    if row.kind == .update {
                        changedCells
                        heading(String(localized: "Row"))
                    }
                    ForEach(row.storedCells) { cell in
                        line(cell.column) {
                            ChangeReviewValueView(column: cell.column, value: cell.value, nullDisplay: nullDisplay)
                        }
                    }
                }
                .padding(8)
            }
            .frame(minHeight: 60, maxHeight: .infinity)
            .valueWell(clipsContent: true)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("change-review-values")
        }
    }

    @ViewBuilder
    private var changedCells: some View {
        line("") {
            HStack {
                heading(String(localized: "Old Value"))
                    .frame(maxWidth: .infinity, alignment: .leading)
                heading(String(localized: "New Value"))
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        // Each value below says which one it is.
        .accessibilityHidden(true)
        ForEach(row.changedCells) { change in
            line(change.column) {
                HStack(alignment: .firstTextBaseline) {
                    ChangeReviewValueView(
                        column: change.column, value: change.old, nullDisplay: nullDisplay, role: String(localized: "Old Value")
                    )
                    .frame(maxWidth: .infinity, alignment: .leading)
                    Image(systemName: "arrow.forward")
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                    ChangeReviewValueView(
                        column: change.column, value: change.new, nullDisplay: nullDisplay, role: String(localized: "New Value")
                    )
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }

    private func heading(_ title: String) -> some View {
        Text(title)
            .font(.subheadline)
            .foregroundStyle(.secondary)
    }

    private func line(_ column: String, @ViewBuilder value: () -> some View) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(verbatim: column)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(width: Self.columnWidth, alignment: .leading)
                .help(column)
                .accessibilityHidden(true)
            value()
        }
    }
}

private struct ChangeReviewValueView: View {
    let column: String
    let value: ReviewedValue
    let nullDisplay: String
    // "Old Value" or "New Value", read before the value where a row shows both.
    var role: String?

    @ObservedObject private var themeEngine = ThemeEngine.shared
    @State private var showsWholeValue = false

    var body: some View {
        let shown = ReviewedValueText(value, nullDisplay: nullDisplay)
        VStack(alignment: .leading) {
            Text(verbatim: shown.text)
                .font(font(shown))
                .foregroundStyle(shown.isPlaceholder ? .secondary : .primary)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityLabel([column, role].compactMap { $0 }.joined(separator: ", "))
                .accessibilityValue(shown.spoken)
            if shown.isCut {
                Button(String(localized: "Show All")) { showsWholeValue = true }
                    .controlSize(.small)
                    .accessibilityLabel(String(format: String(localized: "Show All of “%@”"), column))
                    .popover(isPresented: $showsWholeValue, arrowEdge: .bottom) { wholeValue }
            }
        }
    }

    // A text view: a `Text` lays a value of megabytes out for seconds.
    private var wholeValue: some View {
        PopoverEditorShell(PopoverEditorHeading(column: column, detail: role)) {
            TextValueEditor(
                text: .constant(ReviewedValueText.full(value)),
                isEditable: false,
                font: themeEngine.valueFont,
                style: .code,
                accessibilityLabel: column
            )
            .valueWell(clipsContent: true)
        }
        .frame(width: 480, height: 320)
    }

    private func font(_ shown: ReviewedValueText) -> Font {
        if shown.isPlaceholder { return Font(themeEngine.dataGridFonts.italic) }
        return value.isExpression ? Font(themeEngine.dataGridFonts.medium) : themeEngine.valueFontSwiftUI
    }
}

private struct ChangeReviewStatement: View {
    static let heightUnderValues: CGFloat = 170

    let databaseType: DatabaseType
    let rowsWrittenTogether: Int
    private let prepared: SQLReviewSheet.Prepared

    init(statements: [String], databaseType: DatabaseType, rowsWrittenTogether: Int) {
        self.databaseType = databaseType
        self.rowsWrittenTogether = rowsWrittenTogether
        prepared = SQLReviewSheet.build(statements: statements, databaseType: databaseType)
    }

    var body: some View {
        VStack(alignment: .leading) {
            HStack {
                Text("SQL")
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                Button(action: copy) {
                    Label(String(localized: "Copy"), systemImage: "doc.on.doc")
                }
                .controlSize(.small)
                .accessibilityLabel(String(localized: "Copy SQL"))
                .accessibilityIdentifier("change-review-copy")
            }
            SQLStatementPreview(prepared: prepared, databaseType: databaseType)
            if rowsWrittenTogether > 1 {
                note(String(format: String(localized: "This SQL writes %lld rows together."), Int64(rowsWrittenTogether)))
            }
            if prepared.mode == .truncated {
                note(String(localized: "Output truncated for display"))
            }
        }
    }

    private func note(_ text: String) -> some View {
        Label(text, systemImage: "info.circle")
            .font(.callout)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func copy() {
        ClipboardService.shared.writeText(prepared.full)
        AccessibilityAnnouncement.post(String(localized: "Copied to clipboard"))
    }
}
