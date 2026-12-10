import Foundation
import TableProConnectionLibrary
import TableProDatabase
import TableProImport
import TableProModels

nonisolated enum IOSConnectionExportError: LocalizedError, Equatable {
    case savedQueriesUnreadable

    var errorDescription: String? {
        switch self {
        case .savedQueriesUnreadable:
            String(localized: "The saved queries could not be read. Nothing was exported.")
        }
    }
}

@MainActor
enum IOSConnectionExportService {
    static func exportData(
        connections: [DatabaseConnection],
        appState: AppState,
        includeCredentials: Bool,
        includeSavedQueries: Bool = true,
        includeGlobalSavedQueries: Bool = false,
        passphrase: String?
    ) async throws -> Data {
        var savedQueries: SavedQueryContents?
        if includeSavedQueries {
            guard let readable = readableSavedQueries(in: appState) else {
                throw IOSConnectionExportError.savedQueriesUnreadable
            }
            savedQueries = readable
        }
        let bundle = try BundleExportAssembler.assemble(
            exportInput(connections, appState: appState, includeCredentials: includeCredentials, savedQueries: savedQueries),
            options: BundleExportOptions(
                includesCredentials: includeCredentials,
                includesSavedQueries: includeSavedQueries,
                includesGlobalSavedQueries: includeSavedQueries && includeGlobalSavedQueries
            ),
            appVersion: Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "unknown"
        )
        return try await ConnectionBundleCodec.encode(bundle, passphrase: includeCredentials ? passphrase ?? "" : "")
    }

    // Nil when the saved queries cannot be read, which is not the same as having none.
    static func savedQueryCounts(for connections: [DatabaseConnection], appState: AppState) -> SavedQueryCounts? {
        guard let readable = readableSavedQueries(in: appState) else { return nil }
        return BundleExportAssembler.savedQueryCounts(
            exportInput(connections, appState: appState, includeCredentials: false, savedQueries: readable)
        )
    }

    static func suggestedFilename(for connections: [DatabaseConnection]) -> String {
        if connections.count == 1, let only = connections.first {
            let base = only.name.isEmpty ? only.host : only.name
            return "\(sanitizedFilename(base)).tablepro"
        }
        return "TablePro Connections.tablepro"
    }

    // An export keeps how the row signs in, for the receiving device to ask about. Replace compares without it,
    // since an import never keeps it.
    static func portableSettings(for connection: DatabaseConnection, keepingLocalCredentials: Bool) -> ExportableConnection {
        ExportableConnection(
            name: connection.name,
            host: connection.host,
            port: connection.port,
            database: connection.database,
            username: connection.username,
            type: connection.type.rawValue,
            sshConfig: portableSSH(connection),
            sslConfig: portableSSL(connection),
            color: connection.color == .none ? nil : connection.color.rawValue,
            iconName: LibrarySymbolCatalog.normalizedName(connection.iconName),
            safeModeLevel: connection.safeModeLevel == .off ? nil : connection.safeModeLevel.wireValue,
            connectTimeoutSeconds: connection.connectTimeoutSeconds,
            queryTimeoutSeconds: connection.queryTimeoutSeconds.flatMap {
                DatabaseConnection.queryTimeoutSecondsRange.contains($0) ? $0 : nil
            },
            additionalFields: portableAdditionalFields(connection, keepingLocalCredentials: keepingLocalCredentials)
        )
    }

    private static func readableSavedQueries(in appState: AppState) -> SavedQueryContents? {
        appState.savedQueries.status == .ready ? appState.savedQueries.contents : nil
    }

    private static func exportInput(
        _ connections: [DatabaseConnection],
        appState: AppState,
        includeCredentials: Bool,
        savedQueries: SavedQueryContents?
    ) -> BundleExportInput {
        BundleExportInput(
            connections: connections.map { connection in
                BundleExportInput.Connection(
                    id: connection.id,
                    settings: portableSettings(for: connection, keepingLocalCredentials: true),
                    groupId: connection.groupId,
                    tagIds: connection.tagIds,
                    credentials: includeCredentials ? credentials(of: connection, in: appState.secureStore) : nil,
                    projectId: connection.projectId
                )
            },
            groups: appState.groups.map {
                BundleExportInput.Group(
                    id: $0.id,
                    name: $0.name,
                    color: portableColor($0.color),
                    iconName: LibrarySymbolCatalog.normalizedName($0.iconName),
                    parentId: $0.parentId,
                    projectId: $0.projectId
                )
            },
            tags: appState.tags.map {
                BundleExportInput.Tag(id: $0.id, name: $0.name, color: portableColor($0.color))
            },
            queryFolders: (savedQueries?.folders ?? []).map {
                BundleExportInput.QueryFolder(id: $0.id, name: $0.name, parentId: $0.parentId, connectionId: $0.connectionId)
            },
            savedQueries: (savedQueries?.queries ?? []).map {
                BundleExportInput.SavedQuery(
                    id: $0.id,
                    name: $0.name,
                    sql: $0.query,
                    keyword: $0.keyword,
                    folderId: $0.folderId,
                    connectionId: $0.connectionId
                )
            },
            projects: appState.projects.map {
                BundleExportInput.Project(
                    id: $0.id,
                    name: $0.name,
                    color: portableColor($0.color),
                    iconName: LibrarySymbolCatalog.normalizedName($0.iconName)
                )
            }
        )
    }

