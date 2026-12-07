//
//  QueryPlanResultView.swift
//  TablePro
//
//  One EXPLAIN result, as a diagram, an outline, or the raw text the database returned.
//

import SwiftUI
import TableProPluginKit
import TableProUtilities

enum QueryPlanViewMode: String, CaseIterable, Identifiable {
    case diagram
    case tree
    case raw
    case compare
    case output

    var id: String { rawValue }

    var title: String {
        switch self {
        case .diagram: return String(localized: "Diagram")
        case .tree: return String(localized: "Tree")
        case .raw: return String(localized: "Raw")
        case .compare: return String(localized: "Compare")
        case .output: return String(localized: "Output")
        }
    }

    // Compare needs a readable plan from a known run; Output needs only printed lines, so an unreadable plan has it too.
    static func available(
        for presentation: QueryPlanPresentation.Kind,
        canCompare: Bool,
        hasOutput: Bool
    ) -> [QueryPlanViewMode] {
        let planModes: [QueryPlanViewMode]
        switch presentation {
        case .parsed:
            planModes = canCompare ? [.diagram, .tree, .raw, .compare] : [.diagram, .tree, .raw]
        case .rawOnly, .empty:
            planModes = [.raw]
        }
        return hasOutput ? planModes + [.output] : planModes
    }

    // The chosen mode belongs to the editor tab and outlives the plan it was chosen on.
    static func effective(_ chosen: QueryPlanViewMode, among available: [QueryPlanViewMode]) -> QueryPlanViewMode {
        available.contains(chosen) ? chosen : available.first ?? .raw
    }
}

/// What the pane can actually show for this result, resolved once so the view never has to
/// guess whether a plan is missing because the driver returned nothing or because parsing failed.
enum QueryPlanPresentation {
    case empty
    case parsed(QueryPlan)
    case rawOnly(String)

    enum Kind: Equatable {
        case empty
        case parsed
        case rawOnly
    }

    static func resolve(plan: QueryPlan?, rawText: String) -> QueryPlanPresentation {
        if let plan { return .parsed(plan) }
        let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? .empty : .rawOnly(trimmed)
    }

    var kind: Kind {
        switch self {
        case .empty: return .empty
        case .parsed: return .parsed
        case .rawOnly: return .rawOnly
        }
    }

    var plan: QueryPlan? {
        guard case .parsed(let plan) = self else { return nil }
        return plan
    }

    var rawText: String? {
        guard case .rawOnly(let text) = self else { return nil }
        return text
    }
}

struct QueryPlanResultView: View {
    let rawText: String
    let executionTime: TimeInterval?
    let plan: QueryPlan?
    let planContext: QueryPlanContext?
    let serverOutput: PluginServerOutput
    let analyze: QueryPlanAnalyzeOption?
    let onAnalyze: ((ExplainVariant) -> Void)?
    let onSelectStep: (() -> Void)?

    @AppStorage(CodeTextSize.key, store: AppStorageEnvironment.shared.defaults) private var fontSize = CodeTextSize.defaultSize
    @AppStorage(PreferenceKeys.queryPlanBarMetric.name) private var storedBarMetric: String = ""
    @ObservedObject var tabState: QueryPlanTabState
    @ObservedObject var planState: QueryPlanViewState
    @ObservedObject private var comparison: QueryPlanComparisonModel

    /// Resolved once per plan rather than per body evaluation. Working it out costs a walk of the
    /// whole tree for each metric, and the toolbar asks for it several times per render, which a
    /// ten-thousand-node MySQL tree plan would feel.
    @State private var availableMetrics: [QueryPlanBarMetric] = []

    private var presentation: QueryPlanPresentation {
        QueryPlanPresentation.resolve(plan: plan, rawText: rawText)
    }

    init(
        rawText: String,
        executionTime: TimeInterval?,
        plan: QueryPlan?,
        planContext: QueryPlanContext? = nil,
        serverOutput: PluginServerOutput = .none,
        analyze: QueryPlanAnalyzeOption? = nil,
        onAnalyze: ((ExplainVariant) -> Void)? = nil,
        onSelectStep: (() -> Void)? = nil,
        tabState: QueryPlanTabState,
        planState: QueryPlanViewState
    ) {
        self.rawText = rawText
        self.executionTime = executionTime
        self.plan = plan
        self.planContext = planContext
        self.serverOutput = serverOutput
        self.analyze = analyze
        self.onAnalyze = onAnalyze
        self.onSelectStep = onSelectStep
        self.tabState = tabState
        self.planState = planState
        _comparison = ObservedObject(wrappedValue: tabState.comparison)
    }

