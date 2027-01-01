//
//  WelcomeViewModel+Library.swift
//  TablePro
//

import AppKit
import Foundation
import TableProConnectionLibrary
import TableProImport

// A row the list shows but never saves: a linked folder's file or a team's copy.
internal enum WelcomeSharedConnection {
    case linked(LinkedConnection)
    case team(DatabaseConnection)

    var name: String {
        switch self {
        case .linked(let linked): linked.connection.name
        case .team(let connection): connection.name
        }
    }

    @MainActor
    func databaseConnection() -> DatabaseConnection {
        switch self {
        case .linked(let linked): linked.databaseConnection()
        case .team(let connection): connection.sharedCopy(from: .teamLibrary)
        }
    }
}

internal struct WelcomeResolvedRows: Equatable {
    internal var savedConnectionIds: [UUID] = []
    internal var sharedConnectionIds: [UUID] = []
    internal var groupIds: [UUID] = []
    internal var sections: Set<LibrarySectionKind> = []
    internal var hasSectionHeader = false
}

internal enum WelcomeDeleteIntent: Equatable {
    case connections([UUID])
    case group(UUID)
    case removeFavorites([UUID])
    case removeRecent([UUID])
    case teamConnections([UUID])

    // Only a selection this account may delete whole.
    internal static func team(_ ids: [UUID], editable: Set<UUID>) -> Self? {
        !ids.isEmpty && editable.isSuperset(of: ids) ? .teamConnections(ids) : nil
    }
}

internal struct WelcomeOrganizationState: Equatable {
    internal struct ConnectionPlacement: Equatable {
        internal let groupId: UUID?
        internal let projectId: UUID?
        internal let sortOrder: Int
        internal let isFavorite: Bool
    }

    internal typealias GroupPlacement = ConnectionGroupPlacement

    internal var connections: [UUID: ConnectionPlacement]
    internal var groups: [UUID: GroupPlacement]
    internal var favoritesOrder: [UUID]
}

extension WelcomeViewModel {
    // MARK: - Selection

    func resolve(_ rows: [LibraryRowID]) -> WelcomeResolvedRows {
        var resolved = WelcomeResolvedRows()
        var seenSaved: Set<UUID> = []
        var seenShared: Set<UUID> = []
        var seenGroups: Set<UUID> = []
        let shared = sharedConnectionsById
        for row in rows {
            switch row {
            case .section:
                resolved.hasSectionHeader = true
            case .group(let id):
                resolved.sections.insert(.connections)
                if groupsById[id] != nil, seenGroups.insert(id).inserted {
                    resolved.groupIds.append(id)
                }
            case .connection(let id, let section):
                resolved.sections.insert(section)
                if section.acceptsSavedConnections {
                    if connectionsById[id] != nil, seenSaved.insert(id).inserted {
                        resolved.savedConnectionIds.append(id)
                    }
                } else if shared[id] != nil, seenShared.insert(id).inserted {
                    resolved.sharedConnectionIds.append(id)
                }
            }
        }
        return resolved
    }

    func connect(rows: [LibraryRowID]) {
        let resolved = resolve(rows)
        for id in resolved.savedConnectionIds {
            guard let connection = connectionsById[id] else { continue }
            connectToDatabase(connection)
        }
        let shared = sharedConnectionsById
        for id in resolved.sharedConnectionIds {
            guard let connection = shared[id] else { continue }
            connectToSharedConnection(connection)
        }
    }

    func openWithAssistant(connectionId: UUID) {
        Task {
            do {
                try await TabRouter.shared.route(.openAssistant(connectionId: connectionId))
            } catch {
                guard let connection = connectionsById[connectionId] else { return }
                handleConnectError(error, connection: connection)
            }
        }
    }

    func deleteIntent(for rows: [LibraryRowID]) -> WelcomeDeleteIntent? {
        let resolved = resolve(rows)
        guard !resolved.hasSectionHeader,
              resolved.sections.count == 1,
              let section = resolved.sections.first else { return nil }
        switch section {
        case .favorites:
            return resolved.savedConnectionIds.isEmpty ? nil : .removeFavorites(resolved.savedConnectionIds)
        case .recent:
            return resolved.savedConnectionIds.isEmpty ? nil : .removeRecent(resolved.savedConnectionIds)
        case .connections:
            if !resolved.groupIds.isEmpty {
                guard resolved.savedConnectionIds.isEmpty, resolved.groupIds.count == 1,
                      let groupId = resolved.groupIds.first else { return nil }
                return .group(groupId)
            }
            return resolved.savedConnectionIds.isEmpty ? nil : .connections(resolved.savedConnectionIds)
        case .teamLibrary, .vault:
            return .team(resolved.sharedConnectionIds, editable: editableTeamConnectionIds)
        case .linkedFolders:
            return nil
        }
    }

