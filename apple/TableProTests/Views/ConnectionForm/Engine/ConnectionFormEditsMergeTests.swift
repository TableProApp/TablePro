//
//  ConnectionFormEditsMergeTests.swift
//  TableProTests
//

import Foundation
import TableProAutocomplete
import TableProPluginKit
import TableProSSHConfig
import Testing

@testable import TablePro

// Save applies the form onto a fresh read: a value the form did not change keeps what another writer stored.
@MainActor
struct ConnectionFormEditsMergeTests {
    private struct Property {
        let change: (inout DatabaseConnection) -> Void
        let read: (DatabaseConnection) -> String
    }

    private struct StoredKey {
        let change: (inout DatabaseConnection) -> Void
        let remove: (inout DatabaseConnection) -> Void
        let read: (DatabaseConnection) -> String
    }

    private static let carriedOver: Set<String> = [
        "id", "aiAlwaysAllowedTools", "sortOrder", "isSample", "isFavorite", "passwordSource", "sshRoute", "origin",
        "projectId"
    ]

    private static let pluginKey = "pluginOption"

    private static func describe<Value>(_ value: Value) -> String { String(describing: value) }

    // One entry per property the form writes; the Mirror check below fails when DatabaseConnection gains one.
    private static let properties: [String: Property] = [
        "name": Property(change: { $0.name = "Concurrent" }, read: { describe($0.name) }),
        "host": Property(change: { $0.host = "other.example.com" }, read: { describe($0.host) }),
        "port": Property(change: { $0.port = 6_000 }, read: { describe($0.port) }),
        "database": Property(change: { $0.database = "other" }, read: { describe($0.database) }),
        "username": Property(change: { $0.username = "other" }, read: { describe($0.username) }),
        "type": Property(change: { $0.type = .mariadb }, read: { describe($0.type) }),
        "sshConfig": Property(change: { $0.sshConfig.host = "changed" }, read: { describe($0.sshConfig) }),
        "sslConfig": Property(change: { $0.sslConfig.mode = .required }, read: { describe($0.sslConfig) }),
        "color": Property(change: { $0.color = .red }, read: { describe($0.color) }),
        "iconName": Property(change: { $0.iconName = "star" }, read: { describe($0.iconName) }),
        "tagIds": Property(change: { $0.tagIds = [UUID()] }, read: { describe($0.tagIds) }),
        "groupId": Property(change: { $0.groupId = UUID() }, read: { describe($0.groupId) }),
        "sshProfileId": Property(change: { $0.sshProfileId = UUID() }, read: { describe($0.sshProfileId) }),
        "sshTunnelMode": Property(
            change: { $0.sshTunnelMode = .inline(SSHConfiguration(enabled: true, host: "bastion")) },
            read: { describe($0.sshTunnelMode) }
        ),
        "credentialMode": Property(change: { $0.credentialMode = .profile(id: UUID()) }, read: { describe($0.credentialMode) }),
        "cloudflareTunnelMode": Property(
            change: {
                $0.cloudflareTunnelMode = .inline(CloudflareConfiguration(
                    accessHostname: "db.example.com", localPort: nil, authMethod: .browserSSO, exposeToLAN: false, binaryPath: ""
                ))
            },
            read: { describe($0.cloudflareTunnelMode) }
        ),
        "cloudSQLProxyMode": Property(
            change: {
                $0.cloudSQLProxyMode = .inline(CloudSQLProxyConfiguration(
                    instanceConnectionName: "p:r:i", authMode: .applicationDefault, useIAMAuth: false,
                    usePrivateIP: false, localPort: nil, binaryPath: ""
                ))
            },
            read: { describe($0.cloudSQLProxyMode) }
        ),
        "socksProxyMode": Property(
            change: { $0.socksProxyMode = .inline(SOCKSProxyConfiguration(host: "proxy", port: 1_080, username: "")) },
            read: { describe($0.socksProxyMode) }
        ),
        "tunnelCommandMode": Property(
            change: { $0.tunnelCommandMode = .inline(TunnelCommandConfiguration()) },
            read: { describe($0.tunnelCommandMode) }
        ),
        "preferredSafeModeLevel": Property(change: { $0.preferredSafeModeLevel = .readOnly }, read: { describe($0.preferredSafeModeLevel) }),
        "aiPolicy": Property(change: { $0.aiPolicy = .never }, read: { describe($0.aiPolicy) }),
        "aiRules": Property(change: { $0.aiRules = "Prefer views" }, read: { describe($0.aiRules) }),
        "externalAccess": Property(change: { $0.externalAccess = .blocked }, read: { describe($0.externalAccess) }),
        "redisDatabase": Property(change: { $0.redisDatabase = 4 }, read: { describe($0.redisDatabase) }),
        "startupCommands": Property(change: { $0.startupCommands = "SET x = 1" }, read: { describe($0.startupCommands) }),
        "localOnly": Property(change: { $0.localOnly = true }, read: { describe($0.localOnly) })
    ]

