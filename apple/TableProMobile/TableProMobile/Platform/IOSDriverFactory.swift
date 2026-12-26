import Foundation
import os
import TableProConnectionLibrary
import TableProDatabase
import TableProDuckDBCore
import TableProModels
import TableProPluginKit
import TableProQuery
import TableProRedisCore

nonisolated final class IOSDriverFactory: DriverFactory {
    private static let logger = Logger(subsystem: "com.TablePro", category: "IOSDriverFactory")
    // A lookup still waiting after this has failed; each hop would otherwise wait out dnssd's 30-second timeout.
    private static let endpointLookupSeconds = 10

    private let bookmarkStore: FileBookmarkStore
    private let materializer: CertificateMaterializer
    private let localFiles: LocalDatabaseFileLocator
    private let mint: IAMPasswordMint
    private let secureStore: any SecureStore
    // The session configuration of an engine reached over HTTPS, which a test points at its own URLProtocol.
    private let apiSessionConfiguration: @Sendable () -> URLSessionConfiguration
    // Times how long a MySQL kill may reuse the token its session signed in with.
    private let clock: any Clock<Duration>
    private let cnameResolver: any CNAMEResolving

    init(
        bookmarkStore: FileBookmarkStore = FileBookmarkStore(),
        materializer: CertificateMaterializer = CertificateMaterializer(),
        localFiles: LocalDatabaseFileLocator = .live,
        mint: IAMPasswordMint = IAMPasswordMint(),
        secureStore: any SecureStore = KeychainSecureStore(),
        apiSessionConfiguration: @escaping @Sendable () -> URLSessionConfiguration = { .default },
        clock: any Clock<Duration> = ContinuousClock(),
        cnameResolver: any CNAMEResolving = SystemCNAMEResolver()
    ) {
        self.bookmarkStore = bookmarkStore
        self.materializer = materializer
        self.localFiles = localFiles
        self.mint = mint
        self.secureStore = secureStore
        self.apiSessionConfiguration = apiSessionConfiguration
        self.clock = clock
        self.cnameResolver = cnameResolver
    }

    private func sqliteSource(for connection: DatabaseConnection) throws -> LocalDatabaseFileSource {
        try localFiles.existingSource(for: localFiles.location(forStoredPath: connection.database))
    }

    private func duckDBSource(for connection: DatabaseConnection) throws -> LocalDatabaseFileSource {
        let location = localFiles.location(forStoredPath: connection.database)
        switch location {
        case .inMemory, .appFile:
            return try localFiles.existingSource(for: location)
        case .externalFile, .notOnThisDevice:
            // One read, so the bookmark checked is the one followed, whatever a save does meanwhile.
            guard let choice = bookmarkStore.choice(for: connection.id) else {
                return try localFiles.existingSource(for: location)
            }
            // A bookmark for another file asks for the file again: following it opens the wrong one, and passing over it
            // can open the named one, which nobody chose here, through the app's own permissions.
            guard !choice.isForAnotherFile(than: connection.database) else {
                throw LocalDatabaseFileError.unavailable(
                    fileName: (connection.database as NSString).lastPathComponent,
                    reason: .chosenForAnotherFile
                )
            }
            return .securityScoped(try resolve(choice, storedPath: connection.database, for: connection.id))
        }
    }

    private func resolve(_ choice: FileBookmarkStore.Choice, storedPath: String, for connectionId: UUID) throws -> URL {
        var isStale = false
        let url: URL
        do {
            url = try URL(
                resolvingBookmarkData: choice.bookmark, options: [], relativeTo: nil, bookmarkDataIsStale: &isStale
            )
        } catch {
            Self.logger.error("A DuckDB file bookmark no longer resolves: \(error.localizedDescription, privacy: .private)")
            throw LocalDatabaseFileError.unavailable(
                fileName: (storedPath as NSString).lastPathComponent,
                reason: .accessLost
            )
        }
        if isStale {
            refreshBookmark(choice, of: url, storedPath: storedPath, for: connectionId)
        }
        return url
    }

    private func refreshBookmark(
        _ choice: FileBookmarkStore.Choice,
        of url: URL,
        storedPath: String,
        for connectionId: UUID
    ) {
        let didStart = url.startAccessingSecurityScopedResource()
        defer {
            if didStart { url.stopAccessingSecurityScopedResource() }
        }
        do {
            bookmarkStore.refresh(choice, with: try url.bookmarkData(), chosenAs: storedPath, for: connectionId)
        } catch {
            Self.logger.error("Refreshing a stale DuckDB file bookmark failed: \(error.localizedDescription, privacy: .private)")
        }
    }

    func ssl(for connection: DatabaseConnection, serverName: String?) throws -> DriverSSLConfiguration {
        let declared = DriverSSLConfiguration(
            sslEnabled: connection.sslEnabled,
            configuration: connection.sslConfiguration
        )
        var resolved = declared.applying(try materializer.materialize(for: connection.id))
        try CertificatePreflight.validate(resolved)
        if connection.iamSignIn != nil, !resolved.isEnabled {
            // A token is never sent in plaintext. SSL was off, so no certificate belongs to the raised mode.
            resolved = DriverSSLConfiguration(mode: .require)
        } else if connection.iamSignIn != nil, resolved.isPreferred {
            resolved = DriverSSLConfiguration(
                mode: .require,
                caCertificatePath: resolved.caCertificatePath,
                clientCertificatePath: resolved.clientCertificatePath,
                clientKeyPath: resolved.clientKeyPath
            )
        }
        resolved.serverName = serverName
        return resolved
    }

    // RDS takes a token only for the endpoint AWS issued, so a CNAME of the user's own is dialled as that endpoint
    // too: signing it while dialling the CNAME would hand the token to whoever answers the CNAME's next lookup. Not
    // behind SSH, where the server resolves the name and its PermitOpen matches it as typed.
    func resolvingEndpointAlias(for connection: DatabaseConnection) async throws -> DatabaseConnection {
        guard connection.iamSignIn?.isAWS == true,
              IAMSignIn.engine(for: connection.type)?.awsService == .rds,
              !dialsSSHTunnel(for: connection)
        else { return connection }
        let lookup = await AWSEndpointHost.rdsEndpoint(
            behind: connection.host,
            resolver: cnameResolver,
            within: .seconds(connection.connectTimeoutSeconds ?? Self.endpointLookupSeconds)
        )
        try Task.checkCancellation()
        switch lookup {
        case .notFound:
            return connection
        case .failed:
            throw AWSAuthError.endpointLookupFailed(host: connection.host)
        case .found(let endpoint):
            var resolved = connection
            resolved.host = endpoint
            return resolved
        }
    }

    func resolvePassword(
        for connection: DatabaseConnection,
        stored: String?,
        secureStore: any SecureStore
    ) async throws -> String? {
        guard let method = connection.iamSignIn else { return stored }
        return try await mint.password(for: connection, method: method, secureStore: secureStore)
    }

    func createDriver(for connection: DatabaseConnection, password: String?) throws -> any DatabaseDriver {
        try createDriver(for: connection, password: password, preTunnelHost: nil)
    }

    func createDriver(
        for connection: DatabaseConnection,
        password: String?,
        preTunnelHost: String?
    ) throws -> any DatabaseDriver {
        try createDriver(for: connection, password: password, preTunnelHost: preTunnelHost, refreshPassword: nil)
    }

    func createDriver(
        for connection: DatabaseConnection,
        password: String?,
        preTunnelHost: String?,
        refreshPassword: (@Sendable () async throws -> String?)?
    ) throws -> any DatabaseDriver {
        switch connection.type {
        case .sqlite where connection.isSample:
            return SQLiteBackedDriver(
                source: .file(try SampleDatabaseInstaller.live.installIfNeeded()),
                busyTimeoutSeconds: connection.queryTimeoutSeconds
            )
        case .sqlite:
            return SQLiteBackedDriver(
                source: try sqliteSource(for: connection),
                busyTimeoutSeconds: connection.queryTimeoutSeconds,
                encryptionKey: password ?? ""
            )
        case .duckdb:
            // Before the file is resolved: the driver here opens any file in Local mode, whatever mode the record names.
            if let refusal = Self.duckDBModeRefusal(for: connection) {
                throw refusal
            }
            return DuckDBBackedDriver(
                source: try duckDBSource(for: connection),
                allowsFileAccess: connection.allowsDuckDBFileAccess
            )
        case .mysql, .mariadb, .tidb, .oceanbase:
            guard connection.macSocketPath == nil else {
                throw ConnectionError.localSocketNotSupported
            }
            return MySQLDriver(
                host: connection.host,
                port: connection.port,
                user: connection.username,
                password: password ?? "",
                database: connection.database,
                ssl: try ssl(for: connection, serverName: preTunnelHost),
                databaseType: connection.type,
                connectionEncoding: MySQLConnectionEncoding(additionalFields: connection.additionalFields),
                signsInWithToken: connection.iamSignIn != nil,
                queryTimeoutSeconds: connection.queryTimeoutSeconds,
                // Only a token expires; a password session signs in again with the password it has.
                refreshPassword: connection.iamSignIn == nil ? nil : refreshPassword,
                clock: clock
            )
        case .postgresql, .redshift:
            guard connection.macSocketPath == nil else {
                throw ConnectionError.localSocketNotSupported
            }
            return PostgreSQLDriver(
                host: connection.host,
                port: connection.port,
                user: connection.username,
                password: password ?? "",
                database: connection.database,
                ssl: try ssl(for: connection, serverName: preTunnelHost),
                databaseType: connection.type,
                queryTimeoutSeconds: connection.queryTimeoutSeconds
            )
        case .redis:
            let dbIndex = RedisDatabaseIndex.resolve(
                additionalFields: connection.additionalFields,
                database: connection.database
            )
            return RedisDriver(
                host: connection.host,
                port: connection.port,
                username: connection.username,
                password: password,
                database: dbIndex,
                ssl: try ssl(for: connection, serverName: preTunnelHost)
            )
        case .mssql:
            return MSSQLDriver(connection: connection, password: password)
        case .oracle:
            // The stored mode as it is: this device keeps no certificate file for Oracle, and the form shows none.
            let ssl = DriverSSLConfiguration(sslEnabled: connection.sslEnabled, configuration: connection.sslConfiguration)
            return OracleBackedDriver(
                oracle: OraclePluginDriver(config: pluginConfig(
                    for: connection, password: password, ssl: ssl, preTunnelHost: preTunnelHost
                )),
                dialedHosts: [connection.host],
                queryTimeoutSeconds: connection.queryTimeoutSeconds
            )
        case .clickhouse:
            return PluginRowWritingDriver(
                plugin: ClickHousePluginDriver(config: pluginConfig(
                    for: connection,
                    password: password,
                    ssl: try ssl(for: connection, serverName: preTunnelHost),
                    preTunnelHost: preTunnelHost
                )),
                dialedHosts: [connection.host],
                queryTimeoutSeconds: connection.queryTimeoutSeconds,
                rowIdentity: .everyColumn,
                readsOnly: { !SQLWriteClassifier.isWriteQuery($0, databaseType: .clickhouse) }
            )
        case .mongodb:
            let tls = try MongoDBDialPlan.ssl(try ssl(for: connection, serverName: preTunnelHost))
            let config = pluginConfig(
                for: connection,
                password: password,
                ssl: tls,
                preTunnelHost: preTunnelHost,
                fields: MongoDBDialPlan.addingKeychainSecrets(
                    to: try MongoDBDialPlan.additionalFields(of: connection, preTunnelHost: preTunnelHost),
                    of: connection,
                    in: secureStore
                )
            )
            return MongoDBBackedDriver(
                mongo: MongoDBPluginDriver(config: config),
                dialedHosts: preTunnelHost == nil ? MongoDBDialPlan.seedHosts(of: connection) : [connection.host],
                queryTimeoutSeconds: connection.queryTimeoutSeconds
            )
        case .cloudflareD1:
            return CloudflareD1BackedDriver(
                d1: CloudflareD1PluginDriver(
                    config: pluginConfig(for: connection, password: password, ssl: .disabled, preTunnelHost: nil),
                    sessionConfiguration: apiSessionConfiguration()
                ),
                queryTimeoutSeconds: connection.queryTimeoutSeconds
            )
        default:
            throw ConnectionError.driverNotFound(connection.type.rawValue)
        }
    }

    static let supportedTypeList: [DatabaseType] = [
        .sqlite, .duckdb, .mysql, .mariadb, .tidb, .oceanbase, .postgresql, .redshift, .redis, .mssql, .oracle,
        .clickhouse, .mongodb, .cloudflareD1
    ]

    // A plugin reads the server behind a tunnel from its fields; one stored or imported there never stands in for it.
    func pluginConfig(
        for connection: DatabaseConnection,
        password: String?,
        ssl: DriverSSLConfiguration,
        preTunnelHost: String?,
        fields: [String: String]? = nil
    ) -> DriverConnectionConfig {
        var fields = fields ?? connection.additionalFields
        fields[DatabaseConnection.preTunnelHostKey] = preTunnelHost
        return DriverConnectionConfig(
            host: connection.host,
            port: connection.port,
            username: connection.username,
            password: password ?? "",
            database: connection.database,
            ssl: ssl.pluginConfiguration,
            additionalFields: fields
        )
    }

    // SQL Server here checks no certificate and Oracle reads no CA file, so those verify modes would skip the check.
    static func supportedSSLModes(for type: DatabaseType) -> [SSLModeChoice] {
        switch type {
        case .mssql: [.disable, .preferred, .require]
        case .oracle: [.disable, .preferred, .require, .verifyFull]
        default: [.disable, .preferred, .require, .verifyCa, .verifyFull]
        }
    }

    static func refusal(for connection: DatabaseConnection) -> ConnectionError? {
        guard supportedTypeList.contains(connection.type) else {
            return .driverNotFound(connection.type.mobileDisplayName)
        }
        guard connection.macSocketPath == nil else { return .localSocketNotSupported }
        guard !KerberosAuthFields.isSelected(in: connection.additionalFields) else { return .kerberosNotSupported }
        if let refusal = duckDBModeRefusal(for: connection) { return refusal }
        guard !connection.forwardNeedsInstancePort else { return .instancePortUnknownOverSSH }
        let sslMode = storedSSLMode(of: connection)
        // A file engine dials nothing, and an API engine always reaches its API over HTTPS: neither reads the SSL mode.
        guard !connection.type.dialsServer || supportedSSLModes(for: connection.type).contains(sslMode) else {
            return .sslModeNotSupported(mode: displayName(of: sslMode), typeName: connection.type.mobileDisplayName)
        }
        return nil
    }

    // Only Local opens here. Remote and MotherDuck reach a server the Mac dials, and a mode a newer build wrote names
    // nothing this one can open; any of them would otherwise open the file the record still holds.
    static func duckDBModeRefusal(for connection: DatabaseConnection) -> ConnectionError? {
        guard connection.type == .duckdb else { return nil }
        let stored = connection.additionalFields[DuckDBConnectionMode.fieldId]
        guard DuckDBConnectionMode(fieldValue: stored) != .local else { return nil }
        let options = DuckDBPlugin.additionalConnectionFields.first { $0.id == DuckDBConnectionMode.fieldId }
            .flatMap { field -> [ConnectionField.DropdownOption]? in
                guard case .dropdown(let options) = field.fieldType else { return nil }
                return options
            } ?? []
        let shown = options.first { $0.value == stored }?.label ?? stored ?? ""
        return .connectionTypeNotSupported(shown)
    }

    private static func storedSSLMode(of connection: DatabaseConnection) -> SSLModeChoice {
        connection.sslConfiguration.map { SSLModeChoice($0) } ?? (connection.sslEnabled ? .require : .disable)
    }

    private static func displayName(of mode: SSLModeChoice) -> String {
        switch mode {
        case .disable: String(localized: "Disabled")
        case .preferred: String(localized: "Preferred")
        case .require: String(localized: "sslMode.required", defaultValue: "Required", comment: "An SSL or encryption mode")
        case .verifyCa: String(localized: "Verify CA")
        case .verifyFull: String(localized: "Verify Identity")
        }
    }

    func refusal(for connection: DatabaseConnection) -> ConnectionError? {
        Self.refusal(for: connection)
    }

    // An older form kept the tunnel of a server type switched to a file, and a D1 record can carry one from the Mac.
    func dialsSSHTunnel(for connection: DatabaseConnection) -> Bool {
        connection.sshEnabled && connection.type.dialsServer
    }

    // A second SQLite reader can make the user's COMMIT fail with SQLITE_BUSY, and DuckDB opens a file once per process.
    func opensCatalogConnections(for connection: DatabaseConnection) -> Bool {
        switch connection.type {
        case .mysql, .mariadb, .tidb, .oceanbase, .postgresql, .redshift, .mssql, .oracle:
            true
        default:
            false
        }
    }

    // MySQL: a server started with autocommit off would hold these reads in a transaction that never ends.
    // SQL Server: a catalog view read waits on the user's uncommitted DDL, so it gives up and keeps the cache.
    func prepareCatalogDriver(_ driver: any DatabaseDriver, for connection: DatabaseConnection) async throws {
        switch connection.type {
        case .mysql, .mariadb, .tidb, .oceanbase:
            _ = try await driver.execute(query: "SET autocommit = 1")
        case .mssql:
            _ = try await driver.execute(query: "SET LOCK_TIMEOUT 2000")
        default:
            break
        }
    }

    func supportedTypes() -> [DatabaseType] {
        Self.supportedTypeList
    }
}
