import CryptoKit
import Foundation
import os
import Security
import TableProMCP
import TableProUtilities

enum MCPTokenStoreError: Error, Sendable, Equatable {
    case randomGenerationFailed(OSStatus)
    case keychainUnavailable(OSStatus)
    case storedTokensUnreadable
    case notSaved

    var message: String {
        switch self {
        case .randomGenerationFailed(let status):
            return "Secure random generation failed (OSStatus \(status))"
        case .keychainUnavailable(let status):
            return "Keychain unavailable (OSStatus \(status))"
        case .storedTokensUnreadable:
            return "The saved MCP tokens could not be read, so a new token cannot be saved"
        case .notSaved:
            return "The new MCP token could not be saved to the Keychain"
        }
    }
}

struct MCPAuthToken: Codable, Identifiable, Sendable {
    let id: UUID
    let name: String
    let prefix: String
    let tokenHash: String
    let salt: String
    let permissions: TokenPermissions
    let connectionAccess: ConnectionAccess
    let createdAt: Date
    var lastUsedAt: Date?
    let expiresAt: Date?
    var isActive: Bool
    // Set only by the bridge's own mint, never from the name, which a pairing request supplies.
    let isBridgeCredential: Bool
    // Set only by the Claude Agent chat's own mint, on the same terms.
    let isClaudeAgentCredential: Bool
    let extraScopes: Set<MCPScope>
    // Set only by the Claude Agent chat's own mint; no pairing input reaches it.
    let toolProfile: MCPToolProfile?

    var scopes: Set<MCPScope> {
        let granted = permissions.scopes.union(extraScopes)
        guard let toolProfile else { return granted }
        return granted.intersection(toolProfile.scopes)
    }

    var toolAllowlist: Set<String>? {
        toolProfile?.toolNames
    }

    var isExpired: Bool {
        guard let expiresAt else { return false }
        return Date.now >= expiresAt
    }

    var isEffectivelyActive: Bool { isActive && !isExpired }

    // TablePro mints the bridge and Claude Agent tokens itself, so Settings and the activity window leave them out.
    var isUserManaged: Bool { !isBridgeCredential && !isClaudeAgentCredential }

    func renamed(_ name: String) -> MCPAuthToken {
        MCPAuthToken(
            id: id,
            name: name,
            prefix: prefix,
            tokenHash: tokenHash,
            salt: salt,
            permissions: permissions,
            connectionAccess: connectionAccess,
            createdAt: createdAt,
            lastUsedAt: lastUsedAt,
            expiresAt: expiresAt,
            isActive: isActive,
            isBridgeCredential: isBridgeCredential,
            isClaudeAgentCredential: isClaudeAgentCredential,
            extraScopes: extraScopes
        )
    }

    var grantSubject: MCPGrantSubject {
        MCPGrantSubject(tokenId: id, isBridgeCredential: isBridgeCredential, isClaudeAgentCredential: isClaudeAgentCredential)
    }

    // The bridge's credential rotates on its own, so ending one withdraws nothing the bridge was granted.
    var subjectWithdrawnWhenEnded: MCPGrantSubject? {
        isBridgeCredential ? nil : grantSubject
    }

    init(
        id: UUID,
        name: String,
        prefix: String,
        tokenHash: String,
        salt: String,
        permissions: TokenPermissions,
        connectionAccess: ConnectionAccess,
        createdAt: Date,
        lastUsedAt: Date?,
        expiresAt: Date?,
        isActive: Bool,
        isBridgeCredential: Bool = false,
        isClaudeAgentCredential: Bool = false,
        extraScopes: Set<MCPScope> = [],
        toolProfile: MCPToolProfile? = nil
    ) {
        self.id = id
        self.name = name
        self.prefix = prefix
        self.tokenHash = tokenHash
        self.salt = salt
        self.permissions = permissions
        self.connectionAccess = connectionAccess
        self.createdAt = createdAt
        self.lastUsedAt = lastUsedAt
        self.expiresAt = expiresAt
        self.isActive = isActive
        self.isBridgeCredential = isBridgeCredential
        self.isClaudeAgentCredential = isClaudeAgentCredential
        self.extraScopes = extraScopes.intersection(MCPScope.optionalGrants)
        self.toolProfile = toolProfile
    }

