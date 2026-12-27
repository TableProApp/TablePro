//
//  MySQLWorkbenchImporterTests.swift
//  TableProTests
//

import Foundation
import os
import SQLite3
@testable import TablePro
import TableProImport
import Testing

// Reads the core's own fixtures, so the Swift importer and the Rust one stay one rule.
struct MySQLWorkbenchImporterTests {
    private final class Keychain: Sendable {
        private let asked = OSAllocatedUnfairLock<[String]>(initialState: [])
        let items: [String: String]
        let answersBeforeRefusing: Int

        init(items: [String: String] = [:], answersBeforeRefusing: Int = .max) {
            self.items = items
            self.answersBeforeRefusing = answersBeforeRefusing
        }

        var reads: [String] { asked.withLock { $0 } }

        func read(service: String, account: String) -> KeychainReadResult {
            let count = asked.withLock { reads in
                reads.append("\(service) \(account)")
                return reads.count
            }
            guard count <= answersBeforeRefusing else { return .cancelled }
            return items["\(service) \(account)"].map { .found($0) } ?? .notFound
        }
    }

    private let support: URL
    private var importer: MySQLWorkbenchImporter

    init() throws {
        support = try ForeignFixture.makeTempDirectory("MySQLWorkbenchImporterTests")
        var importer = MySQLWorkbenchImporter()
        importer.applicationSupportURL = support
        importer.resolveAppURL = { _ in nil }
        importer.readKeychain = { _, _ in .notFound }
        self.importer = importer
    }

    // MARK: - Fixtures

    private static func fixture(_ name: String, file: StaticString = #filePath) throws -> String {
        var repository = URL(fileURLWithPath: "\(file)")
        for _ in 0..<6 {
            repository.deleteLastPathComponent()
        }
        let folder = repository.appendingPathComponent("core/crates/foreign-import/tests/fixtures/mysql_workbench")
        return try String(contentsOf: folder.appendingPathComponent(name), encoding: .utf8)
    }

    private func writeClassic(_ text: String? = nil) throws {
        let contents = try text ?? Self.fixture("connections.xml")
        try ForeignFixture.write(contents, to: support.appendingPathComponent("MySQL/Workbench/connections.xml"))
    }

