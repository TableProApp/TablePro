import SwiftUI
import TableProPluginKit

// The window's inspector while the History navigator's selection is what the user last picked: the full query, where
// and how it ran, and what to do with it.
struct HistoryInspectorView: View {
    let inspection: HistoryInspection

    private var entry: QueryHistoryEntry { inspection.entry }
    private var actions: HistoryEntryActions { inspection.actions }

    var body: some View {
        VStack(spacing: 0) {
            header
            HighlightedSQLTextView(
                sql: entry.query,
                databaseType: entry.databaseType,
                accessibilityIdentifier: "query-history-detail-query"
            )
            .frame(maxWidth: .infinity, minHeight: 80, maxHeight: .infinity)

            Divider()
            metadata
            Divider()
            buttons
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("query-history-detail")
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(entry.wasSuccessful ? String(localized: "Query") : String(localized: "Failed Query"))
                .font(.headline)
            Text(entry.executedAt.formatted(date: .abbreviated, time: .standard))
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .padding(.horizontal, InspectorMetrics.horizontalInset)
        .padding(.top, 6)
        .padding(.bottom, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var metadata: some View {
        VStack(alignment: .leading, spacing: 6) {
            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 4) {
                if let connectionLabel = inspection.connectionLabel {
                    row(String(localized: "Connection"), connectionLabel.name)
                }
                row(String(localized: "Database"), databaseDescription)
                durationRows
                row(String(localized: "Rows"), entry.hasKnownRowCount ? entry.formattedRowCount : "–")
                row(String(localized: "Source"), entry.source.displayName)
            }

            if let errorMessage = entry.errorMessage {
                Label {
                    RevealedTextView(errorMessage)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                } icon: {
                    Image(systemName: NoticeSeverity.error.symbolName)
                        .foregroundStyle(NoticeSeverity.error.tint)
                        .accessibilityHidden(true)
                }
                .font(.caption)
            }
        }
        .padding(.horizontal, InspectorMetrics.horizontalInset)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    // Every part a driver measured: the elapsed time alone does not say whether execution or transfer was slow.
    @ViewBuilder
    private var durationRows: some View {
        if !entry.hasMeasuredDuration {
            row(String(localized: "Duration"), "–")
        } else if entry.timing.hasBreakdown {
            ForEach(QueryTimingBreakdown(timing: entry.timing).rows) { breakdownRow in
                row(breakdownRow.label, breakdownRow.value)
            }
        } else {
            row(String(localized: "Duration"), entry.formattedExecutionTime)
        }
    }

    private func row(_ label: String, _ value: String) -> some View {
        GridRow {
            Text(label)
                .font(.caption)
                .foregroundStyle(.secondary)
                .gridColumnAlignment(.trailing)
            Text(value)
                .font(.caption)
                .textSelection(.enabled)
        }
    }

    private var databaseDescription: String {
        guard let schemaName = entry.schemaName, !schemaName.isEmpty else { return entry.databaseDisplayName }
        return "\(entry.databaseDisplayName).\(schemaName)"
    }

    // Return belongs to the navigator's list, so the primary here is marked by prominence and never takes the
    // window's default action.
    private var buttons: some View {
        VStack(alignment: .trailing, spacing: 8) {
            HStack {
                Button(String(localized: "Copy")) { actions.copy(entry) }
                    .secondaryActionStyle()
                    .accessibilityIdentifier("query-history-copy")
                Button(String(localized: "Save Query…")) { actions.saveQuery(entry) }
                    .secondaryActionStyle()
                    .accessibilityIdentifier("query-history-save-query")
                Spacer(minLength: 0)
            }
            // The Data menu restores the selected table's last save; this is the save the entry names.
            if entry.source == .rowEdit, actions.canRestorePreviousValues(entry) {
                HStack {
                    Button(String(localized: "Restore Previous Values…")) { actions.restorePreviousValues(entry) }
                        .secondaryActionStyle()
                        .accessibilityIdentifier("query-history-restore-previous-values")
                    Spacer(minLength: 0)
                }
            }
            HStack {
                Spacer(minLength: 0)
                Button(String(localized: "Run in New Tab")) { actions.runInNewTab(entry) }
                    .secondaryActionStyle()
                    .disabled(!actions.canRun(entry))
                    .help(actions.canRun(entry)
                        ? String(localized: "Open this query in a new tab and run it")
                        : String(localized: "This query belongs to another connection. Open it in a new tab to run it there."))
                    .accessibilityIdentifier("query-history-run-in-new-tab")
                Button(String(localized: "Open in New Tab")) { actions.load(entry) }
                    .primaryActionStyle()
                    .accessibilityIdentifier("query-history-load-in-editor")
            }
        }
        .controlSize(.small)
        .padding(.horizontal, InspectorMetrics.horizontalInset)
        .padding(.vertical, 10)
    }
}
