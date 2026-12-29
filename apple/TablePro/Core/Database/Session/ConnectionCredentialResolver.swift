//
//  ConnectionCredentialResolver.swift
//  TablePro
//

import Foundation
import TableProGoogleCloud
import TableProPluginKit
import TableProUtilities

struct PgpassLookup: Hashable {
    let host: String
    let port: Int
    let database: String
    let username: String
}

// A connection signs in with one of: an IAM token minted per sign-in, a prompted override, a `PasswordSource` (a
// Vault database role answers for the username too), `~/.pgpass`, or the Keychain.
@MainActor
enum ConnectionCredentialResolver {
    static func resolvePassword(
        for connection: DatabaseConnection,
        fields: [String: String],
        override: String? = nil,
        deadline: ConnectionDeadline? = nil
    ) async throws -> String {
        try await resolveSignIn(for: connection, fields: fields, override: override, deadline: deadline).password
    }

    // A nil username keeps the connection's own; Redshift IAM and a Vault database role hand back another.
    // A sign-in that carries a lease belongs to whoever uses it, which releases it when done. `leaseOwner` replaces
    // `credentialOwner(for:)`, for a Vault user that must not be shared.
    static func resolveSignIn(
        for connection: DatabaseConnection,
        fields: [String: String],
        override: String? = nil,
        deadline: ConnectionDeadline? = nil,
        leaseOwner: UUID? = nil,
        connectionStorage: ConnectionStorage = .shared,
        profileStorage: CredentialProfileStorage = .shared
    ) async throws -> ResolvedSignIn {
        if let minter = iamPasswordMinter(for: connection, fields: fields) {
            return try await minter.mint(deadline: deadline)
        }
        if signsInWithoutPassword(connection) {
            return ResolvedSignIn(username: nil, password: "")
        }
        return try await resolveStoredSignIn(
            for: connection,
            override: override,
            leaseOwner: leaseOwner ?? credentialOwner(for: connection),
            connectionStorage: connectionStorage,
            profileStorage: profileStorage
        )
    }

    // A ticket or a browser signs in, so a password source left on the connection is never run.
    private static func signsInWithoutPassword(_ connection: DatabaseConnection) -> Bool {
        KerberosAuthFields.isSelected(in: connection.additionalFields)
            || PluginManager.shared.additionalConnectionFields(for: connection.type)
            .signsInWithEntraBrowser(forValues: connection.additionalFields)
    }

    // A lease is a database user Vault creates, so a caller that only wants to know whether a password exists asks this.
    static func signsInWithLease(_ connection: DatabaseConnection) -> Bool {
        effectivePasswordSource(for: connection)?.vaultDatabaseRole != nil
    }

    private static func effectivePasswordSource(for connection: DatabaseConnection) -> PasswordSource? {
        if case .profile(let profileId) = connection.credentialMode,
           let profile = CredentialProfileStorage.shared.profile(for: profileId) {
            guard case .source(let source) = profile.passwordMode else { return nil }
            return source
        }
        return connection.passwordSource
    }

    private static func resolveStoredSignIn(
        for connection: DatabaseConnection,
        override: String?,
        leaseOwner: UUID,
        connectionStorage: ConnectionStorage,
        profileStorage: CredentialProfileStorage
    ) async throws -> ResolvedSignIn {
        if let override { return ResolvedSignIn(username: nil, password: override) }
        if case .profile(let profileId) = connection.credentialMode,
           let profile = profileStorage.profile(for: profileId) {
            return try await resolveProfileSignIn(
                profile,
                for: connection,
                leaseOwner: leaseOwner,
                connectionStorage: connectionStorage,
                profileStorage: profileStorage
            )
        }
        if let passwordSource = connection.passwordSource {
            guard connectionStorage.storeIsTrusted else {
                throw PasswordSourceResolver.ResolutionError.storeNotTrusted
            }
            return try await resolveSource(passwordSource, for: connection, leaseOwner: leaseOwner)
        }
        if connection.usePgpass, readsPgpass(connection) {
            return ResolvedSignIn(username: nil, password: pgpassPassword(for: connection, username: resolveUsername(for: connection)))
        }
        let password = await storedPassword(
            connectionStorage.passwordRead(for: connection.id),
            of: connection,
            in: connectionStorage
        )
        return ResolvedSignIn(username: nil, password: password)
    }

    private static func storedPassword(
        _ read: DeferredSecretRead,
        of connection: DatabaseConnection,
        in connectionStorage: ConnectionStorage
    ) async -> String {
        await DialedSecrets.read([read], for: connection, storage: connectionStorage)[read.key] ?? ""
    }

    private static func resolveSource(
        _ source: PasswordSource,
        for connection: DatabaseConnection,
        leaseOwner: UUID
    ) async throws -> ResolvedSignIn {
        if case .vaultDatabaseRole(let role) = source {
            return try await VaultDatabaseCredentials.shared.signIn(
                role,
                owner: leaseOwner,
                for: connection.id,
                interactive: false
            )
        }
        let password = try await PasswordSourceResolver.resolve(source, for: ConnectionScriptContext(connection: connection))
        return ResolvedSignIn(username: nil, password: password)
    }

    /// The username a connect signs in as.
    ///
    /// `CredentialProfileStorage.writeUsernameThrough` keeps `connection.username` current for
    /// every other reader, which is most of them. This covers the window before one of those writes
    /// has run: a profile edited on another Mac and synced down, or a connection whose store could
    /// not be written.
    static func resolveUsername(for connection: DatabaseConnection) -> String {
        guard case .profile(let profileId) = connection.credentialMode,
              let profile = CredentialProfileStorage.shared.profile(for: profileId)
        else { return connection.username }
        return profile.username
    }