    private func writeShell(_ sql: String? = nil) throws {
        let folder = support.appendingPathComponent("MySQL Workbench/mysqlsh/plugin_data/gui_plugin", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var db: OpaquePointer?
        try #require(sqlite3_open(folder.appendingPathComponent("mysqlsh_gui_backend.sqlite3").path, &db) == SQLITE_OK)
        defer { sqlite3_close(db) }
        try #require(sqlite3_exec(db, sql ?? Self.fixture("shell.sql"), nil, nil, nil) == SQLITE_OK)
    }

    private func connection(_ name: String, in result: CollectedImport) throws -> ExportableConnection {
        try #require(result.connections.first { $0.name == name })
    }

    private func credentials(_ name: String, in result: CollectedImport) -> ExportableCredentials? {
        result.connectionRef(named: name).flatMap { result.bundle.credentials[$0] }
    }

    private func groupPath(_ name: String, in result: CollectedImport) throws -> [String] {
        let index = try #require(result.connections.firstIndex { $0.name == name })
        return result.groupPath(at: index)
    }

    // MARK: - Workbench 8.0

    @Test("A TCP connection keeps its server, group and certificates")
    func tcpConnection() throws {
        try writeClassic()

        let result = try importer.collect(.connectionsOnly)

        let orders = try connection("Orders", in: result)
        #expect(orders.host == "db.example.com")
        #expect(orders.port == 3_307)
        #expect(orders.database == "orders")
        #expect(orders.username == "app")
        #expect(orders.type == "MySQL")
        #expect(orders.sslConfig == ExportableSSLConfig(
            mode: "Verify Identity",
            caCertificatePath: "/certs/ca.pem",
            clientCertificatePath: "/certs/client.pem",
            clientKeyPath: "/certs/client.key"
        ))
        #expect(try groupPath("Orders", in: result) == ["Shop"])
        #expect(!result.credentialsAborted)
        #expect(result.bundle.credentials.isEmpty)
    }

    @Test("A server that reported a MariaDB version imports as MariaDB")
    func mariaDB() throws {
        try writeClassic()

        let warehouse = try connection("Warehouse", in: importer.collect(.connectionsOnly))

        #expect(warehouse.type == "MariaDB")
        #expect(warehouse.sslConfig?.portableMode == .preferred)
    }

    @Test("A socket connection keeps its socket path, with TLS off")
    func socket() throws {
        try writeClassic()

        let socket = try connection("Local socket", in: importer.collect(.connectionsOnly))

        #expect(socket.host == "localhost")
        #expect(socket.additionalFields == ["localSocketPath": "/run/mysqld/mysqld.sock"])
        #expect(socket.sslConfig == nil)
    }

    @Test("A tunnel signs in with its key file, or else a password")
    func tunnels() throws {
        try writeClassic()

        let result = try importer.collect(.connectionsOnly)

        let byKey = try #require(try connection("Tunnel by key", in: result).sshConfig)
        #expect(byKey.host == "bastion.example.com")
        #expect(byKey.port == 2_222)
        #expect(byKey.username == "jump")
        #expect(byKey.authMethod == "Private Key")
        #expect(byKey.privateKeyPath == "~/.ssh/id_ed25519")
        let byPassword = try #require(try connection("Tunnel by password", in: result).sshConfig)
        #expect(byPassword.host == "edge.example.com")
        #expect(byPassword.port == nil)
        #expect(byPassword.authMethod == "Password")
        #expect(byPassword.privateKeyPath.isEmpty)
    }

    @Test("A sign-in TablePro lacks and an unknown TLS mode reach the review under their own names")
    func unsupportedSignIns() throws {
        try writeClassic()

        let result = try importer.collect(.connectionsOnly)

        #expect(try connection("Directory sign-in", in: result).type == "MySQL LDAP")
        #expect(try connection("Kerberos sign-in", in: result).type == "MySQL Kerberos")
        let newer = try #require(try connection("Newer TLS mode", in: result).sslConfig)
        #expect(newer.mode == "9")
        #expect(newer.portableMode == nil)
        #expect(ForeignAppDatabaseType.resolve("MySQL LDAP") == "MySQL LDAP")
    }

    @Test("A document type is refused before any entity expands")
    func documentTypeRefused() throws {
        let entity = try Self.fixture("connections.xml")
            .replacingOccurrences(of: "<data ", with: "<!DOCTYPE data [<!ENTITY e SYSTEM \"file:///etc/passwd\">]><data ")
            .replacingOccurrences(of: "db.example.com", with: "&e;")
        try writeClassic(entity)

        #expect(throws: ForeignAppImportError.self) { try importer.collect(.connectionsOnly) }
        #expect(throws: ForeignAppImportError.self) { try importer.inventory() }
    }

    @Test("No file is an empty inventory and a missing-data error")
    func missingFile() throws {
        #expect(!importer.isAvailable())
        #expect(try importer.inventory() == .empty)
        #expect {
            try importer.collect(.connectionsOnly)
        } throws: { error in
            guard case ForeignAppImportError.fileNotFound("MySQL Workbench") = error else { return false }
            return true
        }
    }

    // MARK: - Workbench 26

    @Test("Connections only Workbench 26 has import with their folders and without their passwords")
    func shellConnections() throws {
        try writeShell()

        let result = try importer.collect(.withPasswords)

        #expect(result.connections.map { $0.name } == [
            "Local", "X", "HeatWave", "Notes", "LDAP in 26", "Kerberos in 26", "Warehouse", "Default socket",
            "Local socket", "Moved to TCP", "Orders", "Staging", "Staging tunnel", "Main", "Main", "Main"
        ])
        #expect(result.credentialsAborted)
        #expect(result.bundle.credentials.isEmpty)
        #expect(try groupPath("Orders", in: result) == ["Imported from MySQL Workbench", "Shop"])
        #expect(try groupPath("Local", in: result).isEmpty)
        let staging = try connection("Staging", in: result)
        #expect(staging.database == "shop")
        #expect(staging.sslConfig?.portableMode == .verifyCA)
        let tunnel = try connection("Staging tunnel", in: result)
        #expect(tunnel.sshConfig?.host == "bastion.example.com")
        #expect(tunnel.sshConfig?.port == 2_222)
        #expect(tunnel.sshConfig?.username == "jump")
        #expect(tunnel.sshConfig?.privateKeyPath == "/keys/id")
        #expect(tunnel.sslConfig?.portableMode == .preferred)
        #expect(result.notes(named: "Staging tunnel").count == 1)
        #expect(try connection("Local", in: result).additionalFields == ["localSocketPath": "/tmp/mysql.sock"])
        #expect(try connection("Local", in: result).sslConfig == nil)
        #expect(try connection("X", in: result).type == "MySQL X Protocol")
        #expect(try connection("HeatWave", in: result).type == "MySQL OCI Bastion")
        let notes = try connection("Notes", in: result)
        #expect(notes.type == "SQLite")
        #expect(notes.database == "/data/notes.sqlite3")
    }

    @Test("A connection both versions have imports once, with the stricter TLS")
    func mergesBothVersions() throws {
        try writeClassic()
        try writeShell()

        let result = try importer.collect(.connectionsOnly)

        #expect(result.connections.count == 23)
        #expect(try importer.inventory().connections == 23)
        for name in ["Orders", "Default socket", "Local socket"] {
            #expect(result.connections.count { $0.name == name } == 1)
        }
        #expect(try connection("Orders", in: result).database == "orders_2026")
        #expect(try groupPath("Orders", in: result) == ["Shop"])
        let warehouse = try connection("Warehouse", in: result)
        #expect(warehouse.type == "MariaDB")
        #expect(warehouse.sslConfig?.portableMode == .required)
    }

    @Test("A TLS mode only one of the two copies cannot name is the one that imports")
    func mergeKeepsUnknownTLSMode() throws {
        try writeClassic()
        try writeShell(try Self.fixture("shell.sql").replacingOccurrences(of: "REQUIRED", with: "REQUIRE_PQ"))

        let ssl = try #require(try connection("Warehouse", in: importer.collect(.connectionsOnly)).sslConfig)

        #expect(ssl.mode == "REQUIRE_PQ")
        #expect(ssl.portableMode == nil)
    }

    @Test("A sign-in Workbench 26 saved is named, and a password is not")
    func shellSignIns() throws {
        try writeShell()

        let result = try importer.collect(.connectionsOnly)

        #expect(try connection("LDAP in 26", in: result).type == "MySQL LDAP")
        #expect(try connection("Kerberos in 26", in: result).type == "MySQL Kerberos")
        #expect(try connection("Staging", in: result).type == "MySQL")
    }

    @Test("A sign-in changed in Workbench 26 is listed beside the older copy")
    func changedSignIn() throws {
        var sql = try Self.fixture("shell.sql")
        let settings = try #require(sql.range(of: "'{}'"))
        sql.replaceSubrange(settings, with: #"'{"authenticationHints":{"factors":["authentication_ldap_sasl"]}}'"#)
        try writeClassic()
        try writeShell(sql)

        let result = try importer.collect(.connectionsOnly)

        #expect(result.connections.filter { $0.name == "Orders" }.map(\.type) == ["MySQL", "MySQL LDAP"])
    }

    @Test("A socket with no path is the default one in either version")
    func defaultSocket() throws {
        try writeClassic()
        let classic = try connection("Default socket", in: importer.collect(.connectionsOnly))
        #expect(classic.additionalFields == ["localSocketPath": "/tmp/mysql.sock"])

        try FileManager.default.removeItem(at: support.appendingPathComponent("MySQL"))
        try writeShell()
        let shell = try connection("Default socket", in: importer.collect(.connectionsOnly))
        #expect(shell.additionalFields == classic.additionalFields)
        #expect(shell.host == classic.host)
    }

    // The folder and schema of each connection with this name, in the order they are listed.
    private func places(_ name: String, shell: String) throws -> [String] {
        try writeClassic()
        try writeShell(shell)
        let result = try importer.collect(.connectionsOnly)
        return result.connections.enumerated().filter { $0.element.name == name }.map { index, connection in
            (result.groupPath(at: index) + [connection.database]).joined(separator: "/")
        }
    }

    @Test("Connections that differ only by folder or schema keep their own")
    func sameServerInTwoFolders() throws {
        let shell = try Self.fixture("shell.sql")
        #expect(try places("Main", shell: shell) == ["Alpha/alpha", "Beta/beta", "Staging/gamma"])
    }

    @Test("A schema changed in Workbench 26 reaches the original in its folder")
    func changedSchema() throws {
        let shell = try Self.fixture("shell.sql").replacingOccurrences(of: "\"alpha\"", with: "\"alpha_2026\"")
        #expect(try places("Main", shell: shell) == ["Alpha/alpha_2026", "Beta/beta", "Staging/gamma"])
    }

    @Test("Copies that fit more than one original are listed beside them")
    func swappedSchemas() throws {
        let shell = try Self.fixture("shell.sql")
            .replacingOccurrences(of: "\"alpha\"", with: "\"swap\"")
            .replacingOccurrences(of: "\"beta\"", with: "\"alpha\"")
            .replacingOccurrences(of: "\"swap\"", with: "\"beta\"")
        #expect(try places("Main", shell: shell) == [
            "Alpha/alpha", "Beta/beta", "Staging/gamma",
            "Imported from MySQL Workbench/Alpha/beta", "Imported from MySQL Workbench/Beta/alpha"
        ])
    }

    @Test("A socket changed to TCP in Workbench 26 is listed beside the older copy")
    func socketMovedToTCP() throws {
        try writeClassic()
        try writeShell()

        let moved = try importer.collect(.connectionsOnly).connections.filter { $0.name == "Moved to TCP" }

        #expect(moved.map(\.additionalFields) == [["localSocketPath": "/tmp/mysql.sock"], nil])
        #expect(moved.last?.port == 3_306)
    }

    @Test("A connection Workbench 26 cannot hand over is reported")
    func unreadableRow() throws {
        try writeClassic()
        try writeShell()
        #expect(try importer.collect(.connectionsOnly).connectionsMissing)

        try FileManager.default.removeItem(at: support.appendingPathComponent("MySQL Workbench"))
        try writeShell(Self.fixture("shell.sql").replacingOccurrences(of: "'not json'", with: "'{}'"))
        #expect(try !importer.collect(.connectionsOnly).connectionsMissing)
    }

    @Test("A store that cannot be read does not hide the other and is reported, and is an error on its own")
    func unreadableStore() throws {
        try writeClassic("<data")
        try writeShell()
        let result = try importer.collect(.connectionsOnly)
        #expect(result.connections.count == 16)
        #expect(result.connectionsMissing)

        try FileManager.default.removeItem(at: support.appendingPathComponent("MySQL Workbench"))
        #expect(throws: ForeignAppImportError.self) { try importer.inventory() }
    }

    @Test("A view named like one of its tables is not run")
    func viewRefused() throws {
        try writeShell("""
            CREATE TABLE folder_path (id INTEGER, parent_folder_id INTEGER, caption TEXT);
            CREATE TABLE profile_has_db_connection (profile_id, db_connection_id, folder_path_id, "index");
            CREATE VIEW db_connection AS SELECT 1 AS id, 'MySQL' AS db_type, 'x' AS caption, '{}' AS options;
            """)
        #expect(throws: ForeignAppImportError.self) { try importer.inventory() }
    }

    // MARK: - Passwords

    @Test("Passwords come from the Keychain items Workbench files under the server and the tunnel")
    mutating func keychainPasswords() throws {
        try writeClassic()
        let keyFile = ("~/.ssh/id_ed25519" as NSString).expandingTildeInPath
        let keychain = Keychain(items: [
            "Mysql@db.example.com:3307 app": "orders-password",
            "ssh@edge.example.com:22 ops": "edge-password",
            "ssh_keyfile@\(keyFile) jump": "key-passphrase",
            "Mysql@new.example.com:3306 app": "found-by-template"
        ])
        importer.readKeychain = { keychain.read(service: $0, account: $1) }

        let result = try importer.collect(.withPasswords)

        #expect(credentials("Orders", in: result)?.password == "orders-password")
        #expect(credentials("Tunnel by password", in: result)?.sshPassword == "edge-password")
        #expect(credentials("Tunnel by key", in: result)?.keyPassphrase == "key-passphrase")
        #expect(credentials("Newer TLS mode", in: result)?.password == "found-by-template")
        #expect(credentials("Borrowed identifier", in: result) == nil)
        #expect(!result.credentialsAborted)
        #expect(try importer.inventory().keychainPrompts == keychain.reads.count)
    }

    @Test("A refused Keychain prompt stops the rest, and connections still import")
    mutating func refusedKeychain() throws {
        try writeClassic()
        let keychain = Keychain(answersBeforeRefusing: 1)
        importer.readKeychain = { keychain.read(service: $0, account: $1) }

        let result = try importer.collect(.withPasswords)

        #expect(result.credentialsAborted)
        #expect(result.connections.count == 13)
        #expect(keychain.reads.count == 2)
    }

    @Test("The Keychain is not read when passwords were not asked for")
    mutating func noKeychainWithoutConsent() throws {
        try writeClassic()
        let keychain = Keychain()
        importer.readKeychain = { keychain.read(service: $0, account: $1) }

        _ = try importer.collect(.connectionsOnly)
        _ = try importer.inventory()

        #expect(keychain.reads.isEmpty)
    }
}