    func performDelete(rows: [LibraryRowID]) {
        guard let intent = deleteIntent(for: rows) else { return }
        switch intent {
        case .connections(let ids):
            requestDeleteConnections(ids)
        case .group(let id):
            requestDeleteGroup(id)
        case .removeFavorites(let ids):
            setFavorite(ids, false, undoManager: outlineController?.outlineUndoManager)
        case .removeRecent(let ids):
            removeFromRecent(ids)
        case .teamConnections(let ids):
            deleteTeamConnections(rowIDs: ids)
        }
    }

    func renamableRow(in rows: [LibraryRowID]) -> LibraryRowID? {
        guard rows.count == 1, let row = rows.first else { return nil }
        switch row {
        case .group(let id):
            return groupsById[id] == nil ? nil : row
        case .connection(let id, let section):
            return section.acceptsSavedConnections && connectionsById[id] != nil ? row : nil
        case .section:
            return nil
        }
    }

    func renameSelection() {
        guard let row = renamableRow(in: selection) else { return }
        outlineController?.beginRename(row)
    }

    func displayName(for row: LibraryRowID) -> String? {
        switch row {
        case .group(let id):
            return groupsById[id]?.name
        case .connection(let id, _):
            return connectionsById[id]?.name ?? sharedConnectionsById[id]?.name
        case .section:
            return nil
        }
    }

    func commitRename(_ row: LibraryRowID, to proposedName: String) {
        let name = proposedName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name != displayName(for: row) else { return }
        switch row {
        case .connection(let id, let section):
            guard section.acceptsSavedConnections else { return }
            // A pass's write waiting for its read would refuse the save; the rename lands on what it pulled instead.
            storage.readCoreWrites(onlyVerified: true)
            if !storage.mutateConnections(ids: [id], { $0.name = name }) {
                reportLibraryWriteFailure()
            }
        case .group(let id):
            do {
                try groupStorage.mutateGroup(id: id) { $0.name = name }
            } catch {
                libraryErrorMessage = error.localizedDescription
            }
        case .section:
            return
        }
        loadConnections()
    }

    // MARK: - Mutations

    func toggleFavorite(_ ids: [UUID], undoManager: UndoManager?) {
        let makeFavorite = !ids.compactMap { connectionsById[$0] }.allSatisfy(\.isFavorite)
        setFavorite(ids, makeFavorite, undoManager: undoManager)
    }

    func setFavorite(_ ids: [UUID], _ isFavorite: Bool, before: UUID? = nil, undoManager: UndoManager?) {
        let actionName = isFavorite
            ? String(localized: "Add to Favorites")
            : String(localized: "Remove from Favorites")
        performUndoable(actionName, undoManager: undoManager) {
            applyFavorite(ids, isFavorite, before: before)
        }
    }

    private func applyFavorite(_ ids: [UUID], _ isFavorite: Bool, before: UUID?) {
        let targets = ids.filter { connectionsById[$0] != nil }
        guard !targets.isEmpty else { return }
        let displayed = LibraryOutlineBuilder.favoriteIds(outlineRequest(query: LibraryQuery()))
        guard storage.mutateConnections(ids: Set(targets), byUser: false, { $0.isFavorite = isFavorite }) else {
            reportLibraryWriteFailure()
            return
        }
        let order = isFavorite
            ? LibraryOrdering.favoritesOrder(displayed, inserting: targets, before: sortMode == .manual ? before : nil)
            : LibraryOrdering.favoritesOrder(displayed, removing: Set(targets))
        saveFavoritesOrder(order, replacing: displayed)
    }

    func reorderFavorites(_ ids: [UUID], before: UUID?, undoManager: UndoManager?) {
        performUndoable(String(localized: "Reorder Favorites"), undoManager: undoManager) {
            let displayed = LibraryOutlineBuilder.favoriteIds(outlineRequest(query: LibraryQuery()))
            saveFavoritesOrder(LibraryOrdering.favoritesOrder(displayed, inserting: ids, before: before), replacing: displayed)
        }
    }