    private var availableModes: [QueryPlanViewMode] {
        QueryPlanViewMode.available(
            for: presentation.kind,
            canCompare: planContext != nil,
            hasOutput: !serverOutput.isEmpty
        )
    }

    private var shownMode: QueryPlanViewMode {
        QueryPlanViewMode.effective(tabState.viewMode, among: availableModes)
    }

    private var modeSelection: Binding<QueryPlanViewMode> {
        Binding(get: { shownMode }, set: { tabState.viewMode = $0 })
    }

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            Divider()
            content
        }
        .task(id: planContext) {
            guard let planContext else { return }
            comparison.activate(context: planContext, plan: plan, rawText: rawText)
        }
        .task(id: plan?.rootNode.id) {
            availableMetrics = plan.map(QueryPlanMetricIndex.availableMetrics) ?? []
        }
        .onChange(of: planState.selectedNodeId) { selected in
            if selected != nil { onSelectStep?() }
        }
    }

    @ViewBuilder
    private var content: some View {
        switch (shownMode, presentation) {
        case (.output, _):
            ServerOutputView(output: serverOutput)

        case (_, .empty):
            EmptyStateView(
                icon: "chart.bar.doc.horizontal",
                title: String(localized: "No Plan Available"),
                description: String(localized: "This database did not return a query plan for the statement.")
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)

        case (_, .rawOnly(let text)):
            VStack(spacing: 0) {
                unparsedBanner
                DDLTextView(ddl: text, fontSize: $fontSize)
            }

        case (.diagram, .parsed(let plan)):
            QueryPlanDiagramView(plan: plan, selectedNodeId: $planState.selectedNodeId, viewport: planState.viewport)
        case (.tree, .parsed(let plan)):
            QueryPlanTreeView(plan: plan, metric: barMetric, selectedNodeId: $planState.selectedNodeId)
        case (.raw, .parsed):
            DDLTextView(ddl: rawText, fontSize: $fontSize)
        case (.compare, .parsed):
            QueryPlanComparisonView(model: comparison)
        }
    }

    private var unparsedBanner: some View {
        HStack(spacing: 6) {
            Image(systemName: "info.circle")
                .foregroundStyle(.secondary)
            Text(String(localized: "This plan could not be read as a tree. Showing the raw output."))
                .font(.caption)
                .foregroundStyle(.secondary)
            Spacer()
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .paneBarBackground(Color(nsColor: .controlBackgroundColor))
    }

    // MARK: - Toolbar

    private var toolbar: some View {
        HStack(spacing: 12) {
            if availableModes.count > 1 {
                Picker(String(localized: "View Mode"), selection: modeSelection) {
                    ForEach(availableModes) { mode in
                        Text(mode.title).tag(mode)
                    }
                }
                .viewSwitcherStyle()
                .fixedSize()
                .labelsHidden()
                .accessibilityIdentifier("query-plan-mode-picker")
            }

            if shownMode == .compare {
                baselinePicker
            }

            if shownMode == .tree {
                metricPicker
            }

            if shownMode != .compare, shownMode != .output {
                analyzeToggle
                summary
            }

            Spacer()

            Button(action: copyText) {
                Label(String(localized: "Copy"), systemImage: "doc.on.doc")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .help(String(localized: "Copy EXPLAIN output to clipboard"))
            .accessibilityLabel(String(localized: "Copy EXPLAIN output to clipboard"))
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .paneBarBackground(Color(nsColor: .controlBackgroundColor))
    }

    /// Which earlier run this plan is measured against. It sits in the pane's own bar beside the
    /// mode switch, where Xcode's comparison editor puts its revision chooser, so changing the
    /// baseline never leaves the plan.
    @ViewBuilder
    private var baselinePicker: some View {
        if comparison.baselines.isEmpty {
            EmptyView()
        } else {
            Picker(String(localized: "Baseline"), selection: $comparison.selectedBaselineId) {
                ForEach(comparison.baselines) { baseline in
                    if baseline.isPinned {
                        Label(baselineLabel(baseline), systemImage: "pin.fill").tag(Optional(baseline.id))
                    } else {
                        Text(baselineLabel(baseline)).tag(Optional(baseline.id))
                    }
                }
            }
            .controlSize(.small)
            .fixedSize()
            .accessibilityIdentifier("query-plan-baseline-picker")

            if let selected = comparison.selectedBaseline {
                Button {
                    comparison.setPinned(!selected.isPinned, snapshotId: selected.id)
                } label: {
                    Image(systemName: selected.isPinned ? "pin.fill" : "pin")
                }
                .buttonStyle(.borderless)
                .controlSize(.small)
                .help(selected.isPinned
                    ? String(localized: "Stop keeping this plan when history is cleaned up")
                    : String(localized: "Keep this plan when history is cleaned up"))
                .accessibilityLabel(selected.isPinned
                    ? String(localized: "Unpin baseline")
                    : String(localized: "Pin baseline"))
                .accessibilityIdentifier("query-plan-baseline-pin")
            }
        }
    }

    /// Which metric the tree charts. The stored choice is only honoured when this plan reports it,
    /// and a plan that does not is answered with a sensible default rather than by overwriting the
    /// preference: opening one SQLite plan should not lose the metric chosen for PostgreSQL.
    private var barMetric: QueryPlanBarMetric? {
        if let stored = QueryPlanBarMetric(rawValue: storedBarMetric), availableMetrics.contains(stored) {
            return stored
        }
        return QueryPlanMetricIndex.defaultMetric(among: availableMetrics)
    }

    /// Absent when the plan reports nothing to chart, which is four of the seven plan formats.
    @ViewBuilder
    private var metricPicker: some View {
        if availableMetrics.count > 1, let selected = barMetric {
            Picker(QueryPlanLabels.metric, selection: metricBinding(selected: selected)) {
                ForEach(availableMetrics) { metric in
                    Text(metric.title).tag(metric)
                }
            }
            .controlSize(.small)
            .fixedSize()
            .accessibilityIdentifier("query-plan-metric-picker")
        }
    }

    private func metricBinding(selected: QueryPlanBarMetric) -> Binding<QueryPlanBarMetric> {
        Binding(get: { selected }, set: { storedBarMetric = $0.rawValue })
    }

    private func baselineLabel(_ baseline: QueryPlanSnapshotSummary) -> String {
        let stamp = baseline.capturedAt.formatted(date: .abbreviated, time: .shortened)
        let duration = QueryDurationFormatter.string(from: baseline.executionTime)
        return String(format: String(localized: "%1$@ (%2$@)"), stamp, duration)
    }

    // Runs the plan's statement again with or without ANALYZE; the execution gate asks first, as for any run.
    @ViewBuilder
    private var analyzeToggle: some View {
        if let analyze, let onAnalyze {
            Toggle(String(localized: "Analyze"), isOn: Binding(
                get: { analyze.isAnalyzed },
                set: { isOn in
                    guard isOn != analyze.isAnalyzed else { return }
                    onAnalyze(analyze.counterpart)
                }
            ))
            .toggleStyle(.button)
            .controlSize(.small)
            .help(analyze.isAnalyzed
                ? String(localized: "Show the estimated plan without running the statement")
                : String(localized: "Run the statement and show what each step measured"))
            .accessibilityIdentifier("query-plan-analyze")
        }
    }

    // A narrow bar drops the timings before the cost, and both before it wraps a figure onto two lines.
    private var summary: some View {
        ViewThatFits(in: .horizontal) {
            summaryLine(includesTimings: true)
            summaryLine(includesTimings: false)
            Color.clear.frame(width: 0, height: 0)
        }
    }

    private func summaryLine(includesTimings: Bool) -> some View {
        HStack(spacing: 12) {
            if let plan = presentation.plan {
                if let cost = plan.rootNode.estimatedTotalCost {
                    summaryText(String(
                        format: String(localized: "Total Cost %@", comment: "The plan's estimated total cost, as in Total Cost 42.5"),
                        cost.formatted(.number.precision(.fractionLength(0 ... 2)))
                    ))
                    .monospacedDigit()
                    .accessibilityIdentifier("query-plan-total-cost")
                }
                if includesTimings, let planTime = plan.planningTime {
                    summaryText(String(format: String(localized: "Planning: %.3fms"), planTime))
                }
                if includesTimings, let execTime = plan.executionTime {
                    summaryText(String(format: String(localized: "Execution: %.3fms"), execTime))
                }
            } else if let executionTime {
                summaryText(formattedDuration(executionTime))
            }
        }
    }

    private func summaryText(_ text: String) -> some View {
        Text(text)
            .font(.caption)
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .fixedSize()
    }

    private func copyText() {
        ClipboardService.shared.writeText(rawText)
        AccessibilityAnnouncement.post(String(localized: "Copied to clipboard"))
    }

    private func formattedDuration(_ duration: TimeInterval) -> String {
        if duration < 0.001 {
            return "<1ms"
        } else if duration < 1.0 {
            return String(format: "%.0fms", duration * 1_000)
        } else {
            return String(format: "%.2fs", duration)
        }
    }
}
