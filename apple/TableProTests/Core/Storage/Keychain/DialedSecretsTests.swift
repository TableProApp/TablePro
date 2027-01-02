import Foundation
import os
@testable import TablePro
import TableProFFI
import TableProSSHConfig
import Testing

// Runs a hook once inside the next read of a key, as a pull landing on the core's thread would, and one inside each
// write.
private final class HookedKeychain: KeychainStoring, @unchecked Sendable {
    let base = ScopeRecordingKeychain()
    private let lock = NSLock()
    private var readHooks: [String: @Sendable () -> Void] = [:]
    private var writeHook: (@Sendable (String) -> Void)?

    func duringRead(of key: String, _ hook: @escaping @Sendable () -> Void) {
        lock.withLock { readHooks[key] = hook }
    }

    func onWrite(_ hook: @escaping @Sendable (String) -> Void) {
        lock.withLock { writeHook = hook }
    }

    func writeString(_ value: String, forKey key: String) -> Bool {
        writeString(value, forKey: key, deviceOnly: false)
    }

    func writeString(_ value: String, forKey key: String, deviceOnly: Bool) -> Bool {
        lock.withLock { writeHook }?(key)
        return base.writeString(value, forKey: key, deviceOnly: deviceOnly)
    }

    func readStringResult(forKey key: String) -> KeychainStringResult {
        readStringResult(forKey: key, deviceOnly: false)
    }

    func readStringResult(forKey key: String, deviceOnly: Bool) -> KeychainStringResult {
        lock.withLock { readHooks.removeValue(forKey: key) }?()
        return base.readStringResult(forKey: key, deviceOnly: deviceOnly)
    }

    func delete(forKey key: String) {
        base.delete(forKey: key)
    }

    func delete(forKey key: String, deviceOnly: Bool) {
        base.delete(forKey: key, deviceOnly: deviceOnly)
    }

    func removeOwnItem(forKey key: String) -> Bool {
        base.delete(forKey: key, deviceOnly: true)
        return true
    }

    func removeSyncedCopy(forKey key: String) -> Bool {
        base.removeSyncedCopy(forKey: key)
    }

    func deviceOnlyKeys(endingWith suffix: String) -> [String]? {
        base.deviceOnlyKeys(endingWith: suffix)
    }
}

// The test's storage, for a hook that runs on the reading thread and hops to the main actor to write.
private struct MainActorBox<Value>: @unchecked Sendable {
    let value: Value

    func onMain(_ body: @MainActor (Value) -> Void) {
        DispatchQueue.main.sync {
            MainActor.assumeIsolated { body(value) }
        }
    }
}

@MainActor
struct DialedSecretsTests {
    private let keychain = HookedKeychain()
    private let suite: EphemeralDefaults
    private let connections: ConnectionStorage
    private let profiles: CredentialProfileStorage
    private let sshProfiles: SSHProfileStorage
    private let synced: KeychainSyncedSecrets

