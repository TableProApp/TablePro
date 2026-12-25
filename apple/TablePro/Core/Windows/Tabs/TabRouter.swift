import AppKit
import Foundation
import os
import TableProConnectionLibrary
import TableProUtilities

internal enum TabRouterError: Error, LocalizedError {
    case connectionNotFound(UUID)
    case malformedDatabaseURL(URL)
    case fileNoLongerExists(URL)
    case userCancelled
    case unsupportedIntent(String)
    case filterTooLong(Int, limit: Int)
    case connectFailedInWindow(connectionId: UUID, underlying: Error)

    internal var windowConnectionId: UUID? {
        guard case .connectFailedInWindow(let connectionId, _) = self else { return nil }
        return connectionId
    }

    internal var errorDescription: String? {
        switch self {
        case .connectionNotFound(let id):
            return String(
                format: String(localized: "No saved connection with ID “%@”."), id.uuidString
            )
        case .malformedDatabaseURL(let url):
            return String(
                format: String(localized: "Could not parse database URL: %@"), url.sanitizedForLogging
            )
        case .fileNoLongerExists(let url):
            return String(
                format: String(localized: "“%@” is no longer at that location."), url.lastPathComponent
            )
        case .userCancelled:
            return String(localized: "Cancelled by user.")
        case .unsupportedIntent(let detail):
            return String(format: String(localized: "Unsupported intent: %@"), detail)
        case .filterTooLong(let length, let limit):
            return String.localizedStringWithFormat(String(localized: "SQL is too long: %d characters (limit %d)"), length, limit)
        case .connectFailedInWindow(_, let underlying):
            return underlying.localizedDescription
        }
    }
}

