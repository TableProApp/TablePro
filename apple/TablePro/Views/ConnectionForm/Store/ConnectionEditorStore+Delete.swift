//
//  ConnectionEditorStore+Delete.swift
//  TablePro
//

import Combine
import Foundation
import TableProConnectionLibrary

// One question for Welcome's list and the editor.
struct ConnectionDeleteConfirmation: Equatable {
    let connectionNames: [String]
    let deletesLinkedSavedQueries: Bool

    var title: String {
        guard connectionNames.count == 1, let name = connectionNames.first else {
            return String(format: String(localized: "Delete %lld Connections?"), connectionNames.count)
        }
        return String(format: String(localized: "Delete “%@”?"), name)
    }

    // `ConnectionLocalState.purge` clears the history with the connection, and nothing brings it back.
    var message: String {
        switch (connectionNames.count == 1, deletesLinkedSavedQueries) {
        case (true, false):
            String(localized: "Its query history on this Mac is deleted too. This can’t be undone.")
        case (false, false):
            String(localized: "Their query history on this Mac is deleted too. This can’t be undone.")
        case (true, true):
            String(localized: "Its query history on this Mac and the saved queries linked to it are deleted too. This can’t be undone.")
        case (false, true):
            String(localized: "Their query history on this Mac and the saved queries linked to them are deleted too. This can’t be undone.")
        }
    }
}

enum ConnectionEditorDeleteError: Error, Equatable, LocalizedError {
    case notSaved
    case libraryUnreadable
    case recordMissing
    case writeFailed

    var errorDescription: String? {
        switch self {
        case .notSaved:
            return String(localized: "This connection has not been saved yet.")
        case .libraryUnreadable:
            return String(localized: "TablePro could not read your saved connections, so it did not save over them.")
        case .recordMissing:
            return String(localized: "This connection was deleted on another device or window.")
        case .writeFailed:
            return String(localized: "The change could not be saved. Check disk space and permissions, then try again.")
        }
    }
}

extension ConnectionEditorStore {
    var canDelete: Bool { !isNew && !isRecordMissing && teamCopy == nil }

    func deleteConfirmation() async -> ConnectionDeleteConfirmation {
        let name = baseline.name.isEmpty ? windowTitle : baseline.name
        let hasQueries = isNew ? false : await services.sqlFavoriteManager.hasFavorites(for: [connectionId])
        return ConnectionDeleteConfirmation(connectionNames: [name], deletesLinkedSavedQueries: hasQueries)
    }

    // Reports a failed write instead of closing over it, and cleans up what Welcome's delete cleans up.
    @discardableResult
    func delete() -> Result<Void, ConnectionEditorDeleteError> {
        let result = performDelete()
        if case .failure(let error) = result {
            deleteError = error
        } else {
            deleteError = nil
        }
        return result
    }

    private func performDelete() -> Result<Void, ConnectionEditorDeleteError> {
        guard !isNew else { return .failure(.notSaved) }
        guard !storage.isLibraryUnreadable else { return .failure(.libraryUnreadable) }
        guard let record = storage.loadConnection(id: connectionId) else { return .failure(.recordMissing) }
        guard storage.deleteConnection(record) else { return .failure(.writeFailed) }
        isClosing = true
        cancelTest()
        for receipt in Array(pendingTestReceipts.values) {
            cleanupTestSecrets(receipt)
        }
        recentConnections.remove([connectionId])
        listPreferences.setFavoritesOrder(
            LibraryOrdering.favoritesOrder(listPreferences.favoritesOrder, removing: [connectionId])
        )
        hasUnsavedChanges = false
        finishAction?(.deleted)
        services.appEvents.connectionUpdated.send(connectionId)
        return .success(())
    }
}
