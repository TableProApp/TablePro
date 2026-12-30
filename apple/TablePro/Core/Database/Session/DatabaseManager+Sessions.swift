//
//  DatabaseManager+Sessions.swift
//  TablePro
//
//  Created by Ngo Quoc Dat on 16/12/25.
//

import AppKit
import Combine
import Foundation
import os
import TableProConnectionLibrary
import TableProPluginKit
import TableProSSHConfig

// MARK: - Session Management

extension DatabaseManager {
    func connectToSession(
        _ requestedConnection: DatabaseConnection,
        passwordOverride incomingPasswordOverride: String? = nil,
        sshPasswordOverride: String? = nil,
        trigger: ConnectTrigger = .request,
        adoptsSSHProfileEdits: Bool = false
    ) async throws {
        let connection = resolvedConnectionDefinition(for: requestedConnection)
        // Through its SSH profile as it stands, as `pinSSHRoute` takes it for the dial.
        let source = SSHProfileStorage.shared.refreshingLinkedProfile(connection)
        var refused = false
        var fileKeyRefusal: String?
        while true {
            let prompt = PasswordPromptRecord(refused: refused, fileKeyRefusal: fileKeyRefusal)
            do {
                try await PasswordPromptRecord.$current.withValue(prompt) {
                    try await DialedSecrets.$source.withValue(source) {
                        try await dialSession(
                            connection,
                            passwordOverride: incomingPasswordOverride,
                            sshPasswordOverride: sshPasswordOverride,
                            trigger: trigger,
                            adoptsSSHProfileEdits: adoptsSSHProfileEdits
                        )
                    }
                }
                return
            } catch {
                // Only opening the file tells that it is encrypted, so a saved connection and a file opened from Finder
                // both ask here, and ask again after a wrong key.
                if trigger == .request, pluginManager.takesFileEncryptionKey(for: connection.type),
                   ConnectionFailureClassifier.isFileKeyRefusal(error) {
                    fileKeyRefusal = error.localizedDescription
                    continue
                }
                // A password typed into the prompt and refused by the server asks again in place.
                guard prompt.asked, ConnectionFailureClassifier.isAuthenticationFailure(error) else { throw error }
                refused = true
            }
        }
    }

    private func dialSession(
        _ connection: DatabaseConnection,
        passwordOverride incomingPasswordOverride: String?,
        sshPasswordOverride: String?,
        trigger: ConnectTrigger,
        adoptsSSHProfileEdits: Bool
    ) async throws {
        // Reused only while it answers: a driver a reconnect gave up on would make Reconnect a no-op.
        if let existing = activeSessions[connection.id], existing.driver != nil, existing.liveness == .live {
            switchToSession(connection.id)
            return
        }

        // The loop owns a dropped session's redial; only a connect someone asked for takes it over.
        if trigger == .background, recoveryLoops[connection.id] != nil {
            throw DatabaseError.connectionFailed(Self.recoveringConnectMessage)
        }

        Telemetry.shared.connectionAttempted(databaseType: connection.type.rawValue)
        InteractionTracer.shared.begin(.sidebarListing, key: connection.id.uuidString, event: nil)

        // This connect owns the session: no loop or monitor may redial or rebuild the tunnel beside it.
        supersedeRecovery(for: connection.id)
        await stopHealthMonitor(for: connection.id)

        let attempt = connectionAttempts.begin(for: connection.id)
        disconnectReasons[connection.id] = nil
        userRequestedDisconnects.remove(connection.id)

        let effectiveQueryTimeoutSeconds = prepareConnectingSession(for: connection)
        lastActiveSessionId = connection.id

        let (routedConnection, pinnedSSHRoute) = try pinSSHRoute(
            for: connection,
            adoptsSSHProfileEdits: adoptsSSHProfileEdits,
            attempt: attempt
        )

        let (resolvedConnection, dialledConnection) = try await authorizeConnect(
            connection,
            trigger: trigger,
            attempt: attempt
        )

        let (passwordOverride, promptsForPassword, promptCacheKey) = try await resolvePasswordOverride(
            for: connection,
            incoming: incomingPasswordOverride,
            attempt: attempt
        )

        let approvedSSHChain = try await reapprovedSSHChain(for: connection, trigger: trigger, attempt: attempt)

        let preparedConfiguration = try await prepareDriverConfiguration(
            for: resolvedConnection,
            attempt: attempt
        )

        let deadline = ConnectionDeadline(configuredSeconds: resolvedConnection.connectTimeoutSeconds)
        let timeoutEndpoint = ConnectionTimeoutEndpoint.database(resolvedConnection.timeoutEndpointName)
        let effectiveConnection: DatabaseConnection
        do {
            if !resolvedConnection.enabledTunnelKinds.isEmpty {
                reportStage(.resolvingTunnel, attempt: attempt, for: connection.id)
            }
            effectiveConnection = try await buildEffectiveConnectionReportingStages(
                for: dialledConnection,
                sshPasswordOverride: sshPasswordOverride,
                approvedSSHChain: approvedSSHChain,
                pinnedSSHRoute: pinnedSSHRoute,
                deadline: deadline,
                attempt: (attempt, connection.id)
            )
        } catch {
            let reportedError = isAttemptCancelled(attempt, for: connection.id)
                ? error
                : await diagnosedConnectFailure(error, for: resolvedConnection)
            finalizeConnectionFailure(
                for: connection.id,
                cancelled: isAttemptCancelled(attempt, for: connection.id),
                error: reportedError,
                attempt: attempt
            )
            throw reportedError
        }

        let driver: DatabaseDriver
        do {
            driver = try await DatabaseDriverFactory.createDriver(
                for: effectiveConnection,
                passwordOverride: passwordOverride,
                awaitPlugins: true,
                deadline: deadline,
                timeoutEndpoint: timeoutEndpoint,
                effectiveQueryTimeoutSeconds: effectiveQueryTimeoutSeconds,
                preparedConfiguration: preparedConfiguration,
                initialSchema: initialSchema(restoringLastSessionOf: connection, startupCommands: resolvedConnection.startupCommands),
                tunnelForwards: tunnelForwards(for: dialledConnection)
            )
        } catch {
            let cancelled = isAttemptCancelled(attempt, for: connection.id)
            if !cancelled {
                closeActiveTunnel(for: connection)
            }
            finalizeConnectionFailure(for: connection.id, cancelled: cancelled, error: error, attempt: attempt)
            throw error
        }

        do {
            reportStage(.openingConnection, attempt: attempt, for: connection.id)
            try await driver.connectReporting(stage: stageReporter(for: connection.id, attempt: attempt))
            try Task.checkCancellation()
            try ensureAttemptIsCurrent(attempt, for: connection.id, driver: driver)

            reportStage(
                Self.preparingSessionStage(for: resolvedConnection),
                attempt: attempt,
                for: connection.id
            )
            let startupFailures = await applyTimeoutAndStartupCommands(
                on: driver,
                queryTimeoutSeconds: effectiveQueryTimeoutSeconds,
                startupCommands: resolvedConnection.startupCommands,
                connectionName: connection.name
            )
            let openedDatabase = adoptReportedPosition(of: driver, for: connection.id)

            await executePostConnectActions(
                for: connection, resolvedConnection: resolvedConnection, driver: driver
            )

            try Task.checkCancellation()
            try ensureAttemptIsCurrent(attempt, for: connection.id, driver: driver)

            guard var session = activeSessions[connection.id] else {
                throw abandonUnownedConnect(connection)
            }
            // Batch all session mutations into a single write to fire objectWillChange once.
            session.connection = successfulConnectionRecord(
                from: routedConnection,
                preservingSessionFieldsFrom: session.connection
            )
            dialedConnections[connection.id] = routedConnection
            session.commitMode = session.connection.commitMode
            session.install(driver, openedDatabase: openedDatabase)
            session.status = driver.status
            session.effectiveConnection = effectiveConnection
            session.connectionWarning = openingWarning(driver: driver, startupFailures: startupFailures, for: connection.id)
            // A connect answers whatever went wrong before it, including a reconnect that gave up on this entry.
            session.liveness = .live
            session.recovery = nil
            disconnectReasons.removeValue(forKey: connection.id)
            markSessionVerified(connection.id)
            // Of this dial alone: one an earlier link carried could belong to a server the row has since left.
            session.cachedPassword = connection.usesIAMToken ? nil : passwordOverride
            session.cachesLinkPassword = !promptsForPassword
            if let passwordOverride, !connection.usesIAMToken {
                // Only once it authenticated: a mistyped answer shared with the profile locked every connection out.
                if promptsForPassword {
                    promptedPasswords[promptCacheKey] = passwordOverride
                }
                if let record = PasswordPromptRecord.current, record.remember, let typedFor = record.destination {
                    rememberPromptedPassword(passwordOverride, for: connection, typedFor: typedFor)
                }
            }
            setSession(session, for: connection.id)

            // Before `finish`, so the clear is still the current attempt's to make.
            clearConnectionStage(for: connection.id)
            connectionAttempts.finish(attempt, for: connection.id)

            Telemetry.shared.connectionSucceeded(databaseType: connection.type.rawValue)
            AppEvents.shared.databaseDidConnect.send(DatabaseDidConnect(connectionId: connection.id))
            prewarmMetadataConnection(for: connection.id)

            await startHealthMonitor(for: connection.id)
        } catch {
            let cancelled = isAttemptCancelled(attempt, for: connection.id)
            var reportedError = error
            if cancelled {
                driver.disconnect()
            } else {
                if let attributed = await attributedTunnelFailure(for: connection) {
                    reportedError = attributed
                }
                closeActiveTunnel(for: connection)
                reportedError = await diagnosedConnectFailure(reportedError, for: resolvedConnection)
            }

            finalizeConnectionFailure(
                for: connection.id,
                cancelled: cancelled || isAttemptCancelled(attempt, for: connection.id),
                error: reportedError,
                attempt: attempt
            )
            throw reportedError
        }
    }