    func removeFromRecent(_ ids: [UUID]) {
        recentConnections.remove(Set(ids))
        rebuildOutline()
    }

    func clearRecent() {
        recentConnections.clear()
        rebuildOutline()
    }

    func moveConnections(_ ids: [UUID], toGroup groupId: UUID?, before: UUID?, undoManager: UndoManager?) {
        // Before the undo snapshot, so undoing the move restores nothing the pass pulled.
        storage.readCoreWrites(onlyVerified: true)
        performUndoable(String(localized: "Move Connections"), undoManager: undoManager) {
            guard storage.moveConnections(
                ids,
                toGroup: groupId,
                before: before,
                groups: groupStorage.loadGroups()
            ) else {
                reportLibraryWriteFailure()
                return
            }
            if let groupId {
                expandedGroupIds.formUnion(groupGraph.pathIds(to: groupId))
            }
        }
    }

    func moveGroups(_ ids: [UUID], toParent parentId: UUID?, before: UUID?, undoManager: UndoManager?) {
        performUndoable(String(localized: "Move Groups"), undoManager: undoManager) {
            do {
                try groupStorage.moveGroups(ids, toParent: parentId, before: before)
                if let parentId {
                    expandedGroupIds.formUnion(groupGraph.pathIds(to: parentId))
                }
            } catch {
                libraryErrorMessage = error.localizedDescription
            }
        }
    }

    func setGroupColor(_ groupId: UUID, _ color: ConnectionColor) {
        do {
            try groupStorage.mutateGroup(id: groupId) { $0.color = color }
        } catch {
            libraryErrorMessage = error.localizedDescription
        }
        loadConnections()
    }

    func setIncludedInSync(_ ids: [UUID], included: Bool) {
        storage.readCoreWrites(onlyVerified: true)
        if !storage.mutateConnections(ids: Set(ids), { $0.localOnly = !included }) {
            reportLibraryWriteFailure()
        }
        loadConnections()
    }

    // Leaving sync takes the secrets off iCloud Keychain on every device, so it asks first.
    func requestExcludeFromSync(_ ids: [UUID]) {
        let targets = ids.compactMap { connectionsById[$0] }.filter(\.participatesInSync)
        guard !targets.isEmpty else { return }
        excludeFromSyncProvider = services.appSettings.sync.provider
        connectionsToExcludeFromSync = targets
        showExcludeFromSyncConfirmation = true
    }

    func confirmExcludeFromSync() {
        let ids = connectionsToExcludeFromSync.map(\.id)
        connectionsToExcludeFromSync = []
        guard !ids.isEmpty else { return }
        setIncludedInSync(ids, included: false)
    }

    func duplicateConnection(_ id: UUID) {
        guard let connection = connectionsById[id] else { return }
        guard let duplicate = storage.duplicateConnection(connection) else {
            reportLibraryWriteFailure()
            return
        }
        loadConnections()
        WindowOpener.shared.openConnectionForm(editing: duplicate.id)
    }

    func applyDrop(_ operation: LibraryDropOperation, undoManager: UndoManager?) {
        switch operation {
        case .moveConnections(let ids, let groupId, let before):
            moveConnections(ids, toGroup: groupId, before: before, undoManager: undoManager)
        case .moveGroups(let ids, let parentId, let before):
            moveGroups(ids, toParent: parentId, before: before, undoManager: undoManager)
        case .addFavorites(let ids, let before):
            setFavorite(ids, true, before: before, undoManager: undoManager)
        case .reorderFavorites(let ids, let before):
            reorderFavorites(ids, before: before, undoManager: undoManager)
        }
    }

    // MARK: - Undo

    func performUndoable(_ actionName: String, undoManager: UndoManager?, _ change: () -> Void) {
        let before = captureOrganizationState()
        change()
        loadConnections()
        guard let undoManager else { return }
        guard captureOrganizationState() != before else { return }
        registerRestore(to: before, actionName: actionName, undoManager: undoManager)
    }