    init() throws {
        suite = try EphemeralDefaults()
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro-tests")
            .appendingPathComponent("dialed-secrets-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let tracker = SyncJournalRecorder()
        let integrity = ConnectionStoreIntegrity(keySource: StoredIntegrityKeySource(store: InMemoryKeychain()))
        let connectionStorage = ConnectionStorage(
            fileURL: directory.appendingPathComponent("connections.json"),
            userDefaults: suite.defaults,
            syncJournal: tracker.journal,
            keychain: keychain,
            appEvents: AppEvents(),
            integrity: integrity
        )
        connections = connectionStorage
        profiles = CredentialProfileStorage(keychain: keychain, syncJournal: tracker.journal, connectionStorage: connectionStorage)
        sshProfiles = SSHProfileStorage(keychain: keychain, syncJournal: tracker.journal, connectionStorage: connectionStorage)
        synced = KeychainSyncedSecrets(keychain: keychain, landings: connectionStorage.library.secretLandings)
    }

    private func passwordKey(_ id: UUID) -> String { "com.TablePro.password.\(id.uuidString)" }

    private func reference(_ parent: SyncedSecretParentTag, _ id: UUID, _ kind: String) -> SyncedSecretRef {
        SyncedSecretRef(parent: parent, parentId: id.uuidString, kind: kind)
    }

    // A connection whose password is this Mac's own item, as on TablePro Sync.
    private func savedConnection(host: String = "db.example.com") -> DatabaseConnection {
        var connection = TestFixtures.makeConnection(type: .postgresql)
        connection.host = host
        #expect(connections.addConnection(connection))
        keychain.base.seedLocal("before", forKey: passwordKey(connection.id))
        return connection
    }

    private func signIn(_ connection: DatabaseConnection) async throws -> String {
        try await ConnectionCredentialResolver.resolveSignIn(
            for: connection,
            fields: [:],
            connectionStorage: connections,
            profileStorage: profiles
        ).password
    }

    private func passwordReads(of connection: DatabaseConnection) -> Int {
        keychain.base.reads.filter { $0.key == passwordKey(connection.id) }.count
    }

    @Test("A connect whose connection nothing moved signs in with the stored password")
    func unchangedConnectionUsesTheStoredPassword() async throws {
        let connection = savedConnection()

        let password = try await DialedSecrets.$source.withValue(connection) {
            try await signIn(connection)
        }

        #expect(password == "before")
    }

    @Test("A secret that lands while the connect reads the Keychain is not used, and the connect asks as for none")
    func landingDuringTheReadDropsTheSecret() async throws {
        let connection = savedConnection()
        let synced = synced
        let landed = reference(.connection, connection.id, "password")
        keychain.duringRead(of: passwordKey(connection.id)) {
            try? synced.store(secret: landed, value: "moved")
        }

        let password = try await signIn(connection)

        #expect(password.isEmpty)
        #expect(keychain.base.localValue(forKey: passwordKey(connection.id)) == "moved")
    }

    @Test("A write to another connection while the Keychain is read keeps the secret")
    func unrelatedWriteDuringTheReadKeepsTheSecret() async throws {
        let connection = savedConnection()
        var other = savedConnection(host: "other.example.com")
        other.host = "elsewhere.example.com"
        let moved = other
        let storage = MainActorBox(value: connections)
        keychain.duringRead(of: passwordKey(connection.id)) {
            storage.onMain { $0.updateConnection(moved) }
        }

        let password = try await signIn(connection)

        #expect(password == "before")
        #expect(connections.loadConnection(id: other.id)?.host == "elsewhere.example.com")
    }

    @Test("A destination saved here while the Keychain is read drops the secret")
    func destinationSavedDuringTheReadDropsTheSecret() async throws {
        let connection = savedConnection()
        var moved = connection
        moved.port = 6_543
        let saved = moved
        let storage = MainActorBox(value: connections)
        keychain.duringRead(of: passwordKey(connection.id)) {
            storage.onMain { $0.updateConnection(saved) }
        }

        let password = try await DialedSecrets.$source.withValue(connection) {
            try await signIn(connection)
        }

        #expect(password.isEmpty)
    }

    @Test("A session dialing where the library no longer points reads no stored password")
    func sessionThatPointsElsewhereReadsNothing() async throws {
        let dialed = savedConnection(host: "old.example.com")
        var moved = dialed
        moved.host = "new.example.com"
        connections.updateConnection(moved)
        let before = passwordReads(of: dialed)

        let password = try await DialedSecrets.$source.withValue(dialed) {
            try await signIn(dialed)
        }

        #expect(password.isEmpty)
        #expect(passwordReads(of: dialed) == before)
    }

    @Test("A session that moved to another database, or whose label changed since, still signs in with the stored password")
    func sessionOnAnotherDatabaseKeepsThePassword() async throws {
        var session = savedConnection()
        var labeled = session
        labeled.additionalFields[ConnectionEnvironment.fieldKey] = ConnectionEnvironment.production.rawValue
        labeled.commitMode = .manual
        connections.updateConnection(labeled)
        session.database = "reporting"

        let password = try await DialedSecrets.$source.withValue(session) {
            try await signIn(session)
        }

        #expect(password == "before")
    }

    @Test("A secret landed since the library was read sends the library to be read again, and is used where it points")
    func landingBeforeTheLibraryIsReadBackReadsItFirst() async throws {
        let connection = savedConnection()
        try synced.store(secret: reference(.connection, connection.id, "password"), value: "landed")
        #expect(connections.library.landingsRead < connections.library.secretLandings.sequence)

        let password = try await DialedSecrets.$source.withValue(connection) {
            try await signIn(connection)
        }

        #expect(password == "landed")
        #expect(connections.library.landingsRead == connections.library.secretLandings.sequence)
    }

    @Test("A move the core wrote that this Mac has not read back yet never takes its new secret to the old destination")
    func unreadMoveKeepsTheNewSecretFromTheOldDestination() async throws {
        let fixture = try CoreLibraryFixture()
        let storage = fixture.launch()
        var dialed = TestFixtures.makeConnection(type: .postgresql)
        dialed.host = "old.example.com"
        #expect(storage.addConnection(dialed, password: "old"))
        try await fixture.writeAsTheCore { $0.connections[0].connection.host = "new.example.com" }
        let synced = KeychainSyncedSecrets(keychain: fixture.keychain, landings: storage.library.secretLandings)
        try synced.store(secret: reference(.connection, dialed.id, "password"), value: "new")
        let profiles = CredentialProfileStorage(keychain: fixture.keychain, syncJournal: fixture.journal.journal, connectionStorage: storage)
        let signIn = { (connection: DatabaseConnection) in
            try await ConnectionCredentialResolver.resolveSignIn(
                for: connection,
                fields: [:],
                connectionStorage: storage,
                profileStorage: profiles
            ).password
        }

        let toOld = try await DialedSecrets.$source.withValue(dialed) { try await signIn(dialed) }
        let moved = try #require(storage.loadConnection(id: dialed.id))
        let toNew = try await DialedSecrets.$source.withValue(moved) { try await signIn(moved) }

        #expect(toOld.isEmpty)
        #expect(moved.host == "new.example.com")
        #expect(toNew == "new")
    }

    @Test("A secret that lands for the linked SSH profile while it is read is not used")
    func sshProfileLandingDuringTheReadDropsItsSecret() async throws {
        let profile = SSHProfile(name: "Bastion", host: "bastion.example.com", username: "deploy")
        #expect(sshProfiles.addProfile(profile))
        #expect(sshProfiles.saveSSHPassword("tunnel", for: profile.id))
        var connection = TestFixtures.makeConnection(type: .postgresql)
        connection.sshProfileId = profile.id
        connection.sshTunnelMode = .profile(id: profile.id, snapshot: profile.toSSHConfiguration())
        #expect(connections.addConnection(connection))
        let read = sshProfiles.secretRead(.password, for: profile.id)
        let synced = synced
        let landed = reference(.sshProfile, profile.id, "ssh_password")

        let before = await DialedSecrets.read([read], for: connection, storage: connections)
        keychain.duringRead(of: read.key) {
            try? synced.store(secret: landed, value: "moved")
        }
        let during = await DialedSecrets.read([read], for: connection, storage: connections)

        #expect(before[read.key] == "tunnel")
        #expect(during.isEmpty)
    }

    @Test("A profile move read back during the gate keeps its new secret from a dial that took the profile before")
    func profileMoveReadBackKeepsTheNewSecretFromTheOldServer() async throws {
        let fixture = try CoreLibraryFixture()
        let storage = fixture.launch()
        let sshProfiles = SSHProfileStorage(keychain: fixture.keychain, syncJournal: fixture.journal.journal, connectionStorage: storage)
        let profile = SSHProfile(name: "Bastion", host: "old-bastion.example.com", username: "deploy")
        #expect(sshProfiles.addProfile(profile))
        #expect(sshProfiles.saveSSHPassword("old", for: profile.id))
        var connection = TestFixtures.makeConnection(type: .postgresql)
        connection.sshProfileId = profile.id
        connection.sshTunnelMode = .profile(id: profile.id, snapshot: profile.toSSHConfiguration())
        #expect(storage.addConnection(connection))
        let routed = sshProfiles.refreshingLinkedProfile(connection)
        try await fixture.writeAsTheCore { $0.sshProfiles[0].ssh.host = "new-bastion.example.com" }
        let synced = KeychainSyncedSecrets(keychain: fixture.keychain, landings: storage.library.secretLandings)
        try synced.store(secret: reference(.sshProfile, profile.id, "ssh_password"), value: "new")
        let read = sshProfiles.secretRead(.password, for: profile.id)

        let withoutSource = await DialedSecrets.read([read], for: routed, storage: storage)
        let fromSource = await DialedSecrets.$source.withValue(routed) {
            await DialedSecrets.read([read], for: routed, storage: storage)
        }

        #expect(fromSource.isEmpty)
        #expect(withoutSource.isEmpty)
        #expect(sshProfiles.profile(for: profile.id)?.host == "new-bastion.example.com")
    }

    @Test("Test Connection's unsaved copy gets no profile secret that lands while it is read or after the profile moved")
    func unsavedCopyGuardsItsLinkedProfile() async throws {
        let profile = SSHProfile(name: "Bastion", host: "bastion.example.com", username: "deploy")
        #expect(sshProfiles.addProfile(profile))
        #expect(sshProfiles.saveSSHPassword("tunnel", for: profile.id))
        var copy = TestFixtures.makeConnection(type: .postgresql)
        copy.sshProfileId = profile.id
        copy.sshTunnelMode = .profile(id: profile.id, snapshot: profile.toSSHConfiguration())
        let read = sshProfiles.secretRead(.password, for: profile.id)
        let synced = synced
        let landed = reference(.sshProfile, profile.id, "ssh_password")

        let untouched = await DialedSecrets.read([read], for: copy, storage: connections)
        keychain.duringRead(of: read.key) {
            try? synced.store(secret: landed, value: "moved")
        }
        let during = await DialedSecrets.read([read], for: copy, storage: connections)
        var moved = profile
        moved.host = "elsewhere.example.com"
        #expect(sshProfiles.updateProfile(moved))
        let afterMove = await DialedSecrets.read([read], for: copy, storage: connections)

        #expect(untouched[read.key] == "tunnel")
        #expect(during.isEmpty)
        #expect(afterMove.isEmpty)
    }

    @Test("A row the library does not hold reads its secrets for the tunneled copy its dial started from")
    func unsavedRowBehindATunnelReadsItsSecret() async throws {
        var row = TestFixtures.makeConnection(type: .postgresql)
        row.host = "team-db.example.com"
        row.sshConfig = SSHConfiguration(enabled: true, host: "bastion.example.com", username: "deploy")
        row.sshTunnelMode = .inline(row.sshConfig)
        var tunneled = row
        tunneled.host = "127.0.0.1"
        tunneled.port = 54_321
        tunneled.sshConfig = SSHConfiguration()
        tunneled.sshTunnelMode = .disabled
        keychain.base.seedLocal("team", forKey: passwordKey(row.id))

        let password = try await DialedSecrets.$source.withValue(row) {
            try await signIn(tunneled)
        }

        #expect(password == "team")
    }

    @Test("A row Test Connection tunnels through an SSH profile gets no stored password once the profile moved")
    func testedRowBehindAMovedProfileReadsNothing() async throws {
        let bastion = SSHProfile(name: "Bastion", host: "bastion-a.example.com", username: "deploy")
        #expect(sshProfiles.addProfile(bastion))
        let reader = CredentialProfile(name: "Reader", username: "app_reader")
        #expect(profiles.addProfile(reader))
        #expect(profiles.savePassword("reader-pass", for: reader.id))
        var row = TestFixtures.makeConnection(type: .postgresql)
        row.credentialMode = .profile(id: reader.id)
        row.sshProfileId = bastion.id
        row.sshTunnelMode = .profile(id: bastion.id, snapshot: bastion.toSSHConfiguration())
        var tunneled = row
        tunneled.host = "127.0.0.1"
        tunneled.port = 54_321
        tunneled.sshConfig = SSHConfiguration()
        tunneled.sshTunnelMode = .disabled

        let before = try await DialedSecrets.$source.withValue(row) { try await signIn(tunneled) }
        var moved = bastion
        moved.host = "bastion-b.example.com"
        #expect(sshProfiles.updateProfile(moved))
        let after = try await DialedSecrets.$source.withValue(row) { try await signIn(tunneled) }

        #expect(before == "reader-pass")
        #expect(after.isEmpty)
    }

    @Test("A read that cannot wait gives a session no stored secret once the library points it elsewhere")
    func synchronousReadFollowsTheLibrary() {
        var connection = TestFixtures.makeConnection(type: .postgresql)
        connection.additionalFields["schemaRegistryUrl"] = "https://registry-a.example.com"
        #expect(connections.addConnection(connection))
        var edited = connection
        edited.additionalFields["schemaRegistryUrl"] = "https://registry-b.example.com"

        let before = DialedSecrets.storedSecretsGo(to: connection, storage: connections)
        connections.updateConnection(edited)
        let staleSession = DialedSecrets.storedSecretsGo(to: connection, storage: connections)
        let reopened = DialedSecrets.storedSecretsGo(to: edited, storage: connections)

        #expect(before)
        #expect(!staleSession)
        #expect(reopened)
    }

    @Test("A reader that shows secrets learns of a landing after it read the library back")
    func landingAfterTheReadBackIsSeen() throws {
        let connection = savedConnection()
        try synced.store(secret: reference(.connection, connection.id, "password"), value: "first")

        DialedSecrets.readLandingsBack(for: connection.id, storage: connections)
        let reading = DialedSecrets.reading(for: connection.id, storage: connections)
        let quiet = DialedSecrets.landed(since: reading, storage: connections)
        try synced.store(secret: reference(.connection, connection.id, "password"), value: "second")
        let moved = DialedSecrets.landed(since: reading, storage: connections)

        #expect(!quiet)
        #expect(moved)
        #expect(!DialedSecrets.holds(reading, storage: connections))
    }

    @Test("A reading holds until the library points the connection elsewhere, its SSH profile included")
    func readingHoldsUntilTheLibraryMoves() {
        let bastion = SSHProfile(name: "Bastion", host: "bastion-a.example.com", username: "deploy")
        #expect(sshProfiles.addProfile(bastion))
        var connection = savedConnection()
        connection.sshProfileId = bastion.id
        connection.sshTunnelMode = .profile(id: bastion.id, snapshot: bastion.toSSHConfiguration())
        connections.updateConnection(connection)
        let reading = DialedSecrets.reading(for: connection.id, storage: connections)

        var renamed = connection
        renamed.name = "Renamed"
        connections.updateConnection(renamed)
        let afterRename = DialedSecrets.holds(reading, storage: connections)
        var moved = bastion
        moved.host = "bastion-b.example.com"
        #expect(sshProfiles.updateProfile(moved))
        let afterMove = DialedSecrets.holds(reading, storage: connections)
        let fresh = DialedSecrets.reading(for: connection.id, storage: connections)

        #expect(afterRename)
        #expect(!afterMove)
        #expect(DialedSecrets.holds(fresh, storage: connections))
    }

    @Test("A reading taken while a landing is unread holds only once the library read it back and nothing moved")
    func readingWithAnUnreadLandingWaitsForTheReadBack() throws {
        let connection = savedConnection()
        try synced.store(secret: reference(.connection, connection.id, "password"), value: "landed")

        let unread = DialedSecrets.reading(for: connection.id, storage: connections)
        let beforeReadBack = DialedSecrets.holds(unread, storage: connections)
        DialedSecrets.readLandingsBack(for: connection.id, storage: connections)
        let afterReadBack = DialedSecrets.holds(unread, storage: connections)

        #expect(!beforeReadBack)
        #expect(afterReadBack)
    }

    @Test("A connection the library no longer holds holds no reading")
    func deletedConnectionHoldsNoReading() {
        let connection = savedConnection()
        let reading = DialedSecrets.reading(for: connection.id, storage: connections)
        connections.deleteConnection(connection)

        #expect(!DialedSecrets.holds(reading, storage: connections))
    }

    @Test("A connection the library does not hold, as one Test Connection tries unsaved, reads its secrets as before")
    func unsavedConnectionReadsAsBefore() async throws {
        let connection = TestFixtures.makeConnection(type: .postgresql)
        keychain.base.seedLocal("typed", forKey: passwordKey(connection.id))

        #expect(try await signIn(connection) == "typed")
    }

    @Test("A pulled secret is told as landed before it reaches the Keychain, and so is a removal")
    func landingIsToldBeforeTheKeychainChanges() throws {
        let id = UUID()
        let landings = connections.library.secretLandings
        let seen = OSAllocatedUnfairLock<[UInt64]>(initialState: [])
        keychain.onWrite { _ in
            let latest = landings.latest([id])
            seen.withLock { $0.append(latest) }
        }

        try synced.store(secret: reference(.connection, id, "password"), value: "landed")
        let stored = landings.latest([id])
        try synced.delete(secret: reference(.connection, id, "password"))

        #expect(seen.withLock { $0 } == [stored])
        #expect(stored > 0)
        #expect(landings.latest([id]) > stored)
    }
}
