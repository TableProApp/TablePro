//
//  MaintenanceRun.swift
//  TablePro
//

import AppKit
import Combine
import Foundation
import TableProUIModels

enum MaintenanceOutcome: Equatable {
    case succeeded(note: String?, duration: Duration)
    case failed(ErrorPresentation)
    // Stopped after it reached the server, which may keep part of what it did.
    case stopped
    // The person declined a Safe Mode confirmation: nothing ran and nothing failed.
    case cancelled
}

// One maintenance run: ready, running with progress, then the result, as Disk Utility runs First Aid. It owns its
// task, so it goes on when its sheet closes for the background.
@MainActor
final class MaintenanceRun: ObservableObject, Identifiable {
    enum Phase: Equatable {
        case ready
        case running(since: ContinuousClock.Instant)
        case finished(MaintenanceOutcome)
    }

    nonisolated let id = UUID()
    let operationName: String
    // What it runs on: the table, or the database for an operation that names none.
    let subject: String

    @Published private(set) var phase: Phase = .ready
    @Published private(set) var isStopping = false

    // Lists the run for the closers' question, with what stops it, until it ends.
    var beginJob: (@MainActor (MaintenanceRun, @escaping @MainActor () -> Void) -> SheetJob)?

    // Dropped with `beginJob` once the run ends: both hold the window's coordinator, and a background result can
    // outlive the window.
    private var perform: (@MainActor ([String: String]) async -> MaintenanceOutcome)?
    private var task: Task<MaintenanceOutcome, Never>?

    init(
        operationName: String = "",
        subject: String = "",
        perform: @escaping @MainActor ([String: String]) async -> MaintenanceOutcome
    ) {
        self.operationName = operationName
        self.subject = subject
        self.perform = perform
    }

    var isRunning: Bool {
        if case .running = phase { return true }
        return false
    }

    var isFinished: Bool {
        if case .finished = phase { return true }
        return false
    }

    // For a list or a notice, where the sheet's own title is gone.
    var title: String {
        guard !subject.isEmpty else { return operationName }
        return String(
            format: String(localized: "%1$@ “%2$@”", comment: "A maintenance operation and its table, as in VACUUM “orders”"),
            operationName,
            subject
        )
    }

    func run(options: [String: String]) async {
        guard !isRunning, !isFinished, let perform else { return }
        phase = .running(since: .now)
        let task = Task { await perform(options) }
        self.task = task
        let job = beginJob?(self, { [weak self] in self?.stop() })
        let outcome = await task.value
        job?.end()
        self.task = nil
        isStopping = false
        guard outcome != .cancelled else {
            phase = .ready
            return
        }
        self.perform = nil
        beginJob = nil
        phase = .finished(outcome)
    }

    // The run ends once the server answers, so it stays running and stopping until then.
    func stop() {
        guard isRunning, !isStopping, let task else { return }
        isStopping = true
        task.cancel()
    }
}

// Stopping can cost more than time: MySQL's OPTIMIZE and REPAIR can leave a MyISAM table marked crashed.
@MainActor
enum MaintenanceStopPrompt {
    nonisolated static var warning: String {
        String(localized: "Stopped maintenance can leave a table unusable until it is repaired.")
    }

    static func stop(_ run: MaintenanceRun, in window: NSWindow? = NSApp.keyWindow) async {
        let confirmed = await AlertHelper.confirmLoss(
            title: String(format: String(localized: "Stop %@?"), run.title),
            message: warning,
            confirmButton: String(localized: "Stop"),
            window: window
        )
        guard confirmed else { return }
        run.stop()
    }
}

// A driver's option label reads "FULL (rewrites the whole object, blocks access)": the keyword is the toggle's title
// and the words in parentheses its description.
struct MaintenanceOptionLabel: Equatable {
    let title: String
    let detail: String?

    init(_ label: String) {
        guard label.hasSuffix(")"), let open = label.range(of: " (", options: .backwards) else {
            title = label
            detail = nil
            return
        }
        let inner = label[open.upperBound..<label.index(before: label.endIndex)]
        guard !inner.isEmpty else {
            title = label
            detail = nil
            return
        }
        title = String(label[..<open.lowerBound])
        detail = inner.prefix(1).localizedUppercase + inner.dropFirst()
    }
}