    private enum CodingKeys: String, CodingKey {
        case id
        case name
        case prefix
        case tokenHash
        case salt
        case permissions
        case connectionAccess
        case createdAt
        case lastUsedAt
        case expiresAt
        case isActive
        case isBridgeCredential
        case isClaudeAgentCredential
        case extraScopes
        case toolProfile
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try container.decode(UUID.self, forKey: .id)
        self.name = try container.decode(String.self, forKey: .name)
        self.prefix = try container.decodeIfPresent(String.self, forKey: .prefix) ?? ""
        self.tokenHash = try container.decode(String.self, forKey: .tokenHash)
        self.salt = try container.decode(String.self, forKey: .salt)
        self.permissions = try container.decode(TokenPermissions.self, forKey: .permissions)
        self.createdAt = try container.decode(Date.self, forKey: .createdAt)
        self.lastUsedAt = try container.decodeIfPresent(Date.self, forKey: .lastUsedAt)
        self.expiresAt = try container.decodeIfPresent(Date.self, forKey: .expiresAt)
        self.isActive = try container.decode(Bool.self, forKey: .isActive)
        self.connectionAccess = try container.decodeIfPresent(ConnectionAccess.self, forKey: .connectionAccess) ?? .all
        self.isBridgeCredential = try container.decodeIfPresent(Bool.self, forKey: .isBridgeCredential) ?? false
        self.isClaudeAgentCredential = try container.decodeIfPresent(Bool.self, forKey: .isClaudeAgentCredential) ?? false
        // Lenient, so a bad value costs this grant only; the filter keeps a tier scope such as admin out.
        let storedExtraScopes = (try? container.decodeIfPresent([String].self, forKey: .extraScopes)) ?? []
        self.extraScopes = Set(storedExtraScopes.compactMap(MCPScope.init(rawValue:)))
            .intersection(MCPScope.optionalGrants)
        // Strict, unlike extraScopes: a profile only narrows, so a damaged value read as absent would widen the token.
        if container.contains(.toolProfile) {
            self.toolProfile = try container.decode(MCPToolProfile.self, forKey: .toolProfile)
        } else {
            self.toolProfile = nil
        }
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(id, forKey: .id)
        try container.encode(name, forKey: .name)
        try container.encode(prefix, forKey: .prefix)
        try container.encode(tokenHash, forKey: .tokenHash)
        try container.encode(salt, forKey: .salt)
        try container.encode(permissions, forKey: .permissions)
        try container.encode(connectionAccess, forKey: .connectionAccess)
        try container.encode(createdAt, forKey: .createdAt)
        try container.encodeIfPresent(lastUsedAt, forKey: .lastUsedAt)
        try container.encodeIfPresent(expiresAt, forKey: .expiresAt)
        try container.encode(isBridgeCredential, forKey: .isBridgeCredential)
        if isClaudeAgentCredential {
            try container.encode(isClaudeAgentCredential, forKey: .isClaudeAgentCredential)
        }
        try container.encode(isActive, forKey: .isActive)
        if !extraScopes.isEmpty {
            try container.encode(extraScopes.map(\.rawValue).sorted(), forKey: .extraScopes)
        }
        try container.encodeIfPresent(toolProfile, forKey: .toolProfile)
    }
}

enum MCPToolProfile: String, Codable, Sendable {
    // The chat's Ask mode: the schema lookups, no rows, no history.
    case schemaLookup

    var scopes: Set<MCPScope> {
        switch self {
        case .schemaLookup:
            [.toolsRead]
        }
    }

