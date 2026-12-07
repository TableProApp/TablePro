//
//  MainContentCoordinator+Alerts.swift
//  TablePro
//
//  Alert handling methods for MainContentCoordinator
//  Centralizes all NSAlert logic for main content operations
//

import AppKit
import Combine
import Foundation

extension MainContentCoordinator {
    // MARK: - Unsaved Changes

    // Save runs the window's Save and continues only once nothing is left unsaved; Don't Save leaves the discard to the caller.
    func resolveUnsavedChanges(
        forTab tabId: UUID?,
        action: DiscardAction,
        includingTableOperations: Bool = false
    ) async -> UnsavedChangesOutcome {
        guard !isShowingConfirmAlert else { return .keep }
        var prompt = discardPrompt(forTab: tabId, includingTableOperations: includingTableOperations)
        prompt.consequence = action.consequence
        isShowingConfirmAlert = true
        let decision = await answerDiscardPrompt(prompt, contentWindow)
        isShowingConfirmAlert = false
        switch decision {
        case .cancel:
            return .keep
        case .dontSave:
            return .discard
        case .save:
            guard prompt.canSave else { return .keep }
            let saved: Bool
            if let saveBeforeDiscardableAction {
                saved = await saveBeforeDiscardableAction(tabId)
            } else if includingTableOperations {
                saved = await commandActions?.saveDataWorkAwaiting(onTab: tabId) ?? false
            } else {
                saved = await commandActions?.saveRowEditsAwaiting(onTab: tabId) ?? false
            }
            guard saved else { return .keep }
            let manager = tabId.map { changeManager(forTab: $0) } ?? changeManager
            guard !manager.hasChanges else { return .keep }
            // The save reloads the tab it wrote; the action that asked would find the tab busy and do nothing.
            if let tabId { await untilRunsSettle(onTab: tabId) }
            return .saved
        }
    }

    // A run raises the prompt flag before its approval and starts executing before it lowers it.
    private func untilRunsSettle(onTab tabId: UUID) async {
        if isShowingSafeModePrompt {
            await withCheckedContinuation { safeModePromptLoweredWaiters.append($0) }
        }
        guard tabExecution.isExecuting(tabId) else { return }
        for await registry in $tabExecution.values where !registry.isExecuting(tabId) {
            return
        }
    }

    func discardPrompt(forTab tabId: UUID?, includingTableOperations: Bool) -> DiscardPrompt {
        let tab = tabId.flatMap { id in tabManager.tabs.first { $0.id == id } }
        let manager = tabId.map { changeManager(forTab: $0) } ?? changeManager
        let session = services.databaseManager.session(for: connectionId)
        let tableOperations = includingTableOperations
            ? (session?.pendingTruncates.count ?? 0) + (session?.pendingDeletes.count ?? 0)
                + (session?.pendingObjectOperations.count ?? 0)
            : 0
        let subject = manager.hasChanges
            ? (tab?.tableContext.tableName ?? tab?.title ?? connection.name)
            : connection.name
        return DiscardPrompt(
            subject: subject,
            changeCount: manager.pending.summary.total + tableOperations,
            blockingIssue: saveBlockingIssue(forTab: tabId, includingTableOperations: includingTableOperations)
        )
    }

    // Why Save could not write these changes now, nil when it can; a prompt then offers only Cancel and Don't Save.
    func saveBlockingIssue(forTab tabId: UUID?, includingTableOperations: Bool = true) -> String? {
        if safeModeLevel.blocksAllWrites {
            return String(localized: "This connection is read-only.")
        }
        guard services.databaseManager.session(for: connectionId)?.reportedStatus.isConnected == true else {
            return String(localized: "Not connected to the database.")
        }
        guard tabId == nil || tabManager.selectedTabId == tabId else {
            return String(localized: "Show the tab to save its changes.")
        }
        let session = includingTableOperations ? services.databaseManager.session(for: connectionId) : nil
        do {
            _ = try buildDataWritePlan(
                pendingTruncates: session?.pendingTruncates ?? [],
                pendingDeletes: session?.pendingDeletes ?? [],
                tableOperationOptions: session?.tableOperationOptions ?? [:]
            )
            return nil
        } catch {
            return [error.localizedDescription, (error as? DataWriteError)?.recoverySuggestion]
                .compactMap { $0 }
                .joined(separator: " ")
        }
    }

    // MARK: - Error Alerts

    /// Show save changes error as a sheet
    /// - Parameters:
    ///   - error: The error that occurred
    ///   - window: Parent window (optional)
    func showSaveError(_ error: Error, window: NSWindow?) {
        AlertHelper.showErrorSheet(
            title: String(localized: "Failed to Save Changes"),
            message: error.localizedDescription,
            window: window
        )
    }
}
