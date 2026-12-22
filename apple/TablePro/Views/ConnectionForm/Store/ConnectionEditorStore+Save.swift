//
//  ConnectionEditorStore+Save.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProConnectionLibrary
import TableProPluginKit
import TableProSyncTransport

enum ConnectionEditorSaveError: Error, Equatable, LocalizedError {
    case invalid(FieldIssue)
    case libraryUnreadable
    case recordMissing
    case keychainWriteFailed
    case recordWriteFailed
    // A file or switch edit for a file the connection no longer opens, after a change on another device or window.
    case fileMoved
    // A Team Library edit the team refused, worded as the publish words it.
    case teamPublish(String)
    // A Team Library edit is on its way; the window closes once the team takes it.
    case teamPublishInFlight

    var errorDescription: String? {
        switch self {
        case .invalid(let issue):
            return issue.message
        case .libraryUnreadable:
            return String(localized: "TablePro could not read your saved connections, so it did not save over them.")
        case .recordMissing:
            return String(localized: "This connection was deleted on another device or window. Your changes were not saved.")
        case .keychainWriteFailed:
            return String(localized: "Could not save this connection's passwords to the Keychain. Your changes were not saved.")
        case .recordWriteFailed:
            return String(localized: "Could not save the connection. Check disk space and permissions, then try again.")
        case .fileMoved:
            return String(localized: "This connection no longer opens that file, so nothing was changed.")
        case .teamPublish(let reason):
            return reason
        case .teamPublishInFlight:
            return String(localized: "Publishing to the team library…")
        }
    }
}

extension ConnectionEditorStore {
    // The window's default action: a new connection opens once stored, an edited one is only saved.
    @discardableResult
    func commit() -> Result<DatabaseConnection, ConnectionEditorSaveError> {
        save(connect: isNew)
    }

    // Preflight, secrets, record, then deletes; a new id's secrets go again when its record write fails.
    @discardableResult
    func save(connect: Bool = false) -> Result<DatabaseConnection, ConnectionEditorSaveError> {
        revealAllIssues()
        if let teamCopy {
            return saveTeamCopy(teamCopy)
        }
        switch performSave() {
        case .success(let saved):
            saveError = nil
            finishSave(saved.record, reviewed: saved.reviewed, connect: connect)
            return .success(saved.record)
        case .failure(let error):
            saveError = error
            if case .invalid(let issue) = error {
                focus(on: issue)
            }
            return .failure(error)
        }
    }

    // `reviewed` is the record as this window showed it: the draft's edits over the record it loaded.
    private func performSave() -> Result<(record: DatabaseConnection, reviewed: DatabaseConnection), ConnectionEditorSaveError> {
        if let issue = firstBlockingIssue {
            return .failure(.invalid(issue))
        }
        guard !storage.isLibraryUnreadable else { return .failure(.libraryUnreadable) }
        // A sync pass can have written the library since this Mac read it, and the merge has to see what it pulled.
        storage.readCoreWrites(onlyVerified: true)
        var connections = storage.loadConnections()
        guard !storage.lastLoadFailed else { return .failure(.libraryUnreadable) }

        let existingIndex = connections.firstIndex { $0.id == connectionId }
        if !isNew, existingIndex == nil {
            return .failure(.recordMissing)
        }

        let saving = ConnectionEditorEngine.normalized(draft, traits, context)
        let edits = ConnectionEditorEngine.edits(saving, traits, originalTraits: originalTraits, context)
        var record: DatabaseConnection
        let reviewed: DatabaseConnection
        var plan: SecretWritePlan
        let groups = services.groupStorage.loadGroups()
        if let existingIndex {
            let fresh = connections[existingIndex]
            if edits.movesFileAway(from: fresh, since: baselineEdits) {
                return .failure(.fileMoved)
            }
            let merged = enforcingInvariants(edits.applied(to: fresh, since: baselineEdits))
            record = merged.record
            // Read before the save: a connection the form takes out of a group keeps that group's project.
            record.projectId = LibraryProjectNormalizer.movingConnections(
                [record.id],
                toGroup: record.groupId,
                connections: connections,
                groups: groups
            ).connectionProjectId(record.id, current: fresh.projectId)
            if fresh.groupId != record.groupId {
                record.sortOrder = ConnectionStorage.nextSortOrder(in: connections, groupId: record.groupId)
            }
            reviewed = enforcingInvariants(edits.applied(to: loadedRecord ?? fresh, since: baselineEdits)).record
            plan = ConnectionEditorEngine.secretPlan(
                saving, traits, originalTraits: originalTraits, context, since: baseline, mergedInto: record
            )
            settlePlaintextSecrets(merged.plaintextSecrets, plan: &plan, record: &record)
        } else {
            record = enforcingInvariants(edits.applied(to: DatabaseConnection(id: connectionId, name: ""))).record
            // A new connection lands in the active project. Inside a group it stores none of its own.
            record.projectId = LibraryProjectNormalizer.connectionProjectId(
                scope.activeProjectId,
                groupId: record.groupId,
                groups: groups
            )
            record.sortOrder = ConnectionStorage.nextSortOrder(in: connections, groupId: record.groupId)
            reviewed = record
            plan = ConnectionEditorEngine.secretPlan(saving, traits, originalTraits: originalTraits, context)
        }
        // A value read into the form goes back to no item of the connection's: on every attempt the item holds it, or
        // what a pull left there. One read from the linked SSH profile goes to the connection's own items only while
        // the library still points where it did at the read.
        plan.writes.removeAll { write in
            guard let read = secretReadings[write.item] else { return false }
            return read.fromConnection || !DialedSecrets.holds(read.reading, storage: storage)
        }

        let staged = storage.stagingSecretEdits(
            for: connectionId,
            deviceOnly: !record.participatesInSync,
            keeping: unreadableSecretKeys,
            unchanged: loadedSecrets
        ) {
            for write in plan.writes {
                writeSecret(write.item, value: write.value, for: connectionId)
            }
            for item in plan.stagedDeletes {
                deleteSecret(item, for: connectionId)
            }
        }
        // The Keychain may hold this attempt's values now, whether or not the record saves.
        loadedSecrets = [:]
        guard !staged.writeFailed else {
            if existingIndex == nil {
                removeEverySecret(for: connectionId)
            }
            return .failure(.keychainWriteFailed)
        }

        if let existingIndex {
            connections[existingIndex] = record
        } else {
            connections.append(record)
        }
        guard storage.saveConnections(connections) else {
            if existingIndex == nil {
                removeEverySecret(for: connectionId)
            }
            return .failure(.recordWriteFailed)
        }

        storage.applyStagedDeletions(staged)
        for item in plan.deletesAfterRecord {
            deleteSecret(item, for: connectionId)
        }
        return .success((record, reviewed))
    }