    // The typed properties that sit over an additionalFields key, plus a plugin field.
    private static let storedKeys: [String: StoredKey] = [
        "connectTimeoutSeconds": StoredKey(
            change: { $0.connectTimeoutSeconds = 45 },
            remove: { $0.connectTimeoutSeconds = nil },
            read: { describe($0.connectTimeoutSeconds) }
        ),
        "queryTimeoutSeconds": StoredKey(
            change: { $0.queryTimeoutSeconds = 90 },
            remove: { $0.queryTimeoutSeconds = nil },
            read: { describe($0.queryTimeoutSeconds) }
        ),
        "binaryInlineLimitKilobytes": StoredKey(
            change: { $0.binaryInlineLimitKilobytes = 512 },
            remove: { $0.binaryInlineLimitKilobytes = nil },
            read: { describe($0.binaryInlineLimitKilobytes) }
        ),
        "completionIdentifierCase": StoredKey(
            change: { $0.completionIdentifierCase = .lower },
            remove: { $0.completionIdentifierCase = .default },
            read: { describe($0.completionIdentifierCase) }
        ),
        "commitMode": StoredKey(
            change: { $0.commitMode = .automatic },
            remove: { $0.commitMode = .automatic },
            read: { describe($0.commitMode) }
        ),
        "maskingRules": StoredKey(
            change: { $0.maskingRules = [MaskingRule(pattern: "*.ssn")] },
            remove: { $0.maskingRules = [] },
            read: { describe($0.maskingRules.map(\.pattern)) }
        ),
        pluginKey: StoredKey(
            change: { $0.additionalFields[pluginKey] = "changed" },
            remove: { $0.additionalFields[pluginKey] = nil },
            read: { describe($0.additionalFields[pluginKey]) }
        )
    ]

    private static func base() -> DatabaseConnection {
        var connection = DatabaseConnection(
            id: UUID(),
            name: "Shop",
            host: "db.example.com",
            port: 3_306,
            database: "shop",
            username: "app",
            type: .mysql
        )
        connection.connectTimeoutSeconds = 20
        connection.queryTimeoutSeconds = 30
        connection.binaryInlineLimitKilobytes = 128
        connection.completionIdentifierCase = .upper
        connection.commitMode = .manual
        connection.maskingRules = [MaskingRule(pattern: "*.email")]
        connection.additionalFields[pluginKey] = "original"
        return connection
    }