@MainActor
internal final class TabRouter {
    internal static let shared = TabRouter()

    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "TabRouter")

    private let externalConnectionGate: ExternalConnectionGate

    private init(externalConnectionGate: ExternalConnectionGate? = nil) {
        self.externalConnectionGate = externalConnectionGate ?? ExternalConnectionGate()
    }

    internal func route(_ intent: LaunchIntent) async throws {
        switch intent {
        case .openConnection(let id):
            try await openConnection(id: id)

        case .openTable(let id, let database, let schema, let table, let isView, let objectType):
            try await openTable(
                connectionId: id,
                database: database, schema: schema, table: table, isView: isView, objectType: objectType
            )

        case .openQuery(let id, let sql):
            try await openQuery(connectionId: id, sql: sql)

        case .openAssistant(let id):
            try await openAssistant(connectionId: id)

        case .openDatabaseURL(let url):
            try await openDatabaseURL(url)

        case .openDatabaseFile(let url, let type):
            try await openDatabaseFile(url, type: type)

        case .openSQLFile(let url):
            try await openSQLFile(url)

        case .reopenClosedTab(let entry):
            try await reopenClosedTab(entry)

        default:
            throw TabRouterError.unsupportedIntent(String(describing: intent))
        }
    }

    // MARK: - Recently Closed

    private func reopenClosedTab(_ entry: RecentlyClosedTabEntry) async throws {
        guard let connection = ConnectionStorage.shared.loadConnections()
            .first(where: { $0.id == entry.connectionId }) else {
            throw TabRouterError.connectionNotFound(entry.connectionId)
        }
        try await confirmConnectConsent(connection)
        try await DatabaseManager.shared.ensureConnected(connection)
        RecentlyClosedTabReopener.reopen(entry)
        WindowOpener.shared.closeWelcome()
    }

    // MARK: - Connection

    internal func openTransientConnection(_ connection: DatabaseConnection) async throws {
        try await openConnection(id: connection.id, transientConnection: connection)
    }

    internal func openConnectionPreferringNewWindow(id: UUID) async throws {
        guard WindowManager.shared.window(for: id) == nil else {
            try await openConnection(id: id)
            return
        }
        guard let connection = ConnectionStorage.shared.loadConnections().first(where: { $0.id == id }) else {
            throw TabRouterError.connectionNotFound(id)
        }

        let payload = EditorTabPayload(connectionId: connection.id, intent: .restoreOrDefault)
        WindowManager.shared.openInNewWindow(
            payload: payload,
            activate: true,
            autoConnect: true
        )
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
        WindowOpener.shared.closeWelcome()
    }

    private func openConnection(id: UUID, transientConnection: DatabaseConnection? = nil) async throws {
        WelcomeRouter.shared.claimPendingSharedQueries(for: id)
        let connection: DatabaseConnection
        if let stored = ConnectionStorage.shared.loadConnections().first(where: { $0.id == id }) {
            connection = stored
        } else if let transientConnection {
            connection = transientConnection
        } else {
            throw TabRouterError.connectionNotFound(id)
        }
        if let existing = WindowLifecycleMonitor.shared.mostRecentWindow(for: id)
            ?? WindowManager.shared.window(for: id) {
            existing.makeKeyAndOrderFront(nil)
            AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
            WindowOpener.shared.closeWelcome()
            if let host = existing.contentViewController as? MainSplitViewController {
                if host.workspaces.contains(id) {
                    // A team row the team moved since dials where it points now, never where the window last dialed.
                    if let transientConnection, let workspace = host.workspaces.workspace(for: id),
                       ConnectionWindowPhaseMachine.allowsManualConnect(phase: workspace.phase) {
                        workspace.payloadConnection = transientConnection
                    }
                    host.reconnectWorkspaceIfIdle(id, adoptsSSHProfileEdits: false)
                } else {
                    // Dialed by a workspace of its own, so a failure lands inline in its pane, not as an alert.
                    if transientConnection != nil {
                        DatabaseManager.shared.registerPendingSession(connection)
                    }
                    let adopted = host.adoptWorkspace(
                        payload: EditorTabPayload(connectionId: connection.id, intent: .restoreOrDefault),
                        autoConnect: false
                    )
                    if adopted?.phase != .connected {
                        host.reconnectWorkspace(id, adoptsSSHProfileEdits: false)
                    }
                }
                return
            }
        }
        let payload = EditorTabPayload(connectionId: connection.id, intent: .restoreOrDefault)
        if transientConnection != nil {
            // The seeded entry reads as a connect in flight, so a window opened over it never dials on its own.
            DatabaseManager.shared.registerPendingSession(connection)
            WindowManager.shared.openTab(payload: payload, autoConnect: false)
            (WindowManager.shared.window(for: id)?.contentViewController as? MainSplitViewController)?
                .reconnectWorkspace(id, adoptsSSHProfileEdits: false)
        } else {
            WindowManager.shared.openTab(payload: payload, autoConnect: true)
        }
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
        WindowOpener.shared.closeWelcome()
    }

    // The same reuse-or-open path as any connection intent; the pane shows the conversation once the connect lands.
    private func openAssistant(connectionId: UUID) async throws {
        try await openConnection(id: connectionId)
        await MainActor.run {
            guard let host = WindowManager.shared.window(for: connectionId)?
                .contentViewController as? MainSplitViewController else { return }
            host.selectHostedConnection(connectionId)
            host.showAssistant()
        }
    }

    // MARK: - Table

    private func openTable(
        connectionId: UUID, approvedConnection: DatabaseConnection? = nil,
        database: String?, schema: String?, table: String, isView: Bool,
        objectType: TableInfo.TableType? = nil,
        initialFilterState: TabFilterState? = nil,
        passwordOverride: String? = nil, sshPasswordOverride: String? = nil
    ) async throws {
        let connection: DatabaseConnection
        // The one the alert named: read again from the library, it could have moved to another server meanwhile.
        if let approvedConnection {
            connection = approvedConnection
        } else if let stored = ConnectionStorage.shared.loadConnections().first(where: { $0.id == connectionId }) {
            connection = stored
        } else {
            throw TabRouterError.connectionNotFound(connectionId)
        }
        if initialFilterState == nil,
           focusExistingTableTab(connectionId: connectionId, database: database, schema: schema, table: table) {
            AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
            WindowOpener.shared.closeWelcome()
            return
        }

        try await confirmConnectConsent(connection)

        let payload = EditorTabPayload(
            connectionId: connectionId,
            tabType: .table,
            tableName: table,
            databaseName: database,
            schemaName: schema,
            isView: isView,
            objectType: objectType,
            forcesNewTab: initialFilterState != nil,
            initialFilterState: initialFilterState
        )
        DatabaseManager.shared.registerPendingSession(connection)
        WindowManager.shared.openTab(payload: payload)
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
        WindowOpener.shared.closeWelcome()

        try await connectWithLinkCredentials(
            connection, password: passwordOverride, sshPassword: sshPasswordOverride
        )

        await applyContainerSwitch(connectionId: connectionId, database: database, schema: schema)
    }

    // Held by the workspace the window just opened, for the connects its pane starts after this one. A refused password
    // is not kept.
    internal func connectWithLinkCredentials(
        _ connection: DatabaseConnection, password: String?, sshPassword: String?
    ) async throws {
        let workspace = (WindowManager.shared.window(for: connection.id)?.contentViewController as? MainSplitViewController)?
            .workspaces.workspace(for: connection.id)
        if let credentials = LinkCredentials(password: password, sshPassword: sshPassword, for: connection) {
            workspace?.linkCredentials = credentials
        }
        do {
            try await DatabaseManager.shared.ensureConnected(
                connection, passwordOverride: password, sshPasswordOverride: sshPassword
            )
        } catch {
            if ConnectionFailureClassifier.isAuthenticationFailure(error) {
                workspace?.linkCredentials = nil
            }
            throw error
        }
    }

    private func focusExistingTableTab(
        connectionId: UUID, database: String?, schema: String?, table: String
    ) -> Bool {
        let databaseManager = DatabaseManager.shared
        let wanted = databaseManager.requestedTableIdentity(
            table: table, database: database, schema: schema, for: connectionId
        )
        return HostedTabRouting.live.revealFirstTab(of: connectionId) { tab in
            databaseManager.tableIdentity(of: tab, for: connectionId) == wanted
        }
    }

    // MARK: - Query

    private func openQuery(connectionId: UUID, sql: String) async throws {
        guard let connection = ConnectionStorage.shared.loadConnections().first(where: { $0.id == connectionId }) else {
            throw TabRouterError.connectionNotFound(connectionId)
        }

        let confirmed = await AlertHelper.runQueryLinkApproval(
            connectionName: connection.name, sql: sql, databaseType: connection.type
        )
        guard confirmed else { throw TabRouterError.userCancelled }

        if Self.revealExistingQueryTab(connectionId: connectionId, sql: sql, routing: .live) {
            AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
            WindowOpener.shared.closeWelcome()
            return
        }

        try await confirmConnectConsent(connection)

        let payload = EditorTabPayload(
            connectionId: connectionId,
            tabType: .query,
            initialQuery: sql
        )
        DatabaseManager.shared.registerPendingSession(connection)
        WindowManager.shared.openTab(payload: payload)
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
        WindowOpener.shared.closeWelcome()

        try await DatabaseManager.shared.ensureConnected(connection)
    }

    // Through the reveal, which selects the connection's workspace too; selecting the tab alone left another showing.
    internal static func revealExistingQueryTab(
        connectionId: UUID, sql: String, routing: HostedTabRouting
    ) -> Bool {
        routing.revealFirstTab(of: connectionId) { tab in
            tab.tabType == .query && tab.content.query == sql
        }
    }

    // MARK: - Database URL

    private func openDatabaseURL(_ url: URL) async throws {
        guard case .success(let parsed) = ConnectionURLParser.parse(url.absoluteString) else {
            throw TabRouterError.malformedDatabaseURL(url)
        }
        let filter = parsed.filter
        if let filter {
            let length = (filter.displayText as NSString).length
            guard length <= DeeplinkParser.sqlLengthLimit else {
                throw TabRouterError.filterTooLong(length, limit: DeeplinkParser.sqlLengthLimit)
            }
        }

        let connections = ConnectionStorage.shared.loadConnections()
        let matched = connections.first {
            DatabaseURLConnectionMatch.matches(saved: $0, parsed: parsed) && !DatabaseManager.shared.dialsAnotherServer(than: $0)
        }

        let connection: DatabaseConnection
        let isTransient: Bool
        if let matched {
            connection = matched
            isTransient = false
        } else {
            connection = TransientConnectionFactory.build(from: parsed)
            isTransient = true
        }

        guard await externalConnectionGate.authorize(
            connection, isSaved: !isTransient, scopeName: parsed.connectionName, filter: filter
        ) else {
            throw TabRouterError.userCancelled
        }

        let passwordOverride = parsed.password.isEmpty ? nil : parsed.password
        let sshPasswordOverride = parsed.sshPassword.flatMap { $0.isEmpty ? nil : $0 }

        // A file link's table is in the database the connection opens on, which only the connect reports, so the
        // connection comes up before the tab is made.
        if parsed.tableName == nil || parsed.namesDatabaseFile {
            try await confirmConnectConsent(connection)
            let payload = EditorTabPayload(connectionId: connection.id, intent: .restoreOrDefault)
            DatabaseManager.shared.registerPendingSession(connection)
            WindowManager.shared.openTab(payload: payload)
            AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
            WindowOpener.shared.closeWelcome()
            try await failuresShownInWindow(of: connection.id) {
                try await connectWithLinkCredentials(
                    connection, password: passwordOverride, sshPassword: sshPasswordOverride
                )
            }
        }

        guard let table = parsed.tableName else {
            await applyContainerSwitch(
                connectionId: connection.id, database: nil, schema: parsed.schema
            )
            return
        }
        try await failuresShownInWindow(of: connection.id) {
            try await openTable(
                connectionId: connection.id,
                approvedConnection: connection,
                database: Self.linkedTableDatabase(
                    parsed, openedDatabase: DatabaseManager.shared.session(for: connection.id)?.openedDatabase
                ),
                schema: parsed.schema,
                table: table,
                isView: parsed.isView,
                initialFilterState: filter?.filterState,
                passwordOverride: passwordOverride,
                sshPasswordOverride: sshPasswordOverride
            )
        }
    }

    // A file link's path is the connection, never a database to switch to. Its table is in the database the
    // connection opened on, which a session browsing a DuckDB catalog attached since has moved away from. With
    // none reported, as on SQLite, the connected session's browse database is the file's own.
    internal static func linkedTableDatabase(_ parsed: ParsedConnectionURL, openedDatabase: String?) -> String? {
        guard !parsed.namesDatabaseFile else { return openedDatabase }
        return parsed.database.isEmpty ? nil : parsed.database
    }

    private func failuresShownInWindow(
        of connectionId: UUID,
        _ body: () async throws -> Void
    ) async throws {
        do {
            try await body()
        } catch {
            guard !ConnectionFailureClassifier.isUserCancelled(error) else { throw error }
            throw TabRouterError.connectFailedInWindow(connectionId: connectionId, underlying: error)
        }
    }

    // MARK: - Database File

    private func openDatabaseFile(_ url: URL, type: DatabaseType) async throws {
        let filePath = url.path(percentEncoded: false)
        let connectionName = url.deletingPathExtension().lastPathComponent
        let pathField = PluginManager.shared.localFilePathField(for: type) ?? .database

        for (sessionId, session) in DatabaseManager.shared.activeSessions
        where session.connection.type == type
            && StoredFilePath.namesSameFile(session.connection.localFilePath(in: pathField), filePath)
            && session.driver != nil {
            bringConnectionWindowToFront(sessionId)
            return
        }

        // A driver this Mac lacks is asked for in the window's pane, as on every other connect.
        guard FileManager.default.fileExists(atPath: filePath) else {
            throw TabRouterError.fileNoLongerExists(url)
        }

        let connection = DatabaseConnection(
            name: connectionName,
            host: "",
            port: 0,
            database: "",
            username: "",
            type: type
        ).substitutingLocalFilePath(filePath, in: pathField)

        let payload = EditorTabPayload(connectionId: connection.id, intent: .restoreOrDefault)
        DatabaseManager.shared.registerPendingSession(connection)
        WindowManager.shared.openTab(payload: payload)
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
        WindowOpener.shared.closeWelcome()
        try await failuresShownInWindow(of: connection.id) {
            try await DatabaseManager.shared.ensureConnected(connection)
        }
    }

    // MARK: - SQL File

    private func openSQLFile(_ url: URL) async throws {
        if HostedTabRouting.live.revealTab(editing: url) {
            AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
            return
        }

        let target = Self.sqlFileConnectionId(
            shownConnectionId: WindowManager.shared.frontmostHost()?.workspaces.selectedConnectionId,
            lastActiveConnectionId: DatabaseManager.shared.lastActiveSessionId,
            activeSessionIds: Set(DatabaseManager.shared.activeSessions.keys)
        )
        guard let target else {
            WelcomeRouter.shared.enqueueSQLFile(url)
            return
        }
        let payload = try await Self.sqlFileTabPayload(for: url, connectionId: target)
        WindowManager.shared.openTab(payload: payload)
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
    }

    // False when no connection is up to open it in; the caller holds it until one connects.
    @discardableResult
    internal func openSharedQuery(_ query: SharedQueryOpen) -> Bool {
        let target = Self.sqlFileConnectionId(
            shownConnectionId: WindowManager.shared.frontmostHost()?.workspaces.selectedConnectionId,
            lastActiveConnectionId: DatabaseManager.shared.lastActiveSessionId,
            activeSessionIds: Set(DatabaseManager.shared.activeSessions.keys)
        )
        guard let target else { return false }
        openSharedQuery(query, in: target)
        return true
    }

    internal func openSharedQuery(_ query: SharedQueryOpen, in connectionId: UUID) {
        WindowManager.shared.openTab(payload: EditorTabPayload(
            connectionId: connectionId,
            tabType: .query,
            initialQuery: query.sql,
            forcesNewTab: true,
            tabTitle: query.title
        ))
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
    }

    internal static func sqlFileConnectionId(
        shownConnectionId: UUID?,
        lastActiveConnectionId: UUID?,
        activeSessionIds: Set<UUID>
    ) -> UUID? {
        if let shownConnectionId, activeSessionIds.contains(shownConnectionId) {
            return shownConnectionId
        }
        if let lastActiveConnectionId, activeSessionIds.contains(lastActiveConnectionId) {
            return lastActiveConnectionId
        }
        return nil
    }

    internal static func sqlFileTabPayload(for url: URL, connectionId: UUID) async throws -> EditorTabPayload {
        let read: FileTextLoader.LoadedText
        do {
            read = try await Task.detached(priority: .userInitiated) {
                try FileTextLoader.read(url)
            }.value
        } catch {
            logger.error("Failed to read SQL file: \(url.lastPathComponent, privacy: .private(mask: .hash))")
            throw error
        }
        return EditorTabPayload(
            connectionId: connectionId,
            tabType: .query,
            initialQuery: read.content,
            sourceFileURL: url,
            sourceFileStamp: read.stamp,
            sourceFileEncoding: read.textEncoding
        )
    }

    // MARK: - Helpers

    internal func bringConnectionWindowToFront(_ connectionId: UUID) {
        if let window = WindowLifecycleMonitor.shared.mostRecentWindow(for: connectionId)
            ?? WindowManager.shared.window(for: connectionId) {
            if let host = window.contentViewController as? MainSplitViewController,
               host.workspaces.contains(connectionId) {
                host.selectHostedConnection(connectionId)
            }
            WindowManager.shared.bringToFront(window)
        } else {
            NSApp.windows.first { AppLaunchCoordinator.isMainWindow($0) && $0.isVisible }?.makeKeyAndOrderFront(nil)
        }
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
    }

    private func applyContainerSwitch(connectionId: UUID, database: String?, schema: String?) async {
        guard let coordinator = MainContentCoordinator.allActiveCoordinators()
            .first(where: { $0.connectionId == connectionId }) else { return }
        await coordinator.switchContainers(database: database, schema: schema)
    }

    private func confirmConnectConsent(_ connection: DatabaseConnection) async throws {
        guard await ConnectConsent.confirmIfNeeded(for: connection) else {
            throw TabRouterError.userCancelled
        }
    }
}