    // The flag says the password may become the prompt's answer. One a link carries was approved for that link's server
    // alone, and a credential profile would hand it to every connection on it.
    internal func resolvePasswordOverride(
        for connection: DatabaseConnection,
        incoming: String?,
        attempt: Int
    ) async throws -> (String?, Bool, PromptedPasswordKey) {
        let promptsForPassword = ConnectionCredentialResolver.promptsForPassword(connection)
        let promptCacheKey = Self.promptCacheKey(for: connection)
        if let refusal = PasswordPromptRecord.current?.fileKeyRefusal {
            let request = PasswordPromptHelper.fileKeyRequest(
                connectionName: connection.name,
                refusal: refusal,
                offersRemember: Self.keepsItsOwnPassword(connection)
            )
            return (try await askForPassword(request, for: connection, attempt: attempt), false, promptCacheKey)
        }
        guard incoming == nil else { return (incoming, false, promptCacheKey) }
        guard promptsForPassword, !pluginManager.hidesPassword(for: connection) else {
            return (nil, promptsForPassword, promptCacheKey)
        }
        // A session's answer is reused only while the connection still dials where it was typed for.
        let session = activeSessions[connection.id]
        let answersThis = session.map {
            $0.connection.destination.digest == connection.dialedDestination.digest
                && pluginManager.passwordKind(for: $0.connection) == promptCacheKey.kind
        }
        let sessionPassword = answersThis == true ? session?.cachedPassword : nil
        if let sessionPassword, session?.cachesLinkPassword == true {
            return (sessionPassword, false, promptCacheKey)
        }
        if let cached = promptedPasswords[promptCacheKey] ?? sessionPassword {
            return (cached, promptsForPassword, promptCacheKey)
        }

        let request = PasswordPromptHelper.request(
            connectionName: connection.name,
            user: connection.username,
            host: connection.host,
            kind: pluginManager.passwordKind(for: connection),
            refused: PasswordPromptRecord.current?.refused ?? false,
            offersRemember: Self.offersRememberingPassword(for: connection)
        )
        return (try await askForPassword(request, for: connection, attempt: attempt), promptsForPassword, promptCacheKey)
    }

    private func askForPassword(
        _ request: SecretPromptRequest,
        for connection: DatabaseConnection,
        attempt: Int
    ) async throws -> String {
        reportStage(.awaitingCredentials, attempt: attempt, for: connection.id)
        let record = PasswordPromptRecord.current
        record?.asked = true
        record?.destination = connection.dialedDestination.digest
        guard let answer = await PasswordPromptHelper.ask(request, window: WindowManager.shared.window(for: connection.id)) else {
            finalizeConnectionFailure(
                for: connection.id,
                cancelled: isAttemptCancelled(attempt, for: connection.id),
                attempt: attempt
            )
            throw CancellationError()
        }
        record?.remember = answer.remember
        return answer.password
    }

    // Only a connection of the library's own that asks for itself: a profile's answer is shared by every connection on it.
    static func offersRememberingPassword(for connection: DatabaseConnection) -> Bool {
        connection.promptForPassword && keepsItsOwnPassword(connection)
    }

    private static func keepsItsOwnPassword(_ connection: DatabaseConnection) -> Bool {
        connection.credentialMode == .inline
            && ConnectionStorage.shared.loadConnections().contains { $0.id == connection.id }
    }

    // The person ticked Remember in Keychain and the server took the password. It is kept only while the saved record
    // still dials where the prompt said it was signing in, since sync, another window or an SSH profile edit can repoint
    // it while the connect runs, and the prompt stays on unless the Keychain took the password.
    func rememberPromptedPassword(_ password: String, for dialed: DatabaseConnection, typedFor destination: String) {
        let storage = ConnectionStorage.shared
        guard let stored = storage.loadConnections().first(where: { $0.id == dialed.id }),
              stored.promptForPassword || pluginManager.takesFileEncryptionKey(for: stored.type),
              stored.credentialMode == .inline,
              stored.username == dialed.username,
              stored.dialedDestination.digest == destination,
              storage.rememberPassword(password, for: stored)
        else { return }
        guard stored.promptForPassword else { return }
        storage.mutateConnections(ids: [dialed.id]) { $0.promptForPassword = false }
    }

    // A profile set to ask every time asks once for every connection on it. Any other answer is kept per
    // destination, so a linked-folder or team-library row whose file names another server asks again.
    static func promptCacheKey(for connection: DatabaseConnection) -> PromptedPasswordKey {
        let sharedByProfile = connection.credentialMode.profileId != nil
        return PromptedPasswordKey(
            owner: ConnectionCredentialResolver.credentialOwner(for: connection),
            destination: sharedByProfile ? "" : connection.dialedDestination.digest,
            kind: PluginManager.shared.passwordKind(for: connection)
        )
    }

