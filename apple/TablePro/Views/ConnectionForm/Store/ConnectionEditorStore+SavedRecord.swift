//
//  ConnectionEditorStore+SavedRecord.swift
//  TablePro
//

import Foundation

// Duplicate and Export act on the connection as saved, as they do from the connection list; edits not saved yet
// stay in this window.
extension ConnectionEditorStore {
    var canActOnSavedRecord: Bool { !isNew && !isRecordMissing && teamCopy == nil }

    @discardableResult
    func duplicateSavedConnection() -> DatabaseConnection? {
        guard canActOnSavedRecord,
              let record = storage.loadConnection(id: connectionId),
              let duplicate = storage.duplicateConnection(record)
        else {
            duplicateFailed = true
            return nil
        }
        openEditorAction(duplicate.id)
        return duplicate
    }

    func requestExport() {
        guard canActOnSavedRecord, let record = storage.loadConnection(id: connectionId) else { return }
        exportRequest = ConnectionExportRequest(connections: [record])
    }
}
