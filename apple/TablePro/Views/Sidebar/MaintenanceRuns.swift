//
//  MaintenanceRuns.swift
//  TablePro
//

import Combine
import Foundation
import SwiftUI
import TableProUIModels

// The runs whose sheet closed for the background, by connection, shown over the connection's content until they are
// stopped or their result is dismissed.
@MainActor
final class MaintenanceRuns: ObservableObject {
    static let shared = MaintenanceRuns()

    @Published private var runs: [UUID: [MaintenanceRun]] = [:]
    private var observations: [UUID: AnyCancellable] = [:]
    private let report: @MainActor (OperationCompletion) -> Void

    init(report: @escaping @MainActor (OperationCompletion) -> Void = { OperationCompletionReporter.shared.report($0) }) {
        self.report = report
    }

    func runs(for connectionId: UUID) -> [MaintenanceRun] {
        runs[connectionId] ?? []
    }

    // A run that ended while its sheet was closing has its result there already.
    func continueInBackground(_ run: MaintenanceRun, connectionId: UUID, connectionName: String, databaseName: String?) {
        guard case .running(let started) = run.phase, observations[run.id] == nil else { return }
        runs[connectionId, default: []].append(run)
        observations[run.id] = run.$phase.dropFirst().sink { [weak self, weak run] phase in
            guard let self, let run else { return }
            switch phase {
            case .running:
                return
            case .ready, .finished(.cancelled), .finished(.stopped):
                self.remove(run)
            case .finished(.succeeded(_, let duration)):
                self.settle(run, connectionId, connectionName, databaseName, duration, .succeeded(OperationSummary()))
            case .finished(.failed(let failure)):
                let elapsed = started.duration(to: .now)
                self.settle(run, connectionId, connectionName, databaseName, elapsed, .failed(reason: failure.message))
            }
        }
    }

    func dismiss(_ run: MaintenanceRun) {
        guard !run.isRunning else { return }
        remove(run)
    }

    private func settle(
        _ run: MaintenanceRun,
        _ connectionId: UUID,
        _ connectionName: String,
        _ databaseName: String?,
        _ elapsed: Duration,
        _ outcome: OperationOutcome
    ) {
        observations[run.id] = nil
        report(OperationCompletion(
            kind: .maintenance,
            owner: .connection(connectionId),
            connectionId: connectionId,
            connectionName: connectionName,
            databaseName: databaseName,
            elapsed: elapsed,
            outcome: outcome
        ))
    }

    private func remove(_ run: MaintenanceRun) {
        observations[run.id] = nil
        for (connectionId, listed) in runs where listed.contains(where: { $0.id == run.id }) {
            let left = listed.filter { $0.id != run.id }
            runs[connectionId] = left.isEmpty ? nil : left
        }
    }
}

struct MaintenanceRunNotices: View {
    let connectionId: UUID
    @ObservedObject var runs: MaintenanceRuns

    var body: some View {
        ForEach(runs.runs(for: connectionId)) { run in
            MaintenanceRunNotice(run: run) { runs.dismiss(run) }
        }
    }
}

private struct MaintenanceRunNotice: View {
    @ObservedObject var run: MaintenanceRun
    let dismiss: () -> Void

    var body: some View {
        if let content = MaintenanceRunNoticeContent(run) {
            NoticeBar(
                severity: content.severity,
                message: content.title,
                detail: content.detail,
                actions: actions(for: content),
                showsProgress: run.isRunning,
                detailLineLimit: 4,
                onDismiss: run.isRunning ? nil : dismiss
            )
            .accessibilityIdentifier("maintenance-notice")
        }
    }

    private func actions(for content: MaintenanceRunNoticeContent) -> [PaneAction] {
        if run.isRunning {
            guard !run.isStopping else { return [] }
            return [PaneAction(String(localized: "Stop"), identifier: "maintenance-notice-stop") {
                Task { await MaintenanceStopPrompt.stop(run) }
            }]
        }
        guard content.severity == .error, let detail = content.detail else { return [] }
        return [NoticeCopyAction.make(String(localized: "Copy Error"), text: detail, identifier: "maintenance-notice-copy")]
    }
}

struct MaintenanceRunNoticeContent: Equatable {
    let severity: NoticeSeverity
    let title: String
    let detail: String?

    @MainActor
    init?(_ run: MaintenanceRun) {
        switch run.phase {
        case .running:
            severity = .info
            title = run.isStopping
                ? String(format: String(localized: "Stopping %@"), run.title)
                : String(format: String(localized: "Running %@"), run.title)
            detail = nil
        case .finished(.succeeded(let note, let duration)):
            severity = .success
            title = String(format: String(localized: "%@ Completed"), run.title)
            detail = [MaintenanceSheet.durationText(duration), note].compactMap { $0 }.joined(separator: "\n")
        case .finished(.failed(let failure)):
            severity = .error
            title = String(format: String(localized: "Couldn't Run %@"), run.title)
            detail = [failure.message, failure.details].compactMap { $0 }.joined(separator: "\n")
        case .ready, .finished(.stopped), .finished(.cancelled):
            return nil
        }
    }
}
