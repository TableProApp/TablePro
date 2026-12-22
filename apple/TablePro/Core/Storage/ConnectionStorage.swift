//
//  ConnectionStorage.swift
//  TablePro
//
//  Created by Ngo Quoc Dat on 16/12/25.
//

import Combine
import Foundation
import os
import TableProConnectionLibrary
import TableProImport
import TableProPluginKit
import TableProSSHTransport
import TableProSyncTransport

@MainActor
final class ConnectionStorage {
    static let shared = ConnectionStorage()
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "ConnectionStorage")

    private let connectionsKey = "com.TablePro.connections"
    private let migratedToFileKey = "com.TablePro.connectionsMigratedToFile"
    private let defaults: UserDefaults
    private static let sshRoutePublisherKey = "com.TablePro.sshRoutePublisherId"
    private let syncJournal: SyncHostJournal
    private let appSettingsProvider: () -> AppSettingsStorage

    // The library's revision this store last recorded standing for.
    private var revisionSeen = -1

    private(set) var lastLoadFailed = false
    var loadFailure: LibraryReadFailure? {
        lastLoadFailed ? library.lastLoadFailure ?? .unreadable : nil
    }
    var fileReadCount: Int { library.readCount }
    var fileWriteCount: Int { library.writeCount }

    // False once something else edited the store, so a connection's password source does not run.
    var storeIsTrusted: Bool { library.isTrusted }

    // Records this build cannot read; what belongs to them is kept. Loads first, as `isLibraryUnreadable` does.
    var unreadableConnectionIds: Set<UUID> {
        _ = loadConnections()
        return library.unreadableIds
    }

    // The groups, tags and favourites share it, since the core writes the library in one commit.
    let library: CoreLibraryStore
    private var fileURL: URL { library.mirror.file.fileURL }

    private let keychain: any KeychainStoring

    // A team library row is never saved, so what it signs in with is opened from the team's envelopes at connect and
    // read here when the Keychain holds no item for it, in memory only. A form's Test stages its own items, which win.
    private var sharedRowSecrets: [String: String] = [:]

    private let appEventsProvider: () -> AppEvents

    init(
        fileURL: URL = ConnectionStorage.defaultFileURL(),
        userDefaults: UserDefaults = AppStorageEnvironment.shared.defaults,
        syncJournal: SyncHostJournal = .shared,
        appSettings: @escaping @autoclosure () -> AppSettingsStorage = .shared,
        keychain: any KeychainStoring = AppStorageEnvironment.shared.keychain,
        appEvents: @escaping @autoclosure () -> AppEvents = .shared,
        integrity: ConnectionStoreIntegrity = .shared
    ) {
        self.library = CoreLibraryStore(
            legacyFileURL: fileURL,
            defaults: userDefaults,
            keychain: keychain,
            integrity: integrity
        )
        self.defaults = userDefaults
        self.syncJournal = syncJournal
        self.appSettingsProvider = appSettings
        self.keychain = keychain
        self.appEventsProvider = appEvents

        migrateFromUserDefaultsIfNeeded()
    }

    nonisolated static func defaultFileURL() -> URL {
        let appSupport = AppStorageEnvironment.shared.applicationSupportRoot
        let dir = appSupport.appendingPathComponent("TablePro", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir.appendingPathComponent("connections.json")
    }

    private func migrateFromUserDefaultsIfNeeded() {
        guard !defaults.bool(forKey: migratedToFileKey),
              let data = defaults.data(forKey: connectionsKey) else { return }
        do {
            try data.write(to: fileURL, options: .atomic)
            defaults.set(true, forKey: migratedToFileKey)
            defaults.removeObject(forKey: connectionsKey)
            Self.logger.info("Migrated connections from UserDefaults to \(self.fileURL.path)")
        } catch {
            Self.logger.error("Failed to migrate connections to file: \(error)")
        }
    }

    // MARK: - Connection CRUD

    func loadConnections() -> [DatabaseConnection] {
        guard let image = library.current() else {
            lastLoadFailed = true
            return []
        }
        lastLoadFailed = false
        guard library.revision != revisionSeen else { return image.connections }
        revisionSeen = library.revision

        let connections = image.connections
        let migrated = Self.numberingUnrankedGroups(connections)
        guard migrated != connections, storeIsTrusted, persist(migrated, byUser: false) else { return connections }
        return migrated
    }

    func loadConnection(id: UUID) -> DatabaseConnection? {
        loadConnections().first { $0.id == id }
    }

    // Loads first, so the answer does not depend on whether anything has read the file yet.
    var isLibraryUnreadable: Bool {
        _ = loadConnections()
        return lastLoadFailed
    }

    // False refuses dependent writes (journal entries, keychain items), or a password goes while its record stays.
    // `byUser` false is a write the app makes itself, which never clears a failed integrity check.
    // `removingUnreadable` drops records this build cannot read, by id, as a deletion another device made does.
    @discardableResult
    func saveConnections(
        _ connections: [DatabaseConnection],
        byUser: Bool = true,
        removingSecrets: Bool = false,
        removingUnreadable removedIds: Set<UUID> = []
    ) -> Bool {
        let previous = loadConnections()
        guard !lastLoadFailed else {
            Self.logger.error("Refused to save over connections.json: it could not be read")
            return false
        }
        guard persist(connections, byUser: byUser, removingSecrets: removingSecrets, removingUnreadable: removedIds) else {
            return false
        }
        moveSecretsWhoseScopeChanged(from: previous, to: connections)
        return true
    }

    // Reads the stores again, so a change another build made to them since is taken in.
    func invalidateCache() {
        library.invalidate()
    }

    // After a sync pass, what the core's engine wrote into the library.
    // `onlyVerified` takes in only a write the core reports as its own, as a person's save does before it merges.
    @discardableResult
    func readCoreWrites(onlyVerified: Bool = false) -> Bool {
        let before = library.current()
        let landingsRead = library.landingsRead
        let changed = library.readCoreWrites(onlyVerified: onlyVerified)
        if changed, let before, let after = library.current() {
            handOverPulledProfileDeletions(before: before, after: after)
        }
        // A secret can land with no record change, and an open editor that read the old one still has to hear of it.
        guard changed || library.landingsRead > landingsRead else { return changed }
        appEventsProvider().connectionUpdated.send(nil)
        return changed
    }

    // A profile another device deleted hands its settings and secrets to the connections here still using it, as that
    // device did for its own: a Local only connection gets no update from it, and a password that does not sync stays
    // behind. The pull removed the record and left the profile's Keychain items for this.
    private func handOverPulledProfileDeletions(before: LibraryImage, after: LibraryImage) {
        let held = library.unreadableProfileIds
        let sshKept = Set(after.sshProfiles.map(\.id)).union(held)
        let credentialsKept = Set(after.credentialProfiles.map(\.id)).union(held)
        let goneSSH = before.sshProfiles.filter { !sshKept.contains($0.id) }
        let goneCredentials = before.credentialProfiles.filter { !credentialsKept.contains($0.id) }
        guard !goneSSH.isEmpty || !goneCredentials.isEmpty else { return }
        let sshProfiles = SSHProfileStorage(keychain: keychain, syncJournal: syncJournal, connectionStorage: self)
        for profile in goneSSH {
            guard sshProfiles.unlinkConnections(fromProfile: profile, byUser: false) else {
                Self.logger.error("Kept SSH profile \(profile.id.uuidString, privacy: .public)'s secrets: its connections could not take them")
                continue
            }
            sshProfiles.deleteSecrets(for: profile.id)
        }
        let credentialProfiles = CredentialProfileStorage(keychain: keychain, syncJournal: syncJournal, connectionStorage: self)
        for profile in goneCredentials {
            guard credentialProfiles.unlinkConnections(from: profile, byUser: false) else {
                Self.logger.error("Kept credential profile \(profile.id.uuidString, privacy: .public)'s secrets: its connections could not take them")
                continue
            }
            credentialProfiles.deleteSecrets(for: profile)
        }
    }

    @discardableResult
    func addConnection(_ connection: DatabaseConnection, password: String? = nil) -> Bool {
        var connections = loadConnections()
        var placed = connection
        placed.sortOrder = Self.nextSortOrder(in: connections, groupId: connection.groupId)
        connections.append(placed)
        guard saveConnections(connections) else {
            Self.logger.error("Aborted addConnection: persistence failed for \(connection.id, privacy: .public)")
            return false
        }
        if connection.participatesInSync {
            syncJournal.recorded(.connection, written: [connection.id.uuidString])
        }

        if let password = password, !password.isEmpty {
            savePassword(password, for: connection.id)
        }
        return true
    }

    // A replace keeps the stored row's device-local state, except a credential profile the import
    // created and a tunnel command the user agreed to import. A replace whose row is gone is not written.
    func applyImport(adding: [DatabaseConnection], replacing: [DatabaseConnection]) -> ConnectionImportWrite? {
        var connections = loadConnections()
        guard !lastLoadFailed else {
            Self.logger.error("Refused import: connections.json could not be read")
            return nil
        }

        var replaced: [DatabaseConnection] = []
        for incoming in replacing {
            guard let index = connections.firstIndex(where: { $0.id == incoming.id }) else { continue }
            let stored = connections[index]
            var updated = incoming.adoptingDeviceLocalState(from: stored)
            updated.origin = .imported
            if incoming.credentialMode.profileId != nil {
                updated.credentialMode = incoming.credentialMode
            }
            if incoming.isTunnelCommandEnabled {
                updated.tunnelCommandMode = incoming.tunnelCommandMode
            }
            // A file carries no route, and readers drop the stored one once it no longer describes the tunnel.
            updated.sshRoute = stored.sshRoute
            // A saved import brings no sign-in with this Mac's credentials, scripts or fields this build does not know, so
            // the row keeps its own.
            for (key, value) in stored.additionalFields where ConnectionFieldCatalog.survivesReplace(key) {
                updated.additionalFields[key] = value
            }
            updated.sortOrder = stored.groupId == updated.groupId
                ? stored.sortOrder
                : Self.nextSortOrder(in: connections, groupId: updated.groupId)
            connections[index] = updated
            replaced.removeAll { $0.id == updated.id }
            replaced.append(updated)
        }

        // A record this build cannot read keeps its id, so the import leaves it alone.
        var knownIds = Set(connections.map(\.id)).union(library.unreadableIds)
        var added: [DatabaseConnection] = []
        for incoming in adding {
            guard knownIds.insert(incoming.id).inserted else { continue }
            var placed = incoming
            placed.origin = .imported
            placed.sortOrder = Self.nextSortOrder(in: connections, groupId: incoming.groupId)
            connections.append(placed)
            added.append(placed)
        }

        guard !added.isEmpty || !replaced.isEmpty else {
            return ConnectionImportWrite(added: [], replaced: [])
        }
        guard saveConnections(connections) else {
            Self.logger.error("Aborted import: persistence failed for \(added.count + replaced.count, privacy: .public) connection(s)")
            return nil
        }
        let dirtyIds = (replaced + added)
            .filter(\.participatesInSync)
            .map { $0.id.uuidString }
        syncJournal.recorded(.connection, written: dirtyIds)
        appEventsProvider().connectionUpdated.send(nil)
        return ConnectionImportWrite(added: added.map(\.id), replaced: replaced.map(\.id))
    }

    // `byUser` false for a write the app makes itself, which never vouches for the store.
    func updateConnection(_ connection: DatabaseConnection, password: String? = nil, byUser: Bool = true) {
        var connections = loadConnections()
        if let index = connections.firstIndex(where: { $0.id == connection.id }) {
            connections[index] = connection
            guard saveConnections(connections, byUser: byUser) else {
                Self.logger.error("Aborted updateConnection: persistence failed for \(connection.id, privacy: .public)")
                return
            }
            if connection.participatesInSync {
                syncJournal.recorded(.connection, written: [connection.id.uuidString])
            }

            if let password = password {
                if password.isEmpty {
                    deletePassword(for: connection.id)
                } else {
                    savePassword(password, for: connection.id)
                }
            }
        }
    }

    @discardableResult
    func updateConnections(_ updates: [DatabaseConnection]) -> Bool {
        guard !updates.isEmpty else { return true }
        var connections = loadConnections()
        let updatesById = Dictionary(updates.map { ($0.id, $0) }, uniquingKeysWith: { _, last in last })
        var didMutate = false
        for index in connections.indices {
            if let replacement = updatesById[connections[index].id] {
                connections[index] = replacement
                didMutate = true
            }
        }
        guard didMutate, saveConnections(connections) else {
            return false
        }
        let dirtyIds = updatesById.values
            .filter(\.participatesInSync)
            .map { $0.id.uuidString }
        syncJournal.recorded(.connection, written: dirtyIds)
        return true
    }

    static func nextSortOrder(in connections: [DatabaseConnection], groupId: UUID?) -> Int {
        LibraryOrdering.nextSortOrder(after: connections.filter { $0.groupId == groupId }.map(\.sortOrder))
    }

    static func numberingUnrankedGroups(_ connections: [DatabaseConnection]) -> [DatabaseConnection] {
        var numbered = connections
        let indicesByGroup = Dictionary(grouping: connections.indices) { connections[$0].groupId }
        for indices in indicesByGroup.values
            where indices.count > 1 && indices.allSatisfy({ connections[$0].sortOrder == 0 }) {
            let displayed = indices.sorted {
                LibrarySorting.connectionPrecedes(connections[$0], connections[$1], mode: .manual, lastConnected: [:])
            }
            for (rank, index) in displayed.enumerated() {
                numbered[index].sortOrder = rank
            }
        }
        return numbered
    }

    @discardableResult
    func mutateConnections(
        ids: Set<UUID>,
        byUser: Bool = true,
        _ mutate: (inout DatabaseConnection) -> Void
    ) -> Bool {
        guard !ids.isEmpty else { return true }
        var connections = loadConnections()
        // True stays for an id the library never held, a connection opened from a file; one it cannot read was not changed.
        guard !lastLoadFailed, library.unreadableIds.isDisjoint(with: ids) else {
            Self.logger.error("Refused mutateConnections: the library or a record in it could not be read")
            return false
        }
        var changed: [DatabaseConnection] = []
        for index in connections.indices where ids.contains(connections[index].id) {
            let original = connections[index]
            mutate(&connections[index])
            if !connections[index].isSameRecord(as: original) {
                changed.append(connections[index])
            }
        }
        guard !changed.isEmpty else { return true }
        guard saveConnections(connections, byUser: byUser) else {
            Self.logger.error("Aborted mutateConnections: persistence failed for \(changed.count, privacy: .public) connection(s)")
            return false
        }
        let dirtyIds = changed
            .filter(\.participatesInSync)
            .map { $0.id.uuidString }
        syncJournal.recorded(.connection, written: dirtyIds)
        appEventsProvider().connectionUpdated.send(changed.count == 1 ? changed.first?.id : nil)
        return true
    }

    // For a group or project that goes, by the user or by a pull. Every connection is offered, a Local only
    // one too, and the caller announces the change. False only when the write failed.
    @discardableResult
    func rewriteMembership(byUser: Bool, _ rewrite: (inout DatabaseConnection) -> Void) -> Bool {
        var connections = loadConnections()
        var changed: [DatabaseConnection] = []
        for index in connections.indices {
            let original = connections[index]
            rewrite(&connections[index])
            if connections[index] != original {
                changed.append(connections[index])
            }
        }
        guard !changed.isEmpty else { return true }
        guard saveConnections(connections, byUser: byUser) else {
            Self.logger.error("Aborted rewriteMembership: persistence failed for \(changed.count, privacy: .public) connection(s)")
            return false
        }
        syncJournal.recorded(.connection, written: changed.filter(\.participatesInSync).map { $0.id.uuidString })
        return true
    }

    var sshRoutePublisherId: UUID {
        if let stored = defaults.string(forKey: Self.sshRoutePublisherKey).flatMap(UUID.init(uuidString:)) {
            return stored
        }
        let id = UUID()
        defaults.set(id.uuidString, forKey: Self.sshRoutePublisherKey)
        return id
    }

    // `refresh` brings a profile-linked connection up to its profile first, so the record carries
    // the settings the route was dialed from even when the profile's own fan-out never landed.
    @discardableResult
    func recordDialedSSHRoute(
        _ dialed: DialedSSHRoute,
        for connectionId: UUID,
        refresh: (DatabaseConnection) -> DatabaseConnection
    ) -> Bool {
        let publisher = sshRoutePublisherId
        return mutateConnections(ids: [connectionId], byUser: false) { connection in
            let current = refresh(connection)
            guard current.resolvedSSHConfig.publishedRouteInput == dialed.input else { return }
            connection = current
            connection.sshRoute = dialed.routeToStore(replacing: connection.sshRoute, publisher: publisher)
        }
    }

    @discardableResult
    func moveConnections(
        _ ids: [UUID],
        toGroup groupId: UUID?,
        before: UUID?,
        groups: [ConnectionGroup]
    ) -> Bool {
        let connections = loadConnections()
        let validGroupIds = Set(groups.map(\.id))
        var seen: Set<UUID> = []
        let moving = ids.filter { id in connections.contains { $0.id == id } && seen.insert(id).inserted }
        guard !moving.isEmpty else { return true }
        let movingSet = Set(moving)

        let siblings = LibrarySorting.sorted(
            connections.filter { connection in
                guard !movingSet.contains(connection.id) else { return false }
                let effectiveGroup = connection.groupId.flatMap { validGroupIds.contains($0) ? $0 : nil }
                return effectiveGroup == groupId
            },
            mode: .manual
        )

        let ranks: [UUID: Int]
        if let before, siblings.contains(where: { $0.id == before }) {
            ranks = LibraryOrdering.ranks(
                for: LibraryOrdering.reordered(siblings.map(\.id), moving: moving, before: before)
            )
        } else {
            let start = LibraryOrdering.nextSortOrder(after: siblings.map(\.sortOrder))
            ranks = Dictionary(uniqueKeysWithValues: moving.enumerated().map { ($0.element, start + $0.offset) })
        }

        // Read before the move: a connection that leaves a group keeps the project that group was in.
        let projects = LibraryProjectNormalizer.movingConnections(
            moving,
            toGroup: groupId,
            connections: connections,
            groups: groups
        )
        return mutateConnections(ids: Set(ranks.keys)) { connection in
            if movingSet.contains(connection.id) {
                connection.groupId = groupId
                connection.projectId = projects.connectionProjectId(connection.id, current: connection.projectId)
            }
            if let rank = ranks[connection.id] {
                connection.sortOrder = rank
            }
        }
    }

    @discardableResult
    func removeTagId(_ tagId: UUID) -> Bool {
        let affected = loadConnections()
            .filter { $0.tagIds.contains(tagId) }
            .map { connection -> DatabaseConnection in
                var updated = connection
                updated.tagIds.removeAll { $0 == tagId }
                return updated
            }
        return updateConnections(affected)
    }

    @discardableResult
    func updateSafeModeLevel(_ level: SafeModeLevel, for connectionId: UUID) -> Bool {
        var connections = loadConnections()
        guard let index = connections.firstIndex(where: { $0.id == connectionId }) else {
            Self.logger.notice(
                "Skipped updateSafeModeLevel: connection not found for \(connectionId, privacy: .public)"
            )
            return false
        }

        guard connections[index].preferredSafeModeLevel != level else { return true }

        connections[index].preferredSafeModeLevel = level
        guard saveConnections(connections) else {
            Self.logger.error(
                "Aborted updateSafeModeLevel: persistence failed for \(connectionId, privacy: .public)"
            )
            return false
        }

        let updatedConnection = connections[index]
        if updatedConnection.participatesInSync {
            syncJournal.recorded(.connection, written: [updatedConnection.id.uuidString])
        }

        return true
    }

    @discardableResult
    func deleteConnection(_ connection: DatabaseConnection) -> Bool {
        var connections = loadConnections()
        connections.removeAll { $0.id == connection.id }
        guard saveConnections(connections) else {
            Self.logger.error("Aborted deleteConnection: persistence failed for \(connection.id, privacy: .public)")
            return false
        }
        if connection.participatesInSync {
            syncJournal.recorded(.connection, deleted: [connection.id.uuidString])
        }
        deleteSecrets(of: [connection], origin: connection.participatesInSync ? .local : .localOnly)
        ConnectionLocalState.purge(connectionIds: [connection.id], appSettings: appSettingsProvider())
        return true
    }

    @discardableResult
    func deleteConnections(_ connectionsToDelete: [DatabaseConnection]) -> Bool {
        let idsToDelete = Set(connectionsToDelete.map(\.id))
        var all = loadConnections()
        all.removeAll { idsToDelete.contains($0.id) }
        guard saveConnections(all) else {
            Self.logger.error("Aborted deleteConnections: persistence failed for \(idsToDelete.count, privacy: .public) connection(s)")
            return false
        }
        let syncedIds = Set(connectionsToDelete.filter(\.participatesInSync).map(\.id))
        syncJournal.recorded(.connection, deleted: syncedIds.map(\.uuidString))
        deleteSecrets(of: connectionsToDelete.filter { syncedIds.contains($0.id) }, origin: .local)
        deleteSecrets(of: connectionsToDelete.filter { !syncedIds.contains($0.id) }, origin: .localOnly)
        ConnectionLocalState.purge(connectionIds: idsToDelete, appSettings: appSettingsProvider())
        return true
    }

    /// The copy is the user's own new connection, so it starts unfavorited and is never a sample.
    /// Every other property carries, External Access too: a Read Only copy of a Blocked connection
    /// would be open to MCP clients with the source's passwords.
    func duplicateConnection(_ connection: DatabaseConnection) -> DatabaseConnection? {
        let newId = UUID()

        var duplicate = DatabaseConnection(
            id: newId,
            name: String(format: String(localized: "%@ (Copy)"), connection.name),
            host: connection.host,
            port: connection.port,
            database: connection.database,
            username: connection.username,
            type: connection.type,
            sshConfig: connection.sshConfig,
            sslConfig: connection.sslConfig,
            color: connection.color,
            iconName: connection.iconName,
            tagIds: connection.tagIds,
            groupId: connection.groupId,
            projectId: connection.projectId,
            sshProfileId: connection.sshProfileId,
            sshTunnelMode: connection.sshTunnelMode,
            credentialMode: connection.credentialMode,
            cloudflareTunnelMode: connection.cloudflareTunnelMode,
            cloudSQLProxyMode: connection.cloudSQLProxyMode,
            socksProxyMode: connection.socksProxyMode,
            tunnelCommandMode: connection.tunnelCommandMode,
            safeModeLevel: connection.preferredSafeModeLevel,
            aiPolicy: connection.aiPolicy,
            aiRules: connection.aiRules,
            aiAlwaysAllowedTools: connection.aiAlwaysAllowedTools,
            externalAccess: connection.externalAccess,
            redisDatabase: connection.redisDatabase,
            startupCommands: connection.startupCommands,
            sortOrder: connection.sortOrder,
            localOnly: connection.localOnly,
            passwordSource: connection.passwordSource,
            additionalFields: connection.additionalFields.isEmpty ? nil : connection.additionalFields
        )
        duplicate.sshRoute = connection.sshRoute
        duplicate.origin = connection.origin

        var connections = loadConnections()
        let siblings = LibrarySorting.sorted(connections.filter { $0.groupId == connection.groupId }, mode: .manual)
        let sourceIndex = siblings.firstIndex { $0.id == connection.id }
        let following = sourceIndex.flatMap { index in
            siblings.indices.contains(index + 1) ? siblings[index + 1].id : nil
        }
        let ranks = LibraryOrdering.ranks(
            for: LibraryOrdering.reordered(siblings.map(\.id), moving: [newId], before: following)
        )
        var renumbered: [DatabaseConnection] = []
        for index in connections.indices {
            guard let rank = ranks[connections[index].id], connections[index].sortOrder != rank else { continue }
            connections[index].sortOrder = rank
            renumbered.append(connections[index])
        }
        var placedDuplicate = duplicate
        placedDuplicate.sortOrder = ranks[newId] ?? Self.nextSortOrder(in: connections, groupId: connection.groupId)
        connections.append(placedDuplicate)
        guard saveConnections(connections) else {
            Self.logger.error("Aborted duplicateConnection: persistence failed for \(duplicate.id, privacy: .public)")
            return nil
        }
        let dirtyIds = ([placedDuplicate] + renumbered)
            .filter(\.participatesInSync)
            .map { $0.id.uuidString }
        syncJournal.recorded(.connection, written: dirtyIds)

        /// A duplicate that shares a credential profile takes the link, not a copy of the secret.
        /// Copying it would put the connection straight back into the N-copies-of-one-password
        /// shape the profile exists to remove.
        if connection.credentialMode == .inline,
           !connection.promptForPassword,
           let password = loadPassword(for: connection.id) {
            savePassword(password, for: newId)
        }
        if let sshPassword = loadSSHPassword(for: connection.id) {
            saveSSHPassword(sshPassword, for: newId)
        }
        if let keyPassphrase = loadKeyPassphrase(for: connection.id) {
            saveKeyPassphrase(keyPassphrase, for: newId)
        }
        if let sslKeyPassphrase = loadSSLClientKeyPassphrase(for: connection.id) {
            saveSSLClientKeyPassphrase(sslKeyPassphrase, for: newId)
        }
        if let totpSecret = loadTOTPSecret(for: connection.id) {
            saveTOTPSecret(totpSecret, for: newId)
        }
        if let cloudflareTokenId = loadCloudflareTokenId(for: connection.id) {
            saveCloudflareTokenId(cloudflareTokenId, for: newId)
        }
        if let cloudflareTokenSecret = loadCloudflareTokenSecret(for: connection.id) {
            saveCloudflareTokenSecret(cloudflareTokenSecret, for: newId)
        }
        if let serviceAccountKey = loadCloudSQLProxyServiceAccountKey(for: connection.id) {
            saveCloudSQLProxyServiceAccountKey(serviceAccountKey, for: newId)
        }
        if let socksProxyPassword = loadSOCKSProxyPassword(for: connection.id) {
            saveSOCKSProxyPassword(socksProxyPassword, for: newId)
        }

        let secureFieldIds = Self.secureFieldIds(for: connection.type)
        for fieldId in secureFieldIds {
            if let value = loadPluginSecureField(fieldId: fieldId, for: connection.id) {
                savePluginSecureField(value, fieldId: fieldId, for: newId)
            }
        }
        LoadableExtensionApprovalStore.shared.copyApprovals(from: connection.id, to: newId)
        for store in ConnectionApprovalStore.all {
            store.copyApprovals(from: connection.id, to: newId)
        }

        appEventsProvider().connectionUpdated.send(nil)
        return placedDuplicate
    }

    // MARK: - Keychain (Password Storage)

    @discardableResult
    func savePassword(_ password: String, for connectionId: UUID) -> Bool {
        let key = Self.secretKey(.password, for: connectionId)
        return writeSecret(password, forKey: key, connectionId: connectionId)
    }

    func loadPassword(for connectionId: UUID) -> String? {
        let key = Self.secretKey(.password, for: connectionId)
        return resolveString(.init(label: "Database password", connectionId: connectionId), forKey: key)
    }

    func passwordRead(for connectionId: UUID) -> DeferredSecretRead {
        let key = Self.secretKey(.password, for: connectionId)
        return deferredRead(.init(label: "Database password", connectionId: connectionId), forKey: key)
    }

    func deletePassword(for connectionId: UUID) {
        let key = Self.secretKey(.password, for: connectionId)
        deleteSecret(forKey: key, connectionId: connectionId)
    }

    // MARK: - SSH Password Storage

    @discardableResult
    func saveSSHPassword(_ password: String, for connectionId: UUID) -> Bool {
        let key = Self.secretKey(.sshPassword, for: connectionId)
        return writeSecret(password, forKey: key, connectionId: connectionId)
    }

    func loadSSHPassword(for connectionId: UUID) -> String? {
        let key = Self.secretKey(.sshPassword, for: connectionId)
        return resolveString(.init(label: "SSH password", connectionId: connectionId), forKey: key)
    }

    func sshPasswordRead(for connectionId: UUID) -> DeferredSecretRead {
        let key = Self.secretKey(.sshPassword, for: connectionId)
        return deferredRead(.init(label: "SSH password", connectionId: connectionId), forKey: key)
    }

    func deleteSSHPassword(for connectionId: UUID) {
        let key = Self.secretKey(.sshPassword, for: connectionId)
        deleteSecret(forKey: key, connectionId: connectionId)
    }

    // MARK: - Key Passphrase Storage

    @discardableResult
    func saveKeyPassphrase(_ passphrase: String, for connectionId: UUID) -> Bool {
        let key = Self.secretKey(.sshKeyPassphrase, for: connectionId)
        return writeSecret(passphrase, forKey: key, connectionId: connectionId)
    }

    func loadKeyPassphrase(for connectionId: UUID) -> String? {
        let key = Self.secretKey(.sshKeyPassphrase, for: connectionId)
        return resolveString(.init(label: "Key passphrase", connectionId: connectionId), forKey: key)
    }

    func keyPassphraseRead(for connectionId: UUID) -> DeferredSecretRead {
        let key = Self.secretKey(.sshKeyPassphrase, for: connectionId)
        return deferredRead(.init(label: "Key passphrase", connectionId: connectionId), forKey: key)
    }

    func deleteKeyPassphrase(for connectionId: UUID) {
        let key = Self.secretKey(.sshKeyPassphrase, for: connectionId)
        deleteSecret(forKey: key, connectionId: connectionId)
    }

    // MARK: - SSL Client Key Passphrase Storage

    @discardableResult
    func saveSSLClientKeyPassphrase(_ passphrase: String, for connectionId: UUID) -> Bool {
        let key = Self.secretKey(.sslClientKeyPassphrase, for: connectionId)
        return writeSecret(passphrase, forKey: key, connectionId: connectionId)
    }

    func loadSSLClientKeyPassphrase(for connectionId: UUID) -> String? {
        let key = Self.secretKey(.sslClientKeyPassphrase, for: connectionId)
        return resolveString(.init(label: "SSL client key passphrase", connectionId: connectionId), forKey: key)
    }

    func sslClientKeyPassphraseRead(for connectionId: UUID) -> DeferredSecretRead {
        let key = Self.secretKey(.sslClientKeyPassphrase, for: connectionId)
        return deferredRead(.init(label: "SSL client key passphrase", connectionId: connectionId), forKey: key)
    }

    func deleteSSLClientKeyPassphrase(for connectionId: UUID) {
        let key = Self.secretKey(.sslClientKeyPassphrase, for: connectionId)
        deleteSecret(forKey: key, connectionId: connectionId)
    }

    // MARK: - Plugin Secure Field Storage

    @discardableResult
    func savePluginSecureField(_ value: String, fieldId: String, for connectionId: UUID) -> Bool {
        let key = "com.TablePro.plugin.\(fieldId).\(connectionId.uuidString)"
        return writeSecret(value, forKey: key, connectionId: connectionId)
    }

    func loadPluginSecureField(fieldId: String, for connectionId: UUID) -> String? {
        let key = "com.TablePro.plugin.\(fieldId).\(connectionId.uuidString)"
        return resolveString(.init(label: "Plugin field \(fieldId)", connectionId: connectionId), forKey: key)
    }

    func pluginSecureFieldRead(fieldId: String, for connectionId: UUID) -> DeferredSecretRead {
        let key = "com.TablePro.plugin.\(fieldId).\(connectionId.uuidString)"
        return deferredRead(.init(label: "Plugin field \(fieldId)", connectionId: connectionId), forKey: key)
    }

    func deletePluginSecureField(fieldId: String, for connectionId: UUID) {
        let key = "com.TablePro.plugin.\(fieldId).\(connectionId.uuidString)"
        deleteSecret(forKey: key, connectionId: connectionId)
    }

    func deleteAllPluginSecureFields(for connectionId: UUID, fieldIds: [String]) {
        for fieldId in fieldIds {
            deletePluginSecureField(fieldId: fieldId, for: connectionId)
        }
    }

    // MARK: - TOTP Secret Storage

    @discardableResult
    func saveTOTPSecret(_ secret: String, for connectionId: UUID) -> Bool {
        let key = Self.secretKey(.totpSecret, for: connectionId)
        return writeSecret(secret, forKey: key, connectionId: connectionId)
    }

    func loadTOTPSecret(for connectionId: UUID) -> String? {
        let key = Self.secretKey(.totpSecret, for: connectionId)
        return resolveString(.init(label: "TOTP secret", connectionId: connectionId), forKey: key)
    }

    func totpSecretRead(for connectionId: UUID) -> DeferredSecretRead {
        let key = Self.secretKey(.totpSecret, for: connectionId)
        return deferredRead(.init(label: "TOTP secret", connectionId: connectionId), forKey: key)
    }

    func deleteTOTPSecret(for connectionId: UUID) {
        let key = Self.secretKey(.totpSecret, for: connectionId)
        deleteSecret(forKey: key, connectionId: connectionId)
    }

    // MARK: - Cloudflare Service Token Storage

    func saveCloudflareTokenId(_ tokenId: String, for connectionId: UUID) {
        let key = "com.TablePro.cloudflaretokenid.\(connectionId.uuidString)"
        writeSecret(tokenId, forKey: key, connectionId: connectionId)
    }

    func loadCloudflareTokenId(for connectionId: UUID) -> String? {
        let key = "com.TablePro.cloudflaretokenid.\(connectionId.uuidString)"
        return resolveString(.init(label: "Cloudflare token ID", connectionId: connectionId), forKey: key)
    }

    func deleteCloudflareTokenId(for connectionId: UUID) {
        let key = "com.TablePro.cloudflaretokenid.\(connectionId.uuidString)"
        deleteSecret(forKey: key, connectionId: connectionId)
    }

    func saveCloudflareTokenSecret(_ tokenSecret: String, for connectionId: UUID) {
        let key = "com.TablePro.cloudflaretokensecret.\(connectionId.uuidString)"
        writeSecret(tokenSecret, forKey: key, connectionId: connectionId)
    }

    func loadCloudflareTokenSecret(for connectionId: UUID) -> String? {
        let key = "com.TablePro.cloudflaretokensecret.\(connectionId.uuidString)"
        return resolveString(.init(label: "Cloudflare token secret", connectionId: connectionId), forKey: key)
    }

    func deleteCloudflareTokenSecret(for connectionId: UUID) {
        let key = "com.TablePro.cloudflaretokensecret.\(connectionId.uuidString)"
        deleteSecret(forKey: key, connectionId: connectionId)
    }

    // MARK: - Cloud SQL Auth Proxy Credential Storage

    func saveCloudSQLProxyServiceAccountKey(_ key: String, for connectionId: UUID) {
        let storageKey = "com.TablePro.cloudsqlproxyserviceaccountkey.\(connectionId.uuidString)"
        writeSecret(key, forKey: storageKey, connectionId: connectionId)
    }

    func loadCloudSQLProxyServiceAccountKey(for connectionId: UUID) -> String? {
        let storageKey = "com.TablePro.cloudsqlproxyserviceaccountkey.\(connectionId.uuidString)"
        return resolveString(.init(label: "Cloud SQL service account key", connectionId: connectionId), forKey: storageKey)
    }

    func deleteCloudSQLProxyServiceAccountKey(for connectionId: UUID) {
        let storageKey = "com.TablePro.cloudsqlproxyserviceaccountkey.\(connectionId.uuidString)"
        deleteSecret(forKey: storageKey, connectionId: connectionId)
    }

    // MARK: - SOCKS Proxy Password Storage

    func saveSOCKSProxyPassword(_ password: String, for connectionId: UUID) {
        let key = "com.TablePro.socksproxypassword.\(connectionId.uuidString)"
        writeSecret(password, forKey: key, connectionId: connectionId)
    }

    func loadSOCKSProxyPassword(for connectionId: UUID) -> String? {
        let key = "com.TablePro.socksproxypassword.\(connectionId.uuidString)"
        return resolveString(.init(label: "SOCKS proxy password", connectionId: connectionId), forKey: key)
    }

    func deleteSOCKSProxyPassword(for connectionId: UUID) {
        let key = "com.TablePro.socksproxypassword.\(connectionId.uuidString)"
        deleteSecret(forKey: key, connectionId: connectionId)
    }

    // MARK: - Secret Scope

    private static let secretKinds = [
        "password", "sshpassword", "keypassphrase", "sslkeypassphrase", "totpsecret",
        "cloudflaretokenid", "cloudflaretokensecret", "cloudsqlproxyserviceaccountkey", "socksproxypassword"
    ]
    private static let localOnlySecretsMigratedKey = "com.TablePro.localOnlySecretsKeptOnDevice"
    private static let pendingSyncedCopyRemovalsKey = "com.TablePro.localOnlySyncedCopiesPendingRemoval"

    private func secretKeys(for connection: DatabaseConnection) -> [String] {
        let id = connection.id.uuidString
        var fieldIds = Self.secureFieldIds(for: connection.type)
        if !fieldIds.contains(ConnectionSecretOptions.mongoSessionTokenFieldId) {
            fieldIds.append(ConnectionSecretOptions.mongoSessionTokenFieldId)
        }
        return Self.secretKinds.map { "com.TablePro.\($0).\(id)" }
            + fieldIds.map { "com.TablePro.plugin.\($0).\(id)" }
    }

    // Found by the id they end with: naming a plugin's secure fields needs the type the record no longer gives, and
    // one left behind would reach whatever later saves a record with that id. Device-only, as for a remote delete.
    func deleteSecrets(ofUnreadable ids: Set<UUID>) {
        for id in ids {
            let keys = keychain.deviceOnlyKeys(endingWith: ".\(id.uuidString)").filter { key in
                key.hasPrefix("com.TablePro.") && !key.hasPrefix(CredentialProfileStorage.secretKeyPrefix)
            }
            for key in keys {
                keychain.delete(forKey: key, deviceOnly: true)
            }
        }
    }

    // Removing an iCloud Keychain item removes it from every device, so only a delete the other devices follow does.
    // One from another device leaves it to that device. A Local only delete cannot tell whether another device still
    // syncs the row, so it keeps it.
    func deleteSecrets(of connections: [DatabaseConnection], origin: ConnectionLocalState.Origin) {
        for connection in connections {
            for key in secretKeys(for: connection) {
                if origin.isFollowedEverywhere {
                    deleteSecret(forKey: key, connectionId: connection.id)
                } else {
                    keychain.delete(forKey: key, deviceOnly: true)
                }
            }
        }
    }

    private func keepsSecretsOnDevice(_ connectionId: UUID) -> Bool {
        loadConnection(id: connectionId).map { !$0.participatesInSync } ?? false
    }

    private func readsOwnItemFirst(_ connectionId: UUID) -> Bool {
        if let staging, staging.connectionId == connectionId {
            return staging.deviceOnly
        }
        return keepsSecretsOnDevice(connectionId)
    }

    @discardableResult
    private func writeSecret(_ value: String, forKey key: String, connectionId: UUID) -> Bool {
        let staged = staging?.connectionId == connectionId
        // Writing it again would date the item as a new save, and a newer copy on another device would lose to it.
        if staged, staging?.loaded[key] == value {
            staging?.edits.deletedKeys.removeAll { $0 == key }
            return true
        }
        let deviceOnly = staged ? staging?.deviceOnly ?? false : keepsSecretsOnDevice(connectionId)
        let written = keychain.writeString(value, forKey: key, deviceOnly: deviceOnly)
        if staged {
            staging?.edits.deletedKeys.removeAll { $0 == key }
            if !written {
                staging?.edits.writeFailed = true
            }
        }
        return written
    }

    private func deleteSecret(forKey key: String, connectionId: UUID) {
        guard let current = staging, current.connectionId == connectionId else {
            keychain.delete(forKey: key)
            return
        }
        guard !current.keptKeys.contains(key), !current.edits.deletedKeys.contains(key) else { return }
        staging?.edits.deletedKeys.append(key)
    }

    // Rewrites each stored secret into the scope the connection now has. removingSyncedCopy then removes the iCloud
    // Keychain copy, from every device, but only of a secret this Mac now holds itself. False when a secret could not
    // be read or written.
    @discardableResult
    private func rewriteSecrets(
        of connection: DatabaseConnection,
        readingOwnItemFirst: Bool,
        deviceOnly: Bool,
        removingSyncedCopy: Bool = false
    ) -> Bool {
        var complete = true
        for key in secretKeys(for: connection) {
            switch keychain.readStringResult(forKey: key, deviceOnly: readingOwnItemFirst) {
            case .found(let value):
                guard keychain.writeString(value, forKey: key, deviceOnly: deviceOnly) else {
                    complete = false
                    continue
                }
                if removingSyncedCopy, !keychain.removeSyncedCopy(forKey: key) {
                    Self.logger.warning("A Local only secret kept its iCloud Keychain copy: \(key, privacy: .public)")
                    notePendingSyncedCopyRemoval(key, connectionId: connection.id)
                }
            case .notFound:
                break
            case .locked, .userCancelled, .authFailed, .error:
                complete = false
            }
        }
        return complete
    }

    // Each direction reads the value the connection was using, so the toggle never changes a secret. Becoming Local
    // only also takes the secrets off iCloud Keychain, so the other devices ask for them again.
    private func moveSecretsWhoseScopeChanged(from previous: [DatabaseConnection], to current: [DatabaseConnection]) {
        let wasSynced = Dictionary(
            previous.map { ($0.id, $0.participatesInSync) },
            uniquingKeysWith: { first, _ in first }
        )
        for connection in current {
            guard let synced = wasSynced[connection.id], synced != connection.participatesInSync else { continue }
            rewriteSecrets(of: connection, readingOwnItemFirst: !synced, deviceOnly: synced, removingSyncedCopy: synced)
        }
    }

    private func notePendingSyncedCopyRemoval(_ key: String, connectionId: UUID) {
        var pending = defaults.dictionary(forKey: Self.pendingSyncedCopyRemovalsKey) as? [String: String] ?? [:]
        pending[key] = connectionId.uuidString
        defaults.set(pending, forKey: Self.pendingSyncedCopyRemovalsKey)
    }

    // A removal the user was promised and the keychain refused is tried again at launch, while the connection is
    // still Local only. One that is back in sync, or gone, wants its synced copy kept or already removed it.
    func removePendingSyncedCopies() {
        guard let pending = defaults.dictionary(forKey: Self.pendingSyncedCopyRemovalsKey) as? [String: String],
              !pending.isEmpty else { return }
        let connections = loadConnections()
        guard !lastLoadFailed else { return }
        let byId = Dictionary(connections.map { ($0.id.uuidString, $0) }, uniquingKeysWith: { first, _ in first })
        var remaining: [String: String] = [:]
        for (key, idString) in pending {
            guard let connection = byId[idString], !connection.participatesInSync else { continue }
            if !keychain.removeSyncedCopy(forKey: key) {
                remaining[key] = idString
            }
        }
        if remaining.isEmpty {
            defaults.removeObject(forKey: Self.pendingSyncedCopyRemovalsKey)
        } else {
            defaults.set(remaining, forKey: Self.pendingSyncedCopyRemovalsKey)
        }
    }

    // Builds before this one wrote a Local only connection's secrets wherever the password sync setting pointed. Only
    // copied: the user saw no note saying the other devices lose them.
    func keepLocalOnlySecretsOnDeviceIfNeeded() {
        removePendingSyncedCopies()
        guard !defaults.bool(forKey: Self.localOnlySecretsMigratedKey) else { return }
        let connections = loadConnections()
        guard !lastLoadFailed else { return }
        var complete = true
        for connection in connections where !connection.participatesInSync {
            let knowsFields = Self.knowsSecureFields(of: connection.type)
            if !rewriteSecrets(of: connection, readingOwnItemFirst: true, deviceOnly: true) || !knowsFields {
                complete = false
            }
        }
        if complete {
            defaults.set(true, forKey: Self.localOnlySecretsMigratedKey)
        } else {
            Self.logger.notice("Not every Local only secret has a copy on this Mac yet; retrying next launch")
        }
    }

    // MARK: - Staged Secret Edits

    struct StagedSecretEdits {
        fileprivate(set) var deletedKeys: [String] = []
        fileprivate(set) var writeFailed = false
    }

    private struct SecretStaging {
        let connectionId: UUID
        let deviceOnly: Bool
        let keptKeys: Set<String>
        let loaded: [String: String]
        var edits = StagedSecretEdits()
    }

    private var staging: SecretStaging?

    private var unreadableSecretsSeen: Set<String>?
    private var loadedSecretsSeen: [String: String]?

    struct SecretReads {
        var unreadable: Set<String> = []
        var loaded: [String: String] = [:]
    }

    // The keys a read inside `body` could not read. A form runs its prefill here, so the field left empty and the
    // key it must not clear come from one read.
    func recordingUnreadableSecrets(_ body: () -> Void) -> Set<String> {
        recordingSecretReads(body).unreadable
    }

    // Also the values the reads found, so a save can leave alone what the form loaded and did not change.
    func recordingSecretReads(_ body: () -> Void) -> SecretReads {
        let outerUnreadable = unreadableSecretsSeen
        let outerLoaded = loadedSecretsSeen
        unreadableSecretsSeen = []
        loadedSecretsSeen = [:]
        body()
        let reads = SecretReads(unreadable: unreadableSecretsSeen ?? [], loaded: loadedSecretsSeen ?? [:])
        unreadableSecretsSeen = outerUnreadable.map { $0.union(reads.unreadable) }
        loadedSecretsSeen = outerLoaded.map { $0.merging(reads.loaded) { _, inner in inner } }
        return reads
    }

    // Inside `body`, this connection's secret writes take `deviceOnly` and report a failure, and its deletes wait
    // for `applyStagedDeletions`, which the caller runs once the record is on disk. A key in `keeping` is never deleted,
    // and a write of the value `unchanged` holds for its key is skipped.
    func stagingSecretEdits(
        for connectionId: UUID,
        deviceOnly: Bool,
        keeping keptKeys: Set<String> = [],
        unchanged loaded: [String: String] = [:],
        _ body: () -> Void
    ) -> StagedSecretEdits {
        let outer = staging
        staging = SecretStaging(connectionId: connectionId, deviceOnly: deviceOnly, keptKeys: keptKeys, loaded: loaded)
        body()
        let edits = staging?.edits ?? StagedSecretEdits()
        staging = outer
        return edits
    }

    func applyStagedDeletions(_ edits: StagedSecretEdits) {
        for key in edits.deletedKeys {
            keychain.delete(forKey: key)
        }
    }

    // MARK: - Stored Secret State

    /// What a keychain read actually said, which `loadPassword` and its siblings collapse to nil.
    ///
    /// The connection form prefills its secret fields from the keychain, so an empty field on save
    /// means the user cleared it and the stored secret should go with it. That inference only holds
    /// when the read succeeded: a locked, cancelled or otherwise unreadable keychain prefills
    /// nothing either, and deleting on that would destroy a secret the user never touched.
    enum StoredSecretState: Equatable {
        case stored
        case absent
        case unreadable
    }

    func passwordState(for connectionId: UUID) -> StoredSecretState {
        secretState(forKey: Self.secretKey(.password, for: connectionId), connectionId: connectionId)
    }

    func sshPasswordState(for connectionId: UUID) -> StoredSecretState {
        secretState(forKey: Self.secretKey(.sshPassword, for: connectionId), connectionId: connectionId)
    }

    func keyPassphraseState(for connectionId: UUID) -> StoredSecretState {
        secretState(forKey: Self.secretKey(.sshKeyPassphrase, for: connectionId), connectionId: connectionId)
    }

    private func secretState(forKey key: String, connectionId: UUID) -> StoredSecretState {
        switch readSecret(forKey: key, connectionId: connectionId) {
        case .found(let value):
            return value.isEmpty ? .absent : .stored
        case .notFound:
            return .absent
        case .locked, .userCancelled, .authFailed, .error:
            return .unreadable
        }
    }

    private func readSecret(forKey key: String, connectionId: UUID) -> KeychainStringResult {
        var result = keychain.readStringResult(forKey: key, deviceOnly: readsOwnItemFirst(connectionId))
        if case .notFound = result, let shared = sharedRowSecrets[key] {
            result = .found(shared)
        }
        switch result {
        case .found(let value):
            loadedSecretsSeen?[key] = value
        case .notFound:
            break
        case .locked, .userCancelled, .authFailed, .error:
            unreadableSecretsSeen?.insert(key)
        }
        return result
    }

    private struct SecretContext {
        let label: String
        let connectionId: UUID

        var logLabel: String { "\(label) (connId=\(connectionId.uuidString))" }
    }

    private func resolveString(_ context: SecretContext, forKey key: String) -> String? {
        readSecret(forKey: key, connectionId: context.connectionId)
            .value(label: context.logLabel, logger: Self.logger)
    }

    // A driver open's read: the scope is decided here, and the result never reaches a form's recorded reads.
    private func deferredRead(_ context: SecretContext, forKey key: String) -> DeferredSecretRead {
        let keychain = keychain
        let deviceOnly = readsOwnItemFirst(context.connectionId)
        let shared = sharedRowSecrets[key]
        return DeferredSecretRead(key: key, label: context.logLabel, logger: Self.logger) {
            let result = keychain.readStringResult(forKey: key, deviceOnly: deviceOnly)
            if case .notFound = result, let shared { return .found(shared) }
            return result
        }
    }

    // MARK: - Shared Row Secrets

    nonisolated static func secretKey(_ item: ConnectionSecretItem, for connectionId: UUID) -> String {
        "\(item.keyPrefix).\(connectionId.uuidString)"
    }

    // Replaces what the row had: a secret the team no longer holds is never read again.
    func setSharedRowSecrets(_ secrets: [ConnectionSecretItem: String], for connectionId: UUID) {
        for item in ConnectionSecretItem.allCases {
            sharedRowSecrets[Self.secretKey(item, for: connectionId)] = secrets[item]
        }
    }

    func removeSharedRowSecrets() {
        sharedRowSecrets.removeAll()
    }

    // MARK: - Plugin Secure Field Migration

    private static func secureFieldIds(for databaseType: DatabaseType) -> [String] {
        PluginManager.shared.secureConnectionFieldIds(for: databaseType)
    }

    // A plugin that is not registered yet has secure fields nothing here can name.
    private static func knowsSecureFields(of databaseType: DatabaseType) -> Bool {
        PluginMetadataRegistry.shared.snapshot(for: databaseType) != nil
    }

    // Not the key older builds read: they set it on every exit, including runs that moved nothing.
    private static let pluginSecureFieldsMovedKey = "com.TablePro.pluginSecureFieldsMovedToKeychain"

    // Done only once every connection's secure fields could be named and each value reached the Keychain. A field
    // leaves the record only after its own write, and a file edited outside TablePro moves nothing.
    func migratePluginSecureFieldsIfNeeded() {
        guard !defaults.bool(forKey: Self.pluginSecureFieldsMovedKey) else { return }
        var connections = loadConnections()
        guard !lastLoadFailed, storeIsTrusted else {
            Self.logger.notice("Plugin secure fields not moved: connections.json is unreadable or changed outside TablePro; retrying next launch")
            return
        }

        var complete = true
        var changed = false
        for index in connections.indices {
            let connection = connections[index]
            if !Self.knowsSecureFields(of: connection.type) {
                complete = false
            }
            for fieldId in Self.secureFieldIds(for: connection.type) {
                guard let value = connection.additionalFields[fieldId], !value.isEmpty else { continue }
                guard holdPluginSecureFieldInKeychain(value, fieldId: fieldId, for: connection.id) else {
                    complete = false
                    continue
                }
                connections[index].additionalFields.removeValue(forKey: fieldId)
                changed = true
            }
        }

        if changed, !saveConnections(connections, byUser: false, removingSecrets: true) {
            complete = false
        }
        if complete {
            defaults.set(true, forKey: Self.pluginSecureFieldsMovedKey)
        } else {
            Self.logger.notice("Not every plugin secure field has moved to the Keychain yet; retrying next launch")
        }
    }

    // A stored item wins: with password sync on it can be a newer value another device saved, which the plain-text
    // copy here would overwrite everywhere. The plain-text value is written only where no item exists.
    private func holdPluginSecureFieldInKeychain(_ value: String, fieldId: String, for connectionId: UUID) -> Bool {
        let key = "com.TablePro.plugin.\(fieldId).\(connectionId.uuidString)"
        switch readSecret(forKey: key, connectionId: connectionId) {
        case .found(let stored) where !stored.isEmpty:
            return true
        case .found, .notFound:
            return savePluginSecureField(value, fieldId: fieldId, for: connectionId)
        case .locked, .userCancelled, .authFailed, .error:
            return false
        }
    }

    // MARK: - MongoDB Connection-String Secrets

    // Import from URL once kept these as plain options, which exports, links, the team library and sync carry. Runs
    // every launch, so a row an older build wrote is moved too.
    func moveMongoURISecretsToKeychain() {
        let connections = loadConnections()
        guard !lastLoadFailed else { return }
        var cleaned: [UUID: [String: String]] = [:]
        for connection in connections {
            let kept = keepingMongoURISecretsInKeychain(connection)
            if kept.additionalFields != connection.additionalFields {
                cleaned[connection.id] = kept.additionalFields
            }
        }
        guard !cleaned.isEmpty else { return }
        let moved = mutateConnections(ids: Set(cleaned.keys), byUser: false) { connection in
            connection.additionalFields = cleaned[connection.id] ?? connection.additionalFields
        }
        if !moved {
            Self.logger.error("Could not remove MongoDB connection-string secrets from connections.json; retrying next launch")
        }
    }

    // The Keychain write comes first: a field whose write fails stays in the record rather than being lost. A value
    // already in the Keychain wins, since a legacy record an older build syncs can carry a stale copy.
    func keepingMongoURISecretsInKeychain(_ connection: DatabaseConnection) -> DatabaseConnection {
        var kept = connection
        let id = connection.id
        let tokenId = ConnectionSecretOptions.mongoSessionTokenFieldId
        let holdsToken = { [self] (token: String) in
            !(loadPluginSecureField(fieldId: tokenId, for: id) ?? "").isEmpty
                || savePluginSecureField(token, fieldId: tokenId, for: id)
        }
        for (key, value) in connection.additionalFields where ConnectionSecretOptions.isSecret(key: key, value: value) {
            guard let option = ConnectionSecretOptions.mongoOption(in: key) else {
                if holdsToken(value) {
                    kept.additionalFields[key] = nil
                }
                continue
            }
            if ConnectionSecretOptions.isMongoKeyPassphrase(option: option) {
                if !(loadSSLClientKeyPassphrase(for: id) ?? "").isEmpty || saveSSLClientKeyPassphrase(value, for: id) {
                    kept.additionalFields[key] = nil
                }
            } else if ConnectionSecretOptions.isMongoMechanismProperties(option: option) {
                let split = ConnectionSecretOptions.splitSessionToken(from: value)
                if let token = split.sessionToken, holdsToken(token) {
                    kept.additionalFields[key] = split.remaining
                }
            } else {
                kept.additionalFields[key] = nil
            }
        }
        return kept
    }
}

