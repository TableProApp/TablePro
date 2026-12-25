//
//  WelcomeViewModel+Sample.swift
//  TablePro
//

import AppKit
import Combine
import Foundation
import os
import TableProPluginKit

@MainActor
internal enum SampleDatabaseLauncher {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "SampleDatabase")

    private static let sampleOpenedCountKey = "com.TablePro.sample.openedCount"
    private static let sampleAutoSelectTable = "Track"

    // Says what the data is; an existing sample keeps the name it was saved with.
    internal static var sampleConnectionName: String {
        String(localized: "Music Store (Sample)")
    }

    internal static func open(
        sampleService: SampleDatabaseService = .shared,
        connectionStorage: ConnectionStorage = .shared,
        onError: @MainActor @escaping (Error) -> Void = defaultErrorHandler
    ) {
        let installedURL: URL
        do {
            try sampleService.installIfNeeded()
            installedURL = sampleService.installedFileURL
        } catch {
            logger.error(
                "Failed to install sample database: \(error.publicLogShape, privacy: .public)"
            )
            onError(error)
            return
        }

        let connection = upsertSampleConnection(
            installedURL: installedURL,
            connectionStorage: connectionStorage
        )
        AppEvents.shared.connectionUpdated.send(connection.id)
        bumpSampleOpenedCounter()
        launchSampleConnection(connection, onError: onError)
    }

    internal static func reset(
        sampleService: SampleDatabaseService = .shared,
        connectionStorage: ConnectionStorage = .shared,
        databaseManager: DatabaseManager = .shared
    ) {
        Task { @MainActor in
            await performReset(
                sampleService: sampleService,
                connectionStorage: connectionStorage,
                databaseManager: databaseManager
            )
        }
    }

    private static func upsertSampleConnection(
        installedURL: URL,
        connectionStorage: ConnectionStorage
    ) -> DatabaseConnection {
        let existing = connectionStorage.loadConnections().first { existing in
            existing.isSample && existing.type == .sqlite
        }

        if let existing {
            if existing.database != installedURL.path {
                var updated = existing
                updated.database = installedURL.path
                connectionStorage.updateConnection(updated, byUser: false)
                return updated
            }
            return existing
        }

        let nextSortOrder = (connectionStorage.loadConnections().map(\.sortOrder).max() ?? -1) + 1
        let connection = DatabaseConnection(
            name: sampleConnectionName,
            host: "",
            port: 0,
            database: installedURL.path,
            username: "",
            type: .sqlite,
            color: .green,
            sortOrder: nextSortOrder,
            localOnly: true,
            isSample: true
        )
        connectionStorage.addConnection(connection)
        return connection
    }

    private static func launchSampleConnection(
        _ connection: DatabaseConnection,
        onError: @MainActor @escaping (Error) -> Void
    ) {
        WindowOpener.shared.closeWelcome()
        Task {
            do {
                try await TabRouter.shared.route(
                    .openTable(
                        connectionId: connection.id,
                        database: nil,
                        schema: nil,
                        table: sampleAutoSelectTable,
                        isView: false
                    )
                )
            } catch is CancellationError {
                WindowOpener.shared.openWelcome()
            } catch {
                logger.error(
                    "Failed to open sample database: \(error.publicLogShape, privacy: .public)"
                )
                handleSampleLaunchFailure(error: error, connectionId: connection.id, onError: onError)
            }
        }
    }

    private static func handleSampleLaunchFailure(
        error: Error,
        connectionId: UUID,
        onError: @MainActor @escaping (Error) -> Void
    ) {
        /// Closes this connection only. The window hosts every open connection, so closing it
        /// would take the rest down over a sample database that failed to open.
        WindowManager.shared.closeWindow(for: connectionId)
        onError(error)
        WindowOpener.shared.openWelcome()
    }

    private static func bumpSampleOpenedCounter() {
        let next = AppStorageEnvironment.shared.defaults.integer(forKey: sampleOpenedCountKey) + 1
        AppStorageEnvironment.shared.defaults.set(next, forKey: sampleOpenedCountKey)
    }

    private static func performReset(
        sampleService: SampleDatabaseService,
        connectionStorage: ConnectionStorage,
        databaseManager: DatabaseManager
    ) async {
        let confirmed = await AlertHelper.confirm(
            title: String(localized: "Reset Sample Database?"),
            message: String(localized: "This discards your edits to the sample database and restores the original copy."),
            confirmButton: String(localized: "Reset Sample"),
            window: NSApp.keyWindow
        )
        guard confirmed else { return }

        let openSampleSessionIds = databaseManager.activeSessions.compactMap { entry -> UUID? in
            entry.value.connection.isSample ? entry.key : nil
        }
        for sessionId in openSampleSessionIds {
            await databaseManager.disconnectSession(sessionId)
        }

        do {
            try sampleService.resetToBundled()
        } catch {
            logger.error("Sample reset failed: \(error.publicLogShape, privacy: .public)")
            AlertHelper.showError(
                error,
                title: String(localized: "Couldn't Reset the Sample"),
                window: NSApp.keyWindow
            )
            return
        }

        let sampleConnection = connectionStorage.loadConnections().first { $0.isSample }
        if let sampleConnection {
            do {
                try await DatabaseManager.shared.ensureConnected(sampleConnection)
                AppEvents.shared.connectionUpdated.send(sampleConnection.id)
            } catch {
                logger.warning(
                    "Reopening sample after reset failed: \(error.publicLogShape, privacy: .public)"
                )
            }
        }
    }

    @MainActor
    private static func defaultErrorHandler(_ error: Error) {
        AlertHelper.showError(
            error,
            title: String(localized: "Couldn't Open the Sample"),
            window: NSApp.keyWindow
        )
    }
}

extension WelcomeViewModel {
    func openSampleDatabase() {
        SampleDatabaseLauncher.open { [weak self] error in
            guard let self else { return }
            self.connectionErrorTitle = String(localized: "Couldn't Open the Sample")
            self.connectionErrorRecovery = nil
            self.connectionError = SSLHandshakeError.formatted(error)
            self.showConnectionError = true
        }
    }
}
