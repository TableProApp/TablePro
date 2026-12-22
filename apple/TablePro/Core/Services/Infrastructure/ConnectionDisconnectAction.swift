//
//  ConnectionDisconnectAction.swift
//  TablePro
//

import AppKit
import Foundation

// Every surface's disconnect lands here, so the confirmation exists once.
@MainActor
internal enum ConnectionDisconnectAction {
    // The steps a disconnect asks and runs, replaced under test.
    internal struct Steps {
        var hasUnsavedWork: @MainActor (UUID) -> Bool = {
            MainContentCoordinator.commitsEditsThenHasUnsavedWork(forConnection: $0)
        }
        var askSave: @MainActor (_ title: String, _ message: String, NSWindow?) async -> AlertHelper.SaveConfirmationResult = {
            await AlertHelper.confirmSaveChanges(title: $0, message: $1, window: $2)
        }
        var save: @MainActor (UUID) async -> Bool = { await ConnectionDisconnectAction.saveEveryWindowsWork(connectionId: $0) }
        var confirmWork: @MainActor (RunningWorkPrompt, NSWindow?) async -> Bool = { await RunningWorkApproval.confirm($0, window: $1) }
        var endTransaction: @MainActor (UUID, String, NSWindow?) async -> TransactionEndingFlow.Outcome = { id, name, window in
            await TransactionEndingFlow.resolve(connectionId: id, action: .disconnect(name: name), window: { window })
        }
        var end: @MainActor (UUID) async -> Void = { await DatabaseManager.shared.disconnectSession($0, origin: .userRequested) }
    }

    internal static func disconnect(
        connectionId: UUID,
        connectionName: String,
        presentingWindow: NSWindow?,
        registry: RunningWorkRegistry = .shared,
        steps: Steps = Steps()
    ) async {
        let work = registry.items(in: .connection(connectionId))
        var discardsEdits = false
        // D-21: edits a disconnect would drop get Save, Don't Save, Cancel. False keeps the connection.
        func resolvesUnsavedWork(alsoStopping work: [RunningWork]) async -> Bool {
            let message = RunningWorkPrompt.saveMessage(
                String(localized: "Your changes will be lost if you don't save them."),
                action: .disconnect,
                alsoStopping: work
            )
            switch await steps.askSave(saveTitle(connectionName: connectionName), message, presentingWindow) {
            case .cancel:
                return false
            case .save:
                return await steps.save(connectionId)
            case .dontSave:
                discardsEdits = true
                return true
            }
        }

        if steps.hasUnsavedWork(connectionId) {
            guard await resolvesUnsavedWork(alsoStopping: work) else { return }
        } else if let prompt = RunningWorkPrompt.make(action: .disconnect, work: work) {
            guard await steps.confirmWork(prompt, presentingWindow) else { return }
            // Another window stays editable while an alert waits here.
            if steps.hasUnsavedWork(connectionId) {
                guard await resolvesUnsavedWork(alsoStopping: []) else { return }
            }
        }
        // Read after the Save: one under Manual Commit lands in a held transaction.
        guard await steps.endTransaction(connectionId, connectionName, presentingWindow) != .cancelled else { return }
        // An edit made since keeps the connection. Saving it now could join a transaction just answered with Roll Back.
        guard discardsEdits || !steps.hasUnsavedWork(connectionId) else { return }
        // Stopped only once every answer is in and any commit landed.
        registry.cancel(work)
        await steps.end(connectionId)
    }

    internal static func saveTitle(connectionName: String) -> String {
        String(
            format: String(localized: "Do you want to save the changes before disconnecting from “%@”?"),
            connectionName
        )
    }

    // Every window hosting the connection, every tab in each, as closing it saves.
    private static func saveEveryWindowsWork(connectionId: UUID) async -> Bool {
        let hosted = WindowManager.shared.coordinators(for: connectionId)
        let targets = hosted.isEmpty
            ? MainContentCoordinator.allActiveCoordinators().filter { $0.connectionId == connectionId && $0.hasAnyUnsavedWork() }
            : hosted
        for coordinator in targets where coordinator.hasAnyUnsavedWork() {
            guard await coordinator.commandActions?.saveEveryTabsWork() == true else { return false }
        }
        return true
    }
}
