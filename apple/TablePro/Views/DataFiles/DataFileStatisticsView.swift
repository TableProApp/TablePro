//
//  DataFileStatisticsView.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI
import TableProNumberFormatting
import TableProTabular

@MainActor
final class DataFileStatisticsModel: ObservableObject {
    enum State: Equatable {
        case computing(Double)
        case ready(TabularColumnSummary)
        case failed(String)
    }

    static let collapsedValueCount = 10

    @Published private(set) var state: State = .computing(0)
    @Published var showsAllValues = false
    let request: DataFileStatisticsRequest
    private var task: Task<Void, Never>?

    init(request: DataFileStatisticsRequest) {
        self.request = request
    }

    func start() {
        task?.cancel()
        state = .computing(0)
        let request = request
        let reportProgress: @Sendable (Double) -> Void = { [weak self] fraction in
            Task { @MainActor in
                guard let self, case .computing = self.state else { return }
                self.state = .computing(fraction)
            }
        }
        task = Task { [weak self] in
            do {
                let summary = try await request.summarize(progress: reportProgress)
                self?.state = .ready(summary)
            } catch {
                guard !error.isDataFileCancellation else { return }
                self?.state = .failed(error.localizedDescription)
            }
        }
    }

    func cancel() {
        task?.cancel()
    }
}