    private static func edits(_ connection: DatabaseConnection) -> ConnectionFormEdits {
        ConnectionFormEdits(
            name: connection.name,
            host: connection.host,
            port: connection.port,
            database: connection.database,
            username: connection.username,
            type: connection.type,
            sshConfig: connection.sshConfig,
            sslConfig: connection.sslConfig,
            color: connection.color,
            iconName: connection.iconName,
            tagIds: connection.tagIds,
            groupId: connection.groupId,
            sshProfileId: connection.sshProfileId,
            sshTunnelMode: connection.sshTunnelMode,
            credentialMode: connection.credentialMode,
            cloudflareTunnelMode: connection.cloudflareTunnelMode,
            cloudSQLProxyMode: connection.cloudSQLProxyMode,
            socksProxyMode: connection.socksProxyMode,
            tunnelCommandMode: connection.tunnelCommandMode,
            safeModeLevel: connection.preferredSafeModeLevel,
            aiPolicy: connection.aiPolicy,
            aiRules: connection.aiRules,
            externalAccess: connection.externalAccess,
            connectTimeoutSeconds: connection.connectTimeoutSeconds,
            queryTimeoutSeconds: connection.queryTimeoutSeconds,
            binaryInlineLimitKilobytes: connection.binaryInlineLimitKilobytes,
            completionIdentifierCase: connection.completionIdentifierCase,
            commitMode: connection.commitMode,
            redisDatabase: connection.redisDatabase,
            startupCommands: connection.startupCommands,
            localOnly: connection.localOnly,
            additionalFields: connection.additionalFields,
            ownedAdditionalFieldIDs: ConnectionFormEdits.appManagedAdditionalFieldIDs.union([pluginKey]),
            maskingRules: connection.maskingRules
        )
    }

    @Test("The table covers every property the form writes")
    func tableCoversEveryWrittenProperty() {
        let stored = Set(Mirror(reflecting: Self.base()).children.compactMap(\.label))
        let written = stored.subtracting(Self.carriedOver).subtracting(["additionalFields"])
        #expect(Set(Self.properties.keys) == written)
    }

    @Test("A property another writer changed, and the form did not, keeps the other writer's value")
    func concurrentChangeIsKept() {
        for (name, property) in Self.properties {
            let base = Self.base()
            var fresh = base
            property.change(&fresh)
            let result = Self.edits(base).applied(to: fresh, since: Self.edits(base))
            #expect(property.read(result) == property.read(fresh), "\(name)")
        }
        for (name, key) in Self.storedKeys {
            let base = Self.base()
            var fresh = base
            key.change(&fresh)
            let result = Self.edits(base).applied(to: fresh, since: Self.edits(base))
            #expect(key.read(result) == key.read(fresh), "\(name)")
        }
    }

    @Test("A property the form changed overwrites the stored one")
    func draftChangeWins() {
        for (name, property) in Self.properties {
            let base = Self.base()
            var edited = base
            property.change(&edited)
            let result = Self.edits(edited).applied(to: base, since: Self.edits(base))
            #expect(property.read(result) == property.read(edited), "\(name)")
        }
        for (name, key) in Self.storedKeys {
            let base = Self.base()
            var edited = base
            key.change(&edited)
            let result = Self.edits(edited).applied(to: base, since: Self.edits(base))
            #expect(key.read(result) == key.read(edited), "\(name)")
        }
    }

    @Test("A key the form cleared is removed")
    func draftDeletionRemovesTheKey() {
        for (name, key) in Self.storedKeys {
            let base = Self.base()
            var edited = base
            key.remove(&edited)
            let result = Self.edits(edited).applied(to: base, since: Self.edits(base))
            #expect(key.read(result) == key.read(edited), "\(name)")
        }
    }

    @Test("A key another writer removed, and the form did not touch, stays removed")
    func concurrentDeletionIsNotResurrected() {
        for (name, key) in Self.storedKeys {
            let base = Self.base()
            var fresh = base
            key.remove(&fresh)
            let result = Self.edits(base).applied(to: fresh, since: Self.edits(base))
            #expect(key.read(result) == key.read(fresh), "\(name)")
        }
    }

