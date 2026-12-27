//
//  DataGripImporterTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProImport
import Testing

struct DataGripImporterTests {
    private let root: URL
    private let optionsDir: URL
    private var importer: DataGripImporter

    init() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("DataGripImporterTests-\(UUID().uuidString)")
        optionsDir = root.appendingPathComponent("DataGrip2025.1/options")
        try FileManager.default.createDirectory(at: optionsDir, withIntermediateDirectories: true)

        var imp = DataGripImporter()
        imp.jetBrainsRoot = root
        importer = imp
    }

    // MARK: - Fixtures

    private func writeDataSources(_ elements: [String]) throws {
        let xml = """
        <?xml version="1.0" encoding="UTF-8"?>
        <application>
          <component name="DataSourceManagerImpl" format="xml" multifile-model="true">
          \(elements.joined(separator: "\n"))
          </component>
        </application>
        """
        try xml.write(to: optionsDir.appendingPathComponent("dataSources.xml"), atomically: true, encoding: .utf8)
    }

    private func writeLocalDataSources(_ elements: [String]) throws {
        let xml = """
        <?xml version="1.0" encoding="UTF-8"?>
        <project version="4">
          <component name="dataSourceStorageLocal">
          \(elements.joined(separator: "\n"))
          </component>
        </project>
        """
        try xml.write(to: optionsDir.appendingPathComponent("dataSources.local.xml"), atomically: true, encoding: .utf8)
    }

    private func writeSSHConfigs(_ configs: [String]) throws {
        let xml = """
        <application>
          <component name="SshConfigs">
            <configs>
            \(configs.joined(separator: "\n"))
            </configs>
          </component>
        </application>
        """
        try xml.write(to: optionsDir.appendingPathComponent("sshConfigs.xml"), atomically: true, encoding: .utf8)
    }

    private func source(
        uuid: String,
        name: String,
        driverRef: String,
        jdbcURL: String,
        userName: String = "",
        group: String? = nil,
        extra: String = ""
    ) -> String {
        let groupAttr = group.map { " group-name=\"\($0)\"" } ?? ""
        let userElement = userName.isEmpty ? "" : "<user-name>\(userName)</user-name>"
        return """
        <data-source source="LOCAL" name="\(name)" uuid="\(uuid)"\(groupAttr)>
          <driver-ref>\(driverRef)</driver-ref>
          <jdbc-url>\(jdbcURL)</jdbc-url>
          \(userElement)
          \(extra)
        </data-source>
        """
    }

    private func localSource(uuid: String, name: String = "", userName: String = "", extra: String = "") -> String {
        let nameAttr = name.isEmpty ? "" : " name=\"\(name)\""
        let userElement = userName.isEmpty ? "" : "<user-name>\(userName)</user-name>"
        return """
        <data-source\(nameAttr) uuid="\(uuid)">
          \(userElement)
          \(extra)
        </data-source>
        """
    }

    // MARK: - Discovery

    @Test("inventory counts unique data sources")
    func inventoryCountsDataSources() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a"),
            source(uuid: "2", name: "B", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://h:5432/b")
        ])
        #expect(try importer.inventory() == ForeignAppInventory(connections: 2, savedQueries: 0, keychainPrompts: 2))
    }

    @Test("A data source over SSH counts its tunnel's Keychain item too")
    func inventoryCountsTunnelPrompts() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a"),
            source(uuid: "2", name: "B", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://h:5432/b")
        ])
        try writeLocalDataSources([
            localSource(
                uuid: "1",
                extra: "<ssh-properties><enabled>true</enabled><ssh-config-id>SSH1</ssh-config-id></ssh-properties>"
            )
        ])

        #expect(try importer.inventory().keychainPrompts == 3)
    }

    @Test("The launch probe stops at DataGrip's config folders")
    func probeLooksAtConfigFoldersOnly() throws {
        var empty = importer
        empty.jetBrainsRoot = root.appendingPathComponent("missing")

        #expect(importer.hasDataAtDefaultLocation())
        #expect(!empty.hasDataAtDefaultLocation())
    }

    @Test("import throws when no DataGrip data found")
    func noData() {
        #expect(throws: ForeignAppImportError.self) {
            try importer.collect(.connectionsOnly)
        }
    }

    // MARK: - Mapping

    @Test("maps driver-ref to database types")
    func driverMapping() throws {
        try writeDataSources([
            source(uuid: "1", name: "my", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a"),
            source(uuid: "2", name: "pg", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://h:5432/b"),
            source(uuid: "3", name: "ms", driverRef: "sqlserver.ms", jdbcURL: "jdbc:sqlserver://h:1433;databaseName=c"),
            source(uuid: "4", name: "or", driverRef: "oracle", jdbcURL: "jdbc:oracle:thin:@h:1521:ORCL"),
            source(uuid: "5", name: "lt", driverRef: "sqlite.xerial", jdbcURL: "jdbc:sqlite:/tmp/x.db")
        ])

        let result = try importer.collect(.connectionsOnly)
        let types = Dictionary(uniqueKeysWithValues: result.connections.map { ($0.name, $0.type) })

        #expect(types["my"] == "MySQL")
        #expect(types["pg"] == "PostgreSQL")
        #expect(types["ms"] == "SQL Server")
        #expect(types["or"] == "Oracle")
        #expect(types["lt"] == "SQLite")
    }

    @Test("parses host, port and database from jdbc url")
    func endpointParsing() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://db.example.com:3307/shop", userName: "root")
        ])

        let connection = try #require(try importer.collect(.connectionsOnly).connections.first)
        #expect(connection.host == "db.example.com")
        #expect(connection.port == 3_307)
        #expect(connection.database == "shop")
        #expect(connection.username == "root")
    }

    @Test("uses default port when jdbc url omits it")
    func defaultPort() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://localhost/app")
        ])

        let connection = try #require(try importer.collect(.connectionsOnly).connections.first)
        #expect(connection.port == 5_432)
    }

    @Test("uses the registry's default port for a portless Redshift url")
    func redshiftDefaultPort() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "redshift", jdbcURL: "jdbc:redshift://cluster.example.com/dev")
        ])

        let connection = try #require(try importer.collect(.connectionsOnly).connections.first)
        #expect(connection.type == "Redshift")
        #expect(connection.port == 5_439)
    }

    @Test("SQLite stores file path as database")
    func sqlitePath() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "sqlite.xerial", jdbcURL: "jdbc:sqlite:/Users/me/app.db")
        ])

        let connection = try #require(try importer.collect(.connectionsOnly).connections.first)
        #expect(connection.type == "SQLite")
        #expect(connection.database == "/Users/me/app.db")
    }

    // MARK: - SSH

    @Test("joins SSH config from local file, infers key auth, expands $USER_HOME$")
    func sshJoin() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a")
        ])
        try writeLocalDataSources([
            localSource(
                uuid: "1",
                userName: "appuser",
                extra: "<ssh-properties><enabled>true</enabled><ssh-config-id>SSH1</ssh-config-id></ssh-properties>"
            )
        ])
        try writeSSHConfigs([
            """
            <sshConfig host="bastion.example.com" id="SSH1" keyPath="$USER_HOME$/.ssh/id_ed25519" \
            port="2222" username="deploy" useOpenSSHConfig="true"/>
            """
        ])

        let connection = try #require(try importer.collect(.connectionsOnly).connections.first)
        #expect(connection.username == "appuser")
        let ssh = try #require(connection.sshConfig)
        #expect(ssh.host == "bastion.example.com")
        #expect(ssh.port == 2_222)
        #expect(ssh.username == "deploy")
        #expect(ssh.authMethod == "Private Key")
        #expect(ssh.privateKeyPath == "\(NSHomeDirectory())/.ssh/id_ed25519")
    }

    @Test("respects explicit password auth even with a key path")
    func sshPasswordAuth() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a")
        ])
        try writeLocalDataSources([
            localSource(
                uuid: "1",
                extra: "<ssh-properties><enabled>true</enabled><ssh-config-id>SSH1</ssh-config-id></ssh-properties>"
            )
        ])
        try writeSSHConfigs([
            "<sshConfig host=\"h\" id=\"SSH1\" port=\"22\" username=\"u\" authType=\"PASSWORD\"/>"
        ])

        let ssh = try #require(try importer.collect(.connectionsOnly).connections.first?.sshConfig)
        #expect(ssh.authMethod == "Password")
        #expect(ssh.privateKeyPath == "")
    }

    @Test("no SSH when properties disabled in local file")
    func sshDisabled() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a")
        ])
        try writeLocalDataSources([
            localSource(uuid: "1", extra: "<ssh-properties><enabled>false</enabled></ssh-properties>")
        ])

        let connection = try #require(try importer.collect(.connectionsOnly).connections.first)
        #expect(connection.sshConfig == nil)
    }

    @Test("imports SSH password from c.kdbx end to end")
    func sshPasswordImported() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a")
        ])
        try writeLocalDataSources([
            localSource(
                uuid: "1",
                extra: "<ssh-properties><enabled>true</enabled><ssh-config-id>SSH1</ssh-config-id></ssh-properties>"
            )
        ])
        try writeSSHConfigs([
            "<sshConfig authType=\"PASSWORD\" host=\"localhost\" id=\"SSH1\" port=\"22\" username=\"u\" useOpenSSHConfig=\"false\"/>"
        ])

        let configDir = optionsDir.deletingLastPathComponent()
        let mainKey = KdbxTestFixture.randomBytes(64)
        let service = JetBrainsCredentialStore.sshPasswordServiceName(host: "localhost", port: 22, configId: "SSH1")
        try KdbxTestFixture.makeKdbx(mainKey: mainKey, title: service, userName: "", password: "ssh-pw")
            .write(to: configDir.appendingPathComponent("c.kdbx"))
        try KdbxTestFixture.makeMainKeyFile(mainKey: mainKey)
            .write(to: configDir.appendingPathComponent("c.pwd"), atomically: true, encoding: .utf8)

        let result = try importer.collect(.withPasswords)
        let credentials = try #require(result.bundle.credentials["1"])
        #expect(credentials.sshPassword == "ssh-pw")
    }

    @Test("merges user-name from local file when shared file omits it")
    func usernameFromLocalFile() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://h:5432/db")
        ])
        try writeLocalDataSources([
            localSource(uuid: "1", userName: "postgres")
        ])

        let connection = try #require(try importer.collect(.connectionsOnly).connections.first)
        #expect(connection.username == "postgres")
    }

    // MARK: - SSL

    @Test("parses SSL config from local file and expands $USER_HOME$")
    func sslParsing() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://h:5432/a")
        ])
        try writeLocalDataSources([
            localSource(uuid: "1", extra: """
            <ssl-config use-ide-store="true">
              <ca-cert>$USER_HOME$/certs/ca.pem</ca-cert>
              <client-cert>$USER_HOME$/certs/client.crt</client-cert>
              <client-key>$USER_HOME$/certs/client.key</client-key>
              <enabled>true</enabled>
              <mode>VERIFY_FULL</mode>
            </ssl-config>
            """)
        ])

        let connection = try #require(try importer.collect(.connectionsOnly).connections.first)
        let ssl = try #require(connection.sslConfig)
        #expect(ssl.mode == "Verify Identity")
        #expect(ssl.caCertificatePath == "\(NSHomeDirectory())/certs/ca.pem")
        #expect(ssl.clientCertificatePath == "\(NSHomeDirectory())/certs/client.crt")
        #expect(ssl.clientKeyPath == "\(NSHomeDirectory())/certs/client.key")
    }

    @Test("A URL that asks for TLS keeps it when the data source has no SSL settings")
    func urlTLSWithoutSSLSettings() throws {
        try writeDataSources([
            source(uuid: "1", name: "verified", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://db/app?sslmode=verify-full"),
            source(uuid: "2", name: "unread", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://db/app?ssl=true"),
            source(uuid: "3", name: "https", driverRef: "clickhouse", jdbcURL: "jdbc:clickhouse:https://ch.example:8443/default"),
            source(uuid: "4", name: "plain", driverRef: "clickhouse", jdbcURL: "jdbc:clickhouse://ch.example:8123/default"),
            source(uuid: "5", name: "off", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://db/app?sslmode=disable")
        ])

        let connections = Dictionary(
            uniqueKeysWithValues: try importer.collect(.connectionsOnly).connections.map { ($0.name, $0) }
        )

        #expect(connections["verified"]?.sslConfig?.portableMode == .verifyIdentity)
        let unread = try #require(connections["unread"]?.sslConfig)
        #expect(unread.portableMode == nil)
        #expect(unread.mode == "ssl")
        #expect(connections["https"]?.sslConfig?.portableMode == .verifyIdentity)
        #expect(connections["https"]?.port == 8_443)
        #expect(connections["plain"]?.sslConfig == nil)
        #expect(connections["off"]?.sslConfig == nil)
    }

    @Test("With no SSL settings and no TLS in the URL, the driver's own default decides")
    func driverDefaultTLS() throws {
        try writeDataSources([
            source(uuid: "1", name: "pg", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://db/app"),
            source(uuid: "2", name: "mysql", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://db:3306/app"),
            source(uuid: "3", name: "mssql", driverRef: "sqlserver.ms", jdbcURL: "jdbc:sqlserver://db:1433;databaseName=app"),
            source(uuid: "4", name: "mariadb", driverRef: "mariadb", jdbcURL: "jdbc:mariadb://db:3306/app"),
            source(uuid: "5", name: "jtds", driverRef: "sqlserver.jtds", jdbcURL: "jdbc:jtds:sqlserver://db:1433/app"),
            source(
                uuid: "6", name: "unchecked", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://db/app",
                extra: "<ssl-config><enabled>false</enabled></ssl-config>"
            ),
            source(
                uuid: "7", name: "trusting", driverRef: "sqlserver.ms",
                jdbcURL: "jdbc:sqlserver://db:1433;databaseName=app;trustServerCertificate=true"
            ),
            source(
                uuid: "8", name: "property", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://db/app",
                extra: "<driver-properties><property name=\"sslmode\" value=\"require\"/></driver-properties>"
            ),
            source(
                uuid: "9", name: "other property", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://db/app",
                extra: "<driver-properties><property name=\"ApplicationName\" value=\"x\"/></driver-properties>"
            )
        ])

        let collected = try importer.collect(.connectionsOnly)
        let connections = Dictionary(uniqueKeysWithValues: collected.connections.map { ($0.name, $0) })

        #expect(connections["pg"]?.sslConfig?.portableMode == .preferred)
        #expect(connections["mysql"]?.sslConfig?.portableMode == .preferred)
        #expect(connections["mssql"]?.sslConfig?.portableMode == .verifyIdentity)
        #expect(connections["mariadb"]?.sslConfig == nil)
        #expect(connections["jtds"]?.sslConfig == nil)
        #expect(connections["unchecked"]?.sslConfig?.portableMode == .preferred)
        let trusting = try #require(connections["trusting"]?.sslConfig)
        #expect(trusting.portableMode == nil)
        let property = try #require(connections["property"]?.sslConfig)
        #expect(property.portableMode == nil)
        #expect(property.mode == "sslmode")
        #expect(connections["other property"]?.sslConfig?.portableMode == .preferred)

        let preferred = "SSL Preferred is on because DataGrip encrypts this connection by default"
        #expect(collected.notes(named: "pg") == [preferred])
        #expect(collected.notes(named: "mysql") == [preferred])
        #expect(collected.notes(named: "unchecked") == [preferred])
        #expect(collected.notes(named: "other property") == [preferred])
        #expect(collected.notes(named: "mssql") == [
            "SSL Verify Identity is on because DataGrip encrypts this connection by default"
        ])
        #expect(["mariadb", "jtds", "trusting", "property"].allSatisfy { collected.notes(named: $0).isEmpty })
    }

    @Test("A section the local file disables turns off the shared one, and an absent one keeps it")
    func localFileDisablesSharedSections() throws {
        let sections = """
        <ssh-properties><enabled>true</enabled><ssh-config-id>SSH1</ssh-config-id></ssh-properties>
        <ssl-config><enabled>true</enabled><mode>REQUIRE</mode></ssl-config>
        """
        try writeDataSources([
            source(uuid: "off", name: "off", driverRef: "mariadb", jdbcURL: "jdbc:mariadb://h:3306/db", extra: sections),
            source(uuid: "kept", name: "kept", driverRef: "mariadb", jdbcURL: "jdbc:mariadb://h:3306/db", extra: sections)
        ])
        try writeLocalDataSources([
            localSource(uuid: "off", extra: """
            <ssh-properties><enabled>false</enabled><ssh-config-id>SSH1</ssh-config-id></ssh-properties>
            <ssl-config><enabled>false</enabled></ssl-config>
            """),
            localSource(uuid: "kept", userName: "me")
        ])
        try writeSSHConfigs(["<sshConfig host=\"bastion\" id=\"SSH1\" port=\"22\" username=\"u\" authType=\"PASSWORD\"/>"])

        let connections = Dictionary(
            uniqueKeysWithValues: try importer.collect(.connectionsOnly).connections.map { ($0.name, $0) }
        )

        #expect(connections["off"]?.sshConfig == nil)
        #expect(connections["off"]?.sslConfig == nil)
        #expect(connections["kept"]?.sshConfig?.host == "bastion")
        #expect(connections["kept"]?.sslConfig?.portableMode == .required)
    }

    @Test("An unknown SSL mode reaches the review as written")
    func keepsUnknownSSLMode() throws {
        try writeDataSources([
            source(
                uuid: "pinned",
                name: "pinned",
                driverRef: "postgresql",
                jdbcURL: "jdbc:postgresql://h:5432/db",
                extra: "<ssl-config><enabled>true</enabled><mode>VERIFY_PINNED</mode></ssl-config>"
            )
        ])

        let ssl = try #require(try importer.collect(.connectionsOnly).connections.first?.sslConfig)

        #expect(ssl.mode == "VERIFY_PINNED")
        #expect(ssl.portableMode == nil)
    }

    // MARK: - URL Forms

    @Test("A native MongoDB seed list keeps its server, seed list and auth database")
    func mongoSeedList() throws {
        try writeDataSources([
            source(
                uuid: "1", name: "atlas", driverRef: "mongo",
                jdbcURL: "mongodb+srv://cluster0.example.net/app?authSource=admin&amp;retryWrites=true"
            ),
            source(uuid: "2", name: "direct", driverRef: "mongo", jdbcURL: "mongodb://mongo.example.com:27018/shop")
        ])

        let connections = Dictionary(
            uniqueKeysWithValues: try importer.collect(.connectionsOnly).connections.map { ($0.name, $0) }
        )

        let atlas = try #require(connections["atlas"])
        #expect(atlas.host == "cluster0.example.net")
        #expect(atlas.database == "app")
        #expect(atlas.additionalFields == ["mongoUseSrv": "true", "mongoAuthSource": "admin"])
        #expect(atlas.sslConfig?.portableMode == .verifyIdentity)
        let direct = try #require(connections["direct"])
        #expect(direct.host == "mongo.example.com")
        #expect(direct.port == 27_018)
        #expect(direct.additionalFields == nil)
    }

    @Test("The URL's user fills in a data source without a user name")
    func urlUser() throws {
        try writeDataSources([
            source(uuid: "1", name: "info", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://alice%40corp:pw@h:3306/a"),
            source(uuid: "2", name: "param", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://h/team%20db?user=Bob"),
            source(uuid: "3", name: "named", driverRef: "postgresql", jdbcURL: "jdbc:postgresql://h/db?user=Bob", userName: "carol")
        ])

        let connections = Dictionary(
            uniqueKeysWithValues: try importer.collect(.connectionsOnly).connections.map { ($0.name, $0) }
        )

        #expect(connections["info"]?.username == "alice@corp")
        #expect(connections["param"]?.username == "Bob")
        #expect(connections["param"]?.database == "team db")
        #expect(connections["named"]?.username == "carol")
    }

    @Test("A BigQuery source names its project")
    func bigQueryProject() throws {
        try writeDataSources([
            source(
                uuid: "1", name: "bq", driverRef: "bigquery",
                jdbcURL: "jdbc:bigquery://https://www.googleapis.com/bigquery/v2;ProjectId=my-project"
            )
        ])

        let connection = try #require(try importer.collect(.connectionsOnly).connections.first)
        #expect(connection.database == "my-project")
        #expect(connection.host == "https://www.googleapis.com/bigquery/v2")
    }

    // MARK: - Files

    @Test("A project whose dataSources.xml links to a device is skipped without reading it")
    func linkedDeviceIsSkipped() throws {
        let project = root.appendingPathComponent("linked-project")
        let idea = project.appendingPathComponent(".idea")
        try FileManager.default.createDirectory(at: idea, withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(
            at: idea.appendingPathComponent("dataSources.xml"),
            withDestinationURL: URL(fileURLWithPath: "/dev/zero")
        )
        try ForeignFixture.write(
            "<application><component><entry key=\"\(project.path)\"/></component></application>",
            to: optionsDir.appendingPathComponent("recentProjects.xml")
        )
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a")
        ])

        #expect(try importer.inventory() == ForeignAppInventory(connections: 1, savedQueries: 0, keychainPrompts: 1))
    }

    @Test("A dataSources.xml past 16 MiB is not read, and with nothing else readable the data is unreadable")
    func oversizedDataSourcesFile() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a"),
            "<!--" + String(repeating: " ", count: ForeignAppFile.maximumByteCount) + "-->"
        ])

        #expect(throws: ForeignAppImportError.self) {
            try importer.inventory()
        }
    }

    @Test("Only a regular file under the cap is read")
    func foreignAppFileReadsRegularFilesOnly() throws {
        let regular = root.appendingPathComponent("settings.xml")
        try Data("<a/>".utf8).write(to: regular)
        #expect(try ForeignAppFile.read(regular) == Data("<a/>".utf8))

        let missing = root.appendingPathComponent("missing.xml")
        do {
            _ = try ForeignAppFile.read(missing)
            Issue.record("Expected a missing file to throw")
        } catch {
            #expect(ForeignAppFile.isMissing(error))
        }

        let pipe = root.appendingPathComponent("pipe.xml")
        try #require(mkfifo(pipe.path, 0o600) == 0)
        #expect(throws: ForeignAppFile.ReadError.notRegularFile) { try ForeignAppFile.read(pipe) }

        let device = root.appendingPathComponent("device.xml")
        try FileManager.default.createSymbolicLink(at: device, withDestinationURL: URL(fileURLWithPath: "/dev/zero"))
        #expect(throws: ForeignAppFile.ReadError.notRegularFile) { try ForeignAppFile.read(device) }

        let huge = root.appendingPathComponent("huge.xml")
        #expect(FileManager.default.createFile(atPath: huge.path, contents: nil))
        let handle = try FileHandle(forWritingTo: huge)
        try handle.truncate(atOffset: UInt64(ForeignAppFile.maximumByteCount + 1))
        try handle.close()
        #expect(throws: ForeignAppFile.ReadError.tooLarge) { try ForeignAppFile.read(huge) }
    }

    // MARK: - Groups & Dedup

    @Test("group-name attribute becomes a group")
    func groups() throws {
        try writeDataSources([
            source(uuid: "1", name: "A", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a", group: "Production")
        ])

        let result = try importer.collect(.connectionsOnly)
        #expect(result.groupPath(at: 0) == ["Production"])
        #expect(result.bundle.connections.first?.ref == "1")
    }

    @Test("deduplicates data sources by uuid")
    func dedup() throws {
        try writeDataSources([
            source(uuid: "dup", name: "A", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a"),
            source(uuid: "dup", name: "A copy", driverRef: "mysql.8", jdbcURL: "jdbc:mysql://h:3306/a")
        ])

        let result = try importer.collect(.connectionsOnly)
        #expect(result.connections.count == 1)
    }

    // MARK: - Consoles

    private static let shopUUID = "11111111-1111-4111-8111-111111111111"
    private static let orphanUUID = "22222222-2222-4222-8222-222222222222"
    private static let mongoUUID = "33333333-3333-4333-8333-333333333333"
    private static let unmappedUUID = "44444444-4444-4444-8444-444444444444"

    private func writeConfig(_ elements: [String], configDir: String) throws {
        let xml = """
        <?xml version="1.0" encoding="UTF-8"?>
        <application>
          <component name="DataSourceManagerImpl" format="xml" multifile-model="true">
          \(elements.joined(separator: "\n"))
          </component>
        </application>
        """
        try ForeignFixture.write(xml, to: root.appendingPathComponent("\(configDir)/options/dataSources.xml"))
    }

    private func consoleURL(_ configDir: String, _ uuid: String, _ path: String) -> URL {
        root.appendingPathComponent("\(configDir)/consoles/db/\(uuid)/\(path)")
    }

    private func writeConsoleFixture() throws {
        let current = "DataGrip2026.2"
        try writeConfig([
            source(
                uuid: Self.shopUUID, name: "dg_sample_shop", driverRef: "sqlite.xerial",
                jdbcURL: "jdbc:sqlite:/tmp/dg_sample_shop.sqlite"
            ),
            source(
                uuid: Self.mongoUUID, name: "dg_sample_mongo", driverRef: "mongo",
                jdbcURL: "mongodb://localhost:27017/dg_sample"
            ),
            "<data-source source=\"LOCAL\" name=\"dg_sample_unmapped\" uuid=\"\(Self.unmappedUUID)\"/>"
        ], configDir: current)

        try ForeignFixture.write("select 1;", to: consoleURL(current, Self.shopUUID, "console.sql"))
        try ForeignFixture.write("select 2;", to: consoleURL(current, Self.shopUUID, "console_1.sql"))
        try ForeignFixture.write("select 7;", to: consoleURL(current, Self.shopUUID, "Console_7.sql"))
        try ForeignFixture.write("  \n", to: consoleURL(current, Self.shopUUID, "console_3.sql"))
        try ForeignFixture.write(
            "select * from dg_sample_items;",
            to: consoleURL(current, Self.shopUUID, "dg_sample_report.sql")
        )
        try ForeignFixture.write(
            "select count(*) from dg_sample_items;",
            to: consoleURL(current, Self.shopUUID, "reports/dg_sample_monthly.sql")
        )
        try ForeignFixture.write("not sql", to: consoleURL(current, Self.shopUUID, "notes.txt"))
        try ForeignFixture.write("db.items.find()", to: consoleURL(current, Self.shopUUID, "script.js"))
        try ForeignFixture.write("junk", to: consoleURL(current, Self.shopUUID, ".DS_Store"))
        try ForeignFixture.write("db.dg_sample_items.find()", to: consoleURL(current, Self.mongoUUID, "console.js"))
        try ForeignFixture.write("select 9;", to: consoleURL(current, Self.orphanUUID, "dg_sample_orphan.sql"))
        try ForeignFixture.write("select 4;", to: consoleURL(current, Self.unmappedUUID, "dg_unmapped_query.sql"))
        try ForeignFixture.write(
            "select 'history';",
            to: root.appendingPathComponent("\(current)/consoles/.history/db/\(Self.shopUUID).sql")
        )
        try ForeignFixture.write("select 'global';", to: root.appendingPathComponent("\(current)/scratches/scratch.sql"))

        let older = "DataGrip2025.3"
        try writeConfig([
            source(
                uuid: Self.shopUUID, name: "dg_sample_shop", driverRef: "sqlite.xerial",
                jdbcURL: "jdbc:sqlite:/tmp/dg_sample_shop.sqlite"
            )
        ], configDir: older)
        try ForeignFixture.write("select 'old';", to: consoleURL(older, Self.shopUUID, "dg_sample_report.sql"))
        try ForeignFixture.write("select 'only old';", to: consoleURL(older, Self.shopUUID, "dg_sample_legacy.sql"))
    }

    private func query(_ name: String, in result: CollectedImport, connection: BundleRef?) -> BundleSavedQuery? {
        result.bundle.savedQueries.first { $0.name == name && $0.connectionRef == connection }
    }

    @Test("collect reads consoles of each data source from its newest config dir")
    func consolesFromNewestConfigDir() throws {
        try writeConsoleFixture()

        let result = try importer.collect(.withSavedQueries)
        let shop = BundleRef(Self.shopUUID)

        let shopNames = Set(result.bundle.savedQueries.filter { $0.connectionRef == shop }.map(\.name))
        #expect(shopNames == ["console", "console_1", "Console_7", "dg_sample_report", "dg_sample_monthly"])
        #expect(query("dg_sample_report", in: result, connection: shop)?.sql == "select * from dg_sample_items;")
        #expect(query("dg_sample_legacy", in: result, connection: shop) == nil)

        let monthly = try #require(query("dg_sample_monthly", in: result, connection: shop))
        #expect(result.folderPath(of: monthly) == ["reports"])
        #expect(result.bundle.folderChain(monthly.folderRef).allSatisfy { $0.connectionRef == shop })
    }

    @Test("collect lists default console names unchecked and user-named consoles checked")
    func autoNamedConsolesUnchecked() throws {
        try writeConsoleFixture()

        let result = try importer.collect(.withSavedQueries)
        let shop = BundleRef(Self.shopUUID)

        for name in ["console", "console_1", "Console_7"] {
            let console = try #require(query(name, in: result, connection: shop))
            #expect(!result.isSuggested(console), "\(name) should start unchecked")
        }
        for name in ["dg_sample_report", "dg_sample_monthly"] {
            let console = try #require(query(name, in: result, connection: shop))
            #expect(result.isSuggested(console), "\(name) should start checked")
        }
    }

    @Test("collect reads .js consoles only for a MongoDB data source")
    func mongoConsolesReadAsJavaScript() throws {
        try writeConsoleFixture()

        let result = try importer.collect(.withSavedQueries)

        let mongo = try #require(query("console", in: result, connection: BundleRef(Self.mongoUUID)))
        #expect(mongo.sql == "db.dg_sample_items.find()")
        #expect(!result.isSuggested(mongo))
        #expect(query("script", in: result, connection: BundleRef(Self.shopUUID)) == nil)
    }

    @Test("A data source that imports no connection keeps its consoles, global and unchecked")
    func unmappedDataSourceConsolesAreGlobal() throws {
        try writeConsoleFixture()

        let result = try importer.collect(.withSavedQueries)

        #expect(result.connections.map { $0.name } == ["dg_sample_shop", "dg_sample_mongo"])
        let unmapped = try #require(query("dg_unmapped_query", in: result, connection: nil))
        #expect(result.folderPath(of: unmapped) == ["DataGrip"])
        #expect(!result.isSuggested(unmapped))
    }

    @Test("collect skips orphan folders, history, scratches and blank or foreign files")
    func skipsWhatDataGripDoesNotList() throws {
        try writeConsoleFixture()

        let result = try importer.collect(.withSavedQueries)

        #expect(!result.savedQueryNames.contains("dg_sample_orphan"))
        #expect(!result.savedQueryNames.contains("scratch"))
        #expect(!result.savedQueryNames.contains("console_3"))
        #expect(!result.savedQueryNames.contains("notes"))
        #expect(!result.bundle.savedQueries.contains { $0.sql.contains("history") })
        #expect(result.bundle.savedQueries.count == 7)
    }

    @Test("A data source uuid that is not a UUID never becomes a console path")
    func nonUUIDDataSourceIsNotAPath() throws {
        let current = "DataGrip2026.2"
        try writeConfig([
            source(
                uuid: "../escape", name: "dg_sample_escape", driverRef: "sqlite.xerial",
                jdbcURL: "jdbc:sqlite:/tmp/dg_sample_escape.sqlite"
            )
        ], configDir: current)
        try ForeignFixture.write(
            "select 'outside';",
            to: root.appendingPathComponent("\(current)/consoles/escape/dg_sample_outside.sql")
        )

        let result = try importer.collect(.withSavedQueries)

        #expect(result.bundle.savedQueries.isEmpty)
    }

    @Test("A custom default file name decides which consoles are auto-named")
    func customScratchesName() throws {
        let current = "DataGrip2026.2"
        try writeConfig([
            source(
                uuid: Self.shopUUID, name: "dg_sample_shop", driverRef: "sqlite.xerial",
                jdbcURL: "jdbc:sqlite:/tmp/dg_sample_shop.sqlite"
            )
        ], configDir: current)
        try ForeignFixture.write(
            """
            <application>
              <component name="QueryFileSettings">
                <option name="scratchesName" value="dg_sample_q" />
              </component>
            </application>
            """,
            to: root.appendingPathComponent("\(current)/options/QueryFileSettings.xml")
        )
        try ForeignFixture.write("select 1;", to: consoleURL(current, Self.shopUUID, "dg_sample_q.sql"))
        try ForeignFixture.write("select 2;", to: consoleURL(current, Self.shopUUID, "dg_sample_q_2.sql"))
        try ForeignFixture.write("select 3;", to: consoleURL(current, Self.shopUUID, "console.sql"))

        let result = try importer.collect(.withSavedQueries)
        let shop = BundleRef(Self.shopUUID)

        let base = try #require(query("dg_sample_q", in: result, connection: shop))
        let numbered = try #require(query("dg_sample_q_2", in: result, connection: shop))
        let console = try #require(query("console", in: result, connection: shop))
        #expect(!result.isSuggested(base))
        #expect(!result.isSuggested(numbered))
        #expect(result.isSuggested(console))
    }

    @Test("Console names DataGrip generates are recognized")
    func autoNamedConsoleNames() {
        #expect(DataGripConsoleReader.isAutoNamed("console", baseName: "console"))
        #expect(DataGripConsoleReader.isAutoNamed("console_1", baseName: "console"))
        #expect(DataGripConsoleReader.isAutoNamed("Console_99999", baseName: "console"))
        #expect(!DataGripConsoleReader.isAutoNamed("console_0", baseName: "console"))
        #expect(!DataGripConsoleReader.isAutoNamed("console_100000", baseName: "console"))
        #expect(!DataGripConsoleReader.isAutoNamed("console_", baseName: "console"))
        #expect(!DataGripConsoleReader.isAutoNamed("consoles", baseName: "console"))
    }

    @Test("collect reads no consoles unless saved queries are requested")
    func noConsolesWithoutRequest() throws {
        try writeConsoleFixture()

        let result = try importer.collect(.connectionsOnly)

        #expect(result.bundle.savedQueries.isEmpty)
    }

    @Test("inventory counts consoles that have text")
    func inventoryCountsConsoles() throws {
        try writeConsoleFixture()

        #expect(try importer.inventory() == ForeignAppInventory(connections: 2, savedQueries: 7, keychainPrompts: 2))
    }
}
