import Foundation
import TableProFFI
@testable import TableProMobile
import TableProModels
import TableProSSHTransport
import Testing

struct LibraryRecordMappingTests {
    private func fullConnection() -> DatabaseConnection {
        var ssh = SSHConfiguration(
            host: "bastion.example.com",
            port: 2_222,
            username: "deploy",
            authMethod: .privateKey,
            privateKeyPath: "/keys/id_ed25519",
            jumpHosts: [
                SSHJumpHost(host: "hop.example.com", port: nil, username: "", macAuthMethod: .sshAgent),
                SSHJumpHost(host: "hop2.example.com", port: 22, username: "ops", macAuthMethod: .privateKey, macPrivateKeyPath: "/k")
            ]
        )
        ssh.macEnabled = true
        ssh.macAgentSocketPath = "/tmp/agent.sock"
        ssh.macRemoteFilePath = "/srv/app.db"
        ssh.macRemoteFileAccess = "onServer"
        ssh.totpMode = TOTPMode.autoGenerate.rawValue
        ssh.totpAlgorithm = TOTPAlgorithm.sha256.rawValue
        ssh.totpDigits = 8
        ssh.totpPeriod = 60
        var connection = DatabaseConnection(
            name: "Orders",
            type: .postgresql,
            host: "db.example.com",
            port: 5_432,
            username: "app",
            database: "orders",
            color: .purple,
            iconName: "server.rack",
            isReadOnly: false,
            safeModeLevel: .confirmWrites,
            queryTimeoutSeconds: 45,
            additionalFields: ["connectTimeoutSeconds": "12", LibraryRecordMapping.redisDatabaseKey: "3", "plugin": "value"],
            sshEnabled: true,
            sshConfiguration: ssh,
            sslEnabled: true,
            sslConfiguration: SSLConfiguration(
                mode: .verifyCa,
                caCertificatePath: "/certs/ca.pem",
                clientCertificatePath: "/certs/client.pem",
                clientKeyPath: "/certs/client.key"
            ),
            groupId: UUID(),
            tagIds: [UUID(), UUID()],
            sortOrder: 7,
            isFavorite: true
        )
        connection.sshProfileId = UUID()
        connection.clearsSSHProfileLink = true
        var route = PublishedSSHRoute(
            publisher: UUID(),
            input: PublishedSSHRoute.Input(host: "alias", port: nil, username: "", jumpHosts: []),
            hops: [PublishedSSHRoute.Hop(id: UUID(), alias: "jump", host: "10.0.0.1", port: 22, username: "ops")],
            target: PublishedSSHRoute.Target(alias: "alias", host: "10.0.0.2", port: 22, username: "deploy")
        )
        route.basis = "v1|kept"
        connection.sshRoute = route
        return connection
    }

    @Test("Every field iOS keeps reads back the same after a write to the core's records")
    func everyFieldRoundTrips() {
        let connection = fullConnection()
        let record = LibraryRecordMapping.record(connection, keeping: nil)
        let read = LibraryRecordMapping.connection(record, isFavorite: true)

        #expect(read == connection)
        #expect(record.details.redisDatabase == 3)
        #expect(record.details.additionalFields[LibraryRecordMapping.redisDatabaseKey] == nil)
    }

    @Test("A write of what was read keeps every value only the Mac or the core holds")
    func storedValuesSurviveAnUntouchedWrite() throws {
        let stored = try #require(LibraryRecordMapping.record(fullConnection(), keeping: nil).withMacOnlyValues())
        let read = LibraryRecordMapping.connection(stored, isFavorite: false)

        #expect(read.safeModeLevel == .confirmAll)
        #expect(read.sslConfiguration?.mode == .verifyFull)
        #expect(read.color == .none)
        #expect(LibraryRecordMapping.record(read, keeping: stored) == stored)
    }

    @Test("An edit writes the value iOS shows, and keeps what it does not touch")
    func editReplacesOnlyWhatChanged() throws {
        let stored = try #require(LibraryRecordMapping.record(fullConnection(), keeping: nil).withMacOnlyValues())
        var read = LibraryRecordMapping.connection(stored, isFavorite: false)
        read.safeModeLevel = .readOnly
        read.name = "Renamed"

        let written = LibraryRecordMapping.record(read, keeping: stored)

        #expect(written.connection.safeMode == .readOnly)
        #expect(written.connection.name == "Renamed")
        #expect(written.connection.tls == stored.connection.tls)
        #expect(written.connection.color == "teal")
        #expect(written.connection.aiPolicy == .never)
        #expect(written.details.startupSql == "SET search_path = app")
        #expect(written.device.origin == "imported")
    }

