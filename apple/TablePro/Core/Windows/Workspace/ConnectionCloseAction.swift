//
//  ConnectionCloseAction.swift
//  TablePro
//

import AppKit
import Foundation

// Disconnect keeps the connection to reconnect, an entry close takes one container, this ends the connection and every entry.
@MainActor
internal enum ConnectionCloseAction {
    // Asked in this order. The transaction comes last and is read then: a Save under Manual Commit lands in a held one.
    internal enum Decision: Equatable {
        case closeImmediately
        case confirmRunningWork
        case confirmUnsavedWork
        case confirmEndingTransaction
    }

    // Every window hosting the connection, every tab in each: saving only the selected tab closed over the rest.
    private static func saveEveryWindowsWork(across coordinators: [MainContentCoordinator]) async -> Bool {
        for coordinator in coordinators {
            guard await coordinator.commandActions?.saveEveryTabsWork() == true else { return false }
        }
        return !coordinators.isEmpty
    }

    private static func unsavedWorkMessage(across coordinators: [MainContentCoordinator]) -> String {
        let keepsTabsOpen = coordinators.contains { coordinator in
            coordinator.commandActions?.holdsWorkOnlyItsTabCanSave(among: coordinator.tabManager.tabs) == true
        }
        return MainContentCommandActions.unsavedWorkMessage(keepsTabsOpen: keepsTabsOpen)
    }

    // The Save alert names the running work, so the two never ask separately.
    internal static func decision(hasSession: Bool, hasRunningWork: Bool, hasUnsavedWork: Bool) -> Decision {
        if hasSession, hasUnsavedWork { return .confirmUnsavedWork }
        if hasRunningWork { return .confirmRunningWork }
        return hasSession ? .confirmEndingTransaction : .closeImmediately
    }

    internal static func close(connectionId: UUID, registry: RunningWorkRegistry = .shared) async {
        // Every window hosting the connection: a torn-off tab keeps its edits in its own coordinator. Read at each use,
        // since a tab can be torn off while an alert waits.
        func hostedCoordinators() -> [MainContentCoordinator] {
            let hosted = WindowManager.shared.coordinators(for: connectionId)
            return hosted.isEmpty ? [WindowManager.shared.coordinator(for: connectionId)].compactMap { $0 } : hosted
        }
        let coordinator = hostedCoordinators().first
        let hasSession = coordinator != nil
        // Read at each decision: the window stays editable while the alerts are awaited.
        let hasUnsavedWork = {
            MainContentCoordinator.commitsEditsThenHasUnsavedWork(in: hostedCoordinators())
        }

        // Shown, then asked; a close that closes nothing puts the user back where they were.
        let wasShowing = WindowManager.shared.shownConnection(besides: connectionId)
        func restore() {
            WindowManager.shared.show(wasShowing, inWindowHosting: connectionId)
        }
        let work = registry.items(in: .closingConnection(
            connectionId,
            windowIds: Set(hostedCoordinators().compactMap(\.windowId))
        ))
        var namedWork = false
        var decision = decision(hasSession: hasSession, hasRunningWork: !work.isEmpty, hasUnsavedWork: hasUnsavedWork())

        if decision == .confirmRunningWork {
            if let prompt = RunningWorkPrompt.make(action: .close, work: work) {
                guard await RunningWorkApproval.confirm(prompt, window: reveal(connectionId: connectionId)) else {
                    restore()
                    return
                }
            }
            namedWork = true
            decision = Self.decision(hasSession: hasSession, hasRunningWork: false, hasUnsavedWork: hasUnsavedWork())
        }

        if decision == .confirmUnsavedWork {
            switch await AlertHelper.confirmSaveChanges(
                message: RunningWorkPrompt.saveMessage(
                    unsavedWorkMessage(across: hostedCoordinators()),
                    action: .close,
                    alsoStopping: namedWork ? [] : work
                ),
                window: reveal(connectionId: connectionId)
            ) {
            case .save:
                guard await saveEveryWindowsWork(across: hostedCoordinators()) else {
                    restore()
                    return
                }
            case .dontSave:
                break
            case .cancel:
                restore()
                return
            }
            decision = .confirmEndingTransaction
        }

        if decision == .confirmEndingTransaction {
            let name = coordinator?.connection.name ?? DatabaseManager.shared.session(for: connectionId)?.connection.name ?? ""
            let outcome = await TransactionEndingFlow.resolve(
                connectionId: connectionId,
                action: .closeConnection(name: name),
                window: { reveal(connectionId: connectionId) }
            )
            guard outcome != .cancelled else {
                restore()
                return
            }
        }

        // Stopped only once the close is certain: a Cancel, a failed save or a failed commit keeps the work running.
        registry.cancel(work)
        WindowManager.shared.closeWindow(for: connectionId)
    }

    // The answer can name a connection never on screen, so it is brought forward first.
    @discardableResult
    private static func reveal(connectionId: UUID) -> NSWindow? {
        guard let window = WindowManager.shared.window(for: connectionId),
              let host = window.contentViewController as? MainSplitViewController else { return nil }
        window.makeKeyAndOrderFront(nil)
        host.workspaces.select(connectionId)
        return window
    }
}