    var toolNames: Set<String> {
        switch self {
        case .schemaLookup:
            [
                ListConnectionsTool.name,
                GetConnectionStatusTool.name,
                ListDatabasesTool.name,
                ListSchemasTool.name,
                ListTablesTool.name,
                DescribeTableTool.name,
                GetTableDdlTool.name
            ]
        }
    }
}

enum TokenPermissions: String, Codable, Sendable, CaseIterable, Identifiable {
    case readOnly
    case readWrite
    case fullAccess

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .readOnly:
            String(localized: "Read Only")
        case .readWrite:
            String(localized: "Read & Write")
        case .fullAccess:
            String(localized: "Full Access")
        }
    }

    var summary: String {
        switch self {
        case .readOnly:
            String(localized: "Read schema and run SELECT queries.")
        case .readWrite:
            String(localized: "Read schema and run any non-destructive query, including INSERT, UPDATE, and DELETE.")
        case .fullAccess:
            String(localized: "Full access including destructive DDL after explicit confirmation.")
        }
    }

    var scopes: Set<MCPScope> {
        switch self {
        case .readOnly:
            MCPScope.readOnlySet
        case .readWrite:
            MCPScope.readWriteSet
        case .fullAccess:
            MCPScope.fullAccessSet
        }
    }
}