struct DataFileStatisticsView: View {
    @ObservedObject var model: DataFileStatisticsModel
    let onPickValue: (TabularValueCount) -> Void
    @Environment(\.locale) private var locale

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            header
            switch model.state {
            case .computing(let fraction):
                ProgressView(value: fraction)
                    .progressViewStyle(.linear)
                    .accessibilityLabel(String(localized: "Counting values…"))
                Text(String(localized: "Counting values…"))
                    .font(.callout)
                    .foregroundStyle(.secondary)
            case .failed(let message):
                StatePane(.failed(PaneState.Failure(
                    title: String(localized: "Couldn't Count the Values"),
                    message: message,
                    primary: PaneAction(String(localized: "Try Again"), identifier: "data-file-statistics-retry") {
                        model.start()
                    }
                )))
            case .ready(let summary):
                summaryGrid(summary)
                Divider()
                topValues(summary)
            }
        }
        .padding()
        .frame(minWidth: 300, idealWidth: 340)
        .fixedSize(horizontal: true, vertical: false)
        .onAppear { model.start() }
        .onDisappear { model.cancel() }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(model.request.columnName)
                .font(.headline)
                .lineLimit(1)
            Text(model.request.isFiltered
                ? DataFileCountPhrase.visibleRows(model.request.keys.count)
                : DataFileCountPhrase.rows(model.request.keys.count))
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    private func summaryGrid(_ summary: TabularColumnSummary) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            metric(String(localized: "Count"), summary.rowCount.formatted())
            metric(String(localized: "Empty"), summary.emptyCount.formatted())
            metric(String(localized: "Distinct"), summary.distinctCount.formatted())
            if let numeric = summary.numeric {
                let exactDigits = numeric.scale...numeric.scale
                let averageDigits = 0...(numeric.scale + 4)
                metric(String(localized: "Minimum"), formatted(numeric.minimum, fractionDigits: exactDigits))
                metric(String(localized: "Maximum"), formatted(numeric.maximum, fractionDigits: exactDigits))
                metric(String(localized: "Sum"), formatted(numeric.sum, fractionDigits: exactDigits))
                metric(String(localized: "Mean"), formatted(numeric.mean, fractionDigits: averageDigits))
                metric(String(localized: "Median"), formatted(numeric.median, fractionDigits: averageDigits))
            }
            if summary.nonNumericCount > 0 {
                metric(String(localized: "Not a number"), summary.nonNumericCount.formatted())
            }
            if let earliest = summary.earliestDate, let latest = summary.latestDate {
                metric(String(localized: "Earliest"), earliest)
                metric(String(localized: "Latest"), latest)
            }
            if let shortest = summary.shortestLength, let longest = summary.longestLength {
                metric(String(localized: "Length"), String(format: String(localized: "%@ to %@ characters"), shortest.formatted(), longest.formatted()))
            }
        }
        .font(.callout)
        .monospacedDigit()
    }

    private func formatted(_ number: ExactNumber, fractionDigits: ClosedRange<Int>) -> String {
        ExactNumberFormat.string(number, fractionDigits: fractionDigits, locale: locale)
    }

    private func metric(_ label: String, _ value: String) -> some View {
        HStack {
            Text(label)
                .foregroundStyle(.secondary)
            Spacer()
            Text(value)
                .textSelection(.enabled)
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private func topValues(_ summary: TabularColumnSummary) -> some View {
        let values = model.showsAllValues ? summary.topValues : Array(summary.topValues.prefix(DataFileStatisticsModel.collapsedValueCount))
        VStack(alignment: .leading, spacing: 4) {
            Text(String(localized: "Top Values"))
                .font(.subheadline.weight(.semibold))
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(Array(values.enumerated()), id: \.offset) { _, value in
                        valueRow(value, total: max(1, summary.rowCount))
                    }
                }
            }
            .frame(maxHeight: model.showsAllValues ? 260 : nil)
            if !model.showsAllValues, summary.topValues.count > DataFileStatisticsModel.collapsedValueCount {
                Button(String(format: String(localized: "Show All (%@)"), summary.topValues.count.formatted())) {
                    model.showsAllValues = true
                }
                .buttonStyle(.link)
            }
        }
    }

    // The filter is a visible button on each row, not a click on text that only a tooltip explains.
    private func valueRow(_ value: TabularValueCount, total: Int) -> some View {
        let name = value.isEmpty ? String(localized: "(empty)") : value.value
        return HStack(spacing: 8) {
            Text(name)
                .lineLimit(1)
                .truncationMode(.tail)
                .foregroundStyle(value.isEmpty ? .secondary : .primary)
                .textSelection(.enabled)
            Spacer(minLength: 8)
            Text(value.count.formatted())
                .monospacedDigit()
                .foregroundStyle(.secondary)
            Text(DataFileStatisticsFormat.share(count: value.count, total: total))
                .monospacedDigit()
                .foregroundStyle(.secondary)
            Button(String(localized: "Filter"), systemImage: "line.3.horizontal.decrease.circle") {
                onPickValue(value)
            }
            .labelStyle(.iconControl)
            .buttonStyle(.borderless)
            .help(String(localized: "Show Only Rows with This Value"))
            .accessibilityLabel(String(format: String(localized: "Show Only Rows with “%@”"), name))
            .accessibilityIdentifier("data-file-statistics-filter")
        }
        .contextMenu {
            Button(String(localized: "Show Only Rows with This Value")) { onPickValue(value) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(String(format: String(localized: "%1$@, %2$@"), name, DataFileCountPhrase.rows(value.count)))
        .accessibilityIdentifier("data-file-statistics-value")
    }
}

enum DataFileStatisticsFormat {
    // A share that rounds to nothing reads "<1%", never "0%" beside a value that is there.
    static func share(count: Int, total: Int, locale: Locale = .current) -> String {
        guard total > 0, count > 0 else { return 0.0.formatted(.percent.precision(.fractionLength(0)).locale(locale)) }
        let fraction = Double(count) / Double(total)
        guard fraction < 0.005 else {
            return fraction.formatted(.percent.precision(.fractionLength(0)).locale(locale))
        }
        return String(format: String(localized: "<%@"), 0.01.formatted(.percent.precision(.fractionLength(0)).locale(locale)))
    }
}

extension DataFileSplitViewController {
    func showStatistics(for id: TabularColumnID) {
        guard let request = controller.statisticsRequest(for: id) else { return }
        statisticsPopover?.close()
        let model = DataFileStatisticsModel(request: request)
        let anchor = headerAnchor(for: id)
        statisticsPopover = PopoverPresenter.show(
            relativeTo: anchor.rect,
            of: anchor.view,
            preferredEdge: .maxY,
            behavior: .transient
        ) { [weak self] dismiss in
            DataFileStatisticsView(model: model) { value in
                dismiss()
                self?.controller.addEqualsFilter(column: id, value: value)
            }
        }
    }

    // A hidden column has no header, so its popover points at the middle of the content.
    private func headerAnchor(for id: TabularColumnID) -> (rect: NSRect, view: NSView) {
        if let anchor = controller.headerAnchor(for: id) {
            return (anchor.rect, anchor.view)
        }
        return (view.bounds.insetBy(dx: view.bounds.width / 2 - 1, dy: view.bounds.height / 2 - 1), view)
    }
}
