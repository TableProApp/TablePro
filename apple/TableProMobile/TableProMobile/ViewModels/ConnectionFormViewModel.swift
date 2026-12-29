import Foundation
import os
import TableProConnectionLibrary
import TableProDatabase
import TableProDuckDBCore
import TableProLogRedaction
import TableProModels
import TableProPluginKit
import TableProSSHTransport

@MainActor
@Observable
final class ConnectionFormViewModel {
    enum KeyInputMode: String, CaseIterable {
        case file = "Import File"
        case paste = "Paste Key"

        var displayName: LocalizedStringResource {
            switch self {
            case .file: LocalizedStringResource("Import File")
            case .paste: LocalizedStringResource("Paste Key")
            }
        }
    }

    struct TestResult: Sendable {
        let success: Bool
        let message: String
        let recovery: String?
        var suggestedOracleMode: OracleConnectionOptions.IdentifierMode?
        var serverVersion: String?
        var localNetwork: LocalNetworkIssue?
    }

    nonisolated enum PendingDatabaseFile: Equatable, Sendable {
        case documentsFile
        case newDocumentsFile(URL)
        case bookmarked(Data)
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "ConnectionFormViewModel")

    // Form fields
    var name = ""
    var type: DatabaseType = .mysql {
        didSet { onTypeChange(from: oldValue) }
    }
    var host = ""
    var port = "3306"
    var username = ""
    var password = ""
    var database = "" {
        didSet {
            // Access is given to one file, and two spellings of é can be two.
            if !database.utf8.elementsEqual(oldValue.utf8) { duckDBAllowsFileAccess = false }
        }
    }
    var sslEnabled = false
    var sslMode: SSLModeChoice = .disable
    var mssqlSSLMode: SSLModeChoice = .disable
    @ObservationIgnored private(set) var storedMSSQLVerifyMode: SSLModeChoice?
    var oracleSSLMode: SSLModeChoice = .disable

    // Client certificates
    var certificateSummaries: [CertificateRole: String] = [:]
    var certificateError: String?
    var pastedCertificate = ""
    var pkcs12Password = ""
    var pendingCertificates: [CertificateRole: String] = [:]
    var removedCertificates: Set<CertificateRole> = []
    var storedCertificateRoles: Set<CertificateRole> = []
    @ObservationIgnored var pendingPKCS12: Data?
    @ObservationIgnored let certificateStore: any CertificateMaterialStoring
    var oracleConnectionType: OracleConnectionOptions.IdentifierMode = .service
    var oracleServiceName = ""
    var oracleSID = ""
    var oracleRole: OracleConnectionOptions.Role = .normal
    var oracleNetworkEncryption: OracleConnectionOptions.NetworkEncryption = .accepted
    var mongoHosts = ""
    var mongoAuthSource = ""
    var mongoAuthMechanism = ""
    var mongoReplicaSet = ""
    var mongoUsesSRV = false
    var cloudflareAccountId = ""
    var iam = ConnectionIAMFormState()

    // Organization
    var groupId: UUID?
    var tagIds: [UUID] = []
    var environment: ConnectionEnvironment = .none
    var iconName: String?
    var safeModeLevel: SafeModeLevel = .off

    // SSH
    var sshEnabled = false {
        didSet { onSSHEnabledChange(from: oldValue) }
    }
    var sshHost = ""
    var sshPort = ""
    var sshUsername = ""
    var sshPassword = ""
    var sshAuthMethod: SSHConfiguration.SSHAuthMethod = .password
    var sshKeyPath = ""
    var sshKeyContent = ""
    var sshKeyPassphrase = ""
    var sshKeyInputMode: KeyInputMode = .file

    // Two-factor sign-in, in the Mac's settings
    var totpMode: TOTPMode = .none
    var totpSecret = ""
    var totpAlgorithm: TOTPAlgorithm = .sha1
    var totpDigits = 6
    var totpPeriod = 30

    // Jump hosts
    var jumpHosts: [JumpHostDraft] = []
    // Hops only the Mac's ~/.ssh/config names, from the route it published. Host fields are the Mac's.
    var routeHops: [JumpHostDraft] = []
    var jumpHostKeyFileErrors: [UUID: String] = [:]
    private(set) var jumpHostCredentialsUnreadable = false

    // File picker output
    var selectedFileURL: URL?
    var newDatabaseName = ""
    var duckDBAllowsFileAccess = false
    var duckDBInMemory = false {
        didSet { onDuckDBInMemoryChange() }
    }
    private(set) var pendingFile: PendingDatabaseFile?
    private(set) var fileError: String?
    private(set) var sshKeyFileError: String?

    // Async state
    private(set) var isTesting = false

    /// Test Connection asks its own questions, shown from the form sheet that started it.
    let prompts = ConnectionPromptQueue()
    private(set) var isSaving = false
    private(set) var testResult: TestResult?
    private(set) var credentialError: String?
    private(set) var saveFailure: LibraryWriteFailure?

    @ObservationIgnored let existingConnection: DatabaseConnection?
    @ObservationIgnored let connectionId: UUID
    @ObservationIgnored private var bookmarkIsForAnotherFile = false
    @ObservationIgnored private var createdFileURL: URL?
    @ObservationIgnored private var addedNewConnection = false
    @ObservationIgnored private var hostIsTunnelDefault = false
    @ObservationIgnored private var loadedStoredCredentials = false
    @ObservationIgnored private var sshProfileSecrets: [String: String] = [:]
    @ObservationIgnored private var driverSecrets: [ConnectionSecretKind: String] = [:]
    private(set) var baseline: ConnectionFormSnapshot?
    private(set) var storedSecrets = ConnectionFormSecrets()
    private let localFiles: LocalDatabaseFileLocator
    private let fileCreator: any LocalDatabaseFileCreating
    private let bookmarkStore: FileBookmarkStore