actor MCPTokenStore {
    static let stdioBridgeTokenName = "__stdio_bridge__"
    static let claudeAgentTokenName = "__claude_agent__"
    static let bridgeTokenPermissions: TokenPermissions = .readWrite
    static let defaultTokenLifetime: TimeInterval = 90 * 24 * 60 * 60

    private static let logger = Logger(subsystem: "com.TablePro", category: "MCPTokenStore")

    // Fires when a user-managed token is added, revoked or removed; never for a last-used stamp.
    nonisolated let membershipChanges = MCPChangeSignal()

    private var tokens: [MCPAuthToken] = []
    // Stored entries this build cannot decode, kept as JSON so a save writes them back.
    private var undecodedEntries: [Data] = []
    // Set while the stored list could not be read: saving then would replace tokens nobody loaded.
    private var storedTokensUnread = false
    private let credentialStore: any MCPTokenCredentialStoring
    private let legacyStorageUrl: URL
    private var lastSavedAt: ContinuousClock.Instant = .now
    private static let saveCooldown: Duration = .seconds(60)

    // Called with the token id and the subject whose approvals ended with it, nil when they outlive it.
    private var revocationObservers: [UUID: @Sendable (String, MCPGrantSubject?) async -> Void] = [:]

    init(credentialStore: any MCPTokenCredentialStoring = MCPTokenKeychainStore()) {
        self.credentialStore = credentialStore
        let directory = AppStorageEnvironment.shared.applicationSupportRoot.appendingPathComponent("TablePro")
        self.legacyStorageUrl = directory.appendingPathComponent("mcp-tokens.json")
    }

    @discardableResult
    func addRevocationObserver(_ handler: @escaping @Sendable (String, MCPGrantSubject?) async -> Void) -> UUID {
        let id = UUID()
        revocationObservers[id] = handler
        return id
    }

    func removeRevocationObserver(_ id: UUID) {
        revocationObservers.removeValue(forKey: id)
    }

    // Pairing and Settings mint without a profile; only the Claude Agent mint passes one.
    func generate(
        name: String,
        permissions: TokenPermissions,
        connectionAccess: ConnectionAccess,
        expiresAt: Date?,
        isBridgeCredential: Bool,
        isClaudeAgentCredential: Bool,
        extraScopes: Set<MCPScope>
    ) throws -> (token: MCPAuthToken, plaintext: String) {
        try generate(
            name: name,
            permissions: permissions,
            connectionAccess: connectionAccess,
            expiresAt: expiresAt,
            isBridgeCredential: isBridgeCredential,
            isClaudeAgentCredential: isClaudeAgentCredential,
            extraScopes: extraScopes,
            toolProfile: nil
        )
    }

    // Only the bridge's and the agent's own mints may take their names: a pairing client picks its name,
    // and the window labels both names as TablePro's own. loadFromDisk enforces the same for older tokens.
    func generate(
        name: String,
        permissions: TokenPermissions,
        connectionAccess: ConnectionAccess,
        expiresAt: Date?,
        isBridgeCredential: Bool,
        isClaudeAgentCredential: Bool,
        extraScopes: Set<MCPScope>,
        toolProfile: MCPToolProfile?
    ) throws -> (token: MCPAuthToken, plaintext: String) {
        let isAgentMint = isClaudeAgentCredential && !isBridgeCredential
        let claimsReservedName = (!isBridgeCredential && name == Self.stdioBridgeTokenName)
            || (!isAgentMint && name == Self.claudeAgentTokenName)
        let name = claimsReservedName ? Self.clientName(claiming: name) : name
        // The bridge credential is dropped at every load, so it alone may live in memory only.
        if !isBridgeCredential, !adoptStoredTokensIfUnread() {
            Self.logger.error("Refused to mint an MCP token: the stored list is still unreadable")
            throw MCPTokenStoreError.storedTokensUnreadable
        }
        let plaintext = "tp_" + Self.base64UrlEncode(try Self.randomBytes(count: 32))
        let saltBase64 = try Self.randomBytes(count: 16).base64EncodedString()
        let hash = Self.computeHash(salt: saltBase64, plaintext: plaintext)

        let token = MCPAuthToken(
            id: UUID(),
            name: name,
            prefix: String(plaintext.prefix(8)),
            tokenHash: hash,
            salt: saltBase64,
            permissions: permissions,
            connectionAccess: connectionAccess,
            createdAt: Date.now,
            lastUsedAt: nil,
            expiresAt: expiresAt,
            isActive: true,
            isBridgeCredential: isBridgeCredential,
            isClaudeAgentCredential: isAgentMint,
            extraScopes: isBridgeCredential ? [] : extraScopes,
            toolProfile: toolProfile
        )

        tokens.append(token)
        // A token the Keychain did not take would vanish at the next launch while the client still holds it.
        if !save(), !isBridgeCredential {
            tokens.removeAll { $0.id == token.id }
            Self.logger.error("Refused to hand out an MCP token the Keychain did not save")
            throw MCPTokenStoreError.notSaved
        }

        Self.logger.info("Generated MCP token '\(name, privacy: .private(mask: .hash))'")
        MCPAuditLogger.logTokenCreated(tokenId: token.id, tokenName: name)
        if token.isUserManaged {
            membershipChanges.send()
        }
        return (token, plaintext)
    }

    func resolve(bearerToken: String) -> Result<MCPAuthToken, MCPTokenValidationError> {
        guard let index = index(presenting: bearerToken) else { return .failure(.unknownToken) }
        if tokens[index].isExpired { return .failure(.expired) }
        if !tokens[index].isActive { return .failure(.revoked) }

        tokens[index].lastUsedAt = Date.now
        saveIfCooldownElapsed()
        return .success(tokens[index])
    }

    func validate(bearerToken: String) -> MCPAuthToken? {
        try? resolve(bearerToken: bearerToken).get()
    }

    @discardableResult
    func revoke(tokenId: UUID) -> Bool {
        guard let index = tokens.firstIndex(where: { $0.id == tokenId }) else {
            Self.logger.warning("Attempted to revoke non-existent token \(tokenId.uuidString, privacy: .public)")
            // A token the store no longer holds leaves nothing unsaved to warn about.
            return true
        }

        tokens[index].isActive = false
        let revokedName = tokens[index].name
        let withdrawn = tokens[index].subjectWithdrawnWhenEnded
        let isUserManaged = tokens[index].isUserManaged
        let persisted = save()
        notifyRevocationObservers(tokenId: tokenId, withdrawing: withdrawn)
        if isUserManaged {
            membershipChanges.send()
        }

        Self.logger.info("Revoked MCP token '\(revokedName, privacy: .private(mask: .hash))'")
        MCPAuditLogger.logTokenRevoked(tokenId: tokenId, tokenName: revokedName)
        return persisted
    }

    // The shared bridge credential is refused: any process that reads the handshake file holds it.
    func revoke(presentedToken: String) -> MCPTokenRevocationOutcome {
        guard let index = index(presenting: presentedToken) else { return .unknown }
        let token = tokens[index]
        if token.isBridgeCredential { return .bridgeCredential }
        guard token.isActive else {
            // An earlier revoke may have failed to save, so a retry saves again before it confirms.
            return save() ? .alreadyRevoked : .notPersisted
        }
        return revoke(tokenId: token.id) ? .revoked : .notPersisted
    }

    // False when the Keychain write failed: the token stops working now, but until a later save lands a
    // restart brings it back.
    @discardableResult
    func delete(tokenId: UUID) -> Bool {
        remove(tokenId: tokenId, withdrawsApprovals: true)
    }

    // A Claude Agent turn ends its own token this way: the approvals belong to the agent, not to one turn.
    @discardableResult
    func retire(tokenId: UUID) -> Bool {
        remove(tokenId: tokenId, withdrawsApprovals: false)
    }

    // A rotation revokes nothing, so no observer hears of it; any other token goes through delete.
    func dropSupersededBridgeCredential(tokenId: UUID) {
        guard let index = tokens.firstIndex(where: { $0.id == tokenId }), tokens[index].isBridgeCredential else {
            delete(tokenId: tokenId)
            return
        }
        tokens.remove(at: index)
        save()
        Self.logger.info("Dropped the superseded bridge credential")
    }

    @discardableResult
    private func remove(tokenId: UUID, withdrawsApprovals: Bool) -> Bool {
        guard let index = tokens.firstIndex(where: { $0.id == tokenId }) else {
            Self.logger.warning("Attempted to delete non-existent token \(tokenId.uuidString, privacy: .public)")
            return true
        }

        let name = tokens[index].name
        let withdrawn = withdrawsApprovals ? tokens[index].subjectWithdrawnWhenEnded : nil
        let isUserManaged = tokens[index].isUserManaged
        tokens.remove(at: index)
        let persisted = save()
        notifyRevocationObservers(tokenId: tokenId, withdrawing: withdrawn)
        if isUserManaged {
            membershipChanges.send()
        }

        Self.logger.info("Deleted MCP token '\(name, privacy: .private(mask: .hash))'")
        return persisted
    }

    private func notifyRevocationObservers(tokenId: UUID, withdrawing subject: MCPGrantSubject?) {
        let observers = Array(revocationObservers.values)
        let key = tokenId.uuidString
        for observer in observers {
            Task { await observer(key, subject) }
        }
    }

    private func index(presenting plaintext: String) -> Int? {
        adoptStoredTokensIfUnread()
        return tokens.firstIndex { token in
            Self.constantTimeCompare(Self.computeHash(salt: token.salt, plaintext: plaintext), token.tokenHash)
        }
    }

    func list() -> [MCPAuthToken] {
        tokens
    }

    func activeTokens() -> [MCPAuthToken] {
        tokens.filter { $0.isActive && !$0.isExpired }
    }

    func token(id: UUID) -> MCPAuthToken? {
        tokens.first { $0.id == id }
    }

    // Settings lists tokens while the server is stopped. It never writes, so it cannot race the store a start builds.
    nonisolated static func storedUserTokens(
        credentialStore: any MCPTokenCredentialStoring = MCPTokenKeychainStore()
    ) -> [MCPAuthToken]? {
        switch credentialStore.read() {
        case .found(let data):
            return decodeStored(data).tokens.filter { $0.isUserManaged && !isStaleBridge($0) }
        case .missing:
            return []
        case .unreadable:
            return nil
        }
    }

    func loadFromDisk() {
        undecodedEntries = []
        switch credentialStore.read() {
        case .found(let data):
            storedTokensUnread = false
            let stored = Self.decodeStored(data)
            tokens = stored.tokens
            undecodedEntries = stored.undecoded
            Self.logger.info("Loaded \(stored.tokens.count) MCP tokens from the keychain")
        case .missing:
            storedTokensUnread = false
            tokens = migrateLegacyFileIfPresent()
        case .unreadable:
            storedTokensUnread = true
            tokens = []
            Self.logger.error("MCP tokens could not be read; keeping new tokens in memory until they can")
            return
        }

        let staleCount = tokens.filter(Self.isStaleBridge).count
        tokens.removeAll(where: Self.isStaleBridge)
        let expiredAgentCount = tokens.filter(Self.isExpiredAgentToken).count
        tokens.removeAll(where: Self.isExpiredAgentToken)
        let renamedCount = tokens.filter(Self.claimsAgentName).count
        tokens = tokens.map(Self.releasingAgentName)
        guard staleCount > 0 || expiredAgentCount > 0 || renamedCount > 0 else { return }
        save()
        Self.logger.info(
            "Cleaned up \(staleCount) stale bridge and \(expiredAgentCount) expired agent token(s), renamed \(renamedCount) client token(s)"
        )
    }

    private static func isStaleBridge(_ token: MCPAuthToken) -> Bool {
        token.isBridgeCredential || token.name == stdioBridgeTokenName
    }

    // A turn that crashed never retired its token; once expired it opens nothing and only clutters the list.
    private static func isExpiredAgentToken(_ token: MCPAuthToken) -> Bool {
        token.isClaudeAgentCredential && token.isExpired
    }

    // Builds before the agent's name was reserved let a pairing client take it.
    private static func claimsAgentName(_ token: MCPAuthToken) -> Bool {
        token.name == claudeAgentTokenName && !token.isClaudeAgentCredential
    }

    private static func releasingAgentName(_ token: MCPAuthToken) -> MCPAuthToken {
        claimsAgentName(token) ? token.renamed(clientName(claiming: token.name)) : token
    }

    private static func clientName(claiming reservedName: String) -> String {
        reservedName + " (client)"
    }

    // One entry this build cannot decode costs that entry only, and it is written back untouched.
    static func decodeStored(_ data: Data) -> (tokens: [MCPAuthToken], undecoded: [Data]) {
        guard let entries = try? JSONSerialization.jsonObject(with: data) as? [Any] else {
            logger.error("Stored MCP tokens are not a JSON list; nothing in them can be recovered")
            return ([], [])
        }
        var tokens: [MCPAuthToken] = []
        var undecoded: [Data] = []
        for entry in entries {
            guard let fields = entry as? [String: Any],
                  let entryData = try? JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys])
            else { continue }
            do {
                tokens.append(try decoder.decode(MCPAuthToken.self, from: entryData))
            } catch {
                logger.error("Kept an MCP token this build cannot decode: \(error.publicLogShape, privacy: .public)")
                if fields["isBridgeCredential"] as? Bool != true {
                    undecoded.append(entryData)
                }
            }
        }
        return (tokens, undecoded)
    }

    static func encodeStored(tokens: [MCPAuthToken], undecoded: [Data]) throws -> Data {
        let data = try encoder.encode(tokens)
        guard !undecoded.isEmpty else { return data }
        var entries = try JSONSerialization.jsonObject(with: data) as? [Any] ?? []
        for entry in undecoded {
            entries.append(try JSONSerialization.jsonObject(with: entry))
        }
        return try JSONSerialization.data(withJSONObject: entries, options: [.sortedKeys])
    }

    // Returns false while the stored list is still unreadable. Once it reads, the tokens minted in
    // the meantime are merged over it, so neither side is lost.
    @discardableResult
    private func adoptStoredTokensIfUnread() -> Bool {
        guard storedTokensUnread else { return true }
        let stored: (tokens: [MCPAuthToken], undecoded: [Data])
        switch credentialStore.read() {
        case .unreadable:
            return false
        case .missing:
            stored = ([], [])
        case .found(let data):
            stored = Self.decodeStored(data)
        }
        storedTokensUnread = false
        let minted = Set(tokens.map(\.id))
        tokens = stored.tokens
            .filter { !minted.contains($0.id) && !Self.isStaleBridge($0) && !Self.isExpiredAgentToken($0) }
            .map(Self.releasingAgentName) + tokens
        undecodedEntries = stored.undecoded
        Self.logger.info("Read the stored MCP tokens after an earlier failure")
        return true
    }

    private func migrateLegacyFileIfPresent() -> [MCPAuthToken] {
        guard FileManager.default.fileExists(atPath: legacyStorageUrl.path) else { return [] }
        defer { try? FileManager.default.removeItem(at: legacyStorageUrl) }

        do {
            let data = try Data(contentsOf: legacyStorageUrl)
            let decoded = try Self.decoder.decode([MCPAuthToken].self, from: data)
            guard let encoded = try? Self.encoder.encode(decoded), credentialStore.write(encoded) else {
                Self.logger.error("Could not migrate MCP tokens into the keychain")
                return decoded
            }
            Self.logger.info("Migrated \(decoded.count) MCP tokens from the legacy file into the keychain")
            return decoded
        } catch {
            Self.logger.error("Failed to read legacy MCP tokens: \(error.publicLogShape, privacy: .public)")
            return []
        }
    }

    private func saveIfCooldownElapsed() {
        let now = ContinuousClock.now
        guard now - lastSavedAt > Self.saveCooldown else { return }
        save()
    }

    @discardableResult
    private func save() -> Bool {
        lastSavedAt = .now
        guard adoptStoredTokensIfUnread() else {
            Self.logger.error("MCP tokens not saved: the stored list is still unreadable")
            return false
        }
        do {
            let data = try Self.encodeStored(tokens: tokens, undecoded: undecodedEntries)
            guard credentialStore.write(data) else {
                Self.logger.error("Failed to write MCP tokens to the keychain")
                return false
            }
            return true
        } catch {
            Self.logger.error("Failed to encode MCP tokens: \(error.publicLogShape, privacy: .public)")
            return false
        }
    }

    private static let decoder: JSONDecoder = {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        return decoder
    }()

    private static let encoder: JSONEncoder = {
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        encoder.outputFormatting = [.sortedKeys]
        return encoder
    }()

    private static func randomBytes(count: Int) throws -> Data {
        var bytes = [UInt8](repeating: 0, count: count)
        let status = SecRandomCopyBytes(kSecRandomDefault, count, &bytes)
        guard status == errSecSuccess else {
            logger.error("Secure random generation failed (OSStatus \(status, privacy: .public))")
            throw MCPTokenStoreError.randomGenerationFailed(status)
        }
        return Data(bytes)
    }

    private static func computeHash(salt: String, plaintext: String) -> String {
        let input = salt + plaintext
        guard let data = input.data(using: .utf8) else { return "" }
        return SHA256.hash(data: data).hexEncoded
    }

    private static func base64UrlEncode(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    private static func constantTimeCompare(_ lhs: String, _ rhs: String) -> Bool {
        let lhsBytes = Array(lhs.utf8)
        let rhsBytes = Array(rhs.utf8)

        guard lhsBytes.count == rhsBytes.count else { return false }

        var result: UInt8 = 0
        for index in 0..<lhsBytes.count {
            result |= lhsBytes[index] ^ rhsBytes[index]
        }
        return result == 0
    }
}

