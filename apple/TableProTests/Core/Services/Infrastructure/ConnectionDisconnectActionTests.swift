//
//  ConnectionDisconnectActionTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

// D-21 extended to Disconnect: edits a disconnect would drop get Save, Don't Save, Cancel, never a bare Disconnect.
@MainActor
struct ConnectionDisconnectActionTests {
    private final class Log {
        var savePrompts: [(title: String, message: String)] = []
        var workPrompts: [RunningWorkPrompt] = []
        var saves = 0
        var transactionsAsked = 0
        var ended = 0
    }

    private func steps(
        unsaved: Bool,
        answer: AlertHelper.SaveConfirmationResult = .save,
        saveSucceeds: Bool = true,
        transaction: TransactionEndingFlow.Outcome = .nothingOpen,
        log: Log
    ) -> ConnectionDisconnectAction.Steps {
        var steps = ConnectionDisconnectAction.Steps()
        steps.hasUnsavedWork = { _ in unsaved && log.saves == 0 }
        steps.askSave = { title, message, _ in
            log.savePrompts.append((title, message))
            return answer
        }
        steps.save = { _ in
            log.saves += 1
            return saveSucceeds
        }
        steps.confirmWork = { prompt, _ in
            log.workPrompts.append(prompt)
            return true
        }
        steps.endTransaction = { _, _, _ in
            log.transactionsAsked += 1
            return transaction
        }
        steps.end = { _ in log.ended += 1 }
        return steps
    }

    private func disconnect(_ steps: ConnectionDisconnectAction.Steps, registry: RunningWorkRegistry = RunningWorkRegistry(providers: [])) async {
        await ConnectionDisconnectAction.disconnect(
            connectionId: UUID(),
            connectionName: "Shop",
            presentingWindow: nil,
            registry: registry,
            steps: steps
        )
    }

    @Test("A clean connection disconnects without asking")
    func cleanConnectionAsksNothing() async {
        let log = Log()
        await disconnect(steps(unsaved: false, log: log))
        #expect(log.savePrompts.isEmpty)
        #expect(log.workPrompts.isEmpty)
        #expect(log.ended == 1)
    }

    @Test("Unsaved edits ask Save, Don't Save, Cancel; Save saves, then disconnects")
    func saveThenDisconnect() async {
        let log = Log()
        await disconnect(steps(unsaved: true, answer: .save, log: log))
        #expect(log.savePrompts.map(\.title) == ["Do you want to save the changes before disconnecting from “Shop”?"])
        #expect(log.saves == 1)
        #expect(log.transactionsAsked == 1)
        #expect(log.ended == 1)
    }

    @Test("Don't Save disconnects without saving")
    func dontSaveDisconnects() async {
        let log = Log()
        await disconnect(steps(unsaved: true, answer: .dontSave, log: log))
        #expect(log.saves == 0)
        #expect(log.ended == 1)
    }

    @Test("Cancel, or a Save that fails, keeps the connection")
    func cancelOrFailedSaveKeepsTheConnection() async {
        let cancelled = Log()
        await disconnect(steps(unsaved: true, answer: .cancel, log: cancelled))
        #expect(cancelled.ended == 0)
        #expect(cancelled.transactionsAsked == 0)

        let failed = Log()
        await disconnect(steps(unsaved: true, answer: .save, saveSucceeds: false, log: failed))
        #expect(failed.saves == 1)
        #expect(failed.ended == 0)
    }

    @Test("An edit made in another window while the running-work alert waits is asked about")
    func editDuringTheWorkAlertIsAskedAbout() async {
        let log = Log()
        let id = UUID()
        let registry = RunningWorkRegistry(providers: [])
        registry.begin(.query, subject: "monthly totals", connectionName: "Shop", connectionIds: [id]) {}
        var edited = false
        var steps = steps(unsaved: false, answer: .cancel, log: log)
        steps.hasUnsavedWork = { _ in edited }
        steps.confirmWork = { _, _ in
            edited = true
            return true
        }
        await ConnectionDisconnectAction.disconnect(
            connectionId: id, connectionName: "Shop", presentingWindow: nil, registry: registry, steps: steps
        )
        #expect(log.savePrompts.count == 1)
        #expect(log.ended == 0)
    }

    // Saving it then could join a transaction just answered with Roll Back.
    @Test("An edit made while the transaction alert waits keeps the connection, after an earlier Save too", arguments: [true, false])
    func editDuringTheTransactionAlertKeepsTheConnection(savedFirst: Bool) async {
        let log = Log()
        var edited = savedFirst
        var steps = steps(unsaved: false, log: log)
        steps.hasUnsavedWork = { _ in edited }
        steps.save = { _ in
            log.saves += 1
            edited = false
            return true
        }
        steps.endTransaction = { _, _, _ in
            edited = true
            return .nothingOpen
        }
        await disconnect(steps)
        #expect(log.saves == (savedFirst ? 1 : 0))
        #expect(log.ended == 0)
    }

    @Test("Running work rides along in the save question, never a second alert")
    func runningWorkFoldsIntoTheSaveQuestion() async throws {
        let log = Log()
        let id = UUID()
        let registry = RunningWorkRegistry(providers: [])
        registry.begin(.query, subject: "monthly totals", connectionName: "Shop", connectionIds: [id]) {}
        var steps = steps(unsaved: true, answer: .dontSave, log: log)
        steps.hasUnsavedWork = { _ in true }
        await ConnectionDisconnectAction.disconnect(
            connectionId: id,
            connectionName: "Shop",
            presentingWindow: nil,
            registry: registry,
            steps: steps
        )
        let message = try #require(log.savePrompts.first?.message)
        #expect(message.contains("monthly totals"))
        #expect(log.workPrompts.isEmpty)
    }

    @Test("A cancelled transaction question keeps the connection")
    func transactionCancelKeepsTheConnection() async {
        let log = Log()
        await disconnect(steps(unsaved: false, transaction: .cancelled, log: log))
        #expect(log.transactionsAsked == 1)
        #expect(log.ended == 0)
    }
}
