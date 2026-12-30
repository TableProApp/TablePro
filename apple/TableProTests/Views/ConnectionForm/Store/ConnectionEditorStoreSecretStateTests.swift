//
//  ConnectionEditorStoreSecretStateTests.swift
//  TableProTests
//

import Combine
import Foundation
import TableProFFI
import TableProSSHConfig
import TableProSSHTransport
import Testing

@testable import TablePro

// A Keychain whose deletes can be refused, as a delete the Keychain fails is only logged.
private final class UndeletableKeychain: KeychainStoring, @unchecked Sendable {
    private let lock = NSLock()
    private var items: [String: String] = [:]
    private var refuses = false

    var refusesDeletes: Bool {
        get { lock.withLock { refuses } }
        set { lock.withLock { refuses = newValue } }
    }

    @discardableResult
    func writeString(_ value: String, forKey key: String) -> Bool {
        lock.withLock { items[key] = value }
        return true
    }

    func readStringResult(forKey key: String) -> KeychainStringResult {
        lock.withLock { items[key].map(KeychainStringResult.found) ?? .notFound }
    }

    func delete(forKey key: String) {
        lock.withLock {
            if !refuses {
                items[key] = nil
            }
        }
    }
}

// Emptying a password field must delete the stored secret, or the next connect, an export and a duplicate still carry it.
@MainActor
struct ConnectionEditorStoreSecretStateTests {
    private final class ScriptedKeychain: KeychainStoring, @unchecked Sendable {
        private let lock = NSLock()
        private let result: KeychainStringResult

        init(_ result: KeychainStringResult) {
            self.result = result
        }

        @discardableResult
        func writeString(_ value: String, forKey key: String) -> Bool { true }

        func readStringResult(forKey key: String) -> KeychainStringResult {
            lock.withLock { result }
        }

        func delete(forKey key: String) {}
    }

    // The fixture's services over a library whose every Keychain read answers `result`.
    private func store(
        _ fixture: ConnectionEditorStoreFixture,
        keychain result: KeychainStringResult,
        connection: DatabaseConnection
    ) -> ConnectionEditorStore {
        let storage = ConnectionStorage(
            fileURL: fixture.directory.appendingPathComponent("scripted", isDirectory: true).appendingPathComponent("connections.json"),
            userDefaults: fixture.suite.defaults,
            keychain: ScriptedKeychain(result)
        )
        #expect(storage.saveConnections([connection]))
        return ConnectionEditorStore(
            request: .edit(connectionId: connection.id),
            services: fixture.services.replacingConnectionStorage(storage),
            recentConnections: fixture.recents,
            listPreferences: fixture.listPreferences
        )
    }

    private func plan(_ store: ConnectionEditorStore) -> SecretWritePlan {
        ConnectionEditorEngine.secretPlan(store.draft, store.traits, originalTraits: store.originalTraits, store.context)
    }

    private func clearsPassword(_ store: ConnectionEditorStore) -> Bool {
        ConnectionEditorEngine.clearsStoredPassword(store.draft, store.traits)
    }

    private func sshConnection() -> DatabaseConnection {
        var connection = TestFixtures.makeConnection()
        connection.sshTunnelMode = .inline(SSHConfiguration(enabled: true, host: "bastion.example.com"))
        return connection
    }

    @Test("Clearing a password that was stored asks for the stored one to be deleted")
    func clearedPasswordIsDeleted() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = store(fixture, keychain: .found("hunter2"), connection: TestFixtures.makeConnection())
        #expect(store.draft.credentials.password == "hunter2")
        store.update { $0.credentials.password = "" }

