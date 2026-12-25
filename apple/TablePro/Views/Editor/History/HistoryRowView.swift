import SwiftUI

// A navigator row: the first line of SQL, then when it ran, how long it took and what it returned. Only a failed run
// carries a symbol, so the eye finds failures without a column of check marks to read past.
struct HistoryRowView: View {
    let entry: QueryHistoryEntry
    let connectionLabel: HistoryConnectionLabel?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            if !entry.wasSuccessful {
                // A fixed red does not switch with the selection fill, so it follows it through `selectionAwareTint`.
                Image(systemName: "exclamationmark.circle.fill")
                    .selectionAwareTint(NoticeSeverity.error.tint)
                    .accessibilityLabel(String(localized: "Failed"))
            }

            VStack(alignment: .leading, spacing: 2) {
                Text(entry.singleLinePreview)
                    .font(.system(.callout, design: .monospaced))
                    .lineLimit(1)
                    .truncationMode(.tail)

                // Spacing alone separates the facts; each already reads as its own phrase.
                HStack(spacing: 10) {
                    Text(entry.executedAt, format: .dateTime.hour().minute())
                    if entry.hasMeasuredDuration {
                        Text(entry.formattedExecutionTime)
                    }
                    if entry.hasKnownRowCount {
                        Text(entry.formattedRowCount)
                    }
                    if let connectionLabel {
                        Label {
                            Text(connectionLabel.name)
                                .truncationMode(.middle)
                        } icon: {
                            connectionGlyph(connectionLabel.color?.color)
                        }
                        .labelStyle(.titleAndIcon)
                    }
                    if entry.source != .editor {
                        Image(systemName: entry.source.symbolName)
                            .help(entry.source.displayName)
                            .accessibilityLabel(entry.source.displayName)
                    }
                }
                .font(.caption)
                .monospacedDigit()
                .foregroundStyle(.secondary)
                .lineLimit(1)
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }

    // The connection's own color, the one color a user gives; uncolored, it is secondary content and adapts itself.
    @ViewBuilder
    private func connectionGlyph(_ color: Color?) -> some View {
        let glyph = Image(systemName: "network")
        if let color {
            glyph.selectionAwareTint(color)
        } else {
            glyph.foregroundStyle(Color.secondary)
        }
    }
}
