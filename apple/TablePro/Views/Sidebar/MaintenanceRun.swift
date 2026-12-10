//
//  MaintenanceRun.swift
//  TablePro
//

import Combine
import Foundation
import TableProUIModels

enum MaintenanceOutcome: Equatable {
    case succeeded(note: String?, duration: Duration)
    case failed(ErrorPresentation)
    // The person declined a Safe Mode confirmation: nothing ran and nothing failed.
    case cancelled
}

// One maintenance run in its sheet, as Disk Utility runs First Aid: ready, running with progress, then the result.
@MainActor
final class MaintenanceRun: ObservableObject {
    enum Phase: Equatable {
        case ready
        case running(since: ContinuousClock.Instant)
        case finished(MaintenanceOutcome)
    }

    @Published private(set) var phase: Phase = .ready

    private let perform: ([String: String]) async -> MaintenanceOutcome

    init(perform: @escaping ([String: String]) async -> MaintenanceOutcome) {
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

    func run(options: [String: String]) async {
        guard !isRunning, !isFinished else { return }
        phase = .running(since: .now)
        let outcome = await perform(options)
        phase = outcome == .cancelled ? .ready : .finished(outcome)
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
