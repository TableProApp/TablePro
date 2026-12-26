//
//  MySQLWorkbenchImporter.swift
//  TablePro
//

import AppKit
import Foundation
import os
import TableProImport

// Workbench 8.0 and 26 keep separate stores, and 26 copies the 8.0 connections into its own on first start.
struct MySQLWorkbenchImporter: ForeignAppImporter {
    private static let logger = Logger(subsystem: "com.TablePro", category: "MySQLWorkbenchImporter")
    private static let classicBundleIdentifier = "com.oracle.workbench.MySQLWorkbench"

    private struct Saved {
        let classic: [MySQLWorkbenchConnection]
        let shell: [MySQLWorkbenchConnection]
        let isMissingConnections: Bool
    }

    let id = "mysqlworkbench"
    let displayName = "MySQL Workbench"
    let symbolName = "wrench.and.screwdriver"
    let appBundleIdentifier = "com.oracle.mysqlworkbench"
    let readsPasswordsFromKeychain = true

    var applicationSupportURL: URL = FileManager.default.homeDirectoryForCurrentUser
        .appendingPathComponent("Library/Application Support")

    var resolveAppURL: @Sendable (_ bundleIdentifier: String) -> URL? = {
        NSWorkspace.shared.urlForApplication(withBundleIdentifier: $0)
    }

    var readKeychain: ForeignKeychainRead = ForeignKeychainReader.readPassword

    private var connectionsFileURL: URL {
        applicationSupportURL.appendingPathComponent("MySQL/Workbench/connections.xml")
    }

    private var shellDatabaseURL: URL {
        applicationSupportURL
            .appendingPathComponent("MySQL Workbench/mysqlsh/plugin_data/gui_plugin/mysqlsh_gui_backend.sqlite3")
    }

    var savedQuerySupport: ForeignSavedQuerySupport {
        .unavailable(reason: String(localized: "SQL snippets in MySQL Workbench aren't imported."))
    }

    func installedAppURL() -> URL? {
        resolveAppURL(appBundleIdentifier) ?? resolveAppURL(Self.classicBundleIdentifier)
    }

    func hasDataAtDefaultLocation() -> Bool {
        [connectionsFileURL, shellDatabaseURL].contains { FileManager.default.fileExists(atPath: $0.path) }
    }

    func inventory() throws -> ForeignAppInventory {
        let saved: Saved
        do {
            saved = try readConnections()
        } catch ForeignAppImportError.parseError, ForeignAppImportError.unsupportedFormat {
            throw ForeignAppImportError.unreadableFile(connectionsFileURL)
        }
        return ForeignAppInventory(
            connections: saved.classic.count + saved.shell.count,
            savedQueries: 0,
            keychainPrompts: saved.classic.reduce(0) { $0 + $1.keychainItems.count }
        )
    }

    func collect(_ request: ForeignImportRequest) throws -> CollectedImport {
        guard hasDataAtDefaultLocation() else { throw ForeignAppImportError.fileNotFound(displayName) }
        let saved = try readConnections()

        var records: [ForeignConnectionRecord] = []
        var credentialsAborted = false
        for connection in saved.classic {
            try Task.checkCancellation()
            records.append(record(connection, credentials: request.includePasswords
                ? readCredentials(for: connection, aborted: &credentialsAborted)
                : nil))
        }
        records += saved.shell.map { record($0, credentials: nil) }

        // Workbench 26 leaves its passwords to MySQL Shell, so the review says some were not read.
        let leavesPasswords = request.includePasswords && saved.shell.contains { !$0.settings.username.isEmpty }
        return try ForeignBundleAssembly.collect(
            appName: displayName,
            connections: records,
            savedQueries: [],
            credentialsAborted: credentialsAborted || leavesPasswords,
            connectionsMissing: saved.isMissingConnections
        )
    }

    // MARK: - Private

    // One store that cannot be read is an error only when the other brings nothing.
    private func readConnections() throws -> Saved {
        let classicRead = Result { try readClassicConnections() }
        let shellRead = Result { try readShellStore() }
        try Task.checkCancellation()
        let shellConnections = shellRead.map(\.connections)
        var isMissingConnections = (try? shellRead.get())?.hasSkippedRows ?? false
        for (read, other) in [(classicRead, shellConnections), (shellConnections, classicRead)] {
            guard case .failure(let error) = read else { continue }
            guard let readable = try? other.get(), !readable.isEmpty else { throw error }
            isMissingConnections = true
            Self.logger.warning("One MySQL Workbench store could not be read: \(error.publicLogShape, privacy: .public)")
        }

        var classic = (try? classicRead.get()) ?? []
        // The 8.0 copy is kept, since only it has readable passwords.
        let copies = (try? shellConnections.get()) ?? []
        var unmatched: [MySQLWorkbenchConnection] = []
        for (copy, original) in zip(copies, MySQLWorkbenchConnection.originals(of: copies, in: classic)) {
            if let original {
                classic[original].takeChanges(of: copy)
            } else {
                unmatched.append(copy)
            }
        }
        return Saved(classic: classic, shell: unmatched, isMissingConnections: isMissingConnections)
    }

    private func readClassicConnections() throws -> [MySQLWorkbenchConnection] {
        guard let data = try ForeignAppStoredFile.data(at: connectionsFileURL, read: ForeignAppFile.read) else { return [] }
        return try MySQLWorkbenchConnectionsFile.connections(in: data)
    }

    private func readShellStore() throws -> MySQLWorkbenchShellStore.Contents {
        guard FileManager.default.fileExists(atPath: shellDatabaseURL.path) else { return .init() }
        return try MySQLWorkbenchShellStore.contents(at: shellDatabaseURL)
    }

    private func record(
        _ connection: MySQLWorkbenchConnection,
        credentials: ExportableCredentials?
    ) -> ForeignConnectionRecord {
        ForeignConnectionRecord(
            sourceId: connection.sourceId,
            settings: connection.settings,
            groupPath: connection.groupPath,
            credentials: credentials,
            notes: connection.notes
        )
    }

    private func readCredentials(for connection: MySQLWorkbenchConnection, aborted: inout Bool) -> ExportableCredentials? {
        func read(_ item: MySQLWorkbenchConnection.KeychainItem?) -> String? {
            guard !aborted, let item, !item.account.isEmpty else { return nil }
            switch readKeychain(item.service, item.account) {
            case .found(let value):
                return value
            case .notFound:
                return nil
            case .cancelled:
                aborted = true
                return nil
            }
        }

        let password = read(connection.password)
        let sshPassword = read(connection.sshPassword)
        let keyPassphrase = read(connection.keyPassphrase)
        guard password != nil || sshPassword != nil || keyPassphrase != nil else { return nil }
        return ExportableCredentials(
            password: password,
            sshPassword: sshPassword,
            keyPassphrase: keyPassphrase,
            sslClientKeyPassphrase: nil,
            totpSecret: nil,
            pluginSecureFields: nil
        )
    }
}
