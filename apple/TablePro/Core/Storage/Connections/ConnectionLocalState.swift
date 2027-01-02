//
//  ConnectionLocalState.swift
//  TablePro
//

import Foundation
import os
import TableProUtilities

// Everything a deleted connection leaves on this device, in one place: three delete sites each kept a list and drifted.
@MainActor
internal enum ConnectionLocalState {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "ConnectionLocalState")

    // Who deleted the connection: this Mac, this Mac for a Local only one, or another device. Only the first is a
    // delete every device follows.
    internal enum Origin {
        case local
        case localOnly
        case remote

        var isFollowedEverywhere: Bool {
            self == .local
        }
    }

    // Being cleared, so a pass that reads the core's list meanwhile starts no second purge.
    private static var purging: Set<UUID> = []

    // Cleared, and listed still because the keychain kept the password. An open window goes on writing its state, which
    // the next launch clears.
    private static var cleared: Set<UUID> = []

    // True once the stores that answer late have let go of it all.
    @discardableResult
    internal static func purge(
        connectionIds: Set<UUID>,
        keepingHistory: Bool = false,
        appSettings: AppSettingsStorage = .shared,
        tableScopedStores: [any TableScopedSettingsStore] = TableScopedSettingsRegistry.stores,
        favoriteTables: FavoriteTablesStorage = .shared,
        favoriteDatabases: FavoriteDatabasesStorage = .shared,
        sqlFavorites: SQLFavoriteManager = .shared,
        queryHistory: QueryHistoryManager = .shared,
        defaults: UserDefaults = AppStorageEnvironment.shared.defaults,
        agentSessions: AgentSessionRegistry = .shared,
        openConnectionIds: Set<UUID>? = nil
    ) -> Task<Bool, Never> {
        guard !connectionIds.isEmpty else { return Task { true } }

        for connectionId in connectionIds {
            purgeLiveState(connectionId)
            favoriteTables.removeFavorites(for: connectionId)
            favoriteDatabases.removeFavorites(for: connectionId)
            agentSessions.removeSessions(for: connectionId)
        }
        purgeViewState(connectionIds, appSettings: appSettings, defaults: defaults)
        // An open window goes on without its record and writes its state again, so the next launch clears that.
        let open = openConnectionIds
            ?? Set(DatabaseManager.shared.activeSessions.keys).union(WindowManager.shared.allConnectionIds())
        TransientConnectionLedger(defaults: defaults).record(connectionIds.intersection(open))

        for store in tableScopedStores {
            store.purgeConnections(connectionIds)
        }
        return Task {
            await purgeAsyncStores(
                connectionIds,
                keepingHistory: keepingHistory,
                sqlFavorites: sqlFavorites,
                queryHistory: queryHistory
            )
        }
    }

    // A connection another device deleted leaves as one deleted here does. The core names only those: one that left
    // with its account, or that a pull no longer listed, keeps what it has here. Its history stays: that device may have
    // kept it, and clearing it here would delete it everywhere. If it did not, the runs' own deletions arrive by sync.
    @discardableResult
    internal static func purgeDeletedElsewhere(
        in storage: ConnectionStorage,
        appSettings: AppSettingsStorage,
        queryHistory: QueryHistoryManager = .shared
    ) -> Task<Void, Never>? {
        let ids = storage.library.vouchedDeletions.subtracting(purging)
        guard !ids.isEmpty else { return nil }
        purging.formUnion(ids)
        if !cleared.isEmpty {
            cleared.subtract(storage.loadConnections().map(\.id))
        }
        let purged = purge(
            connectionIds: ids.subtracting(cleared),
            keepingHistory: true,
            appSettings: appSettings,
            queryHistory: queryHistory
        )
        return Task {
            if await purged.value {
                cleared.formUnion(ids)
                storage.library.forgetDeletedElsewhere(ids)
                // Forgetting wrote the file, and a save is refused over a write that was not read.
                storage.library.readCoreWrites(onlyVerified: true)
                cleared.subtract(ids.subtracting(storage.library.deletedElsewhere))
            }
            purging.subtract(ids)
        }
    }

    // A connection this Mac does not save has no delete of its own, so what it keeps here is noted as it opens.
    internal static func opened(_ connection: DatabaseConnection, library: ConnectionStorage) {
        TransientConnectionLedger().recordIfTransient(connection, library: library)
        if connection.origin == .teamLibrary {
            TeamLibrary.shared.opened(connection)
        }
    }

    // Separate from `purge` so a test can await it. Query history and tab versions are device-local.
    @discardableResult
    internal static func purgeAsyncStores(
        _ connectionIds: Set<UUID>,
        keepingHistory: Bool = false,
        sqlFavorites: SQLFavoriteManager = .shared,
        queryHistory: QueryHistoryManager = .shared,
        queryTabVersions: QueryTabVersionStorage = .shared
    ) async -> Bool {
        var cleared = true
        for connectionId in connectionIds {
            if await !sqlFavorites.removeFavoritesAndFolders(for: connectionId) {
                cleared = false
                logger.error(
                    "Saved queries of a deleted connection could not be cleared: \(connectionId, privacy: .public)"
                )
            }
            if !keepingHistory, await !queryHistory.deleteEverything(forConnection: connectionId) {
                cleared = false
                logger.error(
                    "Query history for a deleted connection could not be cleared: \(connectionId, privacy: .public)"
                )
            }
            if await !queryTabVersions.removeVersions(forConnection: connectionId) {
                cleared = false
                logger.error(
                    "Tab versions for a deleted connection could not be cleared: \(connectionId, privacy: .public)"
                )
            }
        }
        return cleared
    }

    /// What a connection leaves on this device that is neither synced nor content: the defaults its
    /// windows, sidebar, panels and approvals wrote under its id. Query history, saved queries and
    /// favorites stay out of it, so a connection that was never saved keeps its history.
    internal static func purgeViewState(
        _ connectionIds: Set<UUID>,
        appSettings: AppSettingsStorage = .shared,
        defaults: UserDefaults = AppStorageEnvironment.shared.defaults,
        removeAutosaveRecords: (UUID) -> Void = { SplitViewAutosaveName.removeRecords(connectionId: $0) }
    ) {
        guard !connectionIds.isEmpty else { return }
        for connectionId in connectionIds {
            appSettings.saveLastDatabase(nil, for: connectionId)
            appSettings.saveLastSchema(nil, for: connectionId)
            SidebarPersistenceKey.removeAll(connectionId: connectionId)
            WindowSidebarState.removeExpansion(connectionId: connectionId, defaults: defaults)
            QuickSwitcherFrecencyStore(connectionId: connectionId, defaults: defaults).clearHistory()
            removeAutosaveRecords(connectionId)
            RecentTablesStore.shared.removeEntries(for: connectionId)
            HistoryPanelPreferencesStorage.remove(for: connectionId)
            QueryInsightsPreferencesStorage.remove(for: connectionId)
            ServerDashboardTileStorage().remove(for: connectionId)
            RoutineDebugOptionStore(defaults: { [defaults] in defaults }).remove(for: connectionId)
            MCPServerStore.shared.forgetConnection(connectionId)
        }
        purgeTrailingPaneKeys(connectionIds, defaults: defaults)
        DatabaseTreeFilterStorage.shared.removeFilters(for: connectionIds)
        LoadableExtensionApprovalStore.shared.revoke(for: connectionIds)
        for store in ConnectionApprovalStore.all {
            for connectionId in connectionIds {
                store.revoke(for: connectionId)
            }
        }
        RecentlyClosedTabStore.shared.removeEntries(for: connectionIds)
        WorkspaceRailOrderStore.shared.removeEntries(for: connectionIds)
    }

    /// For a connection opened from a file or a link that no window can reach again: its view state,
    /// its tab state and each table-scoped store's file. No tombstones, since it was never saved.
    internal static func purgeUnreachable(
        _ connectionIds: Set<UUID>,
        tableScopedStores: [any TableScopedSettingsStore] = TableScopedSettingsRegistry.stores
    ) {
        guard !connectionIds.isEmpty else { return }
        purgeViewState(connectionIds)
        for connectionId in connectionIds {
            TabDiskActor.clearSync(connectionId: connectionId)
        }
        for store in tableScopedStores {
            store.purgeConnections(connectionIds)
        }
    }

    // Written straight onto the defaults, with no store of their own; separate so a test can pass its own defaults.
    internal static func purgeTrailingPaneKeys(
        _ connectionIds: Set<UUID>,
        defaults: UserDefaults = AppStorageEnvironment.shared.defaults
    ) {
        for connectionId in connectionIds {
            defaults.removeObject(forKey: TrailingPaneState.surfaceKey(connectionId))
            defaults.removeObject(forKey: RowInspectorState.viewModeKey(connectionId))
        }
    }

    // First: a live `SharedSidebarState` rewrites its defaults keys on its next mutation.
    private static func purgeLiveState(_ connectionId: UUID) {
        SharedSidebarState.removeConnection(connectionId)
        SidebarViewModel.removeConnection(connectionId)
        HistoryPanelState.removeConnection(connectionId)
        QuickSwitcherCatalogStore.shared.removeConnection(connectionId)
        FavoritesExpansionState.shared.removeConnection(connectionId)
        ConnectionDataCache.removeConnection(connectionId)
    }
}