    // A record another writer retyped while the editor was open is held to its own type's rules.
    func enforcingInvariants(
        _ record: DatabaseConnection,
        use: ConnectionRecordInvariants.Use = .save
    ) -> ConnectionRecordInvariants.Outcome {
        let recordTraits = record.type == traits.type
            ? traits
            : ConnectionTypeTraits.live(for: record.type, pluginManager: services.pluginManager)
        return ConnectionRecordInvariants.enforce(
            record, traits: recordTraits, originalTraits: originalTraits, context: context, use: use
        )
    }

    // The migration's rule: a plain-text secret the editor did not set leaves the record once the Keychain holds the
    // field, a stored item winning over the copy. One whose item cannot be read stays, as the migration leaves it.
    private func settlePlaintextSecrets(
        _ plaintext: [String: String],
        plan: inout SecretWritePlan,
        record: inout DatabaseConnection
    ) {
        for (fieldId, value) in plaintext.sorted(by: { $0.key < $1.key }) {
            let item = SecretWritePlan.Item.pluginField(fieldId)
            guard plan.disposition(of: item) == .untouched else { continue }
            var stored: String?
            let reads = storage.recordingSecretReads {
                stored = storage.loadPluginSecureField(fieldId: fieldId, for: connectionId)
            }
            if !reads.unreadable.isEmpty {
                record.additionalFields[fieldId] = value
            } else if (stored ?? "").isEmpty {
                plan.writes.append(SecretWritePlan.Write(item: item, value: value))
            }
        }
    }

    private func finishSave(_ record: DatabaseConnection, reviewed: DatabaseConnection, connect: Bool) {
        approveSavedDefinition(record, reviewed: reviewed)
        if !record.localOnly {
            services.syncJournal.recorded(.connection, written: [record.id.uuidString])
        }
        baseline = draft
        loadedRecord = record
        baselineEdits = ConnectionEditorEngine.edits(draft, traits, originalTraits: originalTraits, context)
        dirtyBaseline = dirtyFingerprint()
        hasUnsavedChanges = false
        isClosing = true
        finishAction?(.saved(connecting: connect))
        services.appEvents.connectionUpdated.send(record.id)
        if connect {
            connectAction(record)
        }
    }

    // A save is the person's word for what the form showed: a destination or reference another writer added while it
    // was open still asks at connect.
    private func approveSavedDefinition(_ connection: DatabaseConnection, reviewed: DatabaseConnection) {
        LoadableExtensionApprovalStore.shared.approve(editedExtensions, for: connection.id)
        for store in approvalStores {
            store.approve(connection, asReviewed: reviewed)
        }
    }

    // Only an entry added or changed here was chosen on this Mac; an imported list keeps whatever approval it had.
    var editedExtensions: [LoadableExtension] {
        var edited: [LoadableExtension] = []
        for field in traits.fields where field.content == .loadableExtensions {
            let current = (try? LoadableExtensionList.decode(draft.fieldValues[field.id])) ?? []
            let initial = Set((try? LoadableExtensionList.decode(baseline.fieldValues[field.id])) ?? [])
            edited += current.filter { !initial.contains($0) }
        }
        return edited
    }

