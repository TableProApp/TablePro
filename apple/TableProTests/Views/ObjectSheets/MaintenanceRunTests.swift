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

    @Test("Stop cancels the run's work, which ends stopped once the server answers")
    func stopCancelsTheWork() async throws {
        let gate = AsyncGate()
        let run = MaintenanceRun { _ in
            await gate.wait()
            return Task.isCancelled ? .stopped : .succeeded(note: nil, duration: .zero)
        }
        let task = Task { await run.run(options: [:]) }
        await gate.arrived(1)

        run.stop()
        #expect(run.isStopping)
        #expect(run.isRunning)

        await gate.open()
        await task.value
        #expect(run.phase == .finished(.stopped))
        #expect(!run.isStopping)
    }

    @Test("A run is listed for the closers while it goes on, and their stop reaches it")
    func runIsListedWhileItRuns() async throws {
        let gate = AsyncGate()
        let registry = RunningWorkRegistry(providers: [])
        let connectionId = UUID()
        let run = MaintenanceRun(operationName: "VACUUM", subject: "orders") { _ in
            await gate.wait()
            return Task.isCancelled ? .stopped : .succeeded(note: nil, duration: .zero)
        }
        run.beginJob = { run, stop in
            SheetJob(
                .maintenance,
                subject: run.title,
                connectionName: "Production",
                connectionIds: [connectionId],
                registry: registry,
                scope: nil,
                stop: stop
            )
        }
        let task = Task { await run.run(options: [:]) }
        await gate.arrived(1)

        let listed = registry.items(in: .connection(connectionId))
        #expect(listed.map(\.kind) == [.maintenance])
        registry.cancel(listed)
        await gate.open()
        await task.value

        #expect(run.phase == .finished(.stopped))
        #expect(registry.items(in: .app).isEmpty)
    }

    private func backgroundRun(
        ending outcome: MaintenanceOutcome,
        in runs: MaintenanceRuns,
        connectionId: UUID
    ) async -> (run: MaintenanceRun, finish: () async -> Void) {
        let gate = AsyncGate()
        let run = MaintenanceRun(operationName: "VACUUM", subject: "orders") { _ in
            await gate.wait()
            return outcome
        }
        let task = Task { await run.run(options: [:]) }
        await gate.arrived(1)
        runs.continueInBackground(run, connectionId: connectionId, connectionName: "Production", databaseName: "shop")
        return (run, {
            await gate.open()
            await task.value
        })
    }

    @Test("A run continued in the background stays listed with its result until it is dismissed")
    func backgroundRunKeepsItsResult() async throws {
        var reported: [OperationCompletion] = []
        let runs = MaintenanceRuns { reported.append($0) }
        let connectionId = UUID()
        let (run, finish) = await backgroundRun(
            ending: .succeeded(note: "1 row scanned", duration: .seconds(2)), in: runs, connectionId: connectionId
        )
        #expect(runs.runs(for: connectionId).map(\.id) == [run.id])
        #expect(runs.runs(for: UUID()).isEmpty)
        #expect(MaintenanceRunNoticeContent(run)?.severity == .info)
        runs.dismiss(run)
        #expect(runs.runs(for: connectionId).count == 1)

        await finish()

        #expect(reported.map(\.kind) == [.maintenance])
        #expect(MaintenanceRunNoticeContent(run)?.severity == .success)
        #expect(MaintenanceRunNoticeContent(run)?.detail?.contains("1 row scanned") == true)
        runs.dismiss(run)
        #expect(runs.runs(for: connectionId).isEmpty)
    }

    @Test("A background run that fails says why, and one that was stopped leaves nothing behind")
    func backgroundRunFailsOrStops() async throws {
        var reported: [OperationCompletion] = []
        let runs = MaintenanceRuns { reported.append($0) }
        let connectionId = UUID()
        let failure = ErrorPresentation(title: "Couldn't Run VACUUM", message: "permission denied")
        let (failed, finishFailed) = await backgroundRun(ending: .failed(failure), in: runs, connectionId: connectionId)
        await finishFailed()
        #expect(MaintenanceRunNoticeContent(failed)?.severity == .error)
        #expect(MaintenanceRunNoticeContent(failed)?.detail == "permission denied")
        #expect(reported.map(\.outcome) == [.failed(reason: "permission denied")])

        let (_, finishStopped) = await backgroundRun(ending: .stopped, in: runs, connectionId: connectionId)
        await finishStopped()
        #expect(runs.runs(for: connectionId).map(\.id) == [failed.id])
        #expect(reported.count == 1)
    }

    @Test("A run that already ended is not sent to the background")
    func finishedRunStaysInItsSheet() async {
        let runs = MaintenanceRuns { _ in }
        let connectionId = UUID()
        let run = MaintenanceRun { _ in .succeeded(note: nil, duration: .zero) }
        await run.run(options: [:])

        runs.continueInBackground(run, connectionId: connectionId, connectionName: "Production", databaseName: nil)

        #expect(runs.runs(for: connectionId).isEmpty)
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
