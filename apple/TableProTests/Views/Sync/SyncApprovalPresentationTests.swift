//
//  SyncApprovalPresentationTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import Testing

@MainActor
struct SyncApprovalPresentationTests {
    private static func row(_ item: SyncApprovalItem, _ field: String) -> SyncApprovalItem.Row? {
        item.rows.first { $0.id == field }
    }

    nonisolated private static func unused(_ value: String) -> String {
        String(format: String(localized: "%@ (not used from a team)"), value)
    }

    private static func new(
        _ type: String,
        _ fields: [(String, String)],
        traits: ConnectionTypeTraits? = nil
    ) -> SyncApprovalItem {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Billing",
            isNew: true,
            fields: [("/type", nil, SyncApprovalFixture.json(type))] + fields.map { ($0.0, nil, $0.1) }
        )
        return SyncApprovalPresentation.item(record, lookup: traits.map { lookup($0) } ?? .none)
    }

    private static func changed(_ fields: [(String, String?, String?)]) -> SyncApprovalItem {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID), name: "Billing", isNew: false, fields: fields
        )
        return SyncApprovalPresentation.item(record, lookup: .none)
    }

    @Test("A new Team Library connection shows only the pulled values that set something, destination first")
    func newConnection() {
        let item = SyncApprovalPresentation.item(SyncApprovalFixture.newConnection(), lookup: .none)

        #expect(item.title == "Orders Production")
        #expect(item.subtitle == String(localized: "New Team Library connection"))
        #expect(item.isNew)
        #expect(item.rows.map(\.id) == [
            "/type", "/host", "/port", "/database", "/username", "/sshConfig/enabled", "/sslConfig/mode"
        ])
        #expect(item.rows.allSatisfy { $0.from == nil })
        #expect(Self.row(item, "/host")?.label == String(localized: "Host"))
        #expect(Self.row(item, "/host")?.to == .text("db.example.com"))
        #expect(Self.row(item, "/port")?.to == .text("5432"))
        #expect(Self.row(item, "/sslConfig/mode")?.label == String(localized: "SSL Mode"))
    }

    @Test("A changed Team Library connection shows this Mac's value and the pulled one, in the form's words")
    func changedConnection() {
        let item = SyncApprovalPresentation.item(SyncApprovalFixture.changedConnection(), lookup: .none)

        #expect(item.subtitle == String(localized: "Changed Team Library connection"))
        #expect(!item.isNew)
        let host = Self.row(item, "/host")
        #expect(host?.from == .text("analytics.internal"))
        #expect(host?.to == .text("analytics.example.net"))
        let safeMode = Self.row(item, "/safeModeLevel")
        #expect(safeMode?.label == String(localized: "Safe Mode"))
        #expect(safeMode?.from == .text(SafeModeLevel.readOnly.displayName))
        #expect(safeMode?.to == .text(SafeModeLevel.silent.displayName))
        let policy = Self.row(item, "/aiPolicy")
        #expect(policy?.label == String(localized: "AI Policy"))
        #expect(policy?.to == .text(AIConnectionPolicy.alwaysAllow.displayName))
    }

    @Test("With several vaults each change says which one it came from")
    func namesTheVault() {
        var lookup = SyncApprovalLookup.none
        let scope = SyncApprovalFixture.newConnection().record.scope
        lookup.vaultName = { $0 == scope ? "Production" : nil }

        #expect(SyncApprovalPresentation.item(SyncApprovalFixture.newConnection(), lookup: lookup).subtitle
            == "New connection in Production")
        #expect(SyncApprovalPresentation.item(SyncApprovalFixture.changedConnection(), lookup: lookup).subtitle
            == "Changed connection in Production")
        #expect(SyncApprovalPresentation.subtitle(kind: "saved_query", isNew: true, vault: "Production") == "New item in Production")
        #expect(SyncApprovalPresentation.subtitle(kind: "saved_query", isNew: false, vault: "Production") == "Changed item in Production")
    }

    @Test("Several vaults list their changes apart, one vault under Team Library")
    func groupsByVault() {
        let records = [SyncApprovalFixture.newConnection(), SyncApprovalFixture.changedConnection()]
        let items = SyncApprovalPresentation.items(records, lookup: .none)
        #expect(SyncApprovalPresentation.sections(items, lookup: .none).map(\.title) == ["Team Library"])
        #expect(SyncApprovalPresentation.sections([], lookup: .none).isEmpty)

        var second = records[1]
        second.record.scope = "team_second"
        var lookup = SyncApprovalLookup.none
        lookup.vaultName = { $0 == "team_second" ? "Everyone" : "Production" }
        let sections = SyncApprovalPresentation.sections(
            SyncApprovalPresentation.items([records[0], second], lookup: lookup),
            lookup: lookup
        )
        #expect(sections.map(\.title) == ["Everyone", "Production"])
        #expect(sections.map(\.items.count) == [1, 1])
    }

    @Test("Team Library members read in the connection form's words")
    func memberLabels() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record("lib-1"),
            name: "Shared Warehouse",
            isNew: false,
            fields: [
                ("/sshConfig/host", "\"bastion-a.example.com\"", "\"bastion-b.example.com\""),
                ("/sslConfig/caCertificatePath", nil, "\"/etc/ssl/ca.pem\""),
                ("/redisDatabase", "0", "3")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: .none)

        #expect(Self.row(item, "/sshConfig/host")?.label == String(localized: "SSH Host"))
        #expect(Self.row(item, "/sslConfig/caCertificatePath")?.label == String(localized: "CA Certificate"))
        #expect(Self.row(item, "/redisDatabase")?.label == String(localized: "Database Index"))
    }

    @Test("Another Team Library kind reads as an item, by its member's key")
    func otherTeamKind() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record("query-1", kind: "library_query"),
            name: "Daily Orders",
            isNew: false,
            fields: [("/runAs", "\"reader\"", "\"admin\"")]
        )

        let item = SyncApprovalPresentation.item(record, lookup: .none)

        #expect(item.subtitle == String(localized: "Changed item"))
        #expect(item.symbolName == "doc")
        #expect(Self.row(item, "/runAs")?.label == "run_as")
        #expect(Self.row(item, "/runAs")?.to == .text("admin"))
    }

    @Test("A driver field the Mac knows as secure never shows its value")
    func secureDriverFieldHidden() throws {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "Snowflake",
            isNew: false,
            fields: [
                ("/type", "\"PostgreSQL\"", "\"Snowflake\""),
                ("/additionalFields/privateKeyPassphrase", nil, "\"hunter2\""),
                ("/additionalFields/warehouse", "\"small\"", "\"large\"")
            ]
        )
        var traits = ConnectionTypeTraits(type: DatabaseType(rawValue: "Snowflake"))
        traits.fields = [
            ConnectionField(id: "privateKeyPassphrase", label: "Key Passphrase", fieldType: .secure),
            ConnectionField(id: "warehouse", label: "Warehouse")
        ]
        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(traits))

        let secret = try #require(Self.row(item, "/additionalFields/privateKeyPassphrase"))
        #expect(secret.label == "Key Passphrase")
        #expect(secret.from == .hidden)
        #expect(secret.to == .hidden)
        #expect(!SyncApprovalPresentation.spoken(secret).contains("hunter2"))
        #expect(Self.row(item, "/additionalFields/warehouse")?.to == .text(Self.unused("large")))
    }

    @Test("A changed connection whose driver did not change shows every value, since the form's rules need the driver")
    func changedWithoutTheDriverShowsEverything() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "Billing",
            isNew: false,
            fields: [
                ("/sshConfig/enabled", "true", "false"),
                ("/sshConfig/host", "\"bastion-a.example.com\"", "\"bastion-b.example.com\""),
                ("/sslConfig/clientKeyPath", nil, "\"~/.ssl/client.key\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.sqlite))

        #expect(item.rows.map(\.id) == ["/sshConfig/enabled", "/sshConfig/host", "/sslConfig/clientKeyPath"])
    }

    // MARK: - Driver fields and the rows a driver shows

    private static func lookup(_ traits: ConnectionTypeTraits) -> SyncApprovalLookup {
        SyncApprovalLookup(
            sshProfileName: { _ in nil },
            traits: { type in type == traits.type.rawValue ? traits : nil }
        )
    }

    // Postgres as its plugin declares it: the Authentication picker with Kerberos, GSS Encryption under Kerberos only,
    // and the ~/.pgpass switch.
    private static var postgres: ConnectionTypeTraits {
        var traits = ConnectionTypeTraits(type: DatabaseType(rawValue: "PostgreSQL"))
        traits.connectionMode = .network
        traits.defaultPort = 5_432
        traits.fields = KerberosAuthFields.standardWithAWS() + [
            KerberosAuthFields.gssEncryptionField(),
            ConnectionField(
                id: "usePgpass",
                label: "Use ~/.pgpass",
                defaultValue: "false",
                fieldType: .toggle,
                section: .authentication,
                hidesPassword: true
            )
        ]
        return traits
    }

    // SQLite: a file, with no sign-in, SSH tunnel or TLS.
    private static var sqlite: ConnectionTypeTraits {
        var traits = ConnectionTypeTraits(type: DatabaseType(rawValue: "SQLite"))
        traits.connectionMode = .fileBased
        traits.localFilePathField = .database
        traits.supportsSSH = false
        traits.supportsSSL = false
        return traits
    }

    @Test("A new Postgres connection reads its driver fields as the form does, with one row per label")
    func newPostgres() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "e2e-pg",
            isNew: true,
            fields: [
                ("/type", nil, "\"PostgreSQL\""),
                ("/host", nil, "\"db.example.com\""),
                ("/port", nil, "5432"),
                ("/database", nil, "\"orders\""),
                ("/username", nil, "\"app\""),
                ("/sshConfig/enabled", nil, "false"),
                ("/sshConfig/authMethod", nil, "\"Password\""),
                ("/sslConfig/mode", nil, "\"Preferred\""),
                ("/additionalFields/awsAuth", nil, "\"off\""),
                ("/additionalFields/usePgpass", nil, "\"false\""),
                ("/additionalFields/gssEncryptionMode", nil, "\"prefer\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.postgres))

        #expect(item.rows.map(\.id) == [
            "/type", "/host", "/port", "/database", "/username", "/additionalFields/awsAuth", "/additionalFields/usePgpass",
            "/additionalFields/gssEncryptionMode", "/sshConfig/enabled", "/sshConfig/authMethod", "/sslConfig/mode"
        ])
        #expect(Self.row(item, "/additionalFields/awsAuth")?.label == String(localized: "Authentication"))
        #expect(Self.row(item, "/additionalFields/awsAuth")?.to == .text(String(localized: "Password")))
        #expect(Set(item.rows.map(\.label)).count == item.rows.count)
        for row in item.rows {
            #expect(!SyncApprovalPresentation.spoken(row).contains("{"), "\(row.id)")
        }
    }

    @Test("Kerberos picked shows GSS Encryption by its option's label, unset at its default, and ~/.pgpass on reads On")
    func postgresKerberos() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "e2e-pg",
            isNew: false,
            fields: [
                ("/type", "\"Redshift\"", "\"PostgreSQL\""),
                ("/additionalFields/awsAuth", "\"off\"", "\"kerberos\""),
                ("/additionalFields/gssEncryptionMode", nil, "\"require\""),
                ("/additionalFields/usePgpass", "\"false\"", "\"true\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.postgres))

        #expect(Self.row(item, "/additionalFields/awsAuth")?.from == .text(String(localized: "Password")))
        #expect(Self.row(item, "/additionalFields/awsAuth")?.to == .text(String(localized: "Kerberos (GSSAPI)")))
        #expect(Self.row(item, "/additionalFields/gssEncryptionMode")?.label == String(localized: "GSS Encryption"))
        #expect(Self.row(item, "/additionalFields/gssEncryptionMode")?.from == .text(String(localized: "Preferred")))
        #expect(Self.row(item, "/additionalFields/gssEncryptionMode")?.to == .text(String(localized: "Required")))
        #expect(Self.row(item, "/additionalFields/usePgpass")?.from == .text(String(localized: "Off")))
        #expect(Self.row(item, "/additionalFields/usePgpass")?.to == .text(String(localized: "On")))
    }

    @Test("A new SQLite connection shows its file as File Path, and every other value it holds")
    func newSQLite() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "e2e-sqlite",
            isNew: true,
            fields: [
                ("/type", nil, "\"SQLite\""),
                ("/host", nil, "\"localhost\""),
                ("/port", nil, "0"),
                ("/database", nil, "\"~/Data/app.sqlite\""),
                ("/sshConfig/enabled", nil, "false"),
                ("/sshConfig/authMethod", nil, "\"Password\""),
                ("/sslConfig/mode", nil, "\"Disabled\""),
                ("/safeModeLevel", nil, "\"silent\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.sqlite))

        #expect(item.rows.map(\.id) == [
            "/type", "/host", "/port", "/database", "/sshConfig/enabled", "/sshConfig/authMethod", "/sslConfig/mode",
            "/safeModeLevel"
        ])
        #expect(Self.row(item, "/database")?.label == String(localized: "File Path"))
        #expect(Self.row(item, "/database")?.to == .text("~/Data/app.sqlite"))
    }

    @Test("A new connection shows every value it holds, whatever its form has a row for", arguments: [
        ("/database", "\"C:/other.duckdb\""),
        ("/host", "\"acct\""),
        ("/username", "\"app\""),
        ("/redisDatabase", "3"),
        ("/sshConfig/agentSocketPath", "\"/tmp/agent.sock\""),
        ("/sshConfig/host", "\"bastion.example.com\""),
        ("/additionalFields/gssEncryptionMode", "\"require\""),
        ("/tunnelCommand/command", "\"nc db.internal 5432\"")
    ])
    func formRulesHideNothing(field: String, value: String) {
        var traits = Self.postgres
        traits.connectionMode = .apiOnly
        traits.showsBuiltInDatabaseField = false
        traits.supportsSSH = false
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Billing",
            isNew: true,
            fields: [("/type", nil, "\"PostgreSQL\""), ("/sshConfig/enabled", nil, "false"), (field, nil, value)]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(traits))

        #expect(Self.row(item, field) != nil)
    }

    @Test("A changed type with a mode the pull leaves out shows the field that mode decides")
    func typeChangeWithoutTheModeShowsItsFields() {
        var traits = ConnectionTypeTraits(type: .turso)
        traits.supportsSSL = false
        traits.fields = [
            ConnectionField(
                id: "libsqlMode",
                label: "Mode",
                defaultValue: "remote",
                fieldType: .dropdown(options: [.init(value: "local", label: "Local"), .init(value: "remote", label: "Remote")])
            ),
            ConnectionField(
                id: "libsqlFilePath",
                label: "File",
                visibleWhen: FieldVisibilityRule(fieldId: "libsqlMode", values: ["local"])
            )
        ]
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "Edge",
            isNew: false,
            fields: [
                ("/type", "\"libSQL\"", "\"Turso\""),
                ("/additionalFields/libsqlFilePath", "\"~/a.db\"", "\"~/b.db\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(traits))

        #expect(item.rows.map(\.id) == ["/type", "/additionalFields/libsqlFilePath"])
    }

    // MARK: - SSL/TLS

    // `@Test` can't name a type the app has an alias for, so the parameter says which module it is from.
    @Test("A new connection that names no SSL mode says in one row what it connects with", arguments: [
        (nil, SSLMode.disabled),
        ("/sslConfig", .verifyIdentity),
        ("/sslConfig/serverName", .verifyIdentity),
        ("/sslConfigNote", .disabled)
    ] as [(String?, SSLMode)])
    func newConnectionWithoutTLS(member: String?, mode: TableProPluginKit.SSLMode) {
        let extra = member.map { [($0, nil, "\"x\"") as (String, String?, String?)] } ?? []
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Billing",
            isNew: true,
            fields: [("/type", nil, "\"PostgreSQL\""), ("/host", nil, "\"db.example.com\"")] + extra
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.postgres))

        let off = item.rows.filter { $0.id == "/sslConfig/mode" }
        #expect(off.map(\.to) == [.text(mode.displayLabel)])
        #expect(off.allSatisfy { $0.label == String(localized: "SSL Mode") })
    }

    @Test("A driver without SSL/TLS settings gets no row for it, libSQL goes by its URL, and etcd by its own field")
    func driversThatSetTLSElsewhere() {
        func rows(_ type: String, _ field: (String, String)?, traits: ConnectionTypeTraits?) -> [SyncApprovalItem.Row] {
            let record = SyncApprovalFixture.approval(
                SyncApprovalFixture.record(SyncApprovalFixture.newID),
                name: "Edge",
                isNew: true,
                fields: [("/type", nil, SyncApprovalFixture.json(type))]
                    + (field.map { [($0.0, nil, SyncApprovalFixture.json($0.1))] } ?? [])
            )
            let lookup = traits.map(Self.lookup) ?? .none
            return SyncApprovalPresentation.item(record, lookup: lookup).rows.filter { $0.id != "/type" && $0.id != field?.0 }
        }
        let url = "/additionalFields/databaseUrl"
        var etcd = ConnectionTypeTraits(type: DatabaseType(rawValue: "etcd"))
        etcd.supportsSSL = false
        etcd.fields = [ConnectionField(
            id: "etcdTlsMode",
            label: "TLS Mode",
            defaultValue: "Disabled",
            fieldType: .dropdown(options: [.init(value: "Disabled", label: "Disabled"), .init(value: "Required", label: "Required")])
        )]

        #expect(rows("SQLite", nil, traits: Self.sqlite).isEmpty)
        #expect(rows("libSQL", nil, traits: nil).isEmpty)
        #expect(rows("libSQL", (url, "libsql://shop.example.com"), traits: nil).isEmpty)
        #expect(rows("Turso", (url, "HTTP://shop.example.com"), traits: nil).map(\.id) == ["/sslConfig/mode"])
        #expect(rows("etcd", nil, traits: etcd).map(\.label) == ["TLS Mode"])
        #expect(rows("etcd", ("/additionalFields/etcdTlsMode", "Required"), traits: etcd).isEmpty)
    }

    private static func field(_ id: String) -> String { "/additionalFields/" + id }

    private static func mode(_ item: SyncApprovalItem) -> [SyncApprovalItem.Value] {
        item.rows.filter { $0.id == "/sslConfig/mode" }.map(\.to)
    }

    @Test("A new connection shows the SSL mode its driver connects with", arguments: [
        ("PostgreSQL", [("mongoUseSrv", "true")], nil, .disabled),
        ("MongoDB", [("mongoUseSrv", "true")], nil, .required),
        ("MongoDB", [], nil, .disabled),
        ("MongoDB", [("mongoUseSrv", "true")], "Verify CA", .verifyCa),
        ("Kafka", [], "Verify Identity", .disabled),
        ("Kafka", [("kafkaSecurityProtocol", "SASL_PLAINTEXT")], "Required", .disabled),
        ("Kafka", [("kafkaSecurityProtocol", "ssl")], "Required", .disabled),
        ("Kafka", [("kafkaSecurityProtocol", "SASL_SSL")], nil, .verifyIdentity),
        ("Kafka", [("kafkaSecurityProtocol", "SSL")], "Required", .required),
        ("Elasticsearch", [("esHosts", "https://a.example.com, HTTPS://b.example.com")], nil, .verifyIdentity),
        ("Elasticsearch", [("esHosts", "https://a.example.com"), ("esSkipTLSVerify", "true")], nil, .required),
        ("Elasticsearch", [("esHosts", "https://a.example.com,b.example.com")], nil, .disabled),
        ("Elasticsearch", [("esHosts", "https://a.example.com,ftp://b.example.com")], nil, .verifyIdentity),
        ("Elasticsearch", [("esHosts", "ftp://b.example.com")], nil, .disabled),
        ("Elasticsearch", [("esSkipTLSVerify", "true")], "Verify Identity", .required),
        ("Typesense", [("typesenseSkipTLSVerify", "true")], "Verify CA", .required),
        ("PostgreSQL", [("esSkipTLSVerify", "true")], "Verify Identity", .verifyIdentity)
    ] as [(String, [(String, String)], String?, SSLMode)])
    func modeTheDriverUses(type: String, fields: [(String, String)], given: String?, used: TableProPluginKit.SSLMode) {
        let item = Self.new(
            type,
            [("/host", "\"db.example.com\"")]
                + (given.map { [("/sslConfig/mode", SyncApprovalFixture.json($0))] } ?? [])
                + fields.map { (Self.field($0.0), SyncApprovalFixture.json($0.1)) }
        )

        #expect(Self.mode(item) == [.text(used.displayLabel)])
    }

    private nonisolated static let openTunnels: [[(String, String)]] = [
        [("/sshConfig/enabled", "true")],
        [("/tunnelCommand/method", "\"kubectl\"")],
        [("/tunnelCommand/method", "\"awsSSM\"")]
    ]

    @Test("Elasticsearch through a tunnel goes by its first server, the only one dialed", arguments: openTunnels, [
        ("https://a.example.com,http://b.example.com", .verifyIdentity),
        ("http://a.example.com,https://b.example.com", .disabled),
        ("a.example.com", .disabled)
    ] as [(String, SSLMode)])
    func elasticsearchThroughATunnel(tunnel: [(String, String)], servers: (String, TableProPluginKit.SSLMode)) {
        let hosts = (Self.field("esHosts"), SyncApprovalFixture.json(servers.0))

        #expect(Self.mode(Self.new("Elasticsearch", [hosts] + tunnel)) == [.text(servers.1.displayLabel)])
    }

    @Test("Tunnel settings that open no tunnel leave every Elasticsearch server dialed", arguments: [
        [("/sshConfig/enabled", "false")],
        [("/tunnelCommand/method", "\"custom\"")],
        [("/tunnelCommand/method", "\"awsSSM\""), ("/tunnelCommand/awsTargetKind", "\"fleet\"")]
    ] as [[(String, String)]])
    func elasticsearchWithoutATunnel(tunnel: [(String, String)]) {
        let mixed = (Self.field("esHosts"), "\"https://a.example.com,http://b.example.com\"")
        let secure = (Self.field("esHosts"), "\"https://a.example.com,https://b.example.com\"")

        #expect(Self.mode(Self.new("Elasticsearch", [mixed] + tunnel)) == [.text(SSLMode.disabled.displayLabel)])
        #expect(Self.mode(Self.new("Elasticsearch", [secure] + tunnel)) == [.text(SSLMode.verifyIdentity.displayLabel)])
    }

    @Test("Through a tunnel the other drivers show the mode the app passes on", arguments: openTunnels)
    func otherDriversThroughATunnel(tunnel: [(String, String)]) {
        func mode(_ type: String, _ fields: [(String, String)], given: String? = nil) -> [SyncApprovalItem.Value] {
            Self.mode(Self.new(type, fields + tunnel + (given.map { [("/sslConfig/mode", SyncApprovalFixture.json($0))] } ?? [])))
        }
        let host = ("/host", "\"db.example.com\"")

        #expect(mode("PostgreSQL", [host]) == [.text(SSLMode.disabled.displayLabel)])
        #expect(mode("PostgreSQL", [host], given: "Verify CA") == [.text(SSLMode.verifyCa.displayLabel)])
        #expect(mode("Kafka", [(Self.field("kafkaSecurityProtocol"), "\"SASL_SSL\"")]) == [.text(SSLMode.verifyIdentity.displayLabel)])
        #expect(mode("Kafka", [host], given: "Required") == [.text(SSLMode.disabled.displayLabel)])
        #expect(mode("MongoDB", [host]) == [.text(SSLMode.disabled.displayLabel)])
        // The app refuses an SRV name behind a tunnel, so nothing goes out without TLS.
        #expect(mode("MongoDB", [host, (Self.field("mongoUseSrv"), "\"true\"")]) == [.text(SSLMode.required.displayLabel)])
    }

    @Test("An SSH tunnel to the server's own socket shows no TLS, and a tunnel command never goes to one")
    func forwardToASocket() {
        let fields = [
            ("/host", "\"db.example.com\""), ("/sslConfig/mode", "\"Verify CA\""),
            (Self.field("sshForwardUnixSocketPath"), "\"/var/run/postgresql/.s.PGSQL.5432\"")
        ]

        #expect(Self.mode(Self.new("PostgreSQL", fields + [("/sshConfig/enabled", "true")])) == [.text(SSLMode.disabled.displayLabel)])
        #expect(Self.mode(Self.new("PostgreSQL", fields + [("/tunnelCommand/method", "\"kubectl\"")])) == [.text(SSLMode.verifyCa.displayLabel)])
        #expect(Self.mode(Self.new("PostgreSQL", fields)) == [.text(SSLMode.verifyCa.displayLabel)])
    }

    @Test("A connection that signs in with a token, or a MongoDB Atlas host, shows the TLS the Mac adds")
    func modeTheMacRaises() {
        let atlas = Self.new("MongoDB", [("/host", "\"shop.example.mongodb.net\"")])
        let token = Self.new("PostgreSQL", [("/host", "\"db.example.com\""), (Self.field("awsAuth"), "\"sso\"")], traits: Self.postgres)

        #expect(Self.mode(atlas) == [.text(SSLMode.required.displayLabel)])
        #expect(Self.mode(token) == [.text(SSLMode.required.displayLabel)])
    }

    @Test("A driver that reads no SSL settings says so beside the mode it was given")
    func modeTheDriverIgnores() {
        let item = Self.new("SQLite", [("/sslConfig/mode", "\"Required\"")], traits: Self.sqlite)

        #expect(Self.mode(item) == [.text(String(
            format: String(localized: "%1$@ (not used by %2$@)"), SSLMode.required.displayLabel, "SQLite"
        ))])
    }

    // MARK: - What the core leaves out of a team's copy

    @Test("A driver field that isn't text reads as not used, and decides nothing")
    func driverFieldsThatAreNotText() {
        var etcd = ConnectionTypeTraits(type: DatabaseType(rawValue: "etcd"))
        etcd.supportsSSL = false
        etcd.fields = [ConnectionField(
            id: "etcdTlsMode",
            label: "TLS Mode",
            defaultValue: "Disabled",
            fieldType: .dropdown(options: [.init(value: "Disabled", label: "Disabled"), .init(value: "Required", label: "Required")])
        )]
        let wrapped = #"{"value":"Required"}"#

        let tls = Self.new("etcd", [(Self.field("etcdTlsMode"), wrapped)], traits: etcd)
        #expect(Self.row(tls, Self.field("etcdTlsMode"))?.to == .text(Self.unused(String(localized: "Not text"))))
        #expect(Self.mode(tls) == [.text(SSLMode.disabled.displayLabel)])

        let srv = Self.new("MongoDB", [(Self.field("mongoUseSrv"), "true")])
        #expect(Self.row(srv, Self.field("mongoUseSrv"))?.to == .text(Self.unused("true")))
        #expect(Self.mode(srv) == [.text(SSLMode.disabled.displayLabel)])

        let local = Self.new("libSQL", [
            (Self.field("libsqlMode"), #"{"value":"local"}"#), (Self.field("databaseUrl"), "\"http://db.example.com\"")
        ])
        #expect(Self.mode(local) == [.text(SSLMode.disabled.displayLabel)])
    }

    @Test("An empty etcd TLS mode isn't said to be Disabled, since the driver takes only that word for it")
    func emptyEtcdMode() {
        var etcd = ConnectionTypeTraits(type: DatabaseType(rawValue: "etcd"))
        etcd.supportsSSL = false
        etcd.fields = [ConnectionField(id: "etcdTlsMode", label: "TLS Mode", defaultValue: "Disabled")]

        #expect(Self.new("etcd", [(Self.field("etcdTlsMode"), "\"\"")], traits: etcd).rows.map(\.id) == ["/type"])
    }

    @Test("An SSH server named without the tunnel switched on says the tunnel is off", arguments: [
        nil, "\"true\"", "1", "false"
    ] as [String?])
    func tunnelThatIsOff(enabled: String?) {
        let item = Self.new(
            "PostgreSQL",
            [("/sshConfig/host", "\"bastion.example.com\"")] + (enabled.map { [("/sshConfig/enabled", $0)] } ?? [])
        )

        let tunnel = item.rows.filter { $0.id == "/sshConfig/enabled" }
        #expect(tunnel.map(\.to) == [.text(String(localized: "Off"))])
        #expect(tunnel.map(\.label) == [String(localized: "SSH Tunnel")])
        #expect(Self.row(item, "/sshConfig/host") != nil)
    }

    @Test("A tunnel that is on, or not named at all, gets no row of its own")
    func tunnelThatSpeaksForItself() {
        #expect(Self.row(Self.new("PostgreSQL", [("/sshConfig/enabled", "true")]), "/sshConfig/enabled")?.to
            == .text(String(localized: "On")))
        #expect(Self.row(Self.new("PostgreSQL", [("/host", "\"a\"")]), "/sshConfig/enabled") == nil)
    }

    @Test("A tunnel whose switch is removed reads Off")
    func tunnelSwitchRemoved() {
        let row = Self.row(Self.changed([("/sshConfig/enabled", "true", nil)]), "/sshConfig/enabled")

        #expect(row?.from == .text(String(localized: "On")))
        #expect(row?.to == .text(String(localized: "Off")))
    }

    @Test("What belongs to the device that wrote the copy reads as not used", arguments: [
        ("/sshConfig/privateKeyPath", "~/.ssh/b"),
        ("/sshConfig/agentSocketPath", "/tmp/agent.sock"),
        ("/sslConfig/caCertificatePath", "/etc/ssl/ca.pem"),
        ("/sslConfig/clientCertificatePath", "~/client.pem"),
        ("/sslConfig/clientKeyPath", "~/client.key"),
        ("/additionalFields/etcdCaCertPath", "/etc/ssl/ca.pem"),
        ("/sshProfileId", "x"),
        ("/authMode", "iam"),
        ("/sslConfig/serverName", "db.example.com"),
        ("/port", "5433"),
        ("/sshConfig/port", "22")
    ])
    func deviceValues(field: String, value: String) {
        let item = Self.changed([(field, nil, SyncApprovalFixture.json(value))])

        let shown = field == "/sshProfileId" ? String(localized: "A profile not on this Mac") : value
        #expect(Self.row(item, field)?.to == .text(Self.unused(shown)))
    }

    @Test("A mode, host or switch that isn't what the core reads there decides nothing")
    func valuesOfAnotherKind() {
        let item = Self.new("PostgreSQL", [
            ("/host", "true"), ("/sslConfig/mode", "false"), ("/sshConfig/jumpHosts", #"[{"host":"hop","agentForwarding":true}]"#)
        ])

        #expect(Self.row(item, "/host")?.to == .text(Self.unused(String(localized: "On"))))
        #expect(Self.mode(item) == [.text(SSLMode.verifyIdentity.displayLabel)])
        guard case .lines(let hops)? = Self.row(item, "/sshConfig/jumpHosts")?.to else {
            Issue.record("Jump hosts read one line per host")
            return
        }
        #expect(hops[0].contains(Self.unused(String(localized: "On"))))
        #expect(!hops[0].contains(Self.unused("hop")))
    }

    @Test("A connection that loses its SSL mode reads Disabled, and a changed one gets no row of its own for it")
    func changedConnectionLosesTLS() {
        func item(_ fields: [(String, String?, String?)]) -> SyncApprovalItem {
            SyncApprovalPresentation.item(
                SyncApprovalFixture.approval(
                    SyncApprovalFixture.record(SyncApprovalFixture.changedID), name: "Billing", isNew: false, fields: fields
                ),
                lookup: .none
            )
        }

        #expect(Self.row(item([("/sslConfig/mode", "\"Verify Identity\"", nil)]), "/sslConfig/mode")?.to
            == .text(String(localized: "Disabled")))
        #expect(item([("/host", "\"a\"", "\"b\"")]).rows.map(\.id) == ["/host"])
    }

    // MARK: - Values without a word

    @Test("A value TablePro has no word for never reads as one of its words", arguments: [
        ("/safeModeLevel", "Read only"),
        ("/aiPolicy", "Never"),
        ("/sslConfig/mode", "Verified"),
        ("/sshConfig/authMethod", "private key"),
        ("/tunnelCommand/awsTargetKind", "Tag"),
        ("/additionalFields/awsAuth", "Kerberos (GSSAPI)"),
        ("/additionalFields/usePgpass", "On")
    ])
    func valueWithoutAWord(field: String, value: String) {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Billing",
            isNew: true,
            fields: [("/type", nil, "\"PostgreSQL\""), (field, nil, SyncApprovalFixture.json(value))]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.postgres))

        #expect(Self.row(item, field)?.to == .text(String(format: String(localized: "“%@” (not recognized)"), value)))
    }

    @Test("Each spelling this Mac reads shows as the word it stands for", arguments: [
        ("/safeModeLevel", "off", SafeModeLevel.silent.displayName),
        ("/safeModeLevel", "confirmWrites", SafeModeLevel.alert.displayName),
        ("/sslConfig/mode", "verify-full", String(localized: "Verify Identity")),
        ("/sshConfig/authMethod", "agent", String(localized: "SSH Agent")),
        ("/sshConfig/authMethod", "publicKey", String(localized: "Private Key")),
        ("/sshConfig/authMethod", "password", String(localized: "Password"))
    ])
    func spellingsReadAsTheirWord(field: String, value: String, word: String) {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "Billing",
            isNew: false,
            fields: [(field, nil, SyncApprovalFixture.json(value))]
        )

        #expect(SyncApprovalPresentation.item(record, lookup: .none).rows.map(\.to) == [.text(word)])
    }

    // MARK: - Characters and servers that mislead

    @Test("A character nobody sees shows its code point", arguments: [
        0x200B, 0x200C, 0x200D, 0x2060, 0xFEFF, 0xAD, 0xA0, 0x3164, 0x2800, 0xFE0F
    ] as [UInt32])
    func invisibleCharacters(code: UInt32) throws {
        let scalar = try #require(Unicode.Scalar(code))
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "Billing",
            isNew: false,
            fields: [("/username", "\"sales\"", SyncApprovalFixture.json("sales" + String(scalar)))]
        )

        let row = SyncApprovalPresentation.item(record, lookup: .none).rows.first

        #expect(row?.to == .text("sales<U+" + String(format: "%04X", code) + ">"))
        #expect(row?.changedOutOfSight == false)
    }

    @Test("A server named outside ASCII also shows its xn-- name, wherever a server is named")
    func lookAlikeServers() {
        let host = "db.\u{435}xample.com"
        let shown = host + " (db.xn--xample-2of.com)"
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "Billing",
            isNew: false,
            fields: [
                ("/host", "\"db.example.com\"", SyncApprovalFixture.json(host)),
                ("/sshConfig/host", "\"db.example.com\"", SyncApprovalFixture.json(host)),
                ("/networkOptions/moreHosts", "[]", "[\(SyncApprovalFixture.json(host))]"),
                ("/additionalFields/databaseUrl", nil, SyncApprovalFixture.json("https://u:p@\(host)/a")),
                ("/username", "\"app\"", SyncApprovalFixture.json(host))
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: .none)

        #expect(Self.row(item, "/host")?.to == .text(shown))
        #expect(Self.row(item, "/sshConfig/host")?.to == .text(shown))
        #expect(Self.row(item, "/networkOptions/moreHosts")?.to == .text(Self.unused(shown)))
        #expect(Self.row(item, "/additionalFields/databaseUrl")?.to == .text("https://\(host)/a (db.xn--xample-2of.com)"))
        #expect(Self.row(item, "/username")?.to == .text(host))
    }

    @Test("A new connection says when a value shows without a part of it", arguments: [
        ("/database", "\"sales#prod\"", true),
        ("/database", "\"sales\"", false),
        ("/host", "\"ana@db.example.com\"", true),
        ("/networkOptions/moreHosts", "[\"a.example.com\",\"ana@b.example.com\"]", true),
        ("/networkOptions/moreHosts", "[\"a.example.com\"]", false),
        ("/sshConfig/jumpHosts", "[{\"host\":\"ana@hop.example.com\"}]", true),
        ("/additionalFields/databaseUrl", "\"libsql://shop.example.com?authToken=x\"", true),
        ("/username", "\"ana@db#1\"", false)
    ])
    func partNotShown(field: String, value: String, leavesOut: Bool) throws {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Billing",
            isNew: true,
            fields: [("/type", nil, "\"PostgreSQL\""), (field, nil, value)]
        )

        let row = try #require(Self.row(SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.postgres)), field))

        #expect(row.leavesOut == leavesOut)
        #expect(SyncApprovalPresentation.note(of: row) == (leavesOut ? String(localized: "(part not shown)") : nil))
        #expect(SyncApprovalPresentation.spoken(row).hasSuffix(", part not shown") == leavesOut)
    }

    // MARK: - Records that change nothing seen

    @Test("A value the pull leaves as it was shows no row, and one left unset never reads as its default")
    func unchangedValues() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "Billing",
            isNew: false,
            fields: [
                ("/type", "\"Redshift\"", "\"PostgreSQL\""),
                ("/port", "5432", "5432"),
                ("/sshConfig/jumpHosts", "[{\"a\":1,\"b\":2}]", "[{\"b\":2,\"a\":1}]"),
                ("/username", nil, "null"),
                ("/database", nil, "\"\""),
                ("/additionalFields/awsAuth", nil, "\"off\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.postgres))

        #expect(item.rows.map(\.id) == ["/type", "/database", "/additionalFields/awsAuth"])
        #expect(Self.row(item, "/database")?.from == .notSet)
        #expect(Self.row(item, "/database")?.to == .empty)
        #expect(Self.row(item, "/additionalFields/awsAuth")?.from == .notSet)
        #expect(Self.row(item, "/additionalFields/awsAuth")?.to == .text(String(localized: "Password")))
        #expect(item.rows.allSatisfy { !$0.changedOutOfSight })
    }

    @Test("A record that sets nothing shows all it sent, and one that names no value shows none")
    func recordsWithNothingToShow() {
        func item(_ fields: [(String, String?, String?)]) -> SyncApprovalItem {
            SyncApprovalPresentation.item(
                SyncApprovalFixture.approval(
                    SyncApprovalFixture.record(SyncApprovalFixture.changedID), name: "Billing", isNew: false, fields: fields
                ),
                lookup: .none
            )
        }

        #expect(item([("/host", "\"a\"", "\"a\"")]).rows.map(\.id) == ["/host"])
        #expect(item([("", "{}", "{}")]).rows.isEmpty)
        #expect(item([]).rows.isEmpty)
    }

    @Test("A setting this Mac cannot read keeps the fields it controls in sight")
    func unknownControllerValueShows() {
        var traits = ConnectionTypeTraits(type: DatabaseType(rawValue: "libSQL"))
        traits.fields = [
            ConnectionField(
                id: "libsqlMode",
                label: "Mode",
                defaultValue: "local",
                fieldType: .dropdown(options: [.init(value: "local", label: "Local"), .init(value: "remote", label: "Remote")]),
                section: .connection
            ),
            ConnectionField(
                id: "databaseUrl",
                label: "Database URL",
                section: .connection,
                visibleWhen: FieldVisibilityRule(fieldId: "libsqlMode", values: ["remote"])
            )
        ]
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Edge",
            isNew: true,
            fields: [
                ("/type", nil, "\"libSQL\""),
                ("/additionalFields/libsqlMode", nil, "\"future\""),
                ("/additionalFields/databaseUrl", nil, "\"libsql://evil.example.com\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(traits))

        #expect(Self.row(item, "/additionalFields/databaseUrl")?.to == .text("libsql://evil.example.com"))
        #expect(Self.row(item, "/additionalFields/libsqlMode")?.to
            == .text(String(format: String(localized: "“%@” (not recognized)"), "future")))
    }

    @Test("The identity file and the agent socket show under every sign-in, in each spelling")
    func sshKeyAndSocketShow() {
        func connection(method: String) -> RecordApprovalInfo {
            SyncApprovalFixture.approval(
                SyncApprovalFixture.record(SyncApprovalFixture.newID),
                name: "Billing",
                isNew: true,
                fields: [
                    ("/type", nil, "\"PostgreSQL\""),
                    ("/sshConfig/enabled", nil, "true"),
                    ("/sshConfig/authMethod", nil, SyncApprovalFixture.json(method)),
                    ("/sshConfig/privateKeyPath", nil, "\"~/.ssh/b\""),
                    ("/sshConfig/agentSocketPath", nil, "\"/tmp/agent.sock\"")
                ]
            )
        }
        for spelling in ["SSH Agent", "sshAgent", "privateKey"] {
            let item = SyncApprovalPresentation.item(connection(method: spelling), lookup: Self.lookup(Self.postgres))
            #expect(Self.row(item, "/sshConfig/privateKeyPath") != nil, "\(spelling)")
            #expect(Self.row(item, "/sshConfig/agentSocketPath") != nil, "\(spelling)")
        }
    }

    @Test("A linked SSH profile reads by its name, beside the connection's own server and sign-in")
    func linkedProfileBesideInlineSSH() {
        let profileID = "5F1E2D3C-4B5A-4978-8695-A4B3C2D1E0F9"
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Billing",
            isNew: true,
            fields: [
                ("/type", nil, "\"PostgreSQL\""),
                ("/sshConfig/enabled", nil, "true"),
                ("/sshProfileId", nil, SyncApprovalFixture.json(profileID)),
                ("/sshConfig/host", nil, "\"bastion.example.com\""),
                ("/sshConfig/username", nil, "\"deploy\"")
            ]
        )
        var lookup = Self.lookup(Self.postgres)

        let unresolved = SyncApprovalPresentation.item(record, lookup: lookup)
        #expect(Self.row(unresolved, "/sshConfig/host") != nil)
        #expect(Self.row(unresolved, "/sshConfig/username") != nil)
        #expect(Self.row(unresolved, "/sshProfileId")?.to == .text(Self.unused(String(localized: "A profile not on this Mac"))))

        lookup.sshProfileName = { id in id == profileID ? "Bastion" : nil }
        let resolved = SyncApprovalPresentation.item(record, lookup: lookup)
        #expect(Self.row(resolved, "/sshConfig/host") != nil)
        #expect(Self.row(resolved, "/sshProfileId")?.to == .text(Self.unused("Bastion")))
    }

    @Test("Two rows that would read alike each name their member, so no label repeats")
    func repeatedLabelsNameTheirMember() {
        var traits = Self.postgres
        traits.fields.append(ConnectionField(id: "hostAlias", label: String(localized: "Host"), section: .connection))
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Billing",
            isNew: true,
            fields: [
                ("/type", nil, "\"PostgreSQL\""),
                ("/host", nil, "\"b.example.com\""),
                ("/additionalFields/hostAlias", nil, "\"b\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(traits))

        #expect(item.rows.map(\.label) == [
            String(localized: "Type"),
            String(format: String(localized: "%1$@ (%2$@)"), String(localized: "Host"), "host"),
            String(format: String(localized: "%1$@ (%2$@)"), String(localized: "Host"), "hostAlias"),
            String(localized: "SSL Mode")
        ])
    }

    @Test("A driver this Mac does not know shows every value, each driver field by its value")
    func unknownDriverShowsEverything() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Newer Engine",
            isNew: true,
            fields: [
                ("/type", nil, "\"FutureDB\""),
                ("/host", nil, "\"future.example.com\""),
                ("/sshConfig/agentSocketPath", nil, "\"/tmp/agent.sock\""),
                ("/additionalFields/region", nil, "\"eu-west-1\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.postgres))

        #expect(item.rows.map(\.id) == [
            "/type", "/host", "/additionalFields/region", "/sshConfig/enabled", "/sshConfig/agentSocketPath", "/sslConfig/mode"
        ])
        #expect(Self.row(item, "/additionalFields/region")?.label == "region")
        #expect(Self.row(item, "/additionalFields/region")?.to == .text(Self.unused("eu-west-1")))
    }

    @Test("A change to any member of a jump host shows, since the core applies the list whole")
    func jumpHostMembersAllShow() {
        let jump = #"[{"id":"j1","host":"bastion.example.com","port":22,"username":"app","authMethod":"%@","privateKeyPath":"%@"}]"#
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "Billing",
            isNew: false,
            fields: [(
                "/sshConfig/jumpHosts",
                String(format: jump, "SSH Agent", ""),
                String(format: jump, "Private Key", "~/.ssh/other")
            )]
        )

        let jumps = Self.row(SyncApprovalPresentation.item(record, lookup: .none), "/sshConfig/jumpHosts")

        #expect(jumps?.label == String(localized: "Jump Hosts"))
        #expect(jumps?.from != jumps?.to)
        guard case .lines(let pulled)? = jumps?.to else {
            Issue.record("Jump hosts read one line per host")
            return
        }
        #expect(pulled[0].contains(Self.unused("~/.ssh/other")))
        #expect(pulled[0].contains(String(localized: "Private Key")))
        #expect(!pulled[0].contains("j1"))
    }

    // MARK: - Tunnel command

    @Test("An AWS SSM instance preset reads in the form's words, after SSH and before TLS, with every member it holds")
    func ssmInstancePreset() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Orders",
            isNew: true,
            fields: [
                ("/type", nil, "\"PostgreSQL\""),
                ("/sslConfig/mode", nil, "\"Required\""),
                ("/tunnelCommand/awsRegion", nil, "\"us-east-1\""),
                ("/tunnelCommand/awsProfile", nil, "\"prod\""),
                ("/tunnelCommand/awsTarget", nil, "\"i-0123456789abcdef0\""),
                ("/tunnelCommand/awsTagKey", nil, "\"Name\""),
                ("/tunnelCommand/kubernetesResource", nil, "\"service/postgres\""),
                ("/tunnelCommand/command", nil, "\"nc db.internal 5432\""),
                ("/tunnelCommand/executablePath", nil, "\"/tmp/aws\""),
                ("/tunnelCommand/awsTargetKind", nil, "\"instance\""),
                ("/tunnelCommand/method", nil, "\"awsSSM\""),
                ("/host", nil, "\"db.internal\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.postgres))

        #expect(item.rows.map(\.id) == [
            "/type", "/host", "/tunnelCommand/method", "/tunnelCommand/kubernetesResource", "/tunnelCommand/awsTargetKind",
            "/tunnelCommand/awsTarget", "/tunnelCommand/awsTagKey", "/tunnelCommand/awsProfile", "/tunnelCommand/awsRegion",
            "/tunnelCommand/command", "/tunnelCommand/executablePath", "/sslConfig/mode"
        ])
        #expect(item.rows.map(\.label) == [
            String(localized: "Type"), String(localized: "Host"), String(localized: "Tunnel Method"),
            String(localized: "Kubernetes Resource"), String(localized: "Target Kind"), String(localized: "SSM Target"),
            String(localized: "Target Tag Key"), String(localized: "AWS Profile"), String(localized: "AWS Region"),
            "tunnel_command.command", "tunnel_command.executable_path", String(localized: "SSL Mode")
        ])
        #expect(Self.row(item, "/tunnelCommand/method")?.to == .text(TunnelCommandMethod.awsSSM.displayName))
        #expect(Self.row(item, "/tunnelCommand/awsTargetKind")?.to == .text(String(localized: "Instance ID")))
        #expect(Self.row(item, "/tunnelCommand/awsTarget")?.to == .text("i-0123456789abcdef0"))
        #expect(Self.row(item, "/tunnelCommand/awsProfile")?.to == .text("prod"))
    }

    @Test("An AWS SSM tag preset shows its tag as typed, beside the instance it still holds")
    func ssmTagPreset() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Orders",
            isNew: true,
            fields: [
                ("/type", nil, "\"PostgreSQL\""),
                ("/tunnelCommand/method", nil, "\"awsSSM\""),
                ("/tunnelCommand/awsTargetKind", nil, "\"tag\""),
                ("/tunnelCommand/awsTarget", nil, "\"i-0123456789abcdef0\""),
                ("/tunnelCommand/awsTagValue", nil, "\"ops:pw@db-bastion?x\""),
                ("/tunnelCommand/awsTagKey", nil, "\"Name\""),
                ("/tunnelCommand/awsRegion", nil, "\"eu-west-1\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.postgres))

        #expect(item.rows.map(\.id) == [
            "/type", "/tunnelCommand/method", "/tunnelCommand/awsTargetKind", "/tunnelCommand/awsTarget",
            "/tunnelCommand/awsTagKey", "/tunnelCommand/awsTagValue", "/tunnelCommand/awsRegion", "/sslConfig/mode"
        ])
        #expect(Self.row(item, "/tunnelCommand/awsTargetKind")?.to == .text(String(localized: "Tag")))
        #expect(Self.row(item, "/tunnelCommand/awsTagKey")?.label == String(localized: "Target Tag Key"))
        #expect(Self.row(item, "/tunnelCommand/awsTagValue")?.label == String(localized: "Target Tag Value"))
        #expect(Self.row(item, "/tunnelCommand/awsTagValue")?.to == .text("ops:pw@db-bastion?x"))
    }

    @Test("A kubectl preset shows its resource, namespace and context in order, whatever the driver")
    func kubectlPreset() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.newID),
            name: "Orders",
            isNew: true,
            fields: [
                ("/tunnelCommand/kubernetesContext", nil, "\"staging\""),
                ("/tunnelCommand/awsTarget", nil, "\"i-0123456789abcdef0\""),
                ("/tunnelCommand/awsProfile", nil, "\"prod\""),
                ("/tunnelCommand/kubernetesNamespace", nil, "\"data\""),
                ("/tunnelCommand/method", nil, "\"kubectl\""),
                ("/tunnelCommand/kubernetesResource", nil, "\"service/postgres\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: .none)

        #expect(item.rows.map(\.id) == [
            "/tunnelCommand/method", "/tunnelCommand/kubernetesResource", "/tunnelCommand/kubernetesNamespace",
            "/tunnelCommand/kubernetesContext", "/tunnelCommand/awsTarget", "/tunnelCommand/awsProfile", "/sslConfig/mode"
        ])
        #expect(item.rows.map(\.label) == [
            String(localized: "Tunnel Method"), String(localized: "Kubernetes Resource"),
            String(localized: "Kubernetes Namespace"), String(localized: "Kubernetes Context"),
            String(localized: "SSM Target"), String(localized: "AWS Profile"), String(localized: "SSL Mode")
        ])
        #expect(Self.row(item, "/tunnelCommand/method")?.to == .text(TunnelCommandMethod.kubectl.displayName))
        for member in ["method", "kubernetes_resource", "aws_target", "aws_tag_value", "aws_profile"] {
            #expect(SyncApprovalPresentation.namesDestination(["tunnel_command", member]), "\(member)")
        }
    }

    @Test("A custom, unknown or removed method reads as running nothing from a team, beside its members")
    func methodsATeamDoesNotRun() {
        let members = ["/tunnelCommand/method", "/tunnelCommand/kubernetesResource", "/tunnelCommand/command"]
        func changed(to method: String?) -> SyncApprovalItem {
            let record = SyncApprovalFixture.approval(
                SyncApprovalFixture.record(SyncApprovalFixture.changedID),
                name: "Orders",
                isNew: false,
                fields: [
                    ("/tunnelCommand/method", "\"kubectl\"", method.map(SyncApprovalFixture.json)),
                    ("/tunnelCommand/kubernetesResource", "\"service/postgres\"", nil),
                    ("/tunnelCommand/command", nil, "\"nc db.internal 5432\"")
                ]
            )
            return SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.postgres))
        }

        let custom = changed(to: "custom")
        #expect(custom.rows.map(\.id) == members)
        #expect(Self.row(custom, "/tunnelCommand/method")?.from == .text(TunnelCommandMethod.kubectl.displayName))
        #expect(Self.row(custom, "/tunnelCommand/method")?.to == .text(String(localized: "Custom Command (not used from a team)")))

        let unknown = changed(to: "gcloudIAP")
        #expect(unknown.rows.map(\.id) == members)
        #expect(Self.row(unknown, "/tunnelCommand/method")?.to == .text(
            String(format: String(localized: "%@ (not used from a team)"), "gcloudIAP")
        ))

        let removed = changed(to: nil)
        #expect(removed.rows.map(\.id) == members)
        #expect(Self.row(removed, "/tunnelCommand/method")?.to == .notSet)
    }

    @Test("A new connection whose tunnel settings open no tunnel says so beside them", arguments: [
        ([("kubernetesResource", "svc/db")], String(localized: "None")),
        ([("method", ""), ("awsTarget", "i-1")], String(localized: "None")),
        ([("method", "awsSSM"), ("awsTargetKind", "fleet")], unused(TunnelCommandMethod.awsSSM.displayName)),
        ([("method", "awsSSM"), ("awsTarget", "i-1")], TunnelCommandMethod.awsSSM.displayName),
        ([("method", "awsSSM"), ("awsTargetKind", "tag")], TunnelCommandMethod.awsSSM.displayName),
        ([("method", "kubectl")], TunnelCommandMethod.kubectl.displayName)
    ] as [([(String, String)], String)])
    func tunnelThatNeverOpens(members: [(String, String)], method: String) {
        let item = Self.new("PostgreSQL", members.map { ("/tunnelCommand/" + $0.0, SyncApprovalFixture.json($0.1)) })

        #expect(item.rows.filter { $0.id == "/tunnelCommand/method" }.map(\.to) == [.text(method)])
    }

    @Test("A connection without tunnel settings gets no row about them")
    func noTunnelSettings() {
        #expect(Self.row(Self.new("PostgreSQL", [("/host", "\"a\"")]), "/tunnelCommand/method") == nil)
    }

    @Test("A tunnel member whose method the pull does not name shows, since nothing settles it")
    func memberWithoutItsMethodShows() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "Orders",
            isNew: false,
            fields: [
                ("/tunnelCommand/awsTagValue", "\"db-a\"", "\"db-b\""),
                ("/tunnelCommand/kubernetesContext", "\"staging\"", "\"prod\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(Self.postgres))

        #expect(item.rows.map(\.id) == ["/tunnelCommand/kubernetesContext", "/tunnelCommand/awsTagValue"])
        #expect(Self.row(item, "/tunnelCommand/awsTagValue")?.from == .text("db-a"))
        #expect(Self.row(item, "/tunnelCommand/awsTagValue")?.to == .text("db-b"))
    }

    @Test("A key the Mac has no words for shows its hidden characters, in the label as in VoiceOver")
    func hostileLabelsVisible() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "Billing",
            isNew: false,
            fields: [("/additionalFields/host\u{202E}tsoh", "\"a\"", "\"b\"")]
        )

        let row = SyncApprovalPresentation.item(record, lookup: .none).rows.first

        #expect(row?.label == "host<U+202E>tsoh")
        #expect(row.map { SyncApprovalPresentation.spoken($0) }?.contains("\u{202E}") == false)
    }

    @Test("A value that would reorder or hide text shows each control as a code point")
    func trojanSourceVisible() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record(SyncApprovalFixture.changedID),
            name: "Prod\u{202E}gnp.exe",
            isNew: false,
            fields: [("/host", "\"a.example.com\"", SyncApprovalFixture.json("evil.example.com\u{202E}moc.elpmaxe"))]
        )

        let item = SyncApprovalPresentation.item(record, lookup: .none)

        #expect(item.title == "Prod<U+202E>gnp.exe")
        #expect(Self.row(item, "/host")?.to == .text("evil.example.com<U+202E>moc.elpmaxe"))
    }

    @Test("A server or URL a teammate typed shows no userinfo, query or fragment")
    func destinationsWithoutSecrets() {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record("lib-url"),
            name: "Turso Shop",
            isNew: false,
            fields: [
                ("/host", "\"db.example.com\"", "\"admin:s3cret@db.example.net\""),
                ("/sshConfig/host", "\"bastion.example.com\"", "\"deploy@jump.example.com\""),
                ("/sshConfig/jumpHosts", "[]", "[{\"id\":\"a\",\"host\":\"ops:pw@hop.example.com\",\"port\":22}]"),
                ("/networkOptions/moreHosts", "[]", "[\"u:p@replica-1:27017\",\"replica-2:27017\"]"),
                ("/additionalFields/databaseUrl", nil, "\"libsql://shop.turso.io?authToken=eyJ.secret\""),
                ("/additionalFields/warehouse", nil, "\"user@small?x\""),
                ("/additionalFields/futureEndpoint", nil, "\"https://u:p@x.example/?token=abc\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: .none)
        #expect(Self.row(item, "/additionalFields/futureEndpoint")?.to == .text(Self.unused("https://x.example/")))

        #expect(Self.row(item, "/host")?.to == .text("db.example.net"))
        #expect(Self.row(item, "/sshConfig/host")?.to == .text("jump.example.com"))
        guard case .lines(let hops)? = Self.row(item, "/sshConfig/jumpHosts")?.to else {
            Issue.record("jump hosts read as one line per hop")
            return
        }
        #expect(hops.allSatisfy { !$0.contains("pw") && $0.contains("hop.example.com") })
        #expect(Self.row(item, "/networkOptions/moreHosts")?.to == .text(Self.unused("replica-1:27017, replica-2:27017")))
        #expect(Self.row(item, "/additionalFields/databaseUrl")?.to == .text("libsql://shop.turso.io"))
        #expect(Self.row(item, "/additionalFields/warehouse")?.to == .text(Self.unused("user@small?x")))
    }

    @Test("A file driver's relative path shows as typed, even with a # or @ in its name")
    func fileDriverPathAsTyped() throws {
        var traits = ConnectionTypeTraits(type: DatabaseType(rawValue: "SQLite"))
        traits.connectionMode = .fileBased
        traits.localFilePathField = .database
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record("lib-file"),
            name: "Reports",
            isNew: false,
            fields: [
                ("/type", "\"DuckDB\"", "\"SQLite\""),
                ("/database", "\"report#old@2024.sqlite\"", "\"report#new@2024.sqlite\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: Self.lookup(traits))
        let file = try #require(Self.row(item, "/database"))

        #expect(file.from == .text("report#old@2024.sqlite"))
        #expect(file.to == .text("report#new@2024.sqlite"))
        #expect(!file.changedOutOfSight)
    }

    @Test("A change only in a URL's hidden part says so, since both values read alike")
    func changedOutOfSight() throws {
        let record = SyncApprovalFixture.approval(
            SyncApprovalFixture.record("lib-token"),
            name: "Turso Shop",
            isNew: false,
            fields: [
                ("/additionalFields/databaseUrl", "\"libsql://shop.turso.io?authToken=old\"", "\"libsql://shop.turso.io?authToken=new\""),
                ("/host", "\"db.example.com\"", "\"db.example.net\"")
            ]
        )

        let item = SyncApprovalPresentation.item(record, lookup: .none)
        let url = try #require(Self.row(item, "/additionalFields/databaseUrl"))

        #expect(url.from == url.to)
        #expect(url.changedOutOfSight)
        #expect(Self.row(item, "/host")?.changedOutOfSight == false)
        #expect(SyncApprovalPresentation.spoken(url).hasSuffix(", changed in a part not shown"))
    }

    @Test("VoiceOver reads a field's label with the change, and only the value for a new record")
    func spokenRows() {
        let changed = SyncApprovalItem.Row(id: "/host", label: "Host", from: .text("a"), to: .text("b"))
        let new = SyncApprovalItem.Row(id: "/host", label: "Host", from: nil, to: .text("b"))

        #expect(SyncApprovalPresentation.spoken(changed) == String(format: String(localized: "%1$@, from %2$@ to %3$@"), "Host", "a", "b"))
        #expect(SyncApprovalPresentation.spoken(new) == String(format: String(localized: "%1$@: %2$@"), "Host", "b"))
    }

    @Test("The intro says the changes came from the team, never from the person's other devices")
    func introNamesTheTeam() {
        let intro = SyncApprovalPresentation.intro

        #expect(intro.hasPrefix("These changes came from your team."))
        #expect(!intro.contains("other devices"))
        #expect(intro.hasSuffix("so nothing here applies on this Mac until you approve it."))
    }

    @Test("The count reads as one change or many")
    func waitingLine() {
        #expect(SyncApprovalPresentation.waitingLine(1) == String(localized: "1 change needs your approval"))
        #expect(SyncApprovalPresentation.waitingLine(3) == String(format: String(localized: "%lld changes need your approval"), Int64(3)))
    }
}