    // Only on iCloud do the other devices read the passwords from iCloud Keychain; on TablePro Sync each keeps its own.
    var removesSyncedSecretsOnSave: Bool {
        draft.options.localOnly && context.participatesInSync && context.syncProvider == .iCloud
    }

    // MARK: - Secret I/O

    func writeSecret(_ item: SecretWritePlan.Item, value: String, for id: UUID) {
        switch item {
        case .password: storage.savePassword(value, for: id)
        case .sshPassword: storage.saveSSHPassword(value, for: id)
        case .sshKeyPassphrase: storage.saveKeyPassphrase(value, for: id)
        case .totpSecret: storage.saveTOTPSecret(value, for: id)
        case .sslClientKeyPassphrase: storage.saveSSLClientKeyPassphrase(value, for: id)
        case .cloudflareTokenId: storage.saveCloudflareTokenId(value, for: id)
        case .cloudflareTokenSecret: storage.saveCloudflareTokenSecret(value, for: id)
        case .cloudSQLServiceAccountKey: storage.saveCloudSQLProxyServiceAccountKey(value, for: id)
        case .socksPassword: storage.saveSOCKSProxyPassword(value, for: id)
        case .pluginField(let fieldId): storage.savePluginSecureField(value, fieldId: fieldId, for: id)
        }
    }

    func storedSecret(_ item: SecretWritePlan.Item, for id: UUID) -> String? {
        switch item {
        case .password: storage.loadPassword(for: id)
        case .sshPassword: storage.loadSSHPassword(for: id)
        case .sshKeyPassphrase: storage.loadKeyPassphrase(for: id)
        case .totpSecret: storage.loadTOTPSecret(for: id)
        case .sslClientKeyPassphrase: storage.loadSSLClientKeyPassphrase(for: id)
        case .cloudflareTokenId: storage.loadCloudflareTokenId(for: id)
        case .cloudflareTokenSecret: storage.loadCloudflareTokenSecret(for: id)
        case .cloudSQLServiceAccountKey: storage.loadCloudSQLProxyServiceAccountKey(for: id)
        case .socksPassword: storage.loadSOCKSProxyPassword(for: id)
        case .pluginField(let fieldId): storage.loadPluginSecureField(fieldId: fieldId, for: id)
        }
    }

    func deleteSecret(_ item: SecretWritePlan.Item, for id: UUID) {
        switch item {
        case .password: storage.deletePassword(for: id)
        case .sshPassword: storage.deleteSSHPassword(for: id)
        case .sshKeyPassphrase: storage.deleteKeyPassphrase(for: id)
        case .totpSecret: storage.deleteTOTPSecret(for: id)
        case .sslClientKeyPassphrase: storage.deleteSSLClientKeyPassphrase(for: id)
        case .cloudflareTokenId: storage.deleteCloudflareTokenId(for: id)
        case .cloudflareTokenSecret: storage.deleteCloudflareTokenSecret(for: id)
        case .cloudSQLServiceAccountKey: storage.deleteCloudSQLProxyServiceAccountKey(for: id)
        case .socksPassword: storage.deleteSOCKSProxyPassword(for: id)
        case .pluginField(let fieldId): storage.deletePluginSecureField(fieldId: fieldId, for: id)
        }
    }

    // Only for an id no record holds: a new connection whose save did not land.
    private func removeEverySecret(for id: UUID) {
        let fixed: [SecretWritePlan.Item] = [
            .password, .sshPassword, .sshKeyPassphrase, .totpSecret, .sslClientKeyPassphrase,
            .cloudflareTokenId, .cloudflareTokenSecret, .cloudSQLServiceAccountKey, .socksPassword
        ]
        for item in fixed {
            deleteSecret(item, for: id)
        }
        let fieldIds = ConnectionEditorEngine.secretFieldIds(traits, originalTraits: originalTraits)
        storage.deleteAllPluginSecureFields(for: id, fieldIds: Array(fieldIds))
    }

    // MARK: - Connect

    static func connectToDatabase(_ connection: DatabaseConnection) {
        Task {
            do {
                try await TabRouter.shared.route(.openConnection(connection.id))
            } catch {
                Self.handleConnectError(error, connection: connection)
            }
        }
    }

    static func handleConnectError(_ error: Error, connection: DatabaseConnection) {
        if error is CancellationError {
            logger.info("Connection attempt cancelled for \(connection.name, privacy: .private(mask: .hash))")
            return
        }
        guard WindowManager.shared.hasOpenWindow(for: connection.id) else {
            logger.info("Connection failed after window was closed: \(error.publicLogShape, privacy: .public)")
            return
        }
        WindowManager.shared.closeWindow(for: connection.id)
        logger.error("Failed to connect: \(error.publicLogShape, privacy: .public)")
        WelcomeRouter.shared.routeError(error, for: connection)
    }
}