    init(
        editing: DatabaseConnection? = nil,
        localFiles: LocalDatabaseFileLocator = .live,
        fileCreator: any LocalDatabaseFileCreating = DriverDatabaseFileCreator(),
        bookmarkStore: FileBookmarkStore = FileBookmarkStore(),
        certificateStore: any CertificateMaterialStoring = CertificateMaterialStore()
    ) {
        self.existingConnection = editing
        self.connectionId = editing?.id ?? UUID()
        self.localFiles = localFiles
        self.fileCreator = fileCreator
        self.bookmarkStore = bookmarkStore
        self.certificateStore = certificateStore
        defer { baseline = snapshot }
        guard let conn = editing else {
            safeModeLevel = AppPreferences.defaultSafeMode
            return
        }
        name = conn.name
        type = conn.type
        host = conn.host
        port = String(conn.port)
        username = conn.username
        database = conn.database
        sslEnabled = conn.sslEnabled
        let storedMode = conn.sslConfiguration.map { SSLModeChoice($0) } ?? (conn.sslEnabled ? .require : .disable)
        // A verify mode stays as stored: the driver refuses it, where turning it into Required would skip the check.
        mssqlSSLMode = storedMode
        storedMSSQLVerifyMode = (storedMode == .verifyCa || storedMode == .verifyFull) ? storedMode : nil
        oracleSSLMode = storedMode
        sslMode = storedMode
        oracleConnectionType = OracleConnectionOptions.identifierMode(from: conn.additionalFields)
        oracleServiceName = conn.additionalFields[OracleConnectionOptions.AdditionalFieldKey.serviceName] ?? ""
        oracleSID = conn.additionalFields[OracleConnectionOptions.AdditionalFieldKey.sid] ?? ""
        oracleRole = OracleConnectionOptions.role(from: conn.additionalFields)
        oracleNetworkEncryption = OracleConnectionOptions.networkEncryption(from: conn.additionalFields)
        mongoHosts = Self.mongoHosts(of: conn)
        mongoAuthSource = conn.additionalFields[MongoDBDialPlan.authSourceField] ?? ""
        mongoAuthMechanism = conn.additionalFields[MongoDBDialPlan.authMechanismField] ?? ""
        mongoReplicaSet = conn.additionalFields[MongoDBDialPlan.replicaSetField] ?? ""
        mongoUsesSRV = conn.additionalFields[MongoDBDialPlan.srvField] == "true"
        cloudflareAccountId = conn.additionalFields[CloudflareD1Plugin.accountIdFieldId] ?? ""
        iam = ConnectionIAMFormState(connection: conn)
        // The SSH section is hidden for an engine dialed some other way, where a synced tunnel could not be turned off.
        sshEnabled = conn.sshEnabled && hasNetworkTransport
        groupId = conn.groupId
        tagIds = conn.tagIds
        environment = ConnectionEnvironment.stored(in: conn.additionalFields)
        iconName = conn.iconName
        safeModeLevel = conn.safeModeLevel
        if let ssh = conn.sshConfiguration {
            sshHost = ssh.host
            sshPort = ssh.port.map(String.init) ?? ""
            sshUsername = ssh.username
            sshAuthMethod = ssh.authMethod.onDevice
            sshKeyPath = ssh.privateKeyPath ?? ""
            if sshAuthMethod == .privateKey, sshKeyPath.isEmpty {
                sshKeyInputMode = .paste
            }
            jumpHosts = ssh.jumpHosts.map(JumpHostDraft.init(hop:))
            totpMode = ssh.totpMode.flatMap(TOTPMode.init(rawValue:)) ?? .none
            totpAlgorithm = ssh.totpAlgorithm.flatMap(TOTPAlgorithm.init(rawValue:)) ?? .sha1
            totpDigits = ssh.totpDigits ?? 6
            totpPeriod = ssh.totpPeriod ?? 30
            let typedHopIds = Set(ssh.jumpHosts.map(\.id))
            routeHops = (conn.sshRoute?.hops ?? [])
                .filter { !typedHopIds.contains($0.id) }
                .map(JumpHostDraft.init(routeHop:))
        }
        hydrateDatabaseFile(from: conn)
    }

    private func hydrateDatabaseFile(from connection: DatabaseConnection) {
        guard connection.type.isLocalFile else { return }
        let location = localFiles.location(forStoredPath: connection.database)
        guard location != .inMemory else {
            if connection.type == .duckdb {
                duckDBInMemory = true
            }
            return
        }
        guard !connection.database.isEmpty else { return }
        selectedFileURL = location.fileURL ?? URL(fileURLWithPath: connection.database)
        guard connection.type == .duckdb else { return }
        switch location {
        case .inMemory, .appFile:
            break
        case .externalFile, .notOnThisDevice:
            bookmarkIsForAnotherFile = bookmarkStore.isForAnotherFile(than: connection.database, for: connection.id)
        }
        duckDBAllowsFileAccess = connection.allowsDuckDBFileAccess && !bookmarkIsForAnotherFile
    }

    // MARK: - Computed

    var canSave: Bool {
        if type == .sqlite {
            return !database.isEmpty
        }
        if type == .duckdb {
            return duckDBConnectionTypeRefusal != nil || duckDBInMemory || !database.isEmpty
        }
        if type == .mongodb {
            return mongoHostsIssue == nil && !hasJumpHostWithoutHost
        }
        // No token check: an edit keeps the stored token when the field is left empty.
        if type == .cloudflareD1 {
            return !trimmedCloudflareAccountId.isEmpty && !database.isEmpty
        }
        return !host.isEmpty && !hasJumpHostWithoutHost
    }

    // The plugin declares the field, so iOS shows the label the Mac shows.
    static let cloudflareAccountIdLabel: String = {
        let field = CloudflareD1Plugin.additionalConnectionFields.first { $0.id == CloudflareD1Plugin.accountIdFieldId }
        return field?.label ?? String(localized: "Account ID")
    }()

