import SwiftUI
import TableProUtilities

/// Which number leads a row. The panels share a row shape but not a headline: "most run" is about
/// the count, "slowest" about time, "failures" about how many broke.
enum QueryInsightsGroupMetric {
    case callCount
    case duration(QueryInsightsSlowestRanking)
    case failures
}

// The rows of one section of the Insights list, which owns their selection, menu and keys.
struct QueryInsightsGroupList: View {
    let panel: QueryInsightsPanel
    let groups: [QueryInsightsGroup]
    let metric: QueryInsightsGroupMetric

    var body: some View {
        ForEach(groups) { group in
            row(group)
                .tag(QueryInsightsRowID(panel: panel, fingerprintHash: group.id))
        }
    }

    private func row(_ group: QueryInsightsGroup) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Text(headline(group))
                .font(.system(.callout, design: .monospaced))
                .fontWeight(.medium)
                .monospacedDigit()
                .frame(minWidth: 76, alignment: .trailing)

            VStack(alignment: .leading, spacing: 3) {
                Text(group.normalizedQuery)
                    .font(.system(.callout, design: .monospaced))
                    .lineLimit(2)
                    .truncationMode(.tail)

                Text(subtitle(group))
                    .font(.caption)
                    .foregroundStyle(.secondary)

                if let error = group.latestErrorMessage, case .failures = metric {
                    Label {
                        RevealedTextView(error)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                    } icon: {
                        Image(systemName: NoticeSeverity.warning.symbolName)
                            .foregroundStyle(NoticeSeverity.warning.tint)
                            .accessibilityHidden(true)
                    }
                    .font(.caption)
                }
            }

            Spacer(minLength: 0)
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(headline(group)). \(group.normalizedQuery). \(subtitle(group))")
    }

    private func headline(_ group: QueryInsightsGroup) -> String {
        switch metric {
        case .callCount:
            return String(
                format: String(localized: "%@×", comment: "Number of times a query ran, %@ is a count"),
                group.callCount.formatted()
            )
        case .duration(.totalTime):
            return QueryDurationFormatter.string(from: group.totalDuration)
        case .duration(.averageTime):
            return QueryDurationFormatter.string(from: group.meanDuration)
        case .failures:
            return String(
                format: String(localized: "%@ failed", comment: "Failure count, %@ is a count"),
                group.failureCount.formatted()
            )
        }
    }

    private func subtitle(_ group: QueryInsightsGroup) -> String {
        var parts: [String] = [
            String(
                format: String(localized: "ran %@×", comment: "Run count in a detail line, %@ is a count"),
                group.callCount.formatted()
            ),
            String(
                format: String(localized: "avg %@", comment: "Average duration, %@ is a duration"),
                QueryDurationFormatter.string(from: group.meanDuration)
            ),
            String(
                format: String(localized: "max %@", comment: "Longest single run, %@ is a duration"),
                QueryDurationFormatter.string(from: group.maxDuration)
            ),
        ]

        if case .duration = metric {
            parts.append(String(
                format: String(localized: "total %@", comment: "Total duration, %@ is a duration"),
                QueryDurationFormatter.string(from: group.totalDuration)
            ))
        }
        if group.totalRows > 0 {
            parts.append(String(
                format: String(localized: "%@ rows", comment: "Total rows for a query shape, %@ is a count"),
                group.totalRows.formatted()
            ))
        }
        if group.failureCount > 0, !isFailurePanel {
            parts.append(String(
                format: String(localized: "%@ failed", comment: "Failure count, %@ is a count"),
                group.failureCount.formatted()
            ))
        }
        return parts.joined(separator: ", ")
    }

    private var isFailurePanel: Bool {
        if case .failures = metric { return true }
        return false
    }
}

struct QueryInsightsRegressionList: View {
    let regressions: [QueryInsightsRegression]

    var body: some View {
        ForEach(regressions) { regression in
            row(regression)
                .tag(QueryInsightsRowID(panel: .regressions, fingerprintHash: regression.id))
        }
    }

    private func row(_ regression: QueryInsightsRegression) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Text(String(
                format: String(localized: "%@×", comment: "Slowdown multiple, %@ is a number"),
                regression.ratio.formatted(.number.precision(.fractionLength(1)))
            ))
            .font(.system(.callout, design: .monospaced))
            .fontWeight(.medium)
            .monospacedDigit()
            .frame(minWidth: 76, alignment: .trailing)

            VStack(alignment: .leading, spacing: 3) {
                Text(regression.normalizedQuery)
                    .font(.system(.callout, design: .monospaced))
                    .lineLimit(2)
                    .truncationMode(.tail)

                Text(detail(regression))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            Spacer(minLength: 0)
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(regression.normalizedQuery). \(detail(regression))")
    }

    private func detail(_ regression: QueryInsightsRegression) -> String {
        String(
            format: String(
                localized: "%1$@ → %2$@, %3$@ runs before, %4$@ now",
                comment: "Regression detail: prior duration, recent duration, prior count, recent count"
            ),
            QueryDurationFormatter.string(from: regression.priorMeanDuration),
            QueryDurationFormatter.string(from: regression.recentMeanDuration),
            regression.priorCallCount.formatted(),
            regression.recentCallCount.formatted()
        )
    }
}
