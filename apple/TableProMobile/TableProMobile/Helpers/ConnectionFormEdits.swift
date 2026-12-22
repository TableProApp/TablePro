import Foundation
import TableProConnectionLibrary
import TableProDuckDBCore
import TableProModels
import TableProOracleCore

nonisolated struct ConnectionFormEdits: Equatable, Sendable {
    nonisolated struct JumpHostEdit: Equatable, Sendable, Identifiable {
        var id: UUID
        var host: String
        var port: Int?
        var username: String
    }

    // Raw values in the Mac's spelling, as SSHConfiguration stores them.
    nonisolated struct TOTPSettings: Equatable, Sendable {
        var mode: String
        var algorithm: String
        var digits: Int
        var period: Int
    }

    nonisolated struct SSHTunnel: Equatable, Sendable {
        var host: String
        var port: Int?
        var username: String
        var authMethod: SSHConfiguration.SSHAuthMethod
        var privateKeyPath: String?
        var jumpHosts: [JumpHostEdit] = []
        var totp: TOTPSettings?
    }

    nonisolated struct OracleOptions: Equatable, Sendable {
        var identifierMode: OracleConnectionOptions.IdentifierMode
        var serviceName: String
        var sid: String
        var role: OracleConnectionOptions.Role
        var networkEncryption: OracleConnectionOptions.NetworkEncryption
    }

    // The fields the Mac's MongoDB plugin declares that a connection needs to open: `hosts` stands in for Host and Port.
    nonisolated struct MongoOptions: Equatable, Sendable {
        var hosts: String
        var authSource: String
        var authMechanism: String
        var replicaSet: String
        var usesSRV: Bool
    }

    nonisolated struct IAMOptions: Equatable, Sendable {
        var method: IAMSignIn?
        var region: String
        var accessKeyId: String
        var profileName: String
        var rdsEndpoint: String
        var replicationGroupId: String
    }

    // The one field the Mac's Cloudflare D1 plugin declares; the API token is the connection's password.
    nonisolated struct CloudflareD1Options: Equatable, Sendable {
        var accountId: String
    }

    var name: String
    var type: DatabaseType
    var host: String
    var port: Int
    var username: String
    var database: String
    var groupId: UUID?
    var tagIds: [UUID]
    var environment: ConnectionEnvironment
    var iconName: String?
    var safeModeLevel: SafeModeLevel
    var sslMode: SSLModeChoice?
    var sshTunnel: SSHTunnel?
    var oracle: OracleOptions?
    var mongo: MongoOptions?
    var iam: IAMOptions?
    var cloudflareD1: CloudflareD1Options?
    // Nil for anything but a DuckDB file this device can give access to.
    var duckDBAllowsFileAccess: Bool?
    // A file picked or made in the form, also at the path it already showed: the person chose that file, so it counts
    // as a file edit.
    var pickedFile: ConnectionFormViewModel.PendingDatabaseFile?

    // What the form added and removed lands on the tags the record holds now, in their order: a tag another device
    // added while the form was open stays, and one it removed stays removed.
    static func tagIds(_ edited: [UUID], from opening: [UUID], over existing: [UUID]) -> [UUID] {
        let removed = Set(opening).subtracting(edited)
        let opened = Set(opening)
        var seen: Set<UUID> = []
        let kept = existing.filter { !removed.contains($0) && seen.insert($0).inserted }
        let added = edited.filter { !opened.contains($0) && seen.insert($0).inserted }
        return kept + added
    }

    func applied(to base: DatabaseConnection, changedSince opening: ConnectionFormEdits?) -> DatabaseConnection {
        func changed<Value: Equatable>(_ field: KeyPath<ConnectionFormEdits, Value>) -> Bool {
            Self.differs(field, from: opening, to: self)
        }

        var connection = base
        if changed(\.name) { connection.name = name }
        if changed(\.type) {
            // A mode kept from the record's earlier DuckDB life would make the retyped record a Remote one.
            if connection.type != type {
                connection.additionalFields[DuckDBConnectionMode.fieldId] = nil
            }
            connection.type = type
        }
        if changed(\.host) { connection.host = host }
        if changed(\.port) { connection.port = port }
        if changed(\.username) { connection.username = username }
        if isFileEdited(since: opening) { connection.database = database }
        if changed(\.groupId) { connection.groupId = groupId }
        if changed(\.tagIds) {
            connection.tagIds = Self.tagIds(tagIds, from: opening?.tagIds ?? [], over: connection.tagIds)
        }
        if changed(\.environment) {
            connection.additionalFields[ConnectionEnvironment.fieldKey] = environment == .none ? nil : environment.rawValue
        }
        if changed(\.iconName) { connection.iconName = iconName }
        if changed(\.safeModeLevel) {
            connection.safeModeLevel = safeModeLevel
            connection.isReadOnly = safeModeLevel.blocksWrites
        }
        if changed(\.sslMode) { applySSLMode(to: &connection) }
        // A key path respelled in another Unicode form can name another file, though String equates the two.
        if changed(\.sshTunnel) || !StoredFilePath.sameText(opening?.sshTunnel?.privateKeyPath, sshTunnel?.privateKeyPath) {
            applySSHTunnel(to: &connection, changedSince: opening?.sshTunnel)
        }
        if changed(\.oracle) { applyOracleOptions(to: &connection, changedSince: opening?.oracle) }
        if changed(\.mongo) { applyMongoOptions(to: &connection, changedSince: opening?.mongo) }
        if changed(\.iam) { applyIAMOptions(to: &connection, changedSince: opening?.iam) }
        if changed(\.cloudflareD1) { applyCloudflareD1Options(to: &connection, changedSince: opening?.cloudflareD1) }
        applyDuckDBFileAccess(to: &connection, changedSince: opening)
        return connection
    }

    func isFileEdited(since opening: ConnectionFormEdits?) -> Bool {
        guard let opening else { return true }
        return !StoredFilePath.sameText(opening.database, database)
            || (pickedFile != nil && pickedFile != opening.pickedFile)
    }

    private func isFileAccessEdited(since opening: ConnectionFormEdits?) -> Bool {
        guard let duckDBAllowsFileAccess else { return false }
        return duckDBAllowsFileAccess != opening?.duckDBAllowsFileAccess
    }

    // Whether saving over `current` would drop a file or switch edit: the record opens another file by now, or none, as
    // after a move to Remote on another device. The core refuses that save as `storage.connection_file_moved`.
    func movesFileAway(from current: DatabaseConnection, changedSince opening: ConnectionFormEdits?) -> Bool {
        guard let opening, type.isLocalFile else { return false }
        let opensFormFile = StoredFilePath.sameText(current.database, database)
        let choosesFile = isFileEdited(since: opening)
        let isSwitchEdited = isFileAccessEdited(since: opening)
        // Another device retyped the record the form opened under this engine, so the file or switch would land on
        // another one.
        guard current.type == type else {
            return opening.type == type && (choosesFile || isSwitchEdited)
        }
        guard type == .duckdb else { return false }
        // Also for a form retyped to DuckDB: another device can have made the record a Remote DuckDB one meanwhile.
        guard DuckDBConnectionMode(fieldValue: current.additionalFields[DuckDBConnectionMode.fieldId]) == .local else {
            return isSwitchEdited || choosesFile
        }
        return isSwitchEdited && !choosesFile && !opensFormFile
    }

    private static func differs<Root, Value: Equatable>(
        _ field: KeyPath<Root, Value>,
        from opening: Root?,
        to current: Root
    ) -> Bool {
        guard let opening else { return true }
        return opening[keyPath: field] != current[keyPath: field]
    }

    // Another file chosen here takes the switch as the form shows it, for that file. A switch flipped for a file another
    // device has moved the connection from since leaves that device's choice, and so does an edit of neither.
    private func applyDuckDBFileAccess(to connection: inout DatabaseConnection, changedSince opening: ConnectionFormEdits?) {
        guard connection.type == .duckdb else { return }
        let grant = FileBoundGrant.duckDBFileAccess
        if opening?.type != type || isFileEdited(since: opening) {
            connection.additionalFields = grant.setting(
                duckDBAllowsFileAccess ?? false, for: database, in: connection.additionalFields
            )
        } else if let duckDBAllowsFileAccess, isFileAccessEdited(since: opening),
                  StoredFilePath.sameText(connection.database, database) {
            connection.additionalFields = grant.setting(
                duckDBAllowsFileAccess, for: database, in: connection.additionalFields
            )
        } else {
            return
        }
        connection.additionalFields = grant.settled(connection.additionalFields, for: connection.duckDBFile)
    }

    private func applySSLMode(to connection: inout DatabaseConnection) {
        guard let sslMode else {
            connection.sslEnabled = false
            return
        }
        connection.sslConfiguration = sslMode.applied(to: connection.sslConfiguration ?? SSLConfiguration())
        connection.sslEnabled = sslMode != .disable
    }

    private func applySSHTunnel(to connection: inout DatabaseConnection, changedSince opening: SSHTunnel?) {
        // Switched off, not cleared: the Mac keeps a disabled tunnel's settings, and the record carries them.
        guard let sshTunnel else {
            connection.sshEnabled = false
            connection.sshConfiguration?.macEnabled = false
            // The Mac rebuilds a profile tunnel from this link alone, so switching off drops the link.
            if connection.sshProfileId != nil {
                connection.clearsSSHProfileLink = true
            }
            connection.sshProfileId = nil
            return
        }
        func changed<Value: Equatable>(_ field: KeyPath<SSHTunnel, Value>) -> Bool {
            Self.differs(field, from: opening, to: sshTunnel)
        }

        var configuration = connection.sshConfiguration ?? SSHConfiguration()
        if changed(\.host) { configuration.host = sshTunnel.host }
        if changed(\.port) { configuration.port = sshTunnel.port }
        if changed(\.username) { configuration.username = sshTunnel.username }
        if changed(\.authMethod) { configuration.authMethod = sshTunnel.authMethod }
        if changed(\.privateKeyPath) || !StoredFilePath.sameText(opening?.privateKeyPath, sshTunnel.privateKeyPath) {
            configuration.privateKeyPath = sshTunnel.privateKeyPath
        }
        if changed(\.totp), let totp = sshTunnel.totp {
            configuration.totpMode = totp.mode
            configuration.totpAlgorithm = totp.algorithm
            configuration.totpDigits = totp.digits
            configuration.totpPeriod = totp.period
        }
        if changed(\.jumpHosts) {
            configuration.jumpHosts = Self.rebuiltJumpHosts(
                sshTunnel.jumpHosts,
                over: configuration.jumpHosts,
                changedSince: opening?.jumpHosts
            )
        }
        // The Mac reads a missing `enabled` as off.
        if opening == nil {
            connection.sshEnabled = true
            configuration.macEnabled = true
        } else if configuration.macEnabled == nil, connection.sshEnabled {
            configuration.macEnabled = true
        }
        connection.sshConfiguration = configuration
    }

    // Each hop keeps the record's Mac credential fields and takes only the fields the form changed.
    // Where the form left the chain alone, the record's chain wins, since another device may have
    // saved it while the form was open: a field edit keeps the record's order, a hop removed there
    // stays removed, and a hop added there keeps its place after the hop before it.
    private static func rebuiltJumpHosts(
        _ edits: [JumpHostEdit],
        over current: [SSHJumpHost],
        changedSince opening: [JumpHostEdit]?
    ) -> [SSHJumpHost] {
        let currentHops = Dictionary(current.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let openingHops = Dictionary((opening ?? []).map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let editedHops = Dictionary(edits.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })

        func applyingEdit(to hop: SSHJumpHost) -> SSHJumpHost {
            guard let edit = editedHops[hop.id] else { return hop }
            var hop = hop
            let opened = openingHops[hop.id]
            if differs(\JumpHostEdit.host, from: opened, to: edit) { hop.host = edit.host }
            if differs(\JumpHostEdit.port, from: opened, to: edit) { hop.port = edit.port }
            if differs(\JumpHostEdit.username, from: opened, to: edit) { hop.username = edit.username }
            return hop
        }

        if let opening, edits.map(\.id) == opening.map(\.id) {
            return current.map(applyingEdit(to:))
        }

        var merged = edits.compactMap { edit -> SSHJumpHost? in
            if let hop = currentHops[edit.id] { return applyingEdit(to: hop) }
            guard openingHops[edit.id] == nil else { return nil }
            return SSHJumpHost(id: edit.id, host: edit.host, port: edit.port, username: edit.username)
        }
        guard opening != nil else { return merged }
        for (index, hop) in current.enumerated() where openingHops[hop.id] == nil && editedHops[hop.id] == nil {
            let anchor = current[..<index].reversed().lazy
                .compactMap { previous in merged.firstIndex { $0.id == previous.id } }
                .first
            merged.insert(hop, at: anchor.map { $0 + 1 } ?? 0)
        }
        return merged
    }

    private func applyOracleOptions(to connection: inout DatabaseConnection, changedSince opening: OracleOptions?) {
        guard let oracle else { return }
        func changed<Value: Equatable>(_ field: KeyPath<OracleOptions, Value>) -> Bool {
            Self.differs(field, from: opening, to: oracle)
        }

        typealias Key = OracleConnectionOptions.AdditionalFieldKey
        if changed(\.identifierMode) {
            connection.additionalFields[Key.connectionType] = oracle.identifierMode.rawValue
        }
        if changed(\.serviceName) { connection.additionalFields[Key.serviceName] = oracle.serviceName }
        if changed(\.sid) { connection.additionalFields[Key.sid] = oracle.sid }
        if changed(\.role) { connection.additionalFields[Key.role] = oracle.role.rawValue }
        if changed(\.networkEncryption) {
            connection.additionalFields[Key.networkEncryption] = oracle.networkEncryption.rawValue
        }
    }

    private func applyMongoOptions(to connection: inout DatabaseConnection, changedSince opening: MongoOptions?) {
        guard let mongo else { return }
        func changed<Value: Equatable>(_ field: KeyPath<MongoOptions, Value>) -> Bool {
            Self.differs(field, from: opening, to: mongo)
        }

        typealias Plan = MongoDBDialPlan
        if changed(\.hosts) { connection.additionalFields[Plan.hostsField] = mongo.hosts }
        if changed(\.authSource) { connection.additionalFields[Plan.authSourceField] = mongo.authSource }
        if changed(\.authMechanism) { connection.additionalFields[Plan.authMechanismField] = mongo.authMechanism }
        if changed(\.replicaSet) { connection.additionalFields[Plan.replicaSetField] = mongo.replicaSet }
        if changed(\.usesSRV) { connection.additionalFields[Plan.srvField] = mongo.usesSRV ? "true" : "false" }
    }

    private func applyIAMOptions(to connection: inout DatabaseConnection, changedSince opening: IAMOptions?) {
        guard let iam else { return }
        func changed<Value: Equatable>(_ field: KeyPath<IAMOptions, Value>) -> Bool {
            Self.differs(field, from: opening, to: iam)
        }
        func write(_ value: String, to key: String) {
            connection.additionalFields[key] = value.isEmpty ? nil : value
        }

        typealias Field = IAMSignIn.Field
        if changed(\.method) {
            if let method = iam.method {
                connection.additionalFields[Field.method] = method.pickerValue
            } else if connection.additionalFields[Field.method] != nil {
                connection.additionalFields[Field.method] = IAMSignIn.passwordPickerValue
            }
        }
        if changed(\.region) { write(iam.region, to: Field.region) }
        if changed(\.accessKeyId) { write(iam.accessKeyId, to: Field.accessKeyId) }
        if changed(\.profileName) { write(iam.profileName, to: Field.profileName) }
        if changed(\.rdsEndpoint) { write(iam.rdsEndpoint, to: Field.rdsEndpoint) }
        if changed(\.replicationGroupId) { write(iam.replicationGroupId, to: Field.replicationGroupId) }
    }

    private func applyCloudflareD1Options(
        to connection: inout DatabaseConnection,
        changedSince opening: CloudflareD1Options?
    ) {
        guard let cloudflareD1 else { return }
        if Self.differs(\CloudflareD1Options.accountId, from: opening, to: cloudflareD1) {
            connection.additionalFields[CloudflareD1Plugin.accountIdFieldId] = cloudflareD1.accountId
        }
    }
}