    private func prepareDriverConfiguration(
        for connection: DatabaseConnection,
        attempt: Int
    ) async throws -> DatabaseDriverFactory.PreparedDriverConfiguration {
        do {
            return try await DatabaseDriverFactory.prepareConfiguration(
                for: connection
            )
        } catch {
            finalizeConnectionFailure(
                for: connection.id,
                cancelled: isAttemptCancelled(attempt, for: connection.id),
                error: error,
                attempt: attempt
            )
            throw error
        }
    }

    // Where the driver says it opened, before any post-connect action moves it. The install records it as opened.
    private func adoptReportedPosition(of driver: DatabaseDriver, for connectionId: UUID) -> String? {
        if let schemaDriver = driver as? SchemaSwitchable {
            activeSessions[connectionId]?.browseSchema = schemaDriver.currentSchema
        }
        let openedDatabase = ConnectionSession.openedDatabase(reportedBy: driver)
        if let openedDatabase {
            activeSessions[connectionId]?.browseDatabase = openedDatabase
        }
        return openedDatabase
    }

    // A fixed engine's reconnect can open another database than the one browsed, as a project or path resolved again
    // does. The cursor follows it the way a switch moves it, so the window never shows one database under another's name.
    internal func followReconnectedDatabase(_ opened: String?, for connectionId: UUID) {
        guard let opened, let session = activeSessions[connectionId],
              !pluginManager.supportsDatabaseSwitching(for: session.connection.type),
              session.resolvedBrowseDatabase != opened
        else { return }
        updateSession(connectionId) { $0.browseDatabase = opened }
        showBrowsedCatalog(connectionId)
        AppEvents.shared.browseContainerChanged.send(connectionId)
    }

    private func prepareConnectingSession(for connection: DatabaseConnection) -> Int {
        let queryTimeoutSeconds = ConnectionTimeoutPolicy.effectiveQueryTimeoutSeconds(
            configuredSeconds: connection.queryTimeoutSeconds,
            globalSeconds: AppSettingsManager.shared.general.queryTimeoutSeconds
        )
        if activeSessions[connection.id] == nil {
            var session = ConnectionSession(
                connection: connection,
                effectiveQueryTimeoutSeconds: queryTimeoutSeconds
            )
            session.status = .connecting
            setSession(session, for: connection.id)
        } else {
            activeSessions[connection.id]?.effectiveQueryTimeoutSeconds = queryTimeoutSeconds
        }
        return queryTimeoutSeconds
    }

    // Runs the text consent showed: bash expands its variables, never `EnvVarResolver`.
    private func runPreConnectScriptIfNeeded(
        _ connection: DatabaseConnection,
        resolvedConnection: DatabaseConnection,
        attempt: Int
    ) async throws {
        guard let script = connection.trimmedPreConnectScript else { return }
        reportStage(.runningPreConnectScript, attempt: attempt, for: connection.id)
        await postDisconnectScripts.finish(for: connection.id)
        guard !postDisconnectScripts.isDraining else { throw CancellationError() }
        postDisconnectScripts.setupStarted()
        defer { postDisconnectScripts.setupEnded() }
        let context = ConnectionScriptContext(connection: resolvedConnection)
        let timeoutSeconds = connection.effectiveScriptTimeoutSeconds
        let outcome = try await ConnectionScriptRunner.run(
            script,
            environment: context.environment,
            timeoutSeconds: timeoutSeconds
        )
        switch outcome {
        case .succeeded:
            break
        case let .failed(exitCode, stderr):
            throw PreConnectScriptError.failed(exitCode: exitCode, stderr: stderr)
        case .timedOut:
            throw PreConnectScriptError.timedOut(seconds: timeoutSeconds)
        }

        guard let postDisconnectScript = connection.trimmedPostDisconnectScript else { return }
        postDisconnectScripts.arm(
            PendingPostDisconnectScript(script: postDisconnectScript, context: context, timeoutSeconds: timeoutSeconds),
            for: connection.id
        )
        // A cancel that already removed the session entry would otherwise leave it armed until quit.
        if isAttemptCancelled(attempt, for: connection.id), activeSessions[connection.id] == nil {
            postDisconnectScripts.fire(for: connection.id)
        }
    }

    // An entry removed with no cancel reaching the attempt leaves nobody to close its tunnel or fire its script; the
    // connect's catch disconnects the driver of a cancelled attempt.
    private func abandonUnownedConnect(_ connection: DatabaseConnection) -> CancellationError {
        invalidateConnectionAttempt(connection.id)
        closeActiveTunnel(for: connection)
        postDisconnectScripts.fire(for: connection.id)
        return CancellationError()
    }

    private func isAttemptCancelled(_ attempt: Int, for connectionId: UUID) -> Bool {
        Task.isCancelled || !connectionAttempts.isCurrent(attempt, for: connectionId)
    }

    private func ensureAttemptIsCurrent(
        _ attempt: Int,
        for connectionId: UUID,
        driver: DatabaseDriver
    ) throws {
        guard !isAttemptCancelled(attempt, for: connectionId) else {
            driver.disconnect()
            throw CancellationError()
        }
    }

    internal func resolvedConnectionDefinition(for connection: DatabaseConnection) -> DatabaseConnection {
        guard let stored = connectionStorage.loadConnection(id: connection.id) else { return connection }
        var resolved = connection
        resolved.preferredSafeModeLevel = stored.preferredSafeModeLevel
        resolved.commitMode = stored.commitMode
        return resolved
    }

    // The reason is recorded before the entry goes, for windows that did not start the attempt.
    // `attempt` keeps a late failure from clearing a newer attempt's step; nil is the tunnel teardown.
    internal func finalizeConnectionFailure(
        for connectionId: UUID,
        cancelled: Bool,
        error: Error? = nil,
        attempt: Int? = nil
    ) {
        if attempt.map({ connectionAttempts.isCurrent($0, for: connectionId) }) ?? true {
            clearConnectionStage(for: connectionId)
        }
        guard !cancelled else { return }
        if let error, let reason = ConnectionFailureClassifier.endReason(
            for: error,
            canEditConnection: connectionStorage.loadConnection(id: connectionId) != nil
        ) {
            recordDisconnectReason(reason, for: connectionId)
        }
        removeSessionEntry(for: connectionId)
        if lastActiveSessionId == connectionId {
            lastActiveSessionId = activeSessions.keys.first
        }
    }

    private func executePostConnectActions(
        for connection: DatabaseConnection,
        resolvedConnection: DatabaseConnection,
        driver: DatabaseDriver
    ) async {
        let postConnectActions = PluginMetadataRegistry.shared.snapshot(
            for: connection.type
        )?.postConnectActions ?? []

        for action in postConnectActions {
            switch action {
            case .selectDatabaseFromLastSession:
                if resolvedConnection.database.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                   let plugin = driver.plugin,
                   let savedDb = appSettingsStorage.loadLastDatabase(for: connection.id) {
                    do {
                        try await plugin.switchDatabase(to: savedDb)
                        activeSessions[connection.id]?.browseDatabase = savedDb
                    } catch {
                        Self.logger.warning("Failed to restore saved database '\(savedDb, privacy: .private(mask: .hash))' for \(connection.id): \(error.publicLogShape, privacy: .public)")
                    }
                }
            case .selectDatabaseFromConnectionField(let fieldId):
                let initialDb = resolvedConnection.databaseIndex(selectedBy: fieldId)
                if initialDb != 0 {
                    do {
                        try await driver.plugin?.switchDatabase(to: String(initialDb))
                    } catch {
                        Self.logger.error(
                            "Failed to switch to database \(initialDb): \(error.publicLogShape, privacy: .public)"
                        )
                        continue
                    }
                }
                activeSessions[connection.id]?.browseDatabase = String(initialDb)
            case .selectSchemaFromLastSession:
                if let schemaDriver = driver as? SchemaSwitchable,
                   let savedSchema = appSettingsStorage.loadLastSchema(for: connection.id) {
                    do {
                        try await schemaDriver.switchSchemaIfNeeded(to: savedSchema)
                        activeSessions[connection.id]?.browseSchema = savedSchema
                    } catch {
                        Self.logger.warning("Failed to restore saved schema '\(savedSchema, privacy: .private(mask: .hash))': \(error.publicLogShape, privacy: .public)")
                    }
                }
            }
        }
    }

