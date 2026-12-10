//
//  MainContentCoordinator+StagedObjects.swift
//  TablePro
//

import Foundation
import os

private let stagedObjectsLogger = Logger(subsystem: "com.TablePro", category: "StagedObjects")

extension MainContentCoordinator {
    // The queue is the connection's, shared by its windows, so only one of them runs it at a time.
    private static var connectionsSavingStagedObjects: Set<UUID> = []

    var stagedObjectEntries: [StagedObjectEntry] {
        services.databaseManager.session(for: connectionId)?.pendingObjectOperations ?? []
    }

    var stagedObjectOperations: [StagedObjectOperation] { stagedObjectEntries.operations }

    func stageObjectOperation(_ operation: StagedObjectOperation) {
        services.databaseManager.updateSession(connectionId) { $0.pendingObjectOperations.stage(operation) }
    }

    func stagedComment(on target: DatabaseObjectTarget) -> String?? {
        let id = StagedObjectOperation.setComment(target, comment: nil).id
        for case .setComment(let staged, let comment) in stagedObjectOperations
        where StagedObjectOperation.setComment(staged, comment: nil).id == id {
            return .some(comment)
        }
        return .none
    }

    func stageComment(_ draft: ObjectCommentDraft, on target: DatabaseObjectTarget) {
        let operation = StagedObjectOperation.setComment(target, comment: draft.commentToSave)
        guard !draft.matchesServer else {
            services.databaseManager.updateSession(connectionId) { session in
                session.pendingObjectOperations.removeAll { $0.operation.id == operation.id }
            }
            return
        }
        stageObjectOperation(operation)
    }

    func unstageObjectOperations() {
        services.databaseManager.updateSession(connectionId) { $0.pendingObjectOperations.removeAll() }
    }

    // The batch Save was pressed for, in the order staged. One discarded meanwhile is skipped, one staged meanwhile
    // waits for the next Save, and the first failure stops the run and stays staged with everything after it.
    func saveStagedObjectOperations(_ batch: [StagedObjectEntry]) async -> Bool {
        guard !batch.isEmpty else { return true }
        guard Self.connectionsSavingStagedObjects.insert(connectionId).inserted else { return false }
        defer { Self.connectionsSavingStagedObjects.remove(connectionId) }
        for entry in batch {
            guard stagedObjectEntries.contains(entry) else { continue }
            let operation = entry.operation
            do {
                if let stagedObjectOperationPerformer {
                    try await stagedObjectOperationPerformer(operation)
                } else {
                    try await perform(operation)
                }
            } catch {
                let failure = GatedOperationFailure(error)
                if failure.reportsFailure {
                    stagedObjectsLogger.error("Staged change failed: \(error.publicLogShape, privacy: .public)")
                }
                if let message = failure.message {
                    AlertHelper.showError(
                        title: operation.isDrop
                            ? String(localized: "Couldn't Drop")
                            : String(localized: "Couldn't Save the Comment"),
                        message: String(format: String(localized: "%1$@: %2$@"), operation.summary, message),
                        window: contentWindow
                    )
                }
                return false
            }
            // Only this entry: one staged again while the save ran is a newer choice and waits for the next Save.
            services.databaseManager.updateSession(connectionId) { session in
                session.pendingObjectOperations.removeAll { $0.id == entry.id }
            }
        }
        return true
    }

    // What Review Changes lists for each staged object change; a container drop has no statement of its own.
    func stagedObjectStatements() -> [String] {
        let driver = services.databaseManager.driver(for: connectionId)
        return stagedObjectOperations.map { operation in
            switch operation {
            case .dropContainer(let ref, _):
                let entity = ref.kind == .schema
                    ? PluginManager.shared.schemaEntityName(for: connection.type)
                    : PluginManager.shared.containerEntityName(for: connection.type)
                return "-- " + String(format: String(localized: "Drop %1$@ \"%2$@\""), entity, ref.name)
            case .dropType(let ref, let cascade):
                return driver?.generateDropTypeSQL(type: ref.type, cascade: cascade)
                    ?? "-- " + operation.summary
            case .setComment(let target, let comment):
                guard let driver else { return "-- " + operation.summary }
                return ObjectCommentEditing.statement(for: comment, on: target, driver: driver)
                    ?? "-- " + operation.summary
            }
        }
    }

    private func perform(_ operation: StagedObjectOperation) async throws {
        switch operation {
        case .dropContainer(let ref, _):
            try await dropContainer(ref)
            services.catalogChangeService.record(.containerDropped(ref, connectionId: connectionId))
        case .dropType(let ref, let cascade):
            try await runStagedUserTypeDrop(ref, cascade: cascade)
        case .setComment(let target, let comment):
            try await ObjectCommentEditing.setComment(comment, on: target, connection: connection)
        }
    }
}