    @Test("A key or certificate saved in its other spelling of é writes the new spelling over the stored one")
    func otherSpellingOfAFileIsWritten() throws {
        var original = fullConnection()
        original.sshConfiguration?.privateKeyPath = "/keys/caf\u{E9}"
        original.sshConfiguration?.jumpHosts[1].macPrivateKeyPath = "/keys/hop-caf\u{E9}"
        original.sslConfiguration?.caCertificatePath = "/certs/caf\u{E9}.pem"
        let stored = LibraryRecordMapping.record(original, keeping: nil)
        var respelled = LibraryRecordMapping.connection(stored, isFavorite: false)
        respelled.sshConfiguration?.privateKeyPath = "/keys/cafe\u{301}"
        respelled.sshConfiguration?.jumpHosts[1].macPrivateKeyPath = "/keys/hop-cafe\u{301}"
        respelled.sslConfiguration?.caCertificatePath = "/certs/cafe\u{301}.pem"

        let read = LibraryRecordMapping.connection(LibraryRecordMapping.record(respelled, keeping: stored), isFavorite: false)

        let key = try #require(read.sshConfiguration?.privateKeyPath)
        let hopKey = try #require(read.sshConfiguration?.jumpHosts.last?.macPrivateKeyPath)
        let certificate = try #require(read.sslConfiguration?.caCertificatePath)
        #expect(key.utf8.elementsEqual("/keys/cafe\u{301}".utf8))
        #expect(hopKey.utf8.elementsEqual("/keys/hop-cafe\u{301}".utf8))
        #expect(certificate.utf8.elementsEqual("/certs/cafe\u{301}.pem".utf8))
    }

    @Test("A certificate saved in its other spelling of é keeps a TLS mode iOS shows as another")
    func otherSpellingOfACertificateKeepsTheStoredMode() throws {
        var stored = try #require(LibraryRecordMapping.record(fullConnection(), keeping: nil).withMacOnlyValues())
        stored.connection.tls.caFile = "/certs/caf\u{E9}.pem"
        var respelled = LibraryRecordMapping.connection(stored, isFavorite: false)
        respelled.sslConfiguration?.caCertificatePath = "/certs/cafe\u{301}.pem"

        let written = LibraryRecordMapping.record(respelled, keeping: stored).connection.tls

        #expect(written.mode == .strict)
        #expect(written.caFile?.utf8.elementsEqual("/certs/cafe\u{301}.pem".utf8) == true)
    }

    @Test("Each Safe Mode level the core stores reads as its own level and writes back as the same tag")
    func safeModeLevels() {
        let expected: [(SafeModeTag, SafeModeLevel)] = [
            (.silent, .off), (.alert, .confirmWrites), (.alertFull, .confirmAll),
            (.safeMode, .confirmWritesWithProof), (.safeModeFull, .confirmAllWithProof), (.readOnly, .readOnly)
        ]
        for (tag, level) in expected {
            #expect(LibraryRecordMapping.safeMode(tag) == level)
            #expect(LibraryRecordMapping.safeModeTag(level) == tag)
        }
        let levels = Set(expected.map(\.1))
        #expect(levels == Set(SafeModeLevel.allCases))
    }

    @Test("A previous stable's Confirm Writes keeps the asking level the core holds", arguments: [
        (SafeModeTag.alertFull, SafeModeLevel.confirmAll),
        (.safeMode, .confirmWritesWithProof),
        (.safeModeFull, .confirmAllWithProof),
        (.alert, .confirmWrites)
    ])
    func previousStableCopyKeepsStoredAskingLevel(_ tag: SafeModeTag, _ level: SafeModeLevel) {
        var stored = LibraryRecordMapping.record(fullConnection(), keeping: nil)
        stored.connection.safeMode = tag
        var copy = fullConnection()
        copy.safeModeLevel = .confirmWrites

        #expect(LibraryRecordMapping.keepingStoredSafeMode(copy, stored: stored).safeModeLevel == level)
    }

    @Test("A previous stable's other levels replace what the core holds", arguments: [SafeModeLevel.off, .readOnly])
    func previousStableCopyOtherLevelsWin(_ level: SafeModeLevel) {
        var stored = LibraryRecordMapping.record(fullConnection(), keeping: nil)
        stored.connection.safeMode = .safeModeFull
        var copy = fullConnection()
        copy.safeModeLevel = level

        #expect(LibraryRecordMapping.keepingStoredSafeMode(copy, stored: stored).safeModeLevel == level)
    }

