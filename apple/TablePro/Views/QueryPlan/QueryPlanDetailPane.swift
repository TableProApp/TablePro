//
//  QueryPlanDetailPane.swift
//  TablePro
//
//  Everything a plan node reports, in the window's inspector while the plan is on screen. It sits on the
//  inspector's glass, so it draws no fill and keeps system text colors.
//

import SwiftUI

struct QueryPlanDetailPane: View {
    let node: QueryPlanNode?

    var body: some View {
        if let node {
            content(for: node)
        } else {
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "No Step Selected"),
                message: String(localized: "Select a step in the plan to see what it does."),
                systemImage: "square.dashed"
            )))
        }
    }

    private func content(for node: QueryPlanNode) -> some View {
        ScrollView(.vertical) {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 6) {
                    Text(node.operation)
                        .font(.headline)
                    Spacer(minLength: 8)
                    Button {
                        ClipboardService.shared.writeText(QueryPlanNodeSummary.text(for: node))
                    } label: {
                        Image(systemName: "doc.on.doc")
                            .iconControlArea()
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(String(localized: "Copy Node Details"))
                    .help(String(localized: "Copy Node Details"))
                }

                estimates(for: node)
                actuals(for: node)
                warnings(for: node)
                missingIndexes(for: node)
                properties(for: node)
            }
            .padding(.horizontal, InspectorMetrics.horizontalInset)
            .padding(.vertical, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("query-plan-detail-pane")
    }

    @ViewBuilder
    private func estimates(for node: QueryPlanNode) -> some View {
        if let relation = node.relation {
            InspectorInfoRow(label: QueryPlanLabels.table, value: relation)
        }
        let cost = node.costRangeText(fractionDigits: 2)
        let width = node.estimatedWidth.flatMap { $0 > 0 ? $0 : nil }
        if cost != nil || node.estimatedRows != nil || width != nil {
            InspectorInfoSection(title: QueryPlanLabels.estimated) {
                if let cost { InspectorInfoRow(label: QueryPlanLabels.cost, value: cost) }
                if let rows = node.estimatedRows { InspectorInfoRow(label: QueryPlanLabels.rows, value: "\(rows)") }
                if let width { InspectorInfoRow(label: QueryPlanLabels.width, value: "\(width)") }
            }
        }
    }

    @ViewBuilder
    private func actuals(for node: QueryPlanNode) -> some View {
        if let time = node.actualTotalTime {
            InspectorInfoSection(title: QueryPlanLabels.actual) {
                InspectorInfoRow(label: QueryPlanLabels.actualTime, value: QueryPlanLabels.milliseconds(time))
                if let rows = node.actualRows { InspectorInfoRow(label: QueryPlanLabels.actualRows, value: "\(rows)") }
                if let loops = node.actualLoops, loops > 1 {
                    InspectorInfoRow(label: QueryPlanLabels.loops, value: "\(loops)")
                }
            }
        }
    }

    @ViewBuilder
    private func warnings(for node: QueryPlanNode) -> some View {
        if !node.warnings.isEmpty {
            InspectorInfoSection(title: QueryPlanLabels.warnings) {
                ForEach(Array(node.warnings.enumerated()), id: \.offset) { _, warning in
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Image(systemName: QueryPlanWarningBadge.symbolName)
                            .foregroundStyle(NoticeSeverity.warning.tint)
                            .accessibilityHidden(true)
                        Text(warning)
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .font(.subheadline)
                }
            }
        }
    }

    @ViewBuilder
    private func missingIndexes(for node: QueryPlanNode) -> some View {
        if !node.missingIndexes.isEmpty {
            InspectorInfoSection(title: QueryPlanLabels.missingIndexes) {
                ForEach(node.missingIndexes, id: \.self) { index in
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            if let impact = index.impact {
                                Text(QueryPlanLabels.impact(impact))
                                    .font(.subheadline)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer(minLength: 8)
                            Button {
                                ClipboardService.shared.writeText(index.createStatement)
                            } label: {
                                Image(systemName: "doc.on.doc")
                                    .iconControlArea()
                            }
                            .buttonStyle(.borderless)
                            .accessibilityLabel(QueryPlanLabels.copyCreateIndex)
                            .help(QueryPlanLabels.copyCreateIndex)
                        }
                        Text(index.createStatement)
                            .font(.system(.subheadline, design: .monospaced))
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func properties(for node: QueryPlanNode) -> some View {
        let visible = QueryPlanLabels.visibleProperties(of: node)
        if !visible.isEmpty {
            InspectorInfoSection(title: QueryPlanLabels.details) {
                ForEach(visible, id: \.key) { key, value in
                    InspectorInfoRow(label: key, value: value)
                }
            }
        }
    }
}