    // A profile answers for every connection linked to it: one prompt per launch, one Vault user while its lease lives.
    static func credentialOwner(for connection: DatabaseConnection) -> UUID {
        connection.credentialMode.profileId ?? connection.id
    }

    /// Whether a connect has to ask for the password, which a linked profile answers for.
    static func promptsForPassword(_ connection: DatabaseConnection) -> Bool {
        guard case .profile(let profileId) = connection.credentialMode,
              let profile = CredentialProfileStorage.shared.profile(for: profileId)
        else { return connection.promptForPassword }
        switch profile.passwordMode {
        case .prompt: return true
        case .pgpass: return !readsPgpass(connection)
        case .stored, .source: return false
        }
    }

    // ~/.pgpass is libpq's file. Another engine can dial a host list the lookup never saw, so it asks instead.
    static func readsPgpass(_ connection: DatabaseConnection) -> Bool {
        PluginManager.shared.additionalConnectionFields(for: connection.type).contains { $0.id == "usePgpass" }
    }

    private static func resolveProfileSignIn(
        _ profile: CredentialProfile,
        for connection: DatabaseConnection,
        leaseOwner: UUID,
        connectionStorage: ConnectionStorage,
        profileStorage: CredentialProfileStorage
    ) async throws -> ResolvedSignIn {
        switch profile.passwordMode {
        case .stored:
            let password = await storedPassword(
                profileStorage.passwordRead(for: profile.id),
                of: connection,
                in: connectionStorage
            )
            return ResolvedSignIn(username: nil, password: password)
        case .prompt:
            // The prompt's answer arrives as `override`; reaching here means it was declined or the connect is unattended.
            return ResolvedSignIn(username: nil, password: "")
        case .pgpass:
            guard readsPgpass(connection) else { return ResolvedSignIn(username: nil, password: "") }
            return ResolvedSignIn(username: nil, password: pgpassPassword(for: connection, username: profile.username))
        case .source(let source):
            // A source can name a shell command, or a Vault address to send a token to.
            guard profileStorage.storeIsTrusted else {
                throw PasswordSourceResolver.ResolutionError.profileStoreNotTrusted
            }
            return try await resolveSource(source, for: connection, leaseOwner: leaseOwner)
        }
    }

    private static func pgpassPassword(for connection: DatabaseConnection, username: String) -> String {
        let lookup = pgpassLookup(for: connection, username: username)
        return PgpassReader.resolve(
            host: lookup.host,
            port: lookup.port,
            database: lookup.database,
            username: lookup.username
        ) ?? ""
    }

    // What libpq looks up in ~/.pgpass: a socket by its directory, a blank user as the login name.
    nonisolated static func pgpassLookup(for connection: DatabaseConnection, username: String) -> PgpassLookup {
        var host = connection.preTunnelHost ?? connection.host
        var port = connection.preTunnelPort ?? connection.port
        if connection.type.localSocketIsDirectory, let socket = connection.localSocketEndpoint {
            host = socket.path
            port = socket.port
        }
        return PgpassLookup(
            host: PostgreSQLLocalSocket.pgpassHost(forHost: host),
            port: port,
            database: connection.database,
            username: PgpassReader.effectiveUsername(username)
        )
    }

    // The connections `iamPasswordMinter` gives an RDS token, which names the host it is signed for.
    nonisolated static func signsRDSToken(for connection: DatabaseConnection) -> Bool {
        guard case .aws = connection.iamSignIn else { return false }
        return connection.type != .redshift && connection.type != .redis && !connection.resolvesAWSIAMInDriver
    }

    // The AWS token is signed for the resolved username: `connection.username` can lag behind its profile.
    static func iamPasswordMinter(
        for connection: DatabaseConnection,
        fields: [String: String]
    ) -> IAMPasswordMinter? {
        switch connection.iamSignIn {
        case .aws(let source) where connection.type == .redshift:
            return .redshift(RedshiftIAMSignIn(connection: connection, source: source, fields: fields))
        case .aws(let source):
            guard !connection.resolvesAWSIAMInDriver else { return nil }
            return .aws(AWSIAMTokenSigner(
                connection: connection,
                source: source,
                username: resolveUsername(for: connection),
                fields: fields
            ))
        case .googleCloud(.applicationDefault):
            return .googleCloud(CloudSQLIAMLogin(connectionId: connection.id, source: .applicationDefault))
        case .googleCloud(.serviceAccount):
            let key = fields[GoogleCloudSQLAuthFields.serviceAccountKeyFieldId] ?? ""
            return .googleCloud(CloudSQLIAMLogin(connectionId: connection.id, source: .serviceAccountKey(key)))
        case nil:
            return nil
        }
    }

    nonisolated static func credentialRequestTimeout(
        for deadline: ConnectionDeadline,
        at now: ContinuousClock.Instant = .now
    ) -> TimeInterval {
        TimeInterval(max(1, deadline.remainingMilliseconds(at: now))) / 1_000
    }
}

struct ResolvedSignIn: Equatable, Sendable {
    let username: String?
    let password: String
    let lease: VaultLeaseHold?

    init(username: String?, password: String, lease: VaultLeaseHold? = nil) {
        self.username = username
        self.password = password
        self.lease = lease
    }
}