    @Test("A transport picked here replaces one another writer turned on, so one transport stays on")
    func pickedTransportReplacesConcurrentOne() {
        let base = Self.base()
        var fresh = base
        fresh.sshTunnelMode = .inline(SSHConfiguration(enabled: true, host: "bastion"))
        var edited = base
        edited.socksProxyMode = .inline(SOCKSProxyConfiguration(host: "proxy", port: 1_080, username: ""))

        let result = Self.edits(edited).applied(to: fresh, since: Self.edits(base))

        #expect(result.sshTunnelMode == .disabled)
        #expect(result.socksProxyMode == edited.socksProxyMode)
        #expect(result.enabledTunnelKinds == [.socksProxy])
    }

    @Test("A transport another writer switched to stays, with its settings, when the form only edited the old one")
    func concurrentTransportSwitchIsKept() {
        var base = Self.base()
        base.socksProxyMode = .inline(SOCKSProxyConfiguration(host: "proxy", port: 1_080, username: ""))
        var fresh = base
        fresh.socksProxyMode = .disabled
        fresh.sshTunnelMode = .inline(SSHConfiguration(enabled: true, host: "bastion"))
        var edited = base
        edited.socksProxyMode = .inline(SOCKSProxyConfiguration(host: "proxy", port: 1_081, username: ""))

        let result = Self.edits(edited).applied(to: fresh, since: Self.edits(base))

        #expect(result.sshTunnelMode == fresh.sshTunnelMode)
        #expect(result.socksProxyMode == .disabled)
        #expect(result.enabledTunnelKinds == [.ssh])
    }

    // An older build could store SSH and SOCKS together; the editor's load shows SSH alone.
    private static func storedWithTwoTransports() -> (stored: DatabaseConnection, shown: DatabaseConnection) {
        var stored = base()
        let ssh = SSHConfiguration(enabled: true, host: "bastion")
        stored.sshConfig = ssh
        stored.sshTunnelMode = .inline(ssh)
        stored.socksProxyMode = .inline(SOCKSProxyConfiguration(host: "proxy", port: 1_080, username: ""))
        var shown = stored
        shown.socksProxyMode = .disabled
        return (stored, shown)
    }

    @Test("A record stored with two transports keeps only the one the editor shows through an unrelated edit")
    func twoStoredTransportsKeepTheShownOne() {
        let (stored, shown) = Self.storedWithTwoTransports()
        var edited = shown
        edited.name = "Renamed"

        let result = Self.edits(edited).applied(to: stored, since: Self.edits(shown))

        #expect(result.name == "Renamed")
        #expect(result.sshTunnelMode == stored.sshTunnelMode)
        #expect(result.socksProxyMode == .disabled)
        #expect(result.enabledTunnelKinds == [.ssh])
    }

    @Test("An SSH edit on a record stored with two transports lands")
    func sshEditOnTwoStoredTransportsLands() {
        let (stored, shown) = Self.storedWithTwoTransports()
        var edited = shown
        let ssh = SSHConfiguration(enabled: true, host: "bastion-2")
        edited.sshConfig = ssh
        edited.sshTunnelMode = .inline(ssh)

        let result = Self.edits(edited).applied(to: stored, since: Self.edits(shown))

        #expect(result.sshTunnelMode == edited.sshTunnelMode)
        #expect(result.enabledTunnelKinds == [.ssh])
    }

    @Test("A switch another writer made on a record stored with two transports wins over an unrelated edit")
    func concurrentSwitchFromTwoStoredTransportsWins() {
        let (stored, shown) = Self.storedWithTwoTransports()
        var fresh = stored
        fresh.sshTunnelMode = .disabled
        fresh.sshConfig.enabled = false
        var edited = shown
        edited.name = "Renamed"

        let result = Self.edits(edited).applied(to: fresh, since: Self.edits(shown))

        #expect(result.name == "Renamed")
        #expect(result.sshTunnelMode == .disabled)
        #expect(result.socksProxyMode == stored.socksProxyMode)
        #expect(result.enabledTunnelKinds == [.socksProxy])
    }