    var cloudflareD1Credentials: CloudflareD1Credentials {
        CloudflareD1Credentials(accountId: trimmedCloudflareAccountId, apiToken: password)
    }

    // A pasted Account ID often carries a trailing newline.
    private var trimmedCloudflareAccountId: String {
        cloudflareAccountId.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    // The Mac's MongoDB form keeps the seed list in place of Host and Port, and stores its first entry there too.
    static func mongoHosts(of connection: DatabaseConnection) -> String {
        if let listed = connection.additionalFields[MongoDBDialPlan.hostsField], !listed.isEmpty { return listed }
        guard !connection.host.isEmpty else { return "" }
        let port = connection.port > 0 ? connection.port : Self.mongoDefaultPort
        return HostListEndpoint(host: connection.host, port: port).entry
    }

    private static let mongoDefaultPort = 27_017

    private var mongoEndpoints: [HostListEndpoint] {
        HostListEndpoint.parseList(mongoHosts, defaultPort: Self.mongoDefaultPort)
    }

    var mongoHostsIssue: String? {
        let entries = mongoHosts.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        if entries.isEmpty { return String(localized: "Enter at least one host.") }
        guard let invalid = entries.first(where: { HostListEndpoint.parse($0, defaultPort: Self.mongoDefaultPort) == nil })
        else { return nil }
        return String(format: String(localized: "“%@” is not a host or host:port"), invalid)
    }

    var isFileBased: Bool {
        type.isLocalFile
    }

    // A Remote or MotherDuck connection from the Mac: the form shows no file, so a save keeps the one it holds.
    var duckDBConnectionTypeRefusal: ConnectionError? {
        guard type == .duckdb, isEditing else { return nil }
        return IOSDriverFactory.duckDBModeRefusal(for: buildConnection())
    }

    // Access is given to the file the connection names, so there has to be one, and the bookmark has to be for it.
    var canAllowDuckDBFileAccess: Bool {
        var fields = existingConnection?.additionalFields ?? [:]
        // As the save writes them: retyping the record drops a mode left from its earlier DuckDB life.
        if existingConnection?.type != type {
            fields[DuckDBConnectionMode.fieldId] = nil
        }
        guard !duckDBInMemory, FileBoundGrant.duckDBFileAccess.databaseFile(database, fields: fields) != nil else {
            return false
        }
        return pendingFile != nil || !bookmarkIsForAnotherFile
    }

    // Host, port, SSL and SSH exist only for an engine the app dials over the network.
    var hasNetworkTransport: Bool {
        type.dialsServer
    }

    var isEditing: Bool { existingConnection != nil }

    var pastedPrivateKey: String? {
        guard sshEnabled, sshAuthMethod.onDevice == .privateKey, sshKeyInputMode == .paste,
              !sshKeyContent.isEmpty else { return nil }
        return sshKeyContent
    }

    // A Mac SSH profile owns its two-factor settings, as it owns the server.
    var offersTwoFactor: Bool {
        sshAuthMethod != .none && !sshFollowsMacProfile
    }

    var sshAuthMethodNote: String? {
        switch sshAuthMethod {
        case .privateKey where existingConnection?.sshConfiguration?.authMethod == .sshAgent:
            String(localized: "Set to SSH Agent on the Mac. iPhone and iPad sign in with a private key.")
        default:
            nil
        }
    }

    var edits: ConnectionFormEdits {
        // An API-only engine has no server: the hidden Host, Port and Username fields keep what the
        // last type left in them, and a record that stored them would show and match on them.
        let isAPIOnly = type.connectionMode == .apiOnly
        let primary = type == .mongodb ? mongoEndpoints.first : nil
        let dialedHost = isAPIOnly ? "" : (primary?.host ?? self.host)
        return ConnectionFormEdits(
            name: name.isEmpty ? defaultName(dialedHost: dialedHost, isAPIOnly: isAPIOnly) : name,
            type: type,
            host: dialedHost,
            port: isAPIOnly ? 0 : (primary?.port ?? Int(port) ?? Int(type.defaultPort) ?? 0),
            username: isAPIOnly ? "" : username,
            database: database,
            groupId: groupId,
            tagIds: tagIds,
            environment: environment,
            iconName: LibrarySymbolCatalog.normalizedName(iconName),
            safeModeLevel: safeModeLevel,
            sslMode: effectiveSSLMode,
            sshTunnel: sshTunnel,
            oracle: oracleOptions,
            mongo: mongoOptions,
            iam: iamOptions,
            cloudflareD1: cloudflareD1Options,
            duckDBAllowsFileAccess: type == .duckdb && canAllowDuckDBFileAccess ? duckDBAllowsFileAccess : nil,
            pickedFile: isFileBased ? pendingFile : nil
        )
    }

    private func defaultName(dialedHost: String, isAPIOnly: Bool) -> String {
        if let fileName = selectedFileURL?.lastPathComponent { return fileName }
        if duckDBInMemory { return String(localized: "In-Memory Database") }
        return isAPIOnly ? database : dialedHost
    }

    var offersOracleVerifyCa: Bool {
        existingConnection?.sslConfiguration?.mode == .verifyCa
    }

    static let oraclePreferredPlaintextMessage = String(
        localized: "Oracle has no TLS fallback. Preferred connects in plain TCP. Use Required for TCPS to Oracle Autonomous Database."
    )

    var mssqlSSLModeNote: String? {
        guard type == .mssql, mssqlSSLMode == .verifyCa || mssqlSSLMode == .verifyFull else { return nil }
        return String(localized: """
            This device cannot check a SQL Server certificate, so it does not connect in this mode. Choose Required \
            to connect without the check.
            """)
    }

    var oracleSSLModeNote: String? {
        guard type == .oracle else { return nil }
        switch oracleSSLMode {
        case .verifyCa: return DriverSSLConfiguration.oracleVerifyCaUnavailableMessage
        case .preferred: return Self.oraclePreferredPlaintextMessage
        case .disable, .require, .verifyFull: return nil
        }
    }

    static let redisPreferredForcesTLSMessage = String(localized: """
        Redis driver has no TLS fallback. Preferred and Required both force TLS. \
        Use Required for Redis Cloud, Upstash, and AWS ElastiCache encrypted endpoints.
        """)

    static let mongoPreferredForcesTLSMessage = String(
        localized: "The MongoDB driver has no TLS fallback, so Preferred connects with TLS, as Required does."
    )

    var sslModeNote: String? {
        if type == .mongodb {
            switch sslMode {
            case .verifyCa, .verifyFull:
                return hasCertificate(.certificateAuthority) ? nil : MongoDBDialPlan.verifyNeedsCAMessage
            case .preferred:
                return Self.mongoPreferredForcesTLSMessage
            case .disable, .require:
                return nil
            }
        }
        guard type == .redis, sslMode == .preferred else { return nil }
        return Self.redisPreferredForcesTLSMessage
    }

    var effectiveSSLMode: SSLModeChoice? {
        guard hasNetworkTransport else { return nil }
        return switch type {
        case .mssql: mssqlSSLMode
        case .oracle: oracleSSLMode
        default: sslMode
        }
    }

    private var sshTunnel: ConnectionFormEdits.SSHTunnel? {
        guard sshEnabled else { return nil }
        return ConnectionFormEdits.SSHTunnel(
            host: sshHost,
            port: Int(sshPort),
            username: sshUsername,
            authMethod: sshAuthMethodToStore,
            privateKeyPath: sshKeyPath.isEmpty ? nil : sshKeyPath,
            jumpHosts: jumpHosts.map(\.edit),
            totp: ConnectionFormEdits.TOTPSettings(
                mode: totpMode.rawValue,
                algorithm: totpAlgorithm.rawValue,
                digits: totpDigits,
                period: totpPeriod
            )
        )
    }

    // The picker shows how this device signs in. Left as it opened, the method goes back as the Mac
    // stored it, which matters when a switched-off tunnel is turned on and every field is written.
    private var sshAuthMethodToStore: SSHConfiguration.SSHAuthMethod {
        guard let stored = existingConnection?.sshConfiguration?.authMethod, stored.onDevice == sshAuthMethod else {
            return sshAuthMethod
        }
        return stored
    }

    private var mongoOptions: ConnectionFormEdits.MongoOptions? {
        guard type == .mongodb else { return nil }
        return ConnectionFormEdits.MongoOptions(
            hosts: mongoEndpoints.map(\.entry).joined(separator: ","),
            authSource: mongoAuthSource.trimmingCharacters(in: .whitespaces),
            authMechanism: mongoAuthMechanism,
            replicaSet: mongoReplicaSet.trimmingCharacters(in: .whitespaces),
            usesSRV: mongoUsesSRV
        )
    }

    private var cloudflareD1Options: ConnectionFormEdits.CloudflareD1Options? {
        guard type == .cloudflareD1 else { return nil }
        return ConnectionFormEdits.CloudflareD1Options(accountId: trimmedCloudflareAccountId)
    }

    private var oracleOptions: ConnectionFormEdits.OracleOptions? {
        guard type == .oracle else { return nil }
        return ConnectionFormEdits.OracleOptions(
            identifierMode: oracleConnectionType,
            serviceName: oracleServiceName,
            sid: oracleSID,
            role: oracleRole,
            networkEncryption: oracleNetworkEncryption
        )
    }

    // MARK: - Credential Hydration

    // The form's `.task` runs again whenever a pushed screen pops, and a second load would overwrite edits.
    func loadStoredCredentials(secureStore: any SecureStore) async {
        guard let conn = existingConnection, !loadedStoredCredentials else { return }
        loadedStoredCredentials = true
        if let stored = Self.storedSecret(.password, for: conn.id, in: secureStore) {
            password = stored
            storedSecrets.password = stored
        }
        if let sshPwd = Self.storedSecret(.sshPassword, for: conn.id, in: secureStore) {
            sshPassword = sshPwd
            storedSecrets.sshPassword = sshPwd
        }
        if let passphrase = Self.storedSecret(.keyPassphrase, for: conn.id, in: secureStore) {
            sshKeyPassphrase = passphrase
            storedSecrets.sshKeyPassphrase = passphrase
        }
        if let privateKey = Self.storedSecret(.sshPrivateKey, for: conn.id, in: secureStore) {
            sshKeyContent = privateKey
            storedSecrets.privateKey = privateKey
            sshKeyInputMode = .paste
        }
        if let secret = Self.storedSecret(.totpSecret, for: conn.id, in: secureStore) {
            totpSecret = secret
            storedSecrets.totpSecret = secret
        }
        loadJumpHostCredentials(for: conn, in: secureStore)
        if let profileId = conn.sshProfileId {
            for kind in SSHProfileSecretKind.allCases {
                let account = kind.account(for: profileId)
                guard let value = try? secureStore.retrieve(forKey: account), !value.isEmpty else { continue }
                sshProfileSecrets[account] = value
            }
        }
        // The driver reads these itself, so a test connect needs them under its own id.
        for (kind, _) in MongoDBDialPlan.keychainFields {
            driverSecrets[kind] = Self.storedSecret(kind, for: conn.id, in: secureStore)
        }
        let iamSecrets = ConnectionIAMSecrets.stored(for: conn.id, in: secureStore)
        iam.secrets = iamSecrets
        storedSecrets.iam = iamSecrets
        // Read first: `snapshot` reads `baseline`, which an in-place write would already hold.
        let loaded = snapshot.secrets
        baseline?.secrets = loaded
    }

    var hasSSHProfilePassword: Bool {
        guard let profileId = existingConnection?.sshProfileId else { return false }
        return sshProfileSecrets[SSHProfileSecretKind.password.account(for: profileId)] != nil
    }

    private func loadJumpHostCredentials(for connection: DatabaseConnection, in secureStore: any SecureStore) {
        guard connection.sshConfiguration?.jumpHosts.isEmpty == false || !routeHops.isEmpty else { return }
        let loaded: [UUID: JumpHostCredential]
        do {
            loaded = try JumpHostCredentialStore.load(for: connection.id, in: secureStore)
        } catch {
            Self.logger.error("Failed to read jump host keys: \(error.localizedDescription, privacy: .private)")
            jumpHostCredentialsUnreadable = true
            return
        }
        let shown = jumpHostIdsShown
        storedSecrets.jumpHostCredentials = loaded.filter { shown.contains($0.key) }
        for index in jumpHosts.indices {
            guard let credential = loaded[jumpHosts[index].id] else { continue }
            jumpHosts[index].adopt(credential)
        }
        for index in routeHops.indices {
            guard let credential = loaded[routeHops[index].id] else { continue }
            routeHops[index].adopt(credential)
        }
    }

    private static func storedSecret(
        _ kind: ConnectionSecretKind,
        for connectionId: UUID,
        in secureStore: any SecureStore
    ) -> String? {
        guard let value = try? secureStore.retrieve(forKey: kind.account(for: connectionId)),
              !value.isEmpty else { return nil }
        return value
    }

    // MARK: - Type Change

    private func onTypeChange(from oldType: DatabaseType) {
        guard oldType != type else { return }
        fileError = nil
        iam.keepMethodOffered(for: type)
        updateDefaultPort()
        if type == .mongodb, mongoHosts.isEmpty, !host.isEmpty {
            mongoHosts = HostListEndpoint(host: host, port: Self.mongoDefaultPort).entry
        }
        // The SSH section hides for this type, so a tunnel left on could not be turned off and every connect would dial it.
        if !hasNetworkTransport {
            sshEnabled = false
        }
        let changesPasswordKind = type == .sqlite || oldType == .sqlite
            || (existingPasswordIsToken && (type == .mssql || oldType == .mssql))
        if changesPasswordKind {
            password = leavesPasswordBehind ? "" : storedSecrets.password
        }
        selectedFileURL = nil
        database = ""
        pendingFile = nil
        duckDBInMemory = false
        // A Remote or MotherDuck form hides the file, so coming back to that type keeps the one the record holds.
        if let existingConnection, existingConnection.type == type,
           IOSDriverFactory.duckDBModeRefusal(for: existingConnection) != nil {
            database = existingConnection.database
        }
    }

    // Behind a tunnel the host is read on the SSH server, where the database is usually on the same machine. On its own
    // this address is the iPhone or iPad. The baseline is unset while a stored connection is being read in.
    private func onSSHEnabledChange(from wasEnabled: Bool) {
        guard sshEnabled != wasEnabled, baseline != nil else { return }
        if !sshEnabled {
            guard hostIsTunnelDefault else { return }
            hostIsTunnelDefault = false
            if host == Self.tunnelHost { host = "" }
            if mongoHosts == Self.tunnelMongoHosts { mongoHosts = "" }
        } else if type == .mongodb, mongoHosts.isEmpty {
            mongoHosts = Self.tunnelMongoHosts
            hostIsTunnelDefault = true
        } else if type != .mongodb, host.isEmpty {
            host = Self.tunnelHost
            hostIsTunnelDefault = true
        }
    }

    private static let tunnelHost = "127.0.0.1"
    private static let tunnelMongoHosts = HostListEndpoint(host: tunnelHost, port: mongoDefaultPort).entry

    private func onDuckDBInMemoryChange() {
        fileError = nil
        if duckDBInMemory {
            selectedFileURL = nil
            pendingFile = nil
            database = LocalDatabaseLocation.inMemoryPath
        } else if database == LocalDatabaseLocation.inMemoryPath {
            database = ""
        }
    }

    private func updateDefaultPort() {
        port = type.defaultPort
    }

    // MARK: - File Picker

    func handleSQLiteFilePicker(_ result: Result<[URL], Error>) {
        guard let url = pickedDatabaseURL(from: result) else { return }
        guard !localFiles.isInDocuments(url) else {
            adopt(url, pending: .documentsFile)
            return
        }
        let didStart = url.startAccessingSecurityScopedResource()
        defer {
            if didStart { url.stopAccessingSecurityScopedResource() }
        }
        do {
            adopt(try localFiles.importCopy(of: url), pending: .documentsFile)
        } catch {
            fileError = error.localizedDescription
        }
    }

    func handleDuckDBFilePicker(_ result: Result<[URL], Error>) {
        guard let url = pickedDatabaseURL(from: result) else { return }
        guard !localFiles.isInDocuments(url) else {
            adopt(url, pending: .documentsFile)
            return
        }
        let didStart = url.startAccessingSecurityScopedResource()
        defer {
            if didStart { url.stopAccessingSecurityScopedResource() }
        }
        do {
            let bookmark = try url.bookmarkData()
            let replacesChoice = StoredFilePath.sameText(database, url.path)
                && bookmarkStore.choice(for: connectionId) != FileBookmarkStore.Choice(bookmark: bookmark, chosenPath: url.path)
            adopt(url, pending: .bookmarked(bookmark))
            // Another file picked at the same path: the access was given to the one it replaces.
            if replacesChoice { duckDBAllowsFileAccess = false }
        } catch {
            Self.logger.error("Bookmarking a DuckDB file failed: \(error.localizedDescription, privacy: .private)")
            fileError = LocalDatabaseFileError.accessDenied(fileName: url.lastPathComponent).localizedDescription
        }
    }

    private func pickedDatabaseURL(from result: Result<[URL], Error>) -> URL? {
        fileError = nil
        switch result {
        case .success(let urls):
            return urls.first
        case .failure(let error):
            fileError = error.localizedDescription
            return nil
        }
    }

    private func adopt(_ url: URL, pending: PendingDatabaseFile) {
        // A Documents file picked or made again at the form's path replaces the one the access was given to; a
        // bookmarked pick settles that against its bookmark.
        let isBookmarked = if case .bookmarked = pending { true } else { false }
        if !isBookmarked, StoredFilePath.sameText(database, url.path) {
            duckDBAllowsFileAccess = false
        }
        selectedFileURL = url
        database = url.path
        pendingFile = pending
        if name.isEmpty {
            name = url.deletingPathExtension().lastPathComponent
        }
    }

    func handleSSHKeyFilePicker(_ result: Result<[URL], Error>) {
        sshKeyFileError = nil
        let url: URL
        switch result {
        case .success(let urls):
            guard let first = urls.first else { return }
            url = first
        case .failure(let error):
            sshKeyFileError = error.localizedDescription
            return
        }
        let didStart = url.startAccessingSecurityScopedResource()
        defer {
            if didStart { url.stopAccessingSecurityScopedResource() }
        }

        if let content = try? String(contentsOf: url, encoding: .utf8) {
            sshKeyContent = content
            sshKeyInputMode = .paste
            return
        }
        guard !localFiles.isInDocuments(url) else {
            sshKeyPath = url.path
            return
        }
        do {
            sshKeyPath = try localFiles.importCopy(of: url).path
        } catch {
            sshKeyFileError = error.localizedDescription
        }
    }

    func clearSelectedFile() {
        fileError = nil
        selectedFileURL = nil
        database = ""
        pendingFile = nil
    }

    func createNewDatabase() {
        let requestedName = newDatabaseName
        newDatabaseName = ""
        fileError = nil
        do {
            let url = try localFiles.newDatabaseFile(named: requestedName, type: type)
            adopt(url, pending: .newDocumentsFile(url))
        } catch {
            fileError = error.localizedDescription
        }
    }

    // MARK: - Test Connection

    func dismissTestResult() {
        testResult = nil
    }

    func testSecrets(for connectionId: UUID) -> [String: String] {
        var secrets: [String: String] = [:]
        if !password.isEmpty {
            secrets[ConnectionSecretKind.password.account(for: connectionId)] = password
        }
        secrets.merge(iamTestSecrets(for: connectionId)) { _, iamSecret in iamSecret }
        for (kind, value) in driverSecrets {
            secrets[kind.account(for: connectionId)] = value
        }
        guard sshEnabled else { return secrets }
        if !sshPassword.isEmpty {
            secrets[ConnectionSecretKind.sshPassword.account(for: connectionId)] = sshPassword
        }
        if !sshKeyPassphrase.isEmpty {
            secrets[ConnectionSecretKind.keyPassphrase.account(for: connectionId)] = sshKeyPassphrase
        }
        if let pastedPrivateKey {
            secrets[ConnectionSecretKind.sshPrivateKey.account(for: connectionId)] = pastedPrivateKey
        }
        if !totpSecret.isEmpty {
            secrets[ConnectionSecretKind.totpSecret.account(for: connectionId)] = totpSecret
        }
        secrets.merge(sshProfileSecrets) { own, _ in own }
        let hopCredentials = jumpHostCredentials
        guard !hopCredentials.isEmpty else { return secrets }
        do {
            secrets[ConnectionSecretKind.jumpHostKeys.account(for: connectionId)] =
                try JumpHostCredentialStore.encode(hopCredentials)
        } catch {
            Self.logger.error("Failed to encode jump host keys: \(error.localizedDescription, privacy: .private)")
        }
        return secrets
    }

    func testConnection(appState: AppState) async {
        isTesting = true
        testResult = nil
        defer {
            isTesting = false
            prompts.cancelAll()
        }
        // Before any bookmark, secret or scratch file: the test would answer for a file the save does not keep.
        if let stored = appState.connections.first(where: { $0.id == connectionId }), testsAFileTheSaveDrops(over: stored) {
            testResult = TestResult(success: false, message: LibraryWriteFailure.fileMoved.message, recovery: nil)
            return
        }

        let tempId = UUID()
        var testConn = buildConnection()
        testConn.id = tempId
        let scratchDirectory = FileManager.default.temporaryDirectory
            .appendingPathComponent("ConnectionTest-\(tempId.uuidString)", isDirectory: true)

        let secrets = EphemeralSecureStore(testSecrets(for: tempId))
        let manager = ConnectionManager(
            driverFactory: IOSDriverFactory(bookmarkStore: bookmarkStore, localFiles: localFiles, secureStore: secrets),
            secureStore: secrets,
            sshProvider: IOSSSHProvider(secureStore: secrets, container: localFiles.container)
        )
        saveBookmarkForTest(as: tempId)
        defer {
            bookmarkStore.delete(for: tempId)
            removeScratchDirectory(scratchDirectory)
        }

        do {
            // Before the scratch file: a refused connection creates nothing.
            if let refusal = IOSDriverFactory.refusal(for: testConn) {
                throw refusal
            }
            if let scratchPath = try await scratchDatabasePath(in: scratchDirectory) {
                testConn.database = scratchPath
            }
            let session = try await manager.connect(testConn, prompter: prompts)
            // The test asks for a missing key, and the save would leave that answer out.
            if type == .sqlite, let key = Self.storedSecret(.password, for: tempId, in: secrets) { password = key }
            let warning = (session.driver as? SQLiteBackedDriver)?.openingWarning
            let serverVersion = session.driver.serverVersion.flatMap { $0.isEmpty ? nil : $0 }
            await manager.disconnect(tempId)
            testResult = TestResult(
                success: true,
                message: String(localized: "Connection successful"),
                recovery: warning,
                serverVersion: serverVersion
            )
        } catch {
            let context = ErrorContext(
                operation: "testConnection",
                databaseType: type,
                host: testConn.host,
                sshEnabled: sshEnabled,
                signsInWithIAM: testConn.iamSignIn != nil
            )
            let classified = ErrorClassifier.classify(error, context: context)
            testResult = TestResult(
                success: false,
                message: classified.message,
                recovery: classified.recovery,
                suggestedOracleMode: classified.suggestedOracleMode,
                localNetwork: classified.localNetwork
            )
        }
    }

    // A save keeps the file the record opens as stored now, which another window or device can have moved to another
    // file, another engine or a server, so a test of the file the form shows would answer for a file the save drops.
    func testsAFileTheSaveDrops(over stored: DatabaseConnection) -> Bool {
        guard isEditing, type.isLocalFile else { return false }
        if edits.movesFileAway(from: stored, changedSince: openingEdits) { return true }
        let saved = applyingEdits(to: stored)
        if IOSDriverFactory.duckDBModeRefusal(for: saved) != nil, IOSDriverFactory.duckDBModeRefusal(for: buildConnection()) == nil {
            return true
        }
        return saved.type != type || !StoredFilePath.sameText(saved.database, database)
    }

    private func saveBookmarkForTest(as testId: UUID) {
        guard type == .duckdb, !duckDBInMemory else { return }
        switch pendingFile {
        case .bookmarked(let bookmark):
            bookmarkStore.save(bookmark, for: testId, chosenAs: database)
        case .documentsFile, .newDocumentsFile:
            break
        case nil:
            if let existingConnection {
                bookmarkStore.copy(from: existingConnection.id, to: testId)
            }
        }
    }

    private func scratchDatabasePath(in scratchDirectory: URL) async throws -> String? {
        guard case .newDocumentsFile(let destination) = pendingFile else { return nil }
        try FileManager.default.createDirectory(at: scratchDirectory, withIntermediateDirectories: true)
        let scratchFile = scratchDirectory.appendingPathComponent(destination.lastPathComponent)
        try await fileCreator.createDatabase(at: scratchFile, type: type)
        return scratchFile.path
    }

    private func removeScratchDirectory(_ directory: URL) {
        guard FileManager.default.fileExists(atPath: directory.path) else { return }
        do {
            try FileManager.default.removeItem(at: directory)
        } catch {
            Self.logger.error("Removing a test database failed: \(error.localizedDescription, privacy: .private)")
        }
    }

    // MARK: - Save

    // A record that dials another way redials every window itself. One that dials the same way, with a secret changed
    // or its file chosen again at the same path, is redialed here, in every window that holds it.
    func save(appState: AppState, secureStore: any SecureStore) async -> UUID? {
        guard !isSaving else { return nil }
        isSaving = true
        defer { isSaving = false }
        credentialError = nil
        fileError = nil

        let stored = appState.connections.first { $0.id == connectionId }
        if isEditing, let stored, edits.movesFileAway(from: stored, changedSince: openingEdits) {
            saveFailure = .fileMoved
            return nil
        }
        let changesSecrets = reconnectsAfterSave
        guard await createPendingDatabaseFile() else { return nil }
        let draft = buildConnection()
        let outcome = writeToLibrary(draft, appState: appState)
        if let failure = LibraryWriteFailure(outcome, kind: .connection) {
            discardCreatedFile()
            saveFailure = failure
            return nil
        }
        createdFileURL = nil
        let saved = appState.connections.first { $0.id == connectionId }
        let replacedBookmark = settleBookmark(in: saved)
        let storedEverySecret = storeSecrets(appState: appState, secureStore: secureStore)
        advanceBaselineToSavedState()
        let recordRedials = stored.flatMap { before in saved.map { !$0.dialsTheSameWay(as: before) } } ?? false
        if isEditing, !recordRedials, replacedBookmark || (changesSecrets && storedEverySecret) {
            appState.redialConnection(connectionId)
        }
        guard storedEverySecret else { return nil }
        return connectionId
    }

    // A file picked again at the path the saved record names replaces the one its session opened: another bookmark, or
    // a file in Documents the pick copied or made there.
    func replacesBookmark(over current: DatabaseConnection) -> Bool {
        guard isPickedSinceOpening, current.type == type,
              StoredFilePath.sameText(applyingEdits(to: current).database, database)
        else { return false }
        switch pendingFile {
        case .bookmarked(let bookmark):
            return type == .duckdb
                && bookmarkStore.choice(for: connectionId) != FileBookmarkStore.Choice(bookmark: bookmark, chosenPath: database)
        case .documentsFile, .newDocumentsFile:
            return true
        case nil:
            return false
        }
    }

    private var isPickedSinceOpening: Bool {
        pendingFile != nil && pendingFile != openingEdits?.pickedFile
    }

    func applyingEdits(to current: DatabaseConnection) -> DatabaseConnection {
        edits.applied(to: current, changedSince: openingEdits)
    }

    func buildConnection() -> DatabaseConnection {
        edits.applied(to: existingConnection ?? DatabaseConnection(id: connectionId), changedSince: nil)
    }

    func dismissSaveFailure() {
        saveFailure = nil
    }

    private func writeToLibrary(_ draft: DatabaseConnection, appState: AppState) -> LibraryWriteOutcome {
        guard isEditing || addedNewConnection else {
            let outcome = appState.addConnectionToActiveProject(draft)
            if outcome == .applied { addedNewConnection = true }
            return outcome
        }
        return appState.mutateConnection(draft.id, refusingIf: { edits.movesFileAway(from: $0, changedSince: openingEdits) }) {
            $0 = applyingEdits(to: $0)
        }
    }

    private func createPendingDatabaseFile() async -> Bool {
        guard case .newDocumentsFile(let url) = pendingFile else { return true }
        do {
            try await fileCreator.createDatabase(at: url, type: type)
        } catch {
            fileError = error.localizedDescription
            return false
        }
        createdFileURL = url
        if pendingFile == .newDocumentsFile(url) {
            pendingFile = .documentsFile
        }
        return true
    }

    // Against the record as saved, which keeps a file another window or device chose since this form opened. True when
    // the file the session opened is replaced at the same path: another bookmark, or a file picked or made in Documents.
    private func settleBookmark(in saved: DatabaseConnection?) -> Bool {
        let isFileEdited = pendingFile != nil || openingEdits.map {
            $0.type != type || !StoredFilePath.sameText($0.database, database)
        } ?? true
        guard isFileEdited, let saved else { return false }
        guard saved.type == .duckdb else {
            bookmarkStore.delete(for: connectionId)
            return saved.type == type && isPickedSinceOpening && StoredFilePath.sameText(saved.database, database)
        }
        guard StoredFilePath.sameText(saved.database, database) else { return false }
        switch pendingFile {
        case .bookmarked(let bookmark):
            let replaces = bookmarkStore.choice(for: connectionId)
                != FileBookmarkStore.Choice(bookmark: bookmark, chosenPath: database)
            bookmarkStore.save(bookmark, for: connectionId, chosenAs: database)
            return replaces
        case .documentsFile, .newDocumentsFile:
            bookmarkStore.delete(for: connectionId)
            // The session holds the file that was at this path before the pick.
            return isPickedSinceOpening
        case nil:
            if duckDBInMemory {
                bookmarkStore.delete(for: connectionId)
            }
        }
        return false
    }

    private func discardCreatedFile() {
        guard let createdFileURL else { return }
        fileCreator.removeDatabase(at: createdFileURL)
        self.createdFileURL = nil
        if pendingFile == .documentsFile {
            pendingFile = .newDocumentsFile(createdFileURL)
        }
    }

    private func storeSecrets(appState: AppState, secureStore: any SecureStore) -> Bool {
        let writes = secretWrites
        var storageFailed = !persistCertificates(for: connectionId)

        if writes.deletesPassword {
            do {
                try appState.connectionManager.deletePassword(for: connectionId)
                storedSecrets.password = ""
            } catch {
                Self.logger.error("Failed to delete password: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
                storageFailed = true
            }
        }

        if let changed = writes.password {
            do {
                try appState.connectionManager.storePassword(changed, for: connectionId)
                storedSecrets.password = changed
            } catch {
                Self.logger.error("Failed to store password: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
                storageFailed = true
            }
        }

        if let changed = writes.sshPassword {
            do {
                try secureStore.store(changed, forKey: ConnectionSecretKind.sshPassword.account(for: connectionId))
                storedSecrets.sshPassword = changed
            } catch {
                Self.logger.error("Failed to store SSH password: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
                storageFailed = true
            }
        }
        if let changed = writes.sshKeyPassphrase {
            do {
                try secureStore.store(changed, forKey: ConnectionSecretKind.keyPassphrase.account(for: connectionId))
                storedSecrets.sshKeyPassphrase = changed
            } catch {
                Self.logger.error("Failed to store SSH key passphrase: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
                storageFailed = true
            }
        }
        if let changed = writes.totpSecret {
            do {
                try secureStore.store(changed, forKey: ConnectionSecretKind.totpSecret.account(for: connectionId))
                storedSecrets.totpSecret = changed
            } catch {
                Self.logger.error("Failed to store TOTP secret: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
                storageFailed = true
            }
        }

        if !storedSecrets.iam.persist(writes.iam, for: connectionId, in: secureStore) {
            storageFailed = true
        }

        do {
            try persistPrivateKey(secureStore: secureStore)
        } catch {
            Self.logger.error("Failed to store SSH private key: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
            storageFailed = true
        }

        do {
            try persistJumpHostCredentials(secureStore: secureStore)
        } catch {
            Self.logger.error("Failed to store jump host keys: \(error.localizedDescription, privacy: .private)")
            storageFailed = true
        }

        guard !storageFailed else {
            credentialError = String(localized: "Some credentials could not be saved to the keychain. You may need to re-enter them later.")
            return false
        }
        return true
    }

    private func advanceBaselineToSavedState() {
        baseline = ConnectionFormSnapshot(
            edits: edits,
            secrets: storedSecrets,
            stagedCertificates: [:],
            removedStoredCertificates: [],
            pendingFile: pendingFile
        )
    }

    func persistPrivateKey(secureStore: any SecureStore) throws {
        let key = pastedPrivateKey
        guard key != storedSecrets.privateKey else { return }
        let account = ConnectionSecretKind.sshPrivateKey.account(for: connectionId)
        if let key {
            try secureStore.store(key, forKey: account)
        } else {
            try secureStore.delete(forKey: account)
        }
        storedSecrets.privateKey = key
    }

    // The item is synced to every device, which may have changed it while the form was open, so it
    // is re-read and only the entries this form changed are written. An item that could not be read
    // when the form opened is never written; a failed re-read throws, and the next Save tries again.
    func persistJumpHostCredentials(secureStore: any SecureStore) throws {
        guard !jumpHostCredentialsUnreadable else { return }
        let credentials = jumpHostCredentials
        let loaded = storedSecrets.jumpHostCredentials
        guard credentials != loaded else { return }
        var stored = try JumpHostCredentialStore.load(for: connectionId, in: secureStore)
        let kept = Set(jumpHosts.map(\.id) + routeHops.map(\.id))
        for hopId in jumpHostIdsShown where !kept.contains(hopId) || credentials[hopId] != loaded[hopId] {
            stored[hopId] = credentials[hopId]
        }
        try JumpHostCredentialStore.save(sshEnabled ? stored : [:], for: connectionId, in: secureStore)
        storedSecrets.jumpHostCredentials = credentials
    }

    // What the form shows in its sections' footers, for VoiceOver to hear as each one appears.
    var sectionFailures: [String] {
        [credentialError, fileError, certificateError, sshKeyFileError, iam.serviceAccountKeyFileError].compactMap(\.self)
            + jumpHostKeyFileErrors.values
    }
}
