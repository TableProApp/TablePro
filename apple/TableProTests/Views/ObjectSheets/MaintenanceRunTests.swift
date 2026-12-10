//
//  MaintenanceRunTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProTestSupport
import TableProUIModels
import Testing

@MainActor
struct MaintenanceRunTests {
    @Test("A run shows progress while the statements run, then the result")
    func runsThroughProgressToResult() async throws {
        let gate = AsyncGate()
        var received: [String: String]?
        let run = MaintenanceRun { options in
            received = options
            await gate.wait()
            return .succeeded(note: "1 row scanned", duration: .milliseconds(1200))
        }
        #expect(run.phase == .ready)

        let task = Task { await run.run(options: ["full": "true"]) }
        try await waitUntil { run.isRunning }
        #expect(!run.isFinished)

        await gate.open()
        await task.value
        #expect(run.phase == .finished(.succeeded(note: "1 row scanned", duration: .milliseconds(1200))))
        #expect(received == ["full": "true"])
    }

    @Test("A failure stays in the sheet with its explanation")
    func failureIsTheResult() async {
        let failure = ErrorPresentation(title: "Couldn't Run VACUUM", message: "permission denied for table orders")
        let run = MaintenanceRun { _ in .failed(failure) }
        await run.run(options: [:])
        #expect(run.phase == .finished(.failed(failure)))
    }

    @Test("A declined confirmation returns to the options, with nothing run")
    func cancelReturnsToReady() async {
        let run = MaintenanceRun { _ in .cancelled }
        await run.run(options: [:])
        #expect(run.phase == .ready)
    }

    @Test("A finished run is not run again from the same sheet")
    func finishedRunsOnce() async {
        var calls = 0
        let run = MaintenanceRun { _ in
            calls += 1
            return .succeeded(note: nil, duration: .zero)
        }
        await run.run(options: [:])
        await run.run(options: [:])
        #expect(calls == 1)
    }

    @Test("A driver's option label splits into the toggle's title and its description")
    func optionLabelSplits() {
        let full = MaintenanceOptionLabel("FULL (rewrites the whole object, blocks access)")
        #expect(full.title == "FULL")
        #expect(full.detail == "Rewrites the whole object, blocks access")

        let plain = MaintenanceOptionLabel("On")
        #expect(plain.title == "On")
        #expect(plain.detail == nil)

        let empty = MaintenanceOptionLabel("Odd ()")
        #expect(empty.title == "Odd ()")
        #expect(empty.detail == nil)
    }

    @Test("The result says how long the run took, to a tenth of a second")
    func durationText() {
        let seconds = (1.25).formatted(.number.precision(.fractionLength(1)))
        #expect(MaintenanceSheet.durationText(.milliseconds(1250)).contains(seconds))
    }
}