    func initialSchema(restoringLastSessionOf connection: DatabaseConnection, startupCommands: String?) -> String? {
        guard !Self.hasStartupCommands(startupCommands) else { return nil }
        let actions = PluginMetadataRegistry.shared.snapshot(for: connection.type)?.postConnectActions ?? []
        let restoresSchema = actions.contains { action in
            if case .selectSchemaFromLastSession = action { return true }
            return false
        }
        guard restoresSchema else { return nil }
        return appSettingsStorage.loadLastSchema(for: connection.id)
    }

    // MARK: - Database / Schema Switching

    func switchDatabase(to database: String, for connectionId: UUID, persist: Bool = true) async throws {
        guard !database.isEmpty else {
            throw DatabaseError.unsupportedOperation
        }
        await verifyBeforeUse(connectionId)
        guard let driver = driver(for: connectionId) else {
            throw DatabaseError.notConnected
        }

        let pm = session(for: connectionId).flatMap {
            PluginMetadataRegistry.shared.snapshot(for: $0.connection.type)
        }

        if pm?.capabilities.requiresReconnectForDatabaseSwitch == true {
            if let session = session(for: connectionId), usesDatabaseLanes(session) {
                try await moveBrowsingOntoLane(database, for: connectionId)
            } else {
                try await reconnectOntoDatabase(database, for: connectionId)
            }
        } else if driver.plugin != nil {
            let grouping = pm?.schema.databaseGroupingStrategy ?? .byDatabase
            let browsesSchemas = grouping == .bySchema || grouping == .hierarchicalSchema
            let sessionStartedAt = session(for: connectionId)?.connectedAt
            // Read inside the gate: a pinned operation queued behind the switch can move the driver.
            let schema = try await sessionDriverGate.withExclusiveAccess(connectionId) {
                try await trackOperation(sessionId: connectionId) {
                    try Task.checkCancellation()
                    guard session(for: connectionId)?.connectedAt == sessionStartedAt else {
                        throw CancellationError()
                    }
                    guard let current = self.driver(for: connectionId), let plugin = current.plugin else {
                        throw DatabaseError.notConnected
                    }
                    try await plugin.switchDatabase(to: database)
                    noteExecutionDatabase(database, on: current, for: connectionId)
                    let schemaDriver = current as? SchemaSwitchable
                    if grouping == .bySchema, let schemaDriver {
                        await resetSchema(on: schemaDriver, to: pm?.schema.defaultSchemaName)
                    }
                    return schemaDriver?.currentSchema
                }
            }
            updateSession(connectionId) { session in
                session.browseDatabase = database
                if browsesSchemas {
                    session.browseSchema = schema
                }
            }
            showBrowsedCatalog(connectionId)
            if persist, browsesSchemas {
                appSettingsStorage.saveLastSchema(schema, for: connectionId)
            }
        }

        if persist {
            appSettingsStorage.saveLastDatabase(database, for: connectionId)
        }
        Self.logger.info(
            """
            switchDatabase landed conn=\(connectionId, privacy: .public) \
            database=\(database, privacy: .private(mask: .hash)) \
            browse=\(self.session(for: connectionId)?.resolvedBrowseDatabase ?? "none", privacy: .private(mask: .hash))
            """
        )
        AppEvents.shared.browseContainerChanged.send(connectionId)
    }

    private func moveBrowsingOntoLane(_ database: String, for connectionId: UUID) async throws {
        guard let session = session(for: connectionId), let leavingDriver = session.driver else {
            throw DatabaseError.notConnected
        }
        let leavingDatabase = session.resolvedBrowseDatabase
        guard database != leavingDatabase else { return }
        guard !MetadataConnectionPool.shared.isReplacingTransport(for: connectionId) else {
            throw DatabaseError.connectionFailed(Self.reconnectingSwitchMessage)
        }
        let sessionStartedAt = session.connectedAt
        let generation = sessionLanes.beginSwitch(for: connectionId)

        var target: DatabaseDriver
        var freshlyOpened: Bool
        if let parkedDriver = await answeringParkedDriver(database: database, for: connectionId) {
            target = parkedDriver
            freshlyOpened = false
        } else {
            target = try await sessionLanes.open(
                DatabaseScope(connectionId: connectionId, database: database, schema: nil)
            )
            freshlyOpened = true
        }
        guard sessionLanes.isCurrent(generation, for: connectionId),
              !MetadataConnectionPool.shared.isReplacingTransport(for: connectionId),
              self.session(for: connectionId)?.connectedAt == sessionStartedAt,
              self.session(for: connectionId)?.driver === leavingDriver
        else {
            if freshlyOpened { target.disconnect() }
            throw CancellationError()
        }
        // A statement on this database opened its connection while this open was in flight, and may hold
        // a transaction there. That connection is the one to browse on; the one opened here is closed.
        if freshlyOpened, let parkedMeanwhile = sessionLanes.parkedDriver(for: connectionId, database: database) {
            target.disconnect()
            target = parkedMeanwhile
            freshlyOpened = false
        }

        _ = sessionLanes.unpark(database: database, for: connectionId)
        sessionLanes.park(leavingDriver, database: leavingDatabase, for: connectionId)
        if freshlyOpened {
            lastVerifiedAt[connectionId] = Date()
        } else {
            lastVerifiedAt.removeValue(forKey: connectionId)
        }
        let targetSchema = (target as? SchemaSwitchable)?.currentSchema
        updateSession(connectionId) { session in
            session.connection.database = database
            session.effectiveConnection?.database = database
            session.browseDatabase = database
            session.browseSchema = targetSchema
            session.driver = target
            session.status = .connected
        }
        if freshlyOpened || sessionLanes.isFresh(target, within: answerFreshness(for: connectionId)) {
            markSessionLive(connectionId)
        }
        appSettingsStorage.saveLastSchema(targetSchema, for: connectionId)
        showBrowsedCatalog(connectionId)
        Self.logger.info(
            "switchDatabase moved onto a database connection conn=\(connectionId, privacy: .public) reused=\(!freshlyOpened)"
        )
    }