    // The tunnel's secrets are the ones it signs in with, a linked SSH profile's included.
    private static func credentials(of connection: DatabaseConnection, in store: any SecureStore) -> ExportableCredentials? {
        let password = secret(.password, of: connection.id, in: store)
        let tunnel = SSHTunnelCredentials(connectionId: connection.id, sshProfileId: connection.sshProfileId, secureStore: store)
        let sshPassword = tunnel.password
        let keyPassphrase = tunnel.keyPassphrase
        let totpSecret = tunnel.totpSecret
        guard password != nil || sshPassword != nil || keyPassphrase != nil || totpSecret != nil else { return nil }
        return ExportableCredentials(
            password: password,
            sshPassword: sshPassword,
            keyPassphrase: keyPassphrase,
            sslClientKeyPassphrase: nil,
            totpSecret: totpSecret,
            pluginSecureFields: nil
        )
    }

    private static func secret(_ kind: ConnectionSecretKind, of connectionId: UUID, in store: any SecureStore) -> String? {
        (try? store.retrieve(forKey: kind.account(for: connectionId))) ?? nil
    }

    private static func portableColor(_ color: ConnectionColor) -> String? {
        color == .none ? nil : color.rawValue
    }

    private static func portableAdditionalFields(
        _ connection: DatabaseConnection,
        keepingLocalCredentials: Bool
    ) -> [String: String]? {
        var fields = connection.additionalFields
        fields.removeValue(forKey: DatabaseConnection.connectTimeoutSecondsKey)
        fields.removeValue(forKey: DatabaseConnection.queryTimeoutSecondsKey)
        return ExportableConnection.shareableAdditionalFields(fields, keepingLocalCredentials: keepingLocalCredentials)
    }

    private static func portableSSH(_ connection: DatabaseConnection) -> ExportableSSHConfig? {
        guard connection.sshEnabled, let ssh = connection.sshConfiguration else { return nil }
        let jumpHosts: [ExportableJumpHost]? = ssh.jumpHosts.isEmpty ? nil : ssh.jumpHosts.map {
            ExportableJumpHost(
                host: $0.host,
                port: $0.port,
                username: $0.username,
                authMethod: $0.macAuthMethod.rawValue,
                privateKeyPath: $0.macPrivateKeyPath
            )
        }
        return ExportableSSHConfig(
            enabled: true,
            host: ssh.host,
            port: ssh.port,
            username: ssh.username,
            authMethod: ssh.authMethod.rawValue,
            privateKeyPath: PathPortability.contractHome(ssh.privateKeyPath ?? ""),
            agentSocketPath: PathPortability.contractHome(ssh.macAgentSocketPath ?? ""),
            jumpHosts: jumpHosts,
            totpMode: ssh.totpMode.flatMap { $0 == "none" ? nil : $0 },
            totpAlgorithm: ssh.totpAlgorithm.flatMap { $0 == "SHA1" ? nil : $0 },
            totpDigits: ssh.totpDigits.flatMap { $0 == 6 ? nil : $0 },
            totpPeriod: ssh.totpPeriod.flatMap { $0 == 30 ? nil : $0 },
            remoteFilePath: ssh.macRemoteFilePath.flatMap { $0.isEmpty ? nil : $0 },
            remoteFileAccess: ssh.macRemoteFileAccess.flatMap { $0 == "readOnlyCopy" ? nil : $0 }
        )
    }

    private static func portableSSL(_ connection: DatabaseConnection) -> ExportableSSLConfig? {
        guard connection.sslEnabled, let ssl = connection.sslConfiguration, ssl.mode != .disable else { return nil }
        return ExportableSSLConfig(
            mode: (ssl.isMacPreferred ? PortableSSLMode.preferred : ssl.mode.portableMode).rawValue,
            caCertificatePath: PathPortability.contractHome(ssl.caCertificatePath ?? ""),
            clientCertificatePath: PathPortability.contractHome(ssl.clientCertificatePath ?? ""),
            clientKeyPath: PathPortability.contractHome(ssl.clientKeyPath ?? "")
        )
    }

    private static func sanitizedFilename(_ name: String) -> String {
        let invalid = CharacterSet(charactersIn: "/\\:?%*|\"<>")
        let cleaned = name.components(separatedBy: invalid).joined(separator: "-")
        return cleaned.isEmpty ? "Connection" : cleaned
    }
}

internal extension SSLConfiguration.SSLMode {
    var portableMode: PortableSSLMode {
        switch self {
        case .disable: .disabled
        case .require: .required
        case .verifyCa: .verifyCA
        case .verifyFull: .verifyIdentity
        }
    }
}