    func captureOrganizationState() -> WelcomeOrganizationState {
        let storedConnections = storage.loadConnections()
        let storedGroups = groupStorage.loadGroups()
        return WelcomeOrganizationState(
            connections: Dictionary(
                storedConnections.map {
                    ($0.id, WelcomeOrganizationState.ConnectionPlacement(
                        groupId: $0.groupId,
                        projectId: $0.projectId,
                        sortOrder: $0.sortOrder,
                        isFavorite: $0.isFavorite
                    ))
                },
                uniquingKeysWith: { first, _ in first }
            ),
            groups: Dictionary(
                storedGroups.map {
                    ($0.id, WelcomeOrganizationState.GroupPlacement(
                        parentId: $0.parentId,
                        projectId: $0.projectId,
                        sortOrder: $0.sortOrder
                    ))
                },
                uniquingKeysWith: { first, _ in first }
            ),
            favoritesOrder: listPreferences.favoritesOrder
        )
    }

    // False when the library could not take the state back, which is reported and leaves the groups as they were.
    @discardableResult
    func restoreOrganizationState(_ target: WelcomeOrganizationState) -> Bool {
        let current = captureOrganizationState()
        let changedGroups = target.groups.filter { id, placement in
            guard let now = current.groups[id] else { return false }
            return now != placement
        }
        // Groups first: a refused group restore then leaves the connections where they are too.
        do {
            try groupStorage.restorePlacements(changedGroups)
        } catch {
            libraryErrorMessage = error.localizedDescription
            loadConnections()
            return false
        }

        let changedConnections = target.connections.filter { id, placement in
            guard let now = current.connections[id] else { return false }
            return now != placement
        }
        guard storage.mutateConnections(ids: Set(changedConnections.keys), { connection in
            guard let placement = changedConnections[connection.id] else { return }
            connection.groupId = placement.groupId
            connection.projectId = placement.projectId
            connection.sortOrder = placement.sortOrder
            connection.isFavorite = placement.isFavorite
        }) else {
            try? groupStorage.restorePlacements(current.groups.filter { changedGroups[$0.key] != nil })
            reportLibraryWriteFailure()
            loadConnections()
            return false
        }

        listPreferences.setFavoritesOrder(target.favoritesOrder)
        loadConnections()
        return true
    }

    private func registerRestore(to target: WelcomeOrganizationState, actionName: String, undoManager: UndoManager) {
        undoManager.registerUndo(withTarget: self) { viewModel in
            let current = viewModel.captureOrganizationState()
            // A restore that was refused changed nothing, so there is nothing to redo.
            guard viewModel.restoreOrganizationState(target) else { return }
            viewModel.registerRestore(to: current, actionName: actionName, undoManager: undoManager)
        }
        undoManager.setActionName(actionName)
    }

    // MARK: - Menu

    func menuContext(for rows: [LibraryRowID]) -> WelcomeMenuContext {
        let resolved = resolve(rows)
        let disconnectable = Set(resolved.savedConnectionIds.filter { id in
            ConnectionMenuPolicy.showsDisconnect(
                status: ConnectionStatusResolver.status(for: id),
                holdsSession: services.databaseManager.session(for: id) != nil
            )
        })
        let reconnectable = Set(resolved.savedConnectionIds.filter { id in
            ConnectionStatusPresentation(ConnectionStatusResolver.status(for: id)).primaryAction == .reconnect
        })
        return WelcomeMenuContext(
            rows: rows,
            resolved: resolved,
            connections: connectionsById,
            groups: scopedGroups,
            linkedFolderConnectionIds: Set(presentableLinkedConnections.map(\.id)),
            disconnectableConnectionIds: disconnectable,
            reconnectableConnectionIds: reconnectable,
            syncProvider: services.appSettings.sync.provider,
            isCompareSyncEnabled: AppModuleSettings.shared.isEnabled(.compareSync),
            canPublishToTeamCatalog: services.featureAccess.isAvailable(.teamCatalog),
            teamLibraryTeams: TeamLibrary.shared.publishableTeams,
            hasTeamLibraryConflicts: !TeamLibrary.shared.conflicts.conflicts.isEmpty,
            projects: projects,
            editableTeamConnectionIds: editableTeamConnectionIds,
            historyConnectionIds: historyConnectionIds,
            vaults: vaults,
            canMakeVault: !TeamVaults.shared.teamsToMakeIn.isEmpty
        )
    }