    // The connection parked for `database`, if it still answers. One that died is closed, and if it held a transaction
    // or session state, the next work on that database is told what the server dropped. A turn running on it right now
    // is answer enough, and asking would wait for that turn.
    private func answeringParkedDriver(database: String, for connectionId: UUID) async -> DatabaseDriver? {
        let key = SessionDriverGate.Key(connectionId: connectionId, database: database)
        guard var parked = sessionLanes.parkedDriver(for: connectionId, database: database) else { return nil }
        // A check already running decides for this switch too: once it ends it has either confirmed the driver or
        // parked a replacement, and that is what gets promoted.
        if sessionLanes.isVerifying(parked) {
            await sessionLanes.waitForVerification(of: parked)
            guard let settled = sessionLanes.parkedDriver(for: connectionId, database: database) else { return nil }
            parked = settled
        }
        if sessionLanes.isFresh(parked, within: answerFreshness(for: connectionId)) || sessionDriverGate.isHeld(key) {
            return parked
        }
        // Read before the ping, which on a closed socket leaves libpq reporting no state at all.
        let held = await parked.heldSessionTransactionState()
        do {
            try await sessionDriverGate.withExclusiveAccess(key) {
                try await parked.ping()
            }
            sessionLanes.markVerified(parked)
            return parked
        } catch {
            guard sessionLanes.parkedDriver(for: connectionId, database: database) === parked else { return nil }
            sessionLanes.markLost(
                database: database,
                transaction: !held.permitsAppTransaction,
                state: sessionStateLedger.state(heldBy: parked, for: connectionId),
                for: connectionId
            )
            sessionLanes.close(database: database, for: connectionId, supersedingOpens: false)
            return nil
        }
    }

    static let reconnectingSwitchMessage = String(
        localized: "The connection is reconnecting. Switch databases again once it is back."
    )

    private func reconnectOntoDatabase(_ database: String, for connectionId: UUID) async throws {
        let sessionStartedAt = session(for: connectionId)?.connectedAt
        try await sessionDriverGate.withExclusiveAccess(connectionId) {
            try Task.checkCancellation()
            guard session(for: connectionId)?.connectedAt == sessionStartedAt else {
                throw CancellationError()
            }
            try await trackOperation(sessionId: connectionId) {
                try await moveSessionOntoDatabase(database, for: connectionId)
            }
        }
    }

    private func moveSessionOntoDatabase(_ database: String, for connectionId: UUID) async throws {
        guard let previous = session(for: connectionId) else {
            throw DatabaseError.notConnected
        }
        // Refused before anything is torn down, so the session stays on the server it dialed.
        _ = try routedThroughLinkedProfile(previous.connection, pinnedSSHRoute: previous.connection.destinationTunnel)
        // The reconnect would end a live transaction; one on a connection that already stopped answering is gone anyway.
        if previous.liveness == .live, await browsedDriverHoldsTransaction(previous.driver, for: connectionId) {
            throw DatabaseError.connectionFailed(
                Self.switchEndsTransactionMessage(database: previous.resolvedBrowseDatabase)
            )
        }
        let previousDatabase = previous.connection.database
        let previousBrowseDatabase = previous.browseDatabase
        let previousBrowseSchema = previous.browseSchema
        let previousSavedSchema = appSettingsStorage.loadLastSchema(for: connectionId)

        // Noted under the database being left, before the session names the target.
        noteSessionLost(with: previous.driver, for: connectionId, includingState: false)
        updateSession(connectionId) { session in
            session.connection.database = database
            session.browseDatabase = database
            session.browseSchema = nil
            session.status = .connecting
        }
        appSettingsStorage.saveLastSchema(nil, for: connectionId)
        showBrowsedCatalog(connectionId)

        do {
            try await reconnectSession(connectionId)
        } catch {
            updateSession(connectionId) { session in
                session.connection.database = previousDatabase
                session.browseDatabase = previousBrowseDatabase
                session.browseSchema = previousBrowseSchema
            }
            showBrowsedCatalog(connectionId)
            appSettingsStorage.saveLastSchema(previousSavedSchema, for: connectionId)
            throw error
        }
    }

    // The tracker's last answer, or the driver's own: a refusal over a transaction that is there is never wrong.
    private func browsedDriverHoldsTransaction(_ driver: DatabaseDriver?, for connectionId: UUID) async -> Bool {
        guard let driver, driver.supportsTransactions else { return false }
        let tracked = sessionTransactions.holds(for: connectionId).contains { sessionTransactions.driver(for: $0) === driver }
        if tracked { return true }
        let state = await Self.boundedTransactionState(of: driver, clock: ContinuousClock())
        return state == .inTransaction || state == .abortedTransaction
    }

    static func switchEndsTransactionMessage(database: String) -> String {
        String(
            format: String(
                localized: """
                    A transaction is open on %@. Switching databases reconnects, and the server would \
                    roll it back. Commit or roll back the transaction, then switch again.
                    """
            ),
            database
        )
    }

    private func showBrowsedCatalog(_ connectionId: UUID) {
        guard let session = session(for: connectionId), let scope = browseScope(for: connectionId) else { return }
        SchemaService.shared.show(scope: scope, type: session.connection.type)
    }

    private func resetSchema(on driver: any SchemaSwitchable, to defaultSchemaName: String?) async {
        guard let defaultSchemaName, !defaultSchemaName.isEmpty else { return }
        do {
            try await driver.switchSchemaIfNeeded(to: defaultSchemaName)
        } catch {
            Self.logger.warning(
                "Failed to reset schema to '\(defaultSchemaName, privacy: .private(mask: .hash))' after a database switch: \(error.publicLogShape, privacy: .public)"
            )
        }
    }

    func switchSchema(to schema: String, for connectionId: UUID) async throws {
        await verifyBeforeUse(connectionId)
        guard let sessionStartedAt = session(for: connectionId)?.connectedAt,
              driver(for: connectionId) is SchemaSwitchable else {
            throw DatabaseError.unsupportedOperation
        }

        let gateKey = browsedGateKey(for: connectionId)
        try await sessionDriverGate.withExclusiveAccess(gateKey) {
            try await trackOperation(sessionId: connectionId) {
                try Task.checkCancellation()
                guard session(for: connectionId)?.connectedAt == sessionStartedAt else {
                    throw CancellationError()
                }
                if let database = gateKey.database, session(for: connectionId)?.resolvedBrowseDatabase != database {
                    throw CancellationError()
                }
                guard let schemaDriver = driver(for: connectionId) as? SchemaSwitchable else {
                    throw DatabaseError.notConnected
                }
                try await schemaDriver.switchSchema(to: schema)
            }
        }
        updateSession(connectionId) { session in
            session.browseSchema = schema
        }
        // Only a by-schema catalog is keyed by its schema; elsewhere the switch moves nothing the sidebar shows.
        if let type = session(for: connectionId)?.connection.type,
           pluginManager.databaseGroupingStrategy(for: type) == .bySchema {
            showBrowsedCatalog(connectionId)
        }
        appSettingsStorage.saveLastSchema(schema, for: connectionId)
        AppEvents.shared.currentSchemaChanged.send(connectionId)
        AppEvents.shared.browseContainerChanged.send(connectionId)
    }

    func switchToSession(_ sessionId: UUID) {
        guard activeSessions[sessionId] != nil else { return }
        lastActiveSessionId = sessionId
        updateSession(sessionId) { session in
            session.markActive()
        }
    }