// Fans one change out to every listener; a listener that falls behind holds one pending change, not each.
final class MCPChangeSignal: Sendable {
    private let listeners = OSAllocatedUnfairLock<[UUID: AsyncStream<Void>.Continuation]>(initialState: [:])

    func changes() -> AsyncStream<Void> {
        let (stream, continuation) = AsyncStream<Void>.makeStream(bufferingPolicy: .bufferingNewest(1))
        let id = UUID()
        listeners.withLock { $0[id] = continuation }
        continuation.onTermination = { [weak self] _ in
            self?.listeners.withLock { _ = $0.removeValue(forKey: id) }
        }
        return stream
    }

    func send() {
        let current = listeners.withLock { Array($0.values) }
        for continuation in current {
            continuation.yield()
        }
    }
}

enum MCPTokenBlob: Sendable, Equatable {
    case found(Data)
    case missing
    case unreadable
}

enum MCPTokenRevocationOutcome: Sendable, Equatable {
    case revoked
    case alreadyRevoked
    case unknown
    case bridgeCredential
    // Revoked in memory only: the Keychain write failed, so a restart brings the token back.
    case notPersisted
}

protocol MCPTokenRevoking: Sendable {
    func revoke(presentedToken: String) async -> MCPTokenRevocationOutcome
}

