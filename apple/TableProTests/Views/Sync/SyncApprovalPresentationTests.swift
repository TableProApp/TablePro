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

    @Test("A new Team Library connection shows only the pulled values that set something, destination first")
    func newConnection() {
        let item = SyncApprovalPresentation.item(SyncApprovalFixture.newConnection(), lookup: .none)

        #expect(item.title == "Orders Production")
        #expect(item.subtitle == String(localized: "New Team Library connection"))
        #expect(item.isNew)
        #expect(item.rows.map(\.id) == ["/type", "/host", "/port", "/database", "/username", "/sslConfig/mode"])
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
        #expect(Self.row(item, "/additionalFields/warehouse")?.to == .text("large"))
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
            "/type", "/host", "/port", "/database", "/username", "/additionalFields/awsAuth", "/sslConfig/mode"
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

    @Test("A new SQLite connection shows its file, never a host, port, SSH or TLS row")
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

        #expect(item.rows.map(\.id) == ["/type", "/database", "/safeModeLevel"])
        #expect(Self.row(item, "/database")?.label == String(localized: "File Path"))
        #expect(Self.row(item, "/database")?.to == .text("~/Data/app.sqlite"))
    }

    @Test("SSH rows follow the tunnel and its sign-in: none while it is off, only the method's own once on")
    func sshRowsFollowTheTunnel() {
        func connection(tunnel: Bool) -> RecordApprovalInfo {
            SyncApprovalFixture.approval(
                SyncApprovalFixture.record(SyncApprovalFixture.newID),
                name: "Billing",
                isNew: true,
                fields: [
                    ("/type", nil, "\"PostgreSQL\""),
                    ("/sshConfig/enabled", nil, tunnel ? "true" : "false"),
                    ("/sshConfig/authMethod", nil, "\"Private Key\""),
                    ("/sshConfig/host", nil, "\"bastion.example.com\""),
                    ("/sshConfig/privateKeyPath", nil, "\"~/.ssh/b\""),
                    ("/sshConfig/agentSocketPath", nil, "\"/tmp/agent.sock\"")
                ]
            )
        }

        let on = SyncApprovalPresentation.item(connection(tunnel: true), lookup: Self.lookup(Self.postgres))
        #expect(on.rows.map(\.id) == [
            "/type", "/sshConfig/enabled", "/sshConfig/authMethod", "/sshConfig/host", "/sshConfig/privateKeyPath"
        ])

        let off = SyncApprovalPresentation.item(connection(tunnel: false), lookup: Self.lookup(Self.postgres))
        #expect(off.rows.map(\.id) == ["/type"])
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
        #expect(Self.row(item, "/additionalFields/libsqlMode")?.to == .text("future"))
    }

    @Test("Under the SSH agent the identity file shows, and each spelling of a method reads the same")
    func sshAgentIdentityShows() {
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
        for spelling in ["SSH Agent", "sshAgent"] {
            let item = SyncApprovalPresentation.item(connection(method: spelling), lookup: Self.lookup(Self.postgres))
            #expect(Self.row(item, "/sshConfig/privateKeyPath") != nil, "\(spelling)")
            #expect(Self.row(item, "/sshConfig/agentSocketPath") != nil, "\(spelling)")
        }
        let keyItem = SyncApprovalPresentation.item(connection(method: "privateKey"), lookup: Self.lookup(Self.postgres))
        #expect(Self.row(keyItem, "/sshConfig/privateKeyPath") != nil)
        #expect(Self.row(keyItem, "/sshConfig/agentSocketPath") == nil)
    }

    @Test("A linked SSH profile this Mac does not hold leaves the connection's own server and sign-in in sight")
    func unresolvedProfileKeepsInlineSSH() {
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
        #expect(Self.row(unresolved, "/sshProfileId")?.to == .text(String(localized: "A profile not on this Mac")))

        lookup.sshProfileName = { id in id == profileID ? "Bastion" : nil }
        let resolved = SyncApprovalPresentation.item(record, lookup: lookup)
        #expect(Self.row(resolved, "/sshConfig/host") == nil)
        #expect(Self.row(resolved, "/sshProfileId")?.to == .text("Bastion"))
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
            String(format: String(localized: "%1$@ (%2$@)"), String(localized: "Host"), "hostAlias")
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

        #expect(item.rows.map(\.id) == ["/type", "/host", "/additionalFields/region", "/sshConfig/agentSocketPath"])
        #expect(Self.row(item, "/additionalFields/region")?.label == "region")
        #expect(Self.row(item, "/additionalFields/region")?.to == .text("eu-west-1"))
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
        #expect(pulled[0].contains("~/.ssh/other"))
        #expect(pulled[0].contains(String(localized: "Private Key")))
        #expect(!pulled[0].contains("j1"))
    }

    // MARK: - Tunnel command

    @Test("An AWS SSM instance preset reads in the form's words, after SSH and before TLS, with only its own members")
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
            "/type", "/host", "/tunnelCommand/method", "/tunnelCommand/awsTargetKind", "/tunnelCommand/awsTarget",
            "/tunnelCommand/awsProfile", "/tunnelCommand/awsRegion", "/sslConfig/mode"
        ])
        #expect(item.rows.map(\.label) == [
            String(localized: "Type"), String(localized: "Host"), String(localized: "Tunnel Method"),
            String(localized: "Target Kind"), String(localized: "SSM Target"), String(localized: "AWS Profile"),
            String(localized: "AWS Region"), String(localized: "SSL Mode")
        ])
        #expect(Self.row(item, "/tunnelCommand/method")?.to == .text(TunnelCommandMethod.awsSSM.displayName))
        #expect(Self.row(item, "/tunnelCommand/awsTargetKind")?.to == .text(String(localized: "Instance ID")))
        #expect(Self.row(item, "/tunnelCommand/awsTarget")?.to == .text("i-0123456789abcdef0"))
        #expect(Self.row(item, "/tunnelCommand/awsProfile")?.to == .text("prod"))
    }

    @Test("An AWS SSM tag preset shows its tag as typed and hides the instance it no longer uses")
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
            "/type", "/tunnelCommand/method", "/tunnelCommand/awsTargetKind", "/tunnelCommand/awsTagKey",
            "/tunnelCommand/awsTagValue", "/tunnelCommand/awsRegion"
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
            "/tunnelCommand/kubernetesContext"
        ])
        #expect(item.rows.map(\.label) == [
            String(localized: "Tunnel Method"), String(localized: "Kubernetes Resource"),
            String(localized: "Kubernetes Namespace"), String(localized: "Kubernetes Context")
        ])
        #expect(Self.row(item, "/tunnelCommand/method")?.to == .text(TunnelCommandMethod.kubectl.displayName))
        for member in ["method", "kubernetes_resource", "aws_target", "aws_tag_value", "aws_profile"] {
            #expect(SyncApprovalPresentation.namesDestination(["tunnel_command", member]), "\(member)")
        }
    }

    @Test("A custom, unknown or removed method reads as running nothing from a team, and its members hide")
    func methodsATeamDoesNotRun() {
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
        #expect(custom.rows.map(\.id) == ["/tunnelCommand/method"])
        #expect(Self.row(custom, "/tunnelCommand/method")?.from == .text(TunnelCommandMethod.kubectl.displayName))
        #expect(Self.row(custom, "/tunnelCommand/method")?.to == .text(String(localized: "Custom Command (not used from a team)")))

        let unknown = changed(to: "gcloudIAP")
        #expect(unknown.rows.map(\.id) == ["/tunnelCommand/method"])
        #expect(Self.row(unknown, "/tunnelCommand/method")?.to == .text(
            String(format: String(localized: "%@ (not used from a team)"), "gcloudIAP")
        ))

        let removed = changed(to: nil)
        #expect(removed.rows.map(\.id) == ["/tunnelCommand/method"])
        #expect(Self.row(removed, "/tunnelCommand/method")?.to == .notSet)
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
        #expect(Self.row(item, "/additionalFields/futureEndpoint")?.to == .text("https://x.example/"))

        #expect(Self.row(item, "/host")?.to == .text("db.example.net"))
        #expect(Self.row(item, "/sshConfig/host")?.to == .text("jump.example.com"))
        guard case .lines(let hops)? = Self.row(item, "/sshConfig/jumpHosts")?.to else {
            Issue.record("jump hosts read as one line per hop")
            return
        }
        #expect(hops.allSatisfy { !$0.contains("pw") && $0.contains("hop.example.com") })
        #expect(Self.row(item, "/networkOptions/moreHosts")?.to == .text("replica-1:27017, replica-2:27017"))
        #expect(Self.row(item, "/additionalFields/databaseUrl")?.to == .text("libsql://shop.turso.io"))
        #expect(Self.row(item, "/additionalFields/warehouse")?.to == .text("user@small?x"))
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
                ("/type", "\"SQLite\"", "\"SQLite\""),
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