    func disconnectSession(_ sessionId: UUID, origin: SessionDisconnectOrigin = .appManaged) async {
        // Before the lookup: closing the window of a connect that failed has no session to end, only the route.
        dialedConnections[sessionId] = nil
        let lifecycleLogger = Logger(subsystem: "com.TablePro", category: "NativeTabLifecycle")
        guard let session = activeSessions[sessionId] else {
            lifecycleLogger.info(
                "[close] disconnectSession: no session found connId=\(sessionId, privacy: .public)"
            )
            return
        }
        guard !disconnectsInFlight.contains(sessionId) else {
            lifecycleLogger.info(
                "[close] disconnectSession: already in flight connId=\(sessionId, privacy: .public)"
            )
            return
        }
        disconnectsInFlight.insert(sessionId)
        defer { disconnectsInFlight.remove(sessionId) }
        // A connect still running would dial a tunnel and arm a post-disconnect script after the entry is gone.
        invalidateConnectionAttempt(sessionId)
        await ensureConnectedDedup.cancel(key: sessionId)
        // Before the tunnel closes, so a reconnect attempt cannot rebuild it behind the teardown.
        endRecoveryLoop(for: sessionId)

        // Before the tunnel goes: a debug target whose client vanishes keeps its locks until someone aborts it.
        await RoutineDebugSessions.shared.stopAll(connectionId: sessionId, tabsCloseAfter: true)
        defer { RoutineDebugSessions.shared.reopenAdmission(for: sessionId) }
        LiveMessageSessions.shared.end(connectionId: sessionId)
        TerminalSessions.shared.end(connectionId: sessionId)

        tabStatePersister?.persistTabState(for: sessionId)
        if origin == .userRequested {
            userRequestedDisconnects.insert(sessionId)
        }
        let totalStart = Date()
        lifecycleLogger.info(
            "[close] disconnectSession start connId=\(sessionId, privacy: .public) name=\(session.connection.name, privacy: .private(mask: .hash)) hasSSH=\(session.connection.resolvedSSHConfig.enabled)"
        )

        if let tunnelManager = activeTunnelManager(for: session.connection) {
            let tunnelStart = Date()
            do {
                try await tunnelManager.closeTunnel(connectionId: session.connection.id)
            } catch {
                Self.logger.warning("Tunnel cleanup failed for \(session.connection.name): \(error.localizedDescription)")
            }
            lifecycleLogger.info(
                "[close] disconnectSession tunnel close done connId=\(sessionId, privacy: .public) elapsedMs=\(Int(Date().timeIntervalSince(tunnelStart) * 1_000))"
            )
        }

        let hmStart = Date()
        await stopHealthMonitor(for: sessionId)
        lifecycleLogger.info(
            "[close] disconnectSession stopHealthMonitor done connId=\(sessionId, privacy: .public) elapsedMs=\(Int(Date().timeIntervalSince(hmStart) * 1_000))"
        )

        let driverStart = Date()
        session.driver?.disconnect()
        lifecycleLogger.info(
            "[close] disconnectSession driver.disconnect done connId=\(sessionId, privacy: .public) elapsedMs=\(Int(Date().timeIntervalSince(driverStart) * 1_000))"
        )
        removeSessionEntry(for: sessionId)
        VaultDatabaseCredentials.shared.endUse(connection: sessionId, live: Set(activeSessions.keys))

        await SchemaService.shared.invalidate(connectionId: sessionId)
        await DatabaseTreeMetadataService.shared.handleDisconnect(connectionId: sessionId)

        SchemaProviderRegistry.shared.clear(for: sessionId)
        QueryCompletionProfileRegistry.shared.clear(connectionId: sessionId)
        TemporaryTableStore.shared.removeConnection(sessionId)
        ExternalSchemaTracker.shared.reset(connectionId: sessionId)

        SharedSidebarState.removeConnection(sessionId)
        SidebarViewModel.removeConnection(sessionId)
        HistoryPanelState.removeConnection(sessionId)
        QuickSwitcherCatalogStore.shared.removeConnection(sessionId)
        ConnectionDataCache.removeConnection(sessionId)

        if lastActiveSessionId == sessionId {
            if let nextSessionId = activeSessions.keys.first {
                switchToSession(nextSessionId)
            } else {
                lastActiveSessionId = nil
            }
        }
        lifecycleLogger.info(
            "[close] disconnectSession done connId=\(sessionId, privacy: .public) totalMs=\(Int(Date().timeIntervalSince(totalStart) * 1_000))"
        )
    }

    // Closes the connections a cleanup script may need gone, but keeps the entries "Reopen Last Session" reads.
    func runPostDisconnectScriptsBeforeQuit() async {
        await postDisconnectScripts.fireAllAndWait { connectionIds in
            for connectionId in connectionIds {
                self.endRecoveryLoop(for: connectionId)
                await self.stopHealthMonitor(for: connectionId)
                self.activeSessions[connectionId]?.driver?.disconnect()
                MetadataConnectionPool.shared.closeAll(connectionId: connectionId)
                self.sessionLanes.closeAll(for: connectionId)
            }
        }
    }

    func disconnectAll() async {
        let monitorIds = Array(healthMonitors.keys)
        for sessionId in monitorIds {
            await stopHealthMonitor(for: sessionId)
        }

        let sessionIds = Array(activeSessions.keys)
        for sessionId in sessionIds {
            await disconnectSession(sessionId)
        }
    }

    // Skips the write-back when no observable fields changed, avoiding spurious connectionStatusVersion bumps.
    func updateSession(_ sessionId: UUID, update: (inout ConnectionSession) -> Void) {
        guard var session = activeSessions[sessionId] else { return }
        let before = session
        let driverBefore = session.driver as AnyObject?
        update(&session)
        let driverAfter = session.driver as AnyObject?
        guard !session.isContentViewEquivalent(to: before) || driverBefore !== driverAfter else { return }
        setSession(session, for: sessionId)
    }

    func dismissConnectionWarning(for connectionId: UUID) {
        updateSession(connectionId) { $0.connectionWarning = nil }
    }

    func observeConnectionUpdates() {
        connectionUpdatedCancellable = AppEvents.shared.connectionUpdated
            .receive(on: RunLoop.main)
            .sink { [weak self] connectionId in
                self?.reconcileStoredRecord(for: connectionId)
            }
    }

    // An edit reaches the next connect only: a session keeps the server its saved row named before, and its recovery
    // redials that one.
    func dialsAnotherServer(than saved: DatabaseConnection) -> Bool {
        guard let session = activeSessions[saved.id], session.driver != nil else { return false }
        if case .unreachable = session.liveness { return false }
        return session.connection.linkedServer != saved.linkedServer
            || session.connection.destinationTunnel != saved.dialedDestination.tunnel
    }

    func reconcileStoredRecord(for connectionId: UUID?) {
        let targetIds = connectionId.map { [$0] } ?? Array(activeSessions.keys)
        for id in targetIds {
            guard let session = activeSessions[id],
                  let stored = connectionStorage.loadConnection(id: id) else { continue }
            adoptDisplayFields(from: stored, into: session, for: id)
            setSafeModeLevel(stored.preferredSafeModeLevel, for: id)
            setCommitMode(stored.commitMode, for: id)
        }
    }

    private func adoptDisplayFields(
        from stored: DatabaseConnection,
        into session: ConnectionSession,
        for connectionId: UUID
    ) {
        let reconciled = connection(session.connection, adoptingDisplayFieldsFrom: stored)
        guard reconciled != session.connection else { return }

        var updated = session
        updated.connection = reconciled
        setSession(updated, for: connectionId)
    }