        #expect(clearsPassword(store))
        #expect(plan(store).deletesAfterRecord.contains(.password))
    }

    @Test("Leaving a loaded password in place deletes nothing")
    func untouchedPasswordIsKept() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = store(fixture, keychain: .found("hunter2"), connection: TestFixtures.makeConnection())

        #expect(!clearsPassword(store))
        #expect(!plan(store).deletesAfterRecord.contains(.password))
    }

    @Test("An empty field on a connection that never had a password deletes nothing")
    func neverStoredDeletesNothing() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = store(fixture, keychain: .notFound, connection: TestFixtures.makeConnection())
        store.update { $0.credentials.password = "" }

        #expect(!clearsPassword(store))
        #expect(!plan(store).deletesAfterRecord.contains(.password))
    }

    @Test(
        "A keychain that could not be read never causes a delete",
        arguments: [
            KeychainStringResult.locked,
            .userCancelled,
            .authFailed,
            .error(-25_300),
        ]
    )
    func unreadableKeychainNeverDeletes(_ result: KeychainStringResult) throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = store(fixture, keychain: result, connection: TestFixtures.makeConnection())
        store.update { $0.credentials.password = "" }

        #expect(!clearsPassword(store))
        let plan = plan(store)
        #expect(!plan.deletesAfterRecord.contains(.password))
        #expect(!plan.stagedDeletes.contains(.password))
    }

    @Test("Switching to prompt mode is handled by the prompt arm, not by the cleared arm")
    func promptModeIsNotACleared() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = store(fixture, keychain: .found("hunter2"), connection: TestFixtures.makeConnection())
        store.update { $0.credentials.password = "" }
        store.setPasswordPrompt(true)

        #expect(!clearsPassword(store))
        #expect(ConnectionEditorEngine.effectivePromptForPassword(store.draft, store.traits))
        #expect(plan(store).deletesAfterRecord.contains(.password))
    }

    @Test("An emptied inline SSH password and passphrase are deleted too")
    func clearedInlineSSHSecretsAreDeleted() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = store(fixture, keychain: .found("secret"), connection: sshConnection())
        store.update {
            $0.ssh.password = ""
            $0.ssh.keyPassphrase = ""
        }

        #expect(store.draft.ssh.clearsStoredPassword)
        #expect(store.draft.ssh.clearsStoredKeyPassphrase)
        let plan = plan(store)
        #expect(plan.deletesAfterRecord.contains(.sshPassword))
        #expect(plan.deletesAfterRecord.contains(.sshKeyPassphrase))
    }

    @Test("An inline SSH secret that could not be read is never deleted")
    func unreadableInlineSSHSecretsAreKept() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = store(fixture, keychain: .locked, connection: sshConnection())
        store.update {
            $0.ssh.password = ""
            $0.ssh.keyPassphrase = ""
        }

        #expect(!store.draft.ssh.clearsStoredPassword)
        #expect(!store.draft.ssh.clearsStoredKeyPassphrase)
        let plan = plan(store)
        #expect(!plan.deletesAfterRecord.contains(.sshPassword))
        #expect(!plan.deletesAfterRecord.contains(.sshKeyPassphrase))
    }

    @Test("Showing an inline SSH secret the Keychain returned asks for authentication first")
    func savedInlineSSHSecretsNeedAuthenticationToShow() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = store(fixture, keychain: .found("secret"), connection: sshConnection())

        #expect(store.draft.ssh.savedSecrets == [.password, .keyPassphrase, .totpSecret])
        store.update { $0.ssh.password = "typed over the saved one" }
        #expect(store.draft.ssh.savedSecrets.contains(.password))
    }

    @Test("A connection with no inline SSH secrets has nothing to guard")
    func absentInlineSSHSecretsNeedNoAuthentication() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = store(fixture, keychain: .notFound, connection: sshConnection())

        #expect(store.draft.ssh.savedSecrets.isEmpty)
    }

    @Test("A linked profile's secrets stay after a switch to inline, still guarded, and Save writes them to the connection")
    func profileSecretsStayAfterSwitchingToInline() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let profile = SSHProfile(name: "Bastion", host: "bastion.example.com", username: "ops", authMethod: .password)
        #expect(fixture.sshProfiles.addProfile(profile))
        #expect(fixture.sshProfiles.saveSSHPassword("profile-secret", for: profile.id))
        var connection = TestFixtures.makeConnection()
        connection.sshProfileId = profile.id
        connection.sshTunnelMode = .profile(id: profile.id, snapshot: profile.toSSHConfiguration())
        #expect(fixture.seed([connection]))

        let store = fixture.makeStore(.edit(connectionId: connection.id))
        store.switchSSHProfileToInline()

        #expect(store.draft.ssh.host == "bastion.example.com")
        #expect(store.draft.ssh.password == "profile-secret")
        #expect(store.draft.ssh.savedSecrets == [.password])

        _ = try store.save().get()
        #expect(fixture.storage.loadSSHPassword(for: connection.id) == "profile-secret")
        #expect(fixture.sshProfiles.loadSSHPassword(for: profile.id) == "profile-secret")
    }

    @Test("A profile deleted while the editor is open hands its secrets over guarded")
    func deletedProfileSecretsAreGuarded() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let profile = SSHProfile(name: "Bastion", host: "bastion.example.com", username: "ops", authMethod: .privateKey)
        #expect(fixture.sshProfiles.addProfile(profile))
        var connection = TestFixtures.makeConnection()
        connection.sshProfileId = profile.id
        connection.sshTunnelMode = .profile(id: profile.id, snapshot: profile.toSSHConfiguration())
        #expect(fixture.seed([connection]))

        let store = fixture.makeStore(.edit(connectionId: connection.id))
        #expect(store.draft.ssh.savedSecrets.isEmpty)
        #expect(fixture.sshProfiles.saveKeyPassphrase("phrase", for: profile.id))
        #expect(fixture.sshProfiles.deleteProfile(profile))

        #expect(store.draft.ssh.keyPassphrase == "phrase")
        #expect(store.draft.ssh.savedSecrets == [.keyPassphrase])
    }

    @Test("An editor opened before the library read a pulled move back shows the move with its password, never the old server")
    func editorReadsBackAPulledMove() async throws {
        let library = try CoreLibraryFixture()
        let storage = library.launch()
        var connection = TestFixtures.makeConnection()
        connection.host = "old.example.com"
        #expect(storage.addConnection(connection, password: "old"))
        try await library.writeAsTheCore { $0.connections[0].connection.host = "new.example.com" }
        let synced = KeychainSyncedSecrets(keychain: library.keychain, landings: storage.library.secretLandings)
        try synced.store(
            secret: SyncedSecretRef(parent: .connection, parentId: connection.id.uuidString, kind: "password"),
            value: "new"
        )
        let fixture = try ConnectionEditorStoreFixture()

        let store = ConnectionEditorStore(
            request: .edit(connectionId: connection.id),
            services: fixture.services.replacingConnectionStorage(storage),
            recentConnections: fixture.recents,
            listPreferences: fixture.listPreferences
        )

        #expect(store.draft.host == "new.example.com")
        #expect(store.draft.credentials.password == "new")
    }

    // MARK: - Where a read secret goes

    private func synced(_ fixture: ConnectionEditorStoreFixture) -> KeychainSyncedSecrets {
        KeychainSyncedSecrets(keychain: fixture.keychain, landings: fixture.storage.library.secretLandings)
    }

    private func passwordReference(_ id: UUID) -> SyncedSecretRef {
        SyncedSecretRef(parent: .connection, parentId: id.uuidString, kind: "password")
    }

    private func postgres(host: String = "db.example.com") -> DatabaseConnection {
        DatabaseConnection(name: "Orders", host: host, port: 5_432, database: "orders", username: "app", type: .postgresql)
    }

    // A connection that tunnels through a saved SSH profile, its own password stored as "loaded".
    private func behindBastion(
        _ fixture: ConnectionEditorStoreFixture,
        type: DatabaseType = .postgresql
    ) -> (DatabaseConnection, SSHProfile) {
        let bastion = SSHProfile(name: "Bastion", host: "bastion-a.example.com", username: "deploy")
        #expect(fixture.sshProfiles.addProfile(bastion))
        var connection = postgres()
        connection.type = type
        connection.sshProfileId = bastion.id
        connection.sshTunnelMode = .profile(id: bastion.id, snapshot: bastion.toSSHConfiguration())
        #expect(fixture.storage.addConnection(connection, password: "loaded"))
        return (connection, bastion)
    }

    // The password a Test run staged for its throwaway id; the run itself never starts, since this test never yields.
    private func testedPassword(_ store: ConnectionEditorStore, _ fixture: ConnectionEditorStoreFixture) -> String? {
        #expect(store.canTest)
        store.test()
        let testIds = Array(store.pendingTestReceipts.keys)
        #expect(testIds.count == 1)
        let staged = testIds.first.flatMap { fixture.keychain.value(forKey: "com.TablePro.password.\($0.uuidString)") }
        store.teardown()
        return staged
    }

    @Test("Test Connection signs in with the password the editor read while nothing moved")
    func testUsesTheReadPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, _) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))

        #expect(testedPassword(store, fixture) == "loaded")
    }

    @Test("Test Connection sends no password the editor read before the connection's SSH profile moved")
    func testDropsAPasswordReadBeforeTheProfileMoved() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        var moved = bastion
        moved.host = "bastion-b.example.com"
        #expect(fixture.sshProfiles.updateProfile(moved))

        #expect(testedPassword(store, fixture) == nil)
        #expect(store.draft.credentials.password.isEmpty)
    }

    @Test("A password that waited while an access token was chosen is still checked against where its profile points")
    func aPasswordThatWaitedIsStillGuarded() throws {
        for profileMoves in [false, true] {
            let fixture = try ConnectionEditorStoreFixture()
            let (connection, bastion) = behindBastion(fixture, type: .mssql)
            let store = fixture.makeStore(.edit(connectionId: connection.id))
            store.setFieldValue("entra", for: "mssqlAuthMethod")
            store.setFieldValue("token", for: "entraSignIn")
            if profileMoves {
                var moved = bastion
                moved.host = "bastion-b.example.com"
                #expect(fixture.sshProfiles.updateProfile(moved))
            }
            store.setFieldValue("sql", for: "mssqlAuthMethod")

            #expect(store.draft.credentials.password == (profileMoves ? "" : "loaded"))
            #expect(testedPassword(store, fixture) == (profileMoves ? nil : "loaded"))
        }
    }

    @Test("Test Connection sends no password the editor read before a pull landed one for the connection")
    func testDropsAPasswordReadBeforeALanding() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        #expect(fixture.storage.addConnection(connection, password: "loaded"))
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        try synced(fixture).store(secret: passwordReference(connection.id), value: "pulled")

        #expect(testedPassword(store, fixture) == nil)
    }

    @Test("A password typed after the SSH profile moved is the person's and goes to Test Connection")
    func testSendsAPasswordTypedAfterTheMove() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        var moved = bastion
        moved.host = "bastion-b.example.com"
        #expect(fixture.sshProfiles.updateProfile(moved))
        store.update { $0.credentials.password = "typed" }

        #expect(testedPassword(store, fixture) == "typed")
    }

    @Test("A password cleared and typed again after the SSH profile moved is the person's and goes to Test Connection")
    func testSendsTheReadPasswordTypedAgain() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        var moved = bastion
        moved.host = "bastion-b.example.com"
        #expect(fixture.sshProfiles.updateProfile(moved))
        store.update { $0.credentials.password = "" }
        store.update { $0.credentials.password = "loaded" }

        #expect(testedPassword(store, fixture) == "loaded")
    }

    @Test("A move after Test Connection staged a read password takes it back before the dial")
    func moveWhileTestPreparesWithdrawsTheReadPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        let readings = store.secretReadings
        #expect(store.canTest)
        store.test()
        let testId = try #require(store.pendingTestReceipts.keys.first)
        let key = "com.TablePro.password.\(testId.uuidString)"
        let staged = fixture.keychain.value(forKey: key)
        var moved = bastion
        moved.host = "bastion-b.example.com"
        #expect(fixture.sshProfiles.updateProfile(moved))

        let withdrawn = store.withdrawMovedReads(readings, stagedFor: testId)
        let left = fixture.keychain.value(forKey: key)
        store.teardown()

        #expect(staged == "loaded")
        #expect(withdrawn?.contains(.password) == true)
        #expect(left == nil)
    }

    @Test("Test Connection does not dial when a moved read password it staged cannot be taken back")
    func undeletableStagedReadStopsTheTest() throws {
        let keychain = UndeletableKeychain()
        let fixture = try ConnectionEditorStoreFixture(storageKeychain: keychain)
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        let readings = store.secretReadings
        #expect(store.canTest)
        store.test()
        let testId = try #require(store.pendingTestReceipts.keys.first)
        var moved = bastion
        moved.host = "bastion-b.example.com"
        #expect(fixture.sshProfiles.updateProfile(moved))
        keychain.refusesDeletes = true

        let withdrawn = store.withdrawMovedReads(readings, stagedFor: testId)
        store.teardown()

        #expect(withdrawn == nil)
    }

    @Test("An SSH profile the person edits from this editor keeps the read password for Test Connection")
    func profileEditedHereKeepsTheReadPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        store.presentSSHProfileEditing()
        var moved = bastion
        moved.host = "bastion-b.example.com"
        #expect(fixture.sshProfiles.updateProfile(moved))
        store.didSaveSSHProfile(moved)

        #expect(testedPassword(store, fixture) == "loaded")
    }

    @Test("An SSH profile the person deletes from this editor keeps the read password for Test Connection")
    func profileDeletedHereKeepsTheReadPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        store.presentSSHProfileEditing()
        #expect(fixture.sshProfiles.deleteProfile(bastion))
        store.didDeleteSSHProfile()

        #expect(store.draft.ssh.profileId == nil)
        #expect(testedPassword(store, fixture) == "loaded")
    }

    @Test("A Save retried after a failed write writes no read password back to its item, whatever the check saw")
    func retriedSaveWritesNoReadPasswordBack() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        #expect(fixture.storage.addConnection(connection, password: "old"))
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        // Taken out where no landing tells of it, as a core thread could between a check and a write.
        fixture.storage.deletePassword(for: connection.id)

        store.update { $0.name = "Orders (renamed)" }
        try fixture.makeLibraryReadOnly(true)
        #expect(store.save() == .failure(.recordWriteFailed))
        try fixture.makeLibraryReadOnly(false)
        _ = try store.save().get()

        #expect(fixture.storage.loadPassword(for: connection.id) == nil)
    }

    @Test("A Save retried after a failed write never puts back a password a pull took out of a moved connection")
    func retriedSaveKeepsAPulledRemoval() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres(host: "old.example.com")
        #expect(fixture.storage.addConnection(connection, password: "old"))
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        // The pull takes the old password out before the moved record lands (core ADR 0114).
        try synced(fixture).delete(secret: passwordReference(connection.id))
        var moved = connection
        moved.host = "new.example.com"
        fixture.storage.updateConnection(moved, byUser: false)

        store.update { $0.name = "Orders (renamed)" }
        try fixture.makeLibraryReadOnly(true)
        #expect(store.save() == .failure(.recordWriteFailed))
        try fixture.makeLibraryReadOnly(false)
        _ = try store.save().get()

        #expect(fixture.storage.loadConnection(id: connection.id)?.host == "new.example.com")
        #expect(fixture.storage.loadPassword(for: connection.id) == nil)
    }

    // MARK: - What the form shows of a read secret that moved

    private static var clearedNote: String {
        String(localized: "This connection changed outside this window. Enter it again.")
    }

    private func movesBastion(_ bastion: SSHProfile, _ fixture: ConnectionEditorStoreFixture) {
        var moved = bastion
        moved.host = "bastion-b.example.com"
        #expect(fixture.sshProfiles.updateProfile(moved))
    }

    @Test("A password read before the SSH profile moved leaves its field, which says why, and Save keeps the stored one")
    func profileMoveClearsTheReadPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        movesBastion(bastion, fixture)

        let note = store.issue(for: .builtIn(.password))
        store.update { $0.name = "Orders (renamed)" }
        _ = try store.save().get()

        #expect(store.draft.credentials.password.isEmpty)
        #expect(note?.severity == .warning)
        #expect(note?.message == Self.clearedNote)
        #expect(fixture.storage.loadPassword(for: connection.id) == "loaded")
    }

    @Test("A password typed before the SSH profile moved is the person's and stays, with no note")
    func profileMoveKeepsATypedPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        store.update { $0.credentials.password = "typed" }
        movesBastion(bastion, fixture)

        #expect(store.draft.credentials.password == "typed")
        #expect(store.issue(for: .builtIn(.password)) == nil)
    }

    @Test("The note on a cleared password goes once the person types one, and stays gone when they empty it again")
    func typingRemovesTheNote() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        movesBastion(bastion, fixture)
        let cleared = store.issue(for: .builtIn(.password))

        store.update { $0.credentials.password = "typed" }
        let typed = store.issue(for: .builtIn(.password))
        store.update { $0.credentials.password = "" }

        #expect(cleared != nil)
        #expect(typed == nil)
        #expect(store.issue(for: .builtIn(.password)) == nil)
    }

    @Test("A password that lands with no record change clears the read one once the pass is read back, and Save keeps it")
    func landingReadBackClearsTheReadPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        #expect(fixture.storage.addConnection(connection, password: "loaded"))
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        try synced(fixture).store(secret: passwordReference(connection.id), value: "pulled")

        let beforeReadBack = store.draft.credentials.password
        fixture.storage.readCoreWrites()
        let note = store.issue(for: .builtIn(.password))
        let dirty = store.hasUnsavedChanges
        store.update { $0.name = "Orders (renamed)" }
        _ = try store.save().get()

        #expect(beforeReadBack == "loaded")
        #expect(store.draft.credentials.password.isEmpty)
        #expect(note?.message == Self.clearedNote)
        #expect(!dirty)
        #expect(fixture.storage.loadPassword(for: connection.id) == "pulled")
    }

    @Test("SSH secrets read before a pull moved the connection leave their fields, each shown one saying why")
    func connectionMoveClearsTheReadSSHSecrets() throws {
        let fixture = try ConnectionEditorStoreFixture()
        var connection = postgres()
        connection.sshTunnelMode = .inline(SSHConfiguration(
            enabled: true,
            host: "bastion.example.com",
            username: "deploy",
            authMethod: .password,
            totpMode: .autoGenerate
        ))
        #expect(fixture.storage.addConnection(connection))
        fixture.storage.saveSSHPassword("ssh-loaded", for: connection.id)
        fixture.storage.saveKeyPassphrase("phrase-loaded", for: connection.id)
        fixture.storage.saveTOTPSecret("JBSWY3DPEHPK3PXP", for: connection.id)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        let loaded = [store.draft.ssh.password, store.draft.ssh.keyPassphrase, store.draft.ssh.totpSecret]
        var moved = connection
        moved.host = "new.example.com"
        fixture.storage.updateConnection(moved, byUser: false)
        fixture.events.connectionUpdated.send(nil)

        #expect(loaded == ["ssh-loaded", "phrase-loaded", "JBSWY3DPEHPK3PXP"])
        #expect(store.draft.ssh.password.isEmpty)
        #expect(store.draft.ssh.keyPassphrase.isEmpty)
        #expect(store.draft.ssh.totpSecret.isEmpty)
        #expect(store.issue(for: .builtIn(.sshPassword))?.message == Self.clearedNote)
        #expect(store.issue(for: .builtIn(.sshTOTPSecret))?.message == Self.clearedNote)
        #expect(!store.hasUnsavedChanges)
    }

    @Test("Ask Every Time chosen after a cleared password still takes the stored one out on Save")
    func askEveryTimeAfterAClearDeletesTheStoredPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        #expect(fixture.storage.addConnection(connection, password: "loaded"))
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        try synced(fixture).store(secret: passwordReference(connection.id), value: "pulled")
        fixture.storage.readCoreWrites()
        let cleared = store.draft.credentials.password

        store.setPasswordPrompt(true)
        _ = try store.save().get()

        #expect(cleared.isEmpty)
        #expect(fixture.storage.loadPassword(for: connection.id) == nil)
    }

    @Test("After a pull clears the SSH secrets, turning TOTP off takes its stored secret out and keeps the SSH password")
    func totpOffAfterAClearDeletesOnlyTheTOTPSecret() throws {
        let fixture = try ConnectionEditorStoreFixture()
        var connection = postgres()
        connection.sshTunnelMode = .inline(SSHConfiguration(
            enabled: true,
            host: "bastion.example.com",
            username: "deploy",
            authMethod: .password,
            totpMode: .autoGenerate
        ))
        #expect(fixture.storage.addConnection(connection))
        fixture.storage.saveSSHPassword("ssh-loaded", for: connection.id)
        fixture.storage.saveTOTPSecret("JBSWY3DPEHPK3PXP", for: connection.id)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        var moved = connection
        moved.host = "new.example.com"
        fixture.storage.updateConnection(moved, byUser: false)
        fixture.events.connectionUpdated.send(nil)
        let cleared = [store.draft.ssh.password, store.draft.ssh.totpSecret]

        store.update { $0.ssh.totpMode = .none }
        _ = try store.save().get()

        #expect(cleared == ["", ""])
        #expect(fixture.storage.loadTOTPSecret(for: connection.id) == nil)
        #expect(fixture.storage.loadSSHPassword(for: connection.id) == "ssh-loaded")
    }

    // A paste as one undo step, the way a window's manager groups an event.
    private func paste(_ url: String, into store: ConnectionEditorStore) -> UndoManager {
        let undoManager = UndoManager()
        undoManager.groupsByEvent = false
        undoManager.beginUndoGrouping()
        store.applyPastedURL(url, undoManager: undoManager)
        undoManager.endUndoGrouping()
        return undoManager
    }

    private func clearedByALanding(_ fixture: ConnectionEditorStoreFixture, _ connection: DatabaseConnection) throws {
        try synced(fixture).store(secret: passwordReference(connection.id), value: "pulled")
        fixture.storage.readCoreWrites()
    }

    @Test("Undo of a URL pasted before a clear keeps the clear, so Test Connection sends no read password")
    func undoAfterAClearRestoresNoReadPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        let undoManager = paste("postgresql://app@db2.example.com:5432/orders", into: store)
        let pastedPassword = store.draft.credentials.password
        movesBastion(bastion, fixture)

        undoManager.undo()

        #expect(pastedPassword == "loaded")
        #expect(store.draft.host == "db.example.com")
        #expect(store.draft.credentials.password.isEmpty)
        #expect(store.issue(for: .builtIn(.password))?.message == Self.clearedNote)
        #expect(testedPassword(store, fixture) == nil)
    }

    // What the person does between the paste and its Undo.
    enum EditBeforeUndo: CaseIterable {
        case nothing
        case rename
        case typePassword
    }

    @Test(
        "A URL pasted over a cleared password fills it, and Undo brings the clear back, with or without an edit since",
        arguments: EditBeforeUndo.allCases
    )
    func undoOfAPasteRestoresTheClearedPassword(_ edit: EditBeforeUndo) throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        #expect(fixture.storage.addConnection(connection, password: "loaded"))
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        try clearedByALanding(fixture, connection)
        let undoManager = paste("postgresql://app:pasted@db2.example.com:5432/orders", into: store)
        let pasted = (password: store.draft.credentials.password, note: store.issue(for: .builtIn(.password)))
        switch edit {
        case .nothing:
            break
        case .rename:
            store.update { $0.name = "Orders 2" }
        case .typePassword:
            store.update { $0.credentials.password = "typed" }
        }

        undoManager.undo()
        let note = store.issue(for: .builtIn(.password))
        let dirty = store.hasUnsavedChanges
        store.update { $0.name = "Orders (renamed)" }
        _ = try store.save().get()

        #expect(pasted.password == "pasted")
        #expect(pasted.note == nil)
        #expect(store.draft.host == "db.example.com")
        #expect(store.draft.credentials.password.isEmpty)
        #expect(note?.message == Self.clearedNote)
        #expect(!dirty)
        #expect(fixture.storage.loadPassword(for: connection.id) == "pulled")
    }

    @Test("Redo of that paste fills the cleared password again with no note, and Save stores it")
    func redoOfAPasteFillsTheClearedPasswordAgain() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        #expect(fixture.storage.addConnection(connection, password: "loaded"))
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        try clearedByALanding(fixture, connection)
        let undoManager = paste("postgresql://app:pasted@db2.example.com:5432/orders", into: store)

        undoManager.undo()
        undoManager.redo()
        let note = store.issue(for: .builtIn(.password))
        _ = try store.save().get()

        #expect(store.draft.credentials.password == "pasted")
        #expect(note == nil)
        #expect(fixture.storage.loadPassword(for: connection.id) == "pasted")
    }

    @Test("The paste notice's Undo brings a cleared password back cleared")
    func noticeUndoRestoresTheClearedPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres()
        #expect(fixture.storage.addConnection(connection, password: "loaded"))
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        try clearedByALanding(fixture, connection)
        store.applyPastedURL("postgresql://app:pasted@db2.example.com:5432/orders", undoManager: nil)
        let listed = store.pastedURLNotice?.changes ?? []

        store.undoPastedURL()

        #expect(listed.contains(String(localized: "Password")))
        #expect(store.draft.credentials.password.isEmpty)
        #expect(store.issue(for: .builtIn(.password))?.message == Self.clearedNote)
        #expect(!store.hasUnsavedChanges)
    }

    @Test("Undo of a URL that replaced a read password brings it back read, so a move after the Undo clears it")
    func undoBringsAReplacedReadPasswordBackRead() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        let undoManager = paste("postgresql://app:pasted@db2.example.com:5432/orders", into: store)

        undoManager.undo()
        let restored = store.draft.credentials.password
        movesBastion(bastion, fixture)

        #expect(restored == "loaded")
        #expect(store.draft.credentials.password.isEmpty)
        #expect(store.issue(for: .builtIn(.password))?.message == Self.clearedNote)
        #expect(testedPassword(store, fixture) == nil)
    }

    @Test("Undo after the SSH profile moved brings back no read password the paste had replaced")
    func undoAfterAMoveClearsAReplacedReadPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, bastion) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        let undoManager = paste("postgresql://app:pasted@db2.example.com:5432/orders", into: store)
        movesBastion(bastion, fixture)
        let afterMove = store.draft.credentials.password

        undoManager.undo()

        #expect(afterMove == "pasted")
        #expect(store.draft.host == "db.example.com")
        #expect(store.draft.credentials.password.isEmpty)
        #expect(store.issue(for: .builtIn(.password))?.message == Self.clearedNote)
        #expect(testedPassword(store, fixture) == nil)
    }

    @Test("A paste confirmed for another type after a pull cleared the password fills it, and Undo brings the clear back")
    func confirmedRetypePasteRestoresTheClearedPassword() throws {
        let fixture = try ConnectionEditorStoreFixture()
        var connection = postgres()
        connection.additionalFields["connectionOptions"] = "--cluster=orders"
        #expect(fixture.storage.addConnection(connection, password: "loaded"))
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        let undoManager = UndoManager()
        undoManager.groupsByEvent = false
        store.applyPastedURL("mysql://app:pasted@db2.example.com:3306/orders", undoManager: undoManager)
        let asked = store.pendingRetype != nil
        try clearedByALanding(fixture, connection)
        let cleared = store.draft.credentials.password

        undoManager.beginUndoGrouping()
        store.confirmPendingRetype()
        undoManager.endUndoGrouping()
        let pasted = (type: store.draft.type, password: store.draft.credentials.password)
        undoManager.undo()

        #expect(asked)
        #expect(cleared.isEmpty)
        #expect(pasted.type == .mysql)
        #expect(pasted.password == "pasted")
        #expect(store.draft.type == .postgresql)
        #expect(store.draft.credentials.password.isEmpty)
        #expect(store.issue(for: .builtIn(.password))?.message == Self.clearedNote)
    }

    @Test("A move that comes while the SSH profile page is open clears the read password once Back leaves it")
    func moveDuringTheProfilePageWaitsForItToClose() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let (connection, _) = behindBastion(fixture)
        let store = fixture.makeStore(.edit(connectionId: connection.id))
        store.presentSSHProfileEditing()
        var moved = try #require(fixture.storage.loadConnection(id: connection.id))
        moved.host = "new.example.com"
        fixture.storage.updateConnection(moved, byUser: false)
        fixture.events.connectionUpdated.send(nil)

        let whileOpen = store.draft.credentials.password
        store.closeProfilePage()

        #expect(whileOpen == "loaded")
        #expect(store.draft.credentials.password.isEmpty)
        #expect(store.issue(for: .builtIn(.password)) != nil)
    }
}