    @Test("A previous stable's Confirm Writes over a non-asking stored level stays Confirm Writes")
    func previousStableConfirmWritesOverSilent() {
        var stored = LibraryRecordMapping.record(fullConnection(), keeping: nil)
        stored.connection.safeMode = .silent
        var copy = fullConnection()
        copy.safeModeLevel = .confirmWrites

        #expect(LibraryRecordMapping.keepingStoredSafeMode(copy, stored: stored).safeModeLevel == .confirmWrites)
        #expect(LibraryRecordMapping.keepingStoredSafeMode(copy, stored: nil).safeModeLevel == .confirmWrites)
    }

    @Test("The Mac's Preferred and an older build's require keep what each says through the core")
    func sslModes() {
        let preferred = SSLConfiguration(mode: .require, isMacPreferred: true)
        #expect(LibraryRecordMapping.tlsSettings(preferred, keeping: nil).mode == .prefer)

        let legacy = SSLConfiguration(mode: .require, isLegacyRequire: true)
        let settings = LibraryRecordMapping.tlsSettings(legacy, keeping: nil)
        #expect(settings.mode == .require)
        #expect(LibraryRecordMapping.sslConfiguration(settings, legacyRequire: true) == legacy)

        var switchedOn = DatabaseConnection(name: "Orders", type: .mssql, sslEnabled: true)
        switchedOn.sslConfiguration = nil
        let required = LibraryRecordMapping.record(switchedOn, keeping: nil).connection.tls
        #expect(required.mode == .require)
        #expect(LibraryRecordMapping.record(switchedOn, keeping: LibraryRecordMapping.record(switchedOn, keeping: nil)).connection.tls == required)

        let none = LibraryRecordMapping.tlsSettings(nil, keeping: nil)
        #expect(none.mode == .disable)
        #expect(LibraryRecordMapping.sslConfiguration(none, legacyRequire: false) == nil)
    }

    @Test("Groups and tags read back the same, and a colour iOS cannot show stays")
    func groupsAndTags() {
        let group = ConnectionGroup(name: "Team", sortOrder: 3, color: .blue, iconName: "folder", parentId: UUID())
        #expect(LibraryRecordMapping.group(LibraryRecordMapping.record(group, keeping: nil)) == group)

        let tag = ConnectionTag(name: "prod", isPreset: true, color: .gray)
        let tagRecord = LibraryRecordMapping.record(tag, keeping: nil)
        #expect(tagRecord.color == "slate")
        #expect(LibraryRecordMapping.tag(tagRecord) == tag)

        var teal = tagRecord
        teal.color = "teal"
        #expect(LibraryRecordMapping.record(LibraryRecordMapping.tag(teal), keeping: teal) == teal)
    }

    @Test("A hop with no id, as another app types it, gets the same id on every read")
    func hopWithoutIdIsStable() throws {
        var record = LibraryRecordMapping.record(fullConnection(), keeping: nil)
        // As the core gives ids back.
        record.connection.id = record.connection.id.lowercased()
        var ssh = try #require(record.connection.ssh)
        ssh.jumpHosts = [SshJumpHostRecord(id: nil, host: "typed", port: nil, username: nil, auth: nil, keyPath: nil)]
        record.connection.ssh = ssh

        let first = LibraryRecordMapping.connection(record, isFavorite: false)
        let second = LibraryRecordMapping.connection(record, isFavorite: false)

        #expect(first.sshConfiguration?.jumpHosts.map(\.id) == second.sshConfiguration?.jumpHosts.map(\.id))
        #expect(LibraryRecordMapping.record(first, keeping: record).connection.ssh == record.connection.ssh)
    }
}

private extension LibraryConnectionRecord {
    // What a Mac writes that iOS shows differently or has no case for.
    func withMacOnlyValues() -> LibraryConnectionRecord? {
        var record = self
        record.connection.safeMode = .alertFull
        record.connection.tls = TlsSettings(
            mode: .strict,
            caFile: "/certs/ca.pem",
            clientCertificate: nil,
            clientKey: nil,
            serverName: "db.internal"
        )
        record.connection.color = "teal"
        record.connection.aiPolicy = .never
        record.connection.externalAccess = .readWrite
        record.connection.authMode = .integrated
        record.connection.lastOpenedMs = 1_700_000_000_000
        guard var ssh = record.connection.ssh else { return nil }
        ssh.auth = .privateKey(path: "/keys/id_ed25519", hasPassphrase: true)
        ssh.jumpHosts[0].auth = nil
        record.connection.ssh = ssh
        record.details.startupSql = "SET search_path = app"
        record.details.aiRules = "Read only"
        record.details.credentialReference = .env(variable: "PGPASSWORD")
        record.device.origin = "imported"
        return record
    }
}