    private func successfulConnectionRecord(
        from attempted: DatabaseConnection,
        preservingSessionFieldsFrom current: DatabaseConnection
    ) -> DatabaseConnection {
        var adopted = connection(attempted, adoptingDisplayFieldsFrom: current)
        adopted.preferredSafeModeLevel = current.preferredSafeModeLevel
        adopted.commitMode = current.commitMode
        return adopted
    }

    private func connection(
        _ base: DatabaseConnection,
        adoptingDisplayFieldsFrom source: DatabaseConnection
    ) -> DatabaseConnection {
        var adopted = base
        adopted.name = source.name
        adopted.color = source.color
        adopted.iconName = source.iconName
        adopted.tagIds = source.tagIds
        // Masking changes no route, and a rule saved while the window is open must hide values at once.
        adopted.maskingRules = source.maskingRules
        return adopted
    }

    // Judged against the Assistant's floor too, or a weaker pick would be stored and change nothing on screen.
    func chooseSafeModeLevel(_ level: SafeModeLevel, for connectionId: UUID) {
        // A person's choice over a pass's write that has not been read is refused, and the read would then restore the
        // stored level, so the pass is read first and the choice lands on what it pulled.
        connectionStorage.readCoreWrites(onlyVerified: true)
        guard let connection = activeSessions[connectionId]?.connection,
              AgentModeSafeModeFloor.status(for: connection).accepts(level)
        else { return }
        setSafeModeLevel(level, for: connectionId)
    }

    // A floor is never written into the stored setting, so lowering the Assistant's level hands the user's back.
    func refreshSafeModeFloor(for connectionId: UUID) {
        guard var session = activeSessions[connectionId] else { return }
        let resolved = AgentModeSafeModeFloor.level(for: session.connection)
        guard session.safeModeLevel != resolved else { return }
        session.safeModeLevel = resolved
        setSession(session, for: connectionId)
    }

    func setSafeModeLevel(_ level: SafeModeLevel, for connectionId: UUID) {
        guard var session = activeSessions[connectionId] else { return }
        guard session.connection.preferredSafeModeLevel != level
            || session.safeModeLevel != session.connection.safeModeLevel
        else { return }
        session.connection.preferredSafeModeLevel = level
        session.safeModeLevel = AgentModeSafeModeFloor.level(for: session.connection)
        setSession(session, for: connectionId)
        _ = connectionStorage.updateSafeModeLevel(level, for: connectionId)
    }

    // Written to the connection, as the Safe Mode level is, so the form and the Database menu are one setting.
    func setCommitMode(_ mode: ConnectionCommitMode, for connectionId: UUID) {
        guard var session = activeSessions[connectionId] else { return }
        guard session.connection.commitMode != mode || session.commitMode != mode else { return }
        session.connection.commitMode = mode
        session.commitMode = mode
        setSession(session, for: connectionId)
        connectionStorage.mutateConnections(ids: [connectionId]) { $0.commitMode = mode }
    }

    // What writes run under: a stored Manual Commit on an engine that can't hold runs as automatic.
    func commitMode(for connectionId: UUID) -> ConnectionCommitMode {
        guard let session = activeSessions[connectionId] else { return .automatic }
        return ManualCommit.effectiveMode(session.commitMode, databaseType: session.connection.type)
    }

    internal func setSession(_ session: ConnectionSession, for connectionId: UUID) {
        // A session that connects under an open Assistant conversation takes the floor here, not only on a level change.
        var session = session
        let floored = AgentModeSafeModeFloor.level(for: session.connection)
        if session.safeModeLevel != floored {
            session.safeModeLevel = floored
        }
        activeSessions[connectionId] = session
        connectionStatusVersions[connectionId, default: 0] &+= 1
        sessionTransactions.prune(connectionId)
        sessionStateLedger.prune(connectionId)
        AppEvents.shared.connectionStatusChanged.send(
            ConnectionStatusChange(connectionId: connectionId, status: session.reportedStatus)
        )
    }

    internal func registerPendingSession(_ connection: DatabaseConnection) {
        guard activeSessions[connection.id] == nil else { return }
        TransientConnectionLedger().recordIfTransient(connection, library: connectionStorage)
        let queryTimeoutSeconds = ConnectionTimeoutPolicy.effectiveQueryTimeoutSeconds(
            configuredSeconds: connection.queryTimeoutSeconds,
            globalSeconds: AppSettingsManager.shared.general.queryTimeoutSeconds
        )
        var session = ConnectionSession(
            connection: connection,
            effectiveQueryTimeoutSeconds: queryTimeoutSeconds
        )
        session.status = .connecting
        setSession(session, for: connection.id)
    }

    internal func reportStage(_ stage: ConnectionStage, attempt: Int, for connectionId: UUID) {
        guard connectionAttempts.isCurrent(attempt, for: connectionId) else { return }
        connectionStages[connectionId] = stage
        AppEvents.shared.connectionStageChanged.send(
            ConnectionStageChange(connectionId: connectionId, stage: stage)
        )
    }

    private static func preparingSessionStage(for connection: DatabaseConnection) -> ConnectionStage {
        let commands = connection.startupCommands?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !commands.isEmpty else { return .preparingSession }
        return .custom(String(localized: "Waiting for your startup commands"))
    }

    internal func currentStage(for connectionId: UUID) -> ConnectionStage? {
        connectionStages[connectionId]
    }

    internal func clearConnectionStage(for connectionId: UUID) {
        connectionStages.removeValue(forKey: connectionId)
    }

    // What a connect settles before it dials, in order: approvals for this Mac's credentials, `${VAR}` references
    // and the pre-connect script, the script itself, then the RDS endpoint a CNAME stands for, which can ask again.
    // All of it runs before the connect's deadline starts, since each step can wait on a person.
    private func authorizeConnect(
        _ connection: DatabaseConnection,
        trigger: ConnectTrigger,
        attempt: Int
    ) async throws -> (resolved: DatabaseConnection, dialled: DatabaseConnection) {
        do {
            // Before anything signs in: the host resolves some credentials below, and a plugin the rest in `connect()`.
            try await localCredentialConsent.check(connection, trigger: trigger)
            let resolved = try await envVarReferenceConsent.resolve(connection, trigger: trigger)
            try await preConnectScriptConsent.authorize(connection, trigger: trigger)
            // The answer can take a minute, long enough for the person to cancel the attempt.
            guard !isAttemptCancelled(attempt, for: connection.id) else { throw CancellationError() }
            try await runPreConnectScriptIfNeeded(connection, resolvedConnection: resolved, attempt: attempt)
            // After the script, which can be what makes the name resolve, such as a VPN it brings up.
            let dialled = try await resolvingRDSEndpointAlias(of: resolved, trigger: trigger)
            guard !isAttemptCancelled(attempt, for: connection.id) else { throw CancellationError() }
            return (resolved, dialled)
        } catch {
            finalizeConnectionFailure(
                for: connection.id,
                cancelled: isAttemptCancelled(attempt, for: connection.id),
                error: error,
                attempt: attempt
            )
            throw error
        }
    }

    // Checked again after the script and the password prompts, which can each take a while: a shared row's tunnel dials
    // the SSH chain this approves, and a chain or SSH profile that changed since the first check asks again.
    private func reapprovedSSHChain(
        for connection: DatabaseConnection,
        trigger: ConnectTrigger,
        attempt: Int
    ) async throws -> ResolvedSSHChain? {
        guard connection.isSharedRow else { return nil }
        do {
            let chain = try await localCredentialConsent.check(connection, trigger: trigger)
            guard !isAttemptCancelled(attempt, for: connection.id) else { throw CancellationError() }
            return chain
        } catch {
            finalizeConnectionFailure(
                for: connection.id,
                cancelled: isAttemptCancelled(attempt, for: connection.id),
                error: error,
                attempt: attempt
            )
            throw error
        }
    }