extension MCPTokenStore: MCPTokenRevoking {}

protocol MCPTokenCredentialStoring: Sendable {
    func read() -> MCPTokenBlob
    @discardableResult
    func write(_ data: Data) -> Bool
    func delete()
}

struct MCPTokenKeychainStore: MCPTokenCredentialStoring {
    private static let service = "com.TablePro"
    private static let account = "com.TablePro.mcpTokens"
    private static let isolatedKey = "mcpTokens"
    private static let logger = Logger(subsystem: "com.TablePro", category: "MCPTokenKeychainStore")

    private static var isolatedStore: (any KeychainStoring)? {
        AppStorageEnvironment.shared.isProductionStore ? nil : AppStorageEnvironment.shared.keychain
    }

    func read() -> MCPTokenBlob {
        if let isolatedStore = Self.isolatedStore {
            switch isolatedStore.readStringResult(forKey: Self.isolatedKey) {
            case .found(let encoded):
                // A value that is not base64 never becomes readable; treat it like any other corrupt blob.
                return .found(Data(base64Encoded: encoded) ?? Data())
            case .notFound:
                return .missing
            case .locked, .userCancelled, .authFailed, .error:
                return .unreadable
            }
        }

        var query = Self.baseQuery()
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne

        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound { return .missing }
        guard status == errSecSuccess, let data = result as? Data else {
            Self.logger.error("Keychain read failed (OSStatus \(status, privacy: .public))")
            return .unreadable
        }
        return .found(data)
    }

    @discardableResult
    func write(_ data: Data) -> Bool {
        if let isolatedStore = Self.isolatedStore {
            return isolatedStore.writeString(data.base64EncodedString(), forKey: Self.isolatedKey)
        }

        var addQuery = Self.baseQuery()
        addQuery[kSecValueData as String] = data
        addQuery[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly

        var status = SecItemAdd(addQuery as CFDictionary, nil)
        if status == errSecDuplicateItem {
            status = SecItemUpdate(
                Self.baseQuery() as CFDictionary,
                [kSecValueData as String: data] as CFDictionary
            )
        }
        guard status == errSecSuccess else {
            Self.logger.error("Keychain write failed (OSStatus \(status, privacy: .public))")
            return false
        }
        return true
    }

    func delete() {
        if let isolatedStore = Self.isolatedStore {
            isolatedStore.delete(forKey: Self.isolatedKey)
            return
        }
        let status = SecItemDelete(Self.baseQuery() as CFDictionary)
        if status != errSecSuccess, status != errSecItemNotFound {
            Self.logger.error("Keychain delete failed (OSStatus \(status, privacy: .public))")
        }
    }

    private static func baseQuery() -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecUseDataProtectionKeychain as String: true
        ]
    }
}