    @Test("Without a baseline the merge is the plain apply")
    func noBaselineIsPlainApply() {
        let base = Self.base()
        var edited = base
        edited.name = "Renamed"
        #expect(Self.edits(edited).applied(to: base, since: nil) == Self.edits(edited).applied(to: base))
    }

    // MARK: - A file another writer moved

    private static func localDuckDB(_ file: String) -> DatabaseConnection {
        DatabaseConnection(name: "Sales", type: .duckdb, additionalFields: ["duckdbFilePath": file, "duckdbMode": "local"])
    }

    private static func allowed(_ connection: DatabaseConnection) -> DatabaseConnection {
        var allowed = connection
        allowed.additionalFields["duckdbAllowFileAccess"] = "true"
        allowed.additionalFields["duckdbFileAccessPath"] = connection.additionalFields["duckdbFilePath"]
        return allowed
    }

    private static func moved(_ stored: DatabaseConnection, to file: String) -> DatabaseConnection {
        var moved = stored
        moved.additionalFields["duckdbFilePath"] = file
        return moved
    }

    @Test("Turning the switch on for a file another writer moved the connection off moves the file away")
    func switchOnAfterAMoveMovesTheFileAway() {
        let stored = Self.localDuckDB("/data/a.duckdb")
        let fresh = Self.moved(stored, to: "/data/b.duckdb")
        #expect(Self.edits(Self.allowed(stored)).movesFileAway(from: fresh, since: Self.edits(stored)))
    }

    @Test("Turning the switch on after another writer moved the connection to a server moves the file away")
    func switchOnAfterAMoveToRemoteMovesTheFileAway() {
        let stored = Self.localDuckDB("/data/a.duckdb")
        var fresh = stored
        fresh.additionalFields["duckdbMode"] = "remote"
        #expect(Self.edits(Self.allowed(stored)).movesFileAway(from: fresh, since: Self.edits(stored)))
    }

    @Test("Turning the switch on after another writer moved the connection to the other spelling of its file moves the file away")
    func switchOnAfterARespellingMovesTheFileAway() {
        let stored = Self.localDuckDB("/data/caf\u{E9}.duckdb")
        let fresh = Self.moved(stored, to: "/data/cafe\u{301}.duckdb")
        #expect(fresh == stored)
        #expect(Self.edits(Self.allowed(stored)).movesFileAway(from: fresh, since: Self.edits(stored)))
    }

    @Test("A rename while another writer moved the file leaves the file and the switch alone")
    func renameAfterAMoveKeepsTheFile() {
        let stored = Self.localDuckDB("/data/a.duckdb")
        var renamed = stored
        renamed.name = "Renamed"
        #expect(!Self.edits(renamed).movesFileAway(from: Self.moved(stored, to: "/data/b.duckdb"), since: Self.edits(stored)))
    }

    @Test("A file picked here, switch and all, wins over the one another writer moved to")
    func pickedFileKeepsTheFile() {
        let stored = Self.localDuckDB("/data/a.duckdb")
        let picked = Self.allowed(Self.moved(stored, to: "/data/c.duckdb"))
        #expect(!Self.edits(picked).movesFileAway(from: Self.moved(stored, to: "/data/b.duckdb"), since: Self.edits(stored)))
    }

    @Test("Turning the switch on over a record nobody else changed keeps the file")
    func switchOnOverAnUnchangedRecordKeepsTheFile() {
        let stored = Self.localDuckDB("/data/a.duckdb")
        #expect(!Self.edits(Self.allowed(stored)).movesFileAway(from: stored, since: Self.edits(stored)))
    }

    @Test("Without a baseline nothing moves the file away")
    func noBaselineKeepsTheFile() {
        let stored = Self.localDuckDB("/data/a.duckdb")
        #expect(!Self.edits(Self.allowed(stored)).movesFileAway(from: Self.moved(stored, to: "/data/b.duckdb"), since: nil))
    }
}