    // Read once, before any approval is asked for, so the approvals and the dial name one route. A session that
    // already dialed keeps its route under its window; only that window's Connect takes up a profile edit.
    private func pinSSHRoute(
        for connection: DatabaseConnection,
        adoptsSSHProfileEdits: Bool,
        attempt: Int
    ) throws -> (routed: DatabaseConnection, pinned: ConnectionDestination.Tunnel) {
        let routed = SSHProfileStorage.shared.refreshingLinkedProfile(connection)
        let kept = adoptsSSHProfileEdits
            ? nil
            : activeSessions[connection.id].flatMap { $0.effectiveConnection == nil ? nil : $0.connection }
                ?? dialedConnections[connection.id]
        let pinned = kept?.destinationTunnel ?? routed.destinationTunnel
        // A deleted profile leaves its last server inline, so a session dialed through one is checked as well.
        guard Self.followsSSHProfile(routed) || kept.map(Self.followsSSHProfile) == true,
              routed.destinationTunnel != pinned
        else { return (routed, pinned) }
        let error = ConnectionTunnelError.sshProfileMoved
        if connectionAttempts.isCurrent(attempt, for: connection.id) {
            clearConnectionStage(for: connection.id)
        }
        // A session that dialed stays, unreachable, under its window; an entry this attempt made goes.
        if let driver = activeSessions[connection.id]?.driver {
            let info = ConnectionFailureClassifier.info(for: error)
            updateSession(connection.id) { $0.status = .error(info.message) }
            markSessionUnreachable(connection.id, startedWith: driver, info: info)
        } else {
            finalizeConnectionFailure(for: connection.id, cancelled: false, error: error, attempt: attempt)
        }
        throw error
    }

    private static func followsSSHProfile(_ connection: DatabaseConnection) -> Bool {
        if case .profile = connection.sshTunnelMode { return true }
        return false
    }

    // The proxy reports its download as a stage of this attempt.
    private func buildEffectiveConnectionReportingStages(
        for resolvedConnection: DatabaseConnection,
        sshPasswordOverride: String?,
        approvedSSHChain: ResolvedSSHChain?,
        pinnedSSHRoute: ConnectionDestination.Tunnel,
        deadline: ConnectionDeadline,
        attempt: (number: Int, connectionId: UUID)
    ) async throws -> DatabaseConnection {
        try await CloudSQLProxyManager.$connectStageReporter.withValue(
            stageReporter(for: attempt.connectionId, attempt: attempt.number)
        ) {
            try await buildEffectiveConnection(
                for: resolvedConnection,
                sshPasswordOverride: sshPasswordOverride,
                approvedSSHChain: approvedSSHChain,
                pinnedSSHRoute: pinnedSSHRoute,
                deadline: deadline,
                ownsAttempt: { !self.isAttemptCancelled(attempt.number, for: attempt.connectionId) }
            )
        }
    }

    internal func stageReporter(for connectionId: UUID, attempt: Int) -> ConnectionStageReporter {
        { stage in
            Task { @MainActor in
                DatabaseManager.shared.reportStage(stage, attempt: attempt, for: connectionId)
            }
        }
    }

    internal func recordDisconnectReason(_ reason: ConnectionEndReason, for connectionId: UUID) {
        disconnectReasons[connectionId] = reason
    }

    // The driver stays installed: metadata reads, queries and the reconnect still go through it.
    // `startedWith` fences off a late attempt, since a blocked connect cannot be cancelled.
    internal func markSessionUnreachable(
        _ sessionId: UUID,
        startedWith driver: DatabaseDriver?,
        info: ConnectionFailureInfo?
    ) {
        guard let current = activeSessions[sessionId] else { return }
        guard current.driver === driver else { return }
        endRecoveryLoop(for: sessionId)
        if let info { recordDisconnectReason(.sessionLost(info), for: sessionId) }
        updateSession(sessionId) { session in
            session.liveness = .unreachable(info)
            session.recovery = nil
        }
    }

    internal func markSessionLive(_ sessionId: UUID) {
        guard activeSessions[sessionId] != nil else { return }
        endRecoveryLoop(for: sessionId, resuming: .success)
        disconnectReasons.removeValue(forKey: sessionId)
        markSessionVerified(sessionId)
        updateSession(sessionId) { session in
            session.liveness = .live
            session.recovery = nil
        }
    }

    // Keeps the rows on screen: a blip that repairs itself should not blank the window.
    internal func markSessionRecovering(_ sessionId: UUID, progress: ConnectionRecoveryProgress? = nil) {
        guard let current = activeSessions[sessionId] else { return }
        if case .unreachable = current.liveness { return }
        updateSession(sessionId) { session in
            session.liveness = .recovering
            if let progress { session.recovery = progress }
        }
    }

    internal func disconnectReason(for connectionId: UUID) -> ConnectionEndReason? {
        disconnectReasons[connectionId]
    }

    internal func wasDisconnectedByUser(_ connectionId: UUID) -> Bool {
        userRequestedDisconnects.contains(connectionId)
    }

    // Every path that ends a session comes through here, so the gate, the pool and the post-disconnect script go with the entry.
    internal func removeSessionEntry(for connectionId: UUID) {
        activeSessions.removeValue(forKey: connectionId)
        TerminalSessions.shared.end(connectionId: connectionId)
        endRecoveryLoop(for: connectionId)
        postDisconnectScripts.fire(for: connectionId)
        MetadataConnectionPool.shared.closeAll(connectionId: connectionId)
        sessionLanes.closeAll(for: connectionId)
        executionPositions.removeValue(forKey: connectionId)
        monitorPingedDrivers.removeValue(forKey: connectionId)
        sessionDriverGate.drain(connectionId: connectionId)
        connectionStatusVersions.removeValue(forKey: connectionId)
        reportedStartupFailures.removeValue(forKey: connectionId)
        forgetVerification(for: connectionId)
        aiAccessApprovals.revoke(connectionId)
        AppEvents.shared.connectionStatusChanged.send(
            ConnectionStatusChange(connectionId: connectionId, status: .disconnected)
        )
    }

    #if DEBUG
    internal func injectSession(_ session: ConnectionSession, for connectionId: UUID) {
        setSession(session, for: connectionId)
        markSessionVerified(connectionId)
    }

    internal func removeSession(for connectionId: UUID) {
        removeSessionEntry(for: connectionId)
    }
    #endif
}

// What the connect-time password prompt did in one dial, so a refusal can ask again and a success can remember it.
internal final class PasswordPromptRecord: @unchecked Sendable {
    @TaskLocal static var current: PasswordPromptRecord?

    let refused: Bool
    // Why the driver did not open an encrypted file, which makes this dial ask for the file's key.
    let fileKeyRefusal: String?
    var asked = false
    var remember = false
    // Where the connection dialed when the prompt asked, the place the password was typed for.
    var destination: String?

    init(refused: Bool, fileKeyRefusal: String? = nil) {
        self.refused = refused
        self.fileKeyRefusal = fileKeyRefusal
    }
}