@MainActor
private extension AppServices {
    func replacingConnectionStorage(_ storage: ConnectionStorage) -> AppServices {
        AppServices(
            appEvents: appEvents,
            appSettings: appSettings,
            appSettingsStorage: appSettingsStorage,
            connectionStorage: storage,
            databaseManager: databaseManager,
            pluginManager: pluginManager,
            schemaService: schemaService,
            schemaRefreshService: schemaRefreshService,
            schemaProviderRegistry: schemaProviderRegistry,
            catalogChangeService: catalogChangeService,
            sqlFavoriteManager: sqlFavoriteManager,
            favoriteTablesStorage: favoriteTablesStorage,
            favoriteDatabasesStorage: favoriteDatabasesStorage,
            tableFolderStorage: tableFolderStorage,
            aiChatStorage: aiChatStorage,
            aiKeyStorage: aiKeyStorage,
            aiAccessApprovals: aiAccessApprovals,
            groupStorage: groupStorage,
            tagStorage: tagStorage,
            sshProfileStorage: sshProfileStorage,
            credentialProfileStorage: credentialProfileStorage,
            featureAccess: featureAccess,
            favoritesExpansionState: favoritesExpansionState,
            linkedFolderWatcher: linkedFolderWatcher,
            queryHistoryManager: queryHistoryManager,
            dateFormattingService: dateFormattingService,
            copilotService: copilotService,
            mcpServerManager: mcpServerManager,
            syncJournal: syncJournal,
            welcomeRouter: welcomeRouter,
            telemetry: telemetry
        )
    }
}