extension ConnectionStorage {
    // A person's save that meets a file a sync pass wrote since this Mac read it takes that write in, once the core
    // vouches for it as its own, and lands on it: what the save changed wins, every record it left alone keeps what the
    // pass pulled. Any other change, or a pass that keeps writing, leaves the save to rebuild from the trusted image as
    // before.
    @discardableResult
    private func persist(
        _ connections: [DatabaseConnection],
        byUser: Bool = true,
        removingSecrets: Bool = false,
        removingUnreadable removedIds: Set<UUID> = []
    ) -> Bool {
        guard var image = library.current() else { return false }
        var saving = connections
        var base = image.connections
        for _ in 0...Self.pulledRebaseLimit {
            image.connections = saving
            if library.commit(
                image,
                byUser: byUser,
                removingSecrets: removingSecrets,
                removingUnreadable: removedIds,
                yieldingToNewerFile: byUser
            ) {
                return true
            }
            guard library.yieldedToNewerFile else { return false }
            guard readCoreWrites(onlyVerified: true), let pulled = library.current() else {
                return library.commit(image, byUser: byUser, removingSecrets: removingSecrets, removingUnreadable: removedIds)
            }
            guard let rebased = Self.rebased(saving, from: base, onto: pulled.connections) else {
                Self.logger.error("Refused a connection save: a pull deleted a connection it changed")
                return false
            }
            saving = rebased
            base = pulled.connections
            image = pulled
        }
        Self.logger.error("Refused a connection save: sync passes kept writing the library under it")
        return false
    }

    private static let pulledRebaseLimit = 2

    // Each record the save added, changed or removed since `base`, over the records as `pulled` holds them, compared
    // byte for byte so a path saved in its other spelling of é stays an edit. Nil when the pull deleted one it changed.
    nonisolated static func rebased(
        _ saved: [DatabaseConnection],
        from base: [DatabaseConnection],
        onto pulled: [DatabaseConnection]
    ) -> [DatabaseConnection]? {
        let before = Dictionary(base.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let after = Dictionary(saved.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let edited = Set(saved.filter { record in
            before[record.id].map { !record.isSameRecord(as: $0) } ?? false
        }.map(\.id))
        let pulledIds = Set(pulled.map(\.id))
        guard edited.isSubset(of: pulledIds) else { return nil }
        let removed = Set(before.keys).subtracting(after.keys)
        var result = pulled.compactMap { record -> DatabaseConnection? in
            guard !removed.contains(record.id) else { return nil }
            return edited.contains(record.id) ? after[record.id] : record
        }
        result += saved.filter { before[$0.id] == nil && !pulledIds.contains($0.id) }
        return result
    }
}