    func perform(_ command: WelcomeMenuCommand) {
        let undoManager = outlineController?.outlineUndoManager
        switch command {
        case .connect(let rows):
            connect(rows: rows)
        case .openWithAssistant(let id):
            openWithAssistant(connectionId: id)
        case .disconnect(let id):
            let name = connectionsById[id]?.name ?? ""
            Task {
                await ConnectionDisconnectAction.disconnect(
                    connectionId: id,
                    connectionName: name,
                    presentingWindow: NSApp.keyWindow
                )
            }
        case .edit(let id):
            WindowOpener.shared.openConnectionForm(editing: id)
        case .editTeamConnection(let id):
            editTeamConnection(rowID: id)
        case .showTeamConnectionHistory(let id):
            showHistory(ofTeamConnection: id)
        case .deleteTeamConnections(let ids):
            deleteTeamConnections(rowIDs: ids)
        case .rename(let row):
            outlineController?.beginRename(row)
        case .duplicate(let id):
            duplicateConnection(id)
        case .compareAndSync(let id):
            CompareSyncLauncher.open(prefillSource: id)
        case .setFavorite(let ids, let isFavorite):
            setFavorite(ids, isFavorite, undoManager: undoManager)
        case .copyConnectionString(let id):
            guard let connection = connectionsById[id] else { return }
            ClipboardService.shared.writeSecretText(connectionString(for: connection))
        case .copyTableProLink(let id):
            guard let connection = connectionsById[id],
                  let link = ConnectionShareLink.deeplink(for: connection) else { return }
            ClipboardService.shared.writeText(link)
        case .exportToFile(let ids):
            exportConnections(ids.compactMap { connectionsById[$0] })
        case .publishToTeamCatalog(let ids):
            publishToTeamCatalog(ids.compactMap { connectionsById[$0] })
        case .publishToTeamLibrary(let ids, let teamID):
            publishConnectionsToTeamLibrary(ids.compactMap { connectionsById[$0] }, teamID: teamID)
        case .resolveTeamLibraryConflicts:
            presentTeamLibraryConflicts()
        case .moveToGroup(let ids, let groupId):
            moveConnections(ids, toGroup: groupId, before: nil, undoManager: undoManager)
        case .moveToNewGroup(let ids):
            requestNewGroup(parentId: nil, movingConnectionIds: ids)
        case .setIncludedInSync(let ids, let included):
            if included {
                setIncludedInSync(ids, included: true)
            } else {
                requestExcludeFromSync(ids)
            }
        case .deleteConnections(let ids):
            requestDeleteConnections(ids)
        case .removeFromRecent(let ids):
            removeFromRecent(ids)
        case .clearRecent:
            clearRecent()
        case .resetSampleDatabase:
            SampleDatabaseLauncher.reset()
        case .showInFinder(let id):
            guard let linked = linkedConnections.first(where: { $0.id == id }) else { return }
            NSWorkspace.shared.activateFileViewerSelecting([linked.sourceFileURL])
        case .newSubgroup(let parentId):
            requestNewGroup(parentId: parentId, movingConnectionIds: [])
        case .editGroup(let id):
            requestEditGroup(id)
        case .setGroupColor(let id, let color):
            setGroupColor(id, color)
        case .moveGroup(let id, let parentId):
            moveGroups([id], toParent: parentId, before: nil, undoManager: undoManager)
        case .deleteGroup(let id):
            requestDeleteGroup(id)
        case .newConnection:
            WindowOpener.shared.openConnectionForm()
        case .newGroup:
            requestNewGroup(parentId: nil, movingConnectionIds: [])
        case .importConnections:
            importConnectionsFromFile()
        case .importFromURL:
            WindowOpener.shared.openConnectionFormForURL()
        case .importFromApp:
            importConnectionsFromApp()
        case .importFromAWS:
            importConnectionsFromAWS()
        case .openProjectFolder:
            openProjectFolder()
        case .vaultSettings(let id):
            guard let vault = vaults.first(where: { $0.id == id }) else { return }
            VaultSettings.open(vault: vault.id, name: vault.name, teamID: vault.teamID)
        case .newVault(let teamID):
            VaultSettings.requestNewVault(in: teamID)
        case .moveToProject(let connectionIds, let groupIds, let projectId):
            moveToProject(
                connectionIds: connectionIds,
                groupIds: groupIds,
                projectId: projectId,
                undoManager: undoManager
            )
        }
    }
}
