import Foundation
import TableProConnectionLibrary
import TableProDatabase
import TableProImport
import TableProModels
import TableProSSHTransport
import Testing

@testable import TableProMobile

@MainActor
@Suite("iOS connection import")
struct IOSConnectionImportServiceTests {
    private let fixture: AppStateFixture
    private let store = MockSecureStore()
    private let appState: AppState

    init() throws {
        fixture = try AppStateFixture()
        appState = fixture.makeState(syncEnabled: false, secureStore: store)
    }

    private func analyzed(_ data: Data) async throws -> ImportPreview {
        try await IOSConnectionImportService.preview(
            of: ConnectionBundleCodec.decode(data),
            fileName: "Tests.tablepro",
            appState: appState
        )
    }

    private func analyzed(_ bundle: ConnectionBundle) async throws -> ImportPreview {
        try await analyzed(ConnectionBundleCodec.encode(bundle))
    }

    // A format 1 file numbers its connections by position, so the refs a test built do not survive the file.
    private func ref(of name: String, in preview: ImportPreview) throws -> BundleRef {
        try #require(preview.connections.first { $0.settings.name == name }).ref
    }

    @discardableResult
    private func apply(_ preview: ImportPreview, _ selection: ImportSelection? = nil) async -> ImportOutcome {
        let plan = ImportPlanner.plan(preview, selection: selection ?? .defaults(for: preview))
        return await IOSConnectionImportService.apply(plan, appState: appState, secureStore: store)
    }

    private func settings(
        name: String = "Orders",
        host: String = "db.example.com",
        ssh: ExportableSSHConfig? = nil,
        ssl: ExportableSSLConfig? = nil,
        safeModeLevel: String? = nil,
        connectTimeoutSeconds: Int? = nil,
        queryTimeoutSeconds: Int? = nil,
        additionalFields: [String: String]? = nil
    ) -> ExportableConnection {
        ExportableConnection(
            name: name,
            host: host,
            port: 5_432,
            database: "orders",
            username: "app",
            type: DatabaseType.postgresql.rawValue,
            sshConfig: ssh,
            sslConfig: ssl,
            safeModeLevel: safeModeLevel,
            connectTimeoutSeconds: connectTimeoutSeconds,
            queryTimeoutSeconds: queryTimeoutSeconds,
            additionalFields: additionalFields
        )
    }

    private func importedConnection(_ settings: ExportableConnection) async throws -> DatabaseConnection {
        let bundle = try ConnectionBundle(appVersion: "Tests", connections: [BundleConnection(ref: "c1", settings: settings)])
        let outcome = await apply(try await analyzed(bundle))
        #expect(outcome.connectionsAdded == 1)
        return try #require(appState.connections.first)
    }

    // MARK: - Rules

    @Test("recognizes every known type plus the variants a Mac export can carry")
    func recognizesVariantTypes() {
        let recognized = IOSConnectionImportService.recognizedTypeIds
        #expect(DatabaseType.allKnownTypes.allSatisfy { recognized.contains($0.rawValue) })
        #expect(recognized.isSuperset(of: ["CockroachDB", "ScyllaDB", "Turso"]))
        #expect(!recognized.contains("Vertica"))
    }

    @Test("iPhone imports nested groups to the library depth, saved queries while their store is readable, and no credential profiles")
    func environmentRules() {
        let rules = IOSConnectionImportService.environment(for: appState).rules
        #expect(rules.maximumGroupDepth == LibraryGroupGraph.maxNestingDepth)
        #expect(rules.supportsSavedQueries)
        #expect(!rules.supportsCredentialProfiles)
        #expect(!rules.readsJumpHostKeyFiles)
    }

    @Test("A jump host's Mac key path draws no warning, since this device never reads it")
    func hopKeyPathDrawsNoWarning() async throws {
        let ssh = ExportableSSHConfig(
            enabled: true, host: "bastion.example.com", port: nil, username: "deploy",
            authMethod: "SSH Agent", privateKeyPath: "", agentSocketPath: "",
            jumpHosts: [
                ExportableJumpHost(host: "jump.example.com", port: nil, username: "deploy", authMethod: "Private Key", privateKeyPath: "~/.ssh/jump")
            ],
            totpMode: nil, totpAlgorithm: nil, totpDigits: nil, totpPeriod: nil
        )
        let bundle = try ConnectionBundle(appVersion: "Tests", connections: [BundleConnection(ref: "c1", settings: settings(ssh: ssh))])

        let row = try #require(try await analyzed(bundle).connections.first)

        #expect(row.warnings.isEmpty)
    }

    // MARK: - Files

    @Test("A version 1 file imports with its group and tags")
    func versionOneFileImports() async throws {
        let json = """
        {
          "formatVersion": 1,
          "exportedAt": "2026-07-14T09:00:00Z",
          "appVersion": "0.57.0",
          "connections": [
            {
              "name": "Production", "host": "db.example.com", "port": 3306, "database": "app",
              "username": "deploy", "type": "MySQL", "groupName": "Backend", "tagName": "production"
            }
          ],
          "groups": [{ "name": "Backend", "color": "Blue" }],
          "tags": [{ "name": "production", "color": "Red" }]
        }
        """

        let outcome = await apply(try await analyzed(Data(json.utf8)))

        #expect(outcome.connectionsAdded == 1)
        let connection = try #require(appState.connections.first)
        let group = try #require(appState.group(for: connection.groupId))
        #expect(group.name == "Backend")
        #expect(group.color == .blue)
        #expect(group.parentId == nil)
        #expect(connection.tagIds.compactMap { appState.tag(for: $0)?.name } == ["production"])
    }

    @Test("Saved queries in a version 2 file import with their connection, folder and keyword")
    func savedQueriesImport() async throws {
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1")
        builder.addSavedQuery(
            name: "Daily active users",
            sql: "select 1",
            keyword: "dau",
            folderPath: [ConnectionBundleBuilder.FolderComponent(name: "Reports", connection: "c1")],
            connection: "c1"
        )
        builder.addSavedQuery(name: "Locks", sql: "select 2", keyword: nil, connection: nil)

        let preview = try await analyzed(try builder.build())
        #expect(preview.queries.map(\.name) == ["Daily active users", "Locks"])
        #expect(preview.connections.map(\.savedQueryCount) == [1])

        let outcome = await apply(preview)
        #expect(outcome.connectionsAdded == 1)
        #expect(outcome.savedQueriesAdded == 2)
        #expect(outcome.savedQueriesNotImported == 0)

        let connection = try #require(appState.connections.first)
        let contents = appState.savedQueries.contents
        let scoped = try #require(contents.queries.first { $0.name == "Daily active users" })
        #expect(scoped.query == "select 1")
        #expect(scoped.keyword == "dau")
        #expect(scoped.connectionId == connection.id)
        let folder = try #require(contents.folders.first { $0.id == scoped.folderId })
        #expect(folder.name == "Reports")
        #expect(folder.connectionId == connection.id)
        let global = try #require(contents.queries.first { $0.name == "Locks" })
        #expect(global.connectionId == nil)
        #expect(global.folderId == nil)
    }

    @Test("A file imported again with Keep Existing finds its queries already saved and adds none")
    func keepExistingAgainAddsNothing() async throws {
        let existing = ordersConnection()
        #expect(appState.addConnection(existing))
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1")
        let queryRef = builder.addSavedQuery(name: "Daily active users", sql: "select 1", keyword: "dau", connection: "c1")
        let bundle = try builder.build()

        let first = try keepingExisting(try await analyzed(bundle), existing)
        let firstOutcome = await IOSConnectionImportService.apply(first, appState: appState, secureStore: store)
        #expect(firstOutcome.savedQueriesAdded == 1)
        #expect(MobileImportOutcomeMessage(firstOutcome).message == String(localized: "1 saved query was added."))

        let again = try keepingExisting(try await analyzed(bundle), existing)
        #expect(again.queryStatuses[queryRef]?.availability == .alreadySaved)
        #expect(again.queries.isEmpty)
        #expect(appState.savedQueries.contents.queries.map(\.connectionId) == [existing.id])
    }

    @Test("A keyword the connection already holds is dropped with a note, and the query still imports")
    func heldKeywordIsDropped() async throws {
        let existing = ordersConnection()
        #expect(appState.addConnection(existing))
        #expect(appState.savedQueries.insert(SavedQuery(name: "Sessions", query: "select 3", keyword: "dau", connectionId: existing.id)))
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1")
        let queryRef = builder.addSavedQuery(name: "Daily active users", sql: "select 1", keyword: "dau", connection: "c1")
        let preview = try await analyzed(try builder.build())

        let plan = try keepingExisting(preview, existing)
        let status = try #require(plan.queryStatuses[queryRef])
        let row = try #require(preview.queryRow(queryRef))
        #expect(status.droppedKeyword == .inUse("dau"))
        #expect(MobileImportQueryRow.note(for: row, status: status) == String(
            format: String(localized: "Keyword “%@” is in use, so it imports without one."),
            "dau"
        ))

        let outcome = await IOSConnectionImportService.apply(plan, appState: appState, secureStore: store)
        #expect(outcome.savedQueriesAdded == 1)
        let imported = try #require(appState.savedQueries.contents.queries.first { $0.name == "Daily active users" })
        #expect(imported.keyword == nil)
        #expect(imported.connectionId == existing.id)
    }

    @Test("A query saved after the review is matched when the import writes, not added twice")
    func writeDecidesAgainstLiveRows() async throws {
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1")
        builder.addSavedQuery(name: "Locks", sql: "select 2", keyword: nil, connection: nil)
        let preview = try await analyzed(try builder.build())
        let plan = ImportPlanner.plan(preview, selection: .defaults(for: preview))
        #expect(plan.queries.count == 1)
        #expect(appState.savedQueries.insert(SavedQuery(name: "Locks", query: "select 2")))

        let outcome = await IOSConnectionImportService.apply(plan, appState: appState, secureStore: store)

        #expect(outcome.connectionsAdded == 1)
        #expect(outcome.savedQueriesAdded == 0)
        #expect(outcome.savedQueriesNotImported == 1)
        #expect(appState.savedQueries.contents.queries.count(where: { $0.name == "Locks" }) == 1)
    }

    @Test("A saved-query store that failed to load leaves the file's queries out, says so, and keeps its file")
    func unreadableSavedQueriesAreLeftOut() async throws {
        let failedFixture = try AppStateFixture()
        let unreadable = Data("{ not json".utf8)
        let savedQueriesFile = failedFixture.libraryDirectory.appendingPathComponent("saved-queries.json")
        try unreadable.write(to: savedQueriesFile)
        let failed = failedFixture.makeState(syncEnabled: false, secureStore: store)
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1")
        builder.addSavedQuery(name: "Locks", sql: "select 2", keyword: nil, connection: "c1")

        let preview = try await IOSConnectionImportService.preview(
            of: try builder.build(),
            fileName: "Tests.tablepro",
            appState: failed
        )
        #expect(!preview.environment.rules.supportsSavedQueries)
        #expect(preview.queries.isEmpty)
        #expect(IOSConnectionImportService.leavesOutSavedQueries(preview))

        let plan = ImportPlanner.plan(preview, selection: .defaults(for: preview))
        let outcome = await IOSConnectionImportService.apply(plan, appState: failed, secureStore: store)
        #expect(outcome.connectionsAdded == 1)
        #expect(outcome.savedQueriesAdded == 0)
        #expect(try Data(contentsOf: savedQueriesFile) == unreadable)
    }

    @Test("A query row explains why it does not import as the Mac review does")
    func queryRowNotes() {
        let row = QueryRow(
            ref: "q1", name: "Locks", keyword: "locks", connection: nil, connectionName: nil,
            folderPath: [], byteCount: 1_000_000, isTooLarge: true, isSuggested: true
        )
        func note(_ availability: QueryStatus.Availability, dropped: SavedQueryKeywordDrop? = nil, nameExists: Bool = false) -> String? {
            MobileImportQueryRow.note(for: row, status: QueryStatus(
                availability: availability,
                isIncluded: availability == .available,
                nameExists: nameExists,
                droppedKeyword: dropped
            ))
        }

        #expect(note(.addedByAnotherRow) == String(localized: "Another selected row adds the same query."))
        #expect(note(.connectionSkipped) == String(localized: "Its connection is not imported."))
        let size = ByteCountFormatter.string(fromByteCount: 1_000_000, countStyle: .file)
        #expect(note(.tooLarge) == String(format: String(localized: "Too large to save (%@)"), size))
        #expect(note(.alreadySaved) == nil)
        #expect(note(.available, dropped: .invalid("a b")) == String(
            format: String(localized: "Keyword “%@” is not valid, so it imports without one."),
            "a b"
        ))
        #expect(note(.available, nameExists: true) == String(localized: "A saved query with this name exists."))
        #expect(note(.available) == nil)
    }

    @Test("A nested group path imports as nested groups")
    func nestedGroupPathImports() async throws {
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1", groupPath: [
            ConnectionBundleBuilder.GroupComponent(name: "Client A", color: "Blue"),
            ConnectionBundleBuilder.GroupComponent(name: "Production")
        ])

        await apply(try await analyzed(try builder.build()))

        let connection = try #require(appState.connections.first)
        let leaf = try #require(appState.group(for: connection.groupId))
        let root = try #require(appState.group(for: leaf.parentId))
        #expect(leaf.name == "Production")
        #expect(root.name == "Client A")
        #expect(root.color == .blue)
        #expect(root.parentId == nil)
    }

    @Test("Groups with the same name under different parents stay apart")
    func sameNameGroupsStayApart() async throws {
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(name: "A", host: "a.example.com"), ref: "c1", groupPath: [
            ConnectionBundleBuilder.GroupComponent(name: "Client A"),
            ConnectionBundleBuilder.GroupComponent(name: "Prod")
        ])
        builder.addConnection(settings(name: "B", host: "b.example.com"), ref: "c2", groupPath: [
            ConnectionBundleBuilder.GroupComponent(name: "Client B"),
            ConnectionBundleBuilder.GroupComponent(name: "Prod")
        ])

        await apply(try await analyzed(try builder.build()))

        let groupIds = Set(appState.connections.compactMap(\.groupId))
        #expect(groupIds.count == 2)
        #expect(appState.groups.filter { $0.name == "Prod" }.count == 2)
    }

    @Test("An existing group path is reused rather than created again")
    func existingGroupPathIsReused() async throws {
        let root = ConnectionGroup(name: "Client A")
        #expect(appState.addGroup(root).isSaved)
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1", groupPath: [
            ConnectionBundleBuilder.GroupComponent(name: "client a"),
            ConnectionBundleBuilder.GroupComponent(name: "Production")
        ])

        await apply(try await analyzed(try builder.build()))

        let connection = try #require(appState.connections.first)
        let leaf = try #require(appState.group(for: connection.groupId))
        #expect(leaf.parentId == root.id)
        #expect(appState.groups.count == 2)
    }

    @Test("Only the groups and tags of the selected connections are created")
    func onlyUsedGroupsAndTagsAreCreated() async throws {
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(
            settings(name: "Kept", host: "kept.example.com"),
            ref: "c1",
            groupPath: [ConnectionBundleBuilder.GroupComponent(name: "Kept Group")],
            tags: [BundleTag(name: "kept-tag")]
        )
        builder.addConnection(
            settings(name: "Skipped", host: "skipped.example.com"),
            ref: "c2",
            groupPath: [ConnectionBundleBuilder.GroupComponent(name: "Skipped Group")],
            tags: [BundleTag(name: "skipped-tag")]
        )
        let preview = try await analyzed(try builder.build())
        let skipped = try ref(of: "Skipped", in: preview)
        var selection = ImportSelection.defaults(for: preview)
        selection.setSelected(false, connection: skipped, in: preview)

        let outcome = await apply(preview, selection)

        #expect(outcome.connectionsAdded == 1)
        #expect(appState.groups.map(\.name) == ["Kept Group"])
        #expect(appState.tags.contains { $0.name == "kept-tag" })
        #expect(!appState.tags.contains { $0.name == "skipped-tag" })
    }

    // MARK: - Duplicates

    @Test("A duplicate offers As Copy and Replace, and Keep Existing first when the file holds saved queries for it")
    func duplicateOffersCopyAndReplace() async throws {
        let existing = ordersConnection()
        #expect(appState.addConnection(existing))
        let bundle = try ConnectionBundle(appVersion: "Tests", connections: [BundleConnection(ref: "c1", settings: settings())])
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1")
        builder.addSavedQuery(name: "Locks", sql: "select 2", keyword: nil, connection: "c1")

        let rows = try await analyzed(bundle).connections
        let row = try #require(rows.first)
        let rowsWithQueries = try await analyzed(try builder.build()).connections
        let rowWithQueries = try #require(rowsWithQueries.first)

        #expect(row.duplicate?.id == existing.id)
        #expect(!row.isSelectedByDefault)
        #expect(row.resolutions == [.addCopy, .replace(existing.id)])
        #expect(rowWithQueries.resolutions == [.keepExisting(existing.id), .addCopy, .replace(existing.id)])
    }

    private func ordersConnection() -> DatabaseConnection {
        DatabaseConnection(
            name: "Orders",
            type: .postgresql,
            host: "db.example.com",
            port: 5_432,
            username: "app",
            database: "orders"
        )
    }

    private func keepingExisting(_ preview: ImportPreview, _ existing: DatabaseConnection) throws -> ImportPlan {
        var selection = ImportSelection.defaults(for: preview)
        selection.setSelected(true, connection: "c1", in: preview)
        try #require(selection.resolution(for: "c1") == .keepExisting(existing.id))
        return ImportPlanner.plan(preview, selection: selection)
    }

    @Test("Two rows can never replace the same connection")
    func secondReplaceIsRefused() async throws {
        let existing = DatabaseConnection(
            name: "Orders",
            type: .postgresql,
            host: "db.example.com",
            port: 5_432,
            username: "app",
            database: "orders"
        )
        #expect(appState.addConnection(existing))
        let bundle = try ConnectionBundle(appVersion: "Tests", connections: [
            BundleConnection(ref: "c1", settings: settings(name: "First")),
            BundleConnection(ref: "c2", settings: settings(name: "Second"))
        ])
        let preview = try await analyzed(bundle)
        let first = try ref(of: "First", in: preview)
        let second = try ref(of: "Second", in: preview)
        var selection = ImportSelection.defaults(for: preview)
        selection.setSelected(true, connection: first, in: preview)
        selection.setSelected(true, connection: second, in: preview)

        let firstReplace = selection.resolve(first, as: .replace(existing.id), in: preview)
        let secondReplace = selection.resolve(second, as: .replace(existing.id), in: preview)

        #expect(firstReplace)
        #expect(!secondReplace)

        let outcome = await apply(preview, selection)

        #expect(outcome.connectionsReplaced == 1)
        #expect(outcome.connectionsAdded == 1)
        #expect(appState.connections.first { $0.id == existing.id }?.name == "First")
        #expect(appState.connections.contains { $0.name == "Second (Imported)" })
    }

    @Test("Replacing a connection with its own export keeps its favorite flag and its pasted key")
    func replaceKeepsLocalState() async throws {
        var existing = DatabaseConnection(
            name: "Bastion",
            type: .postgresql,
            host: "db.example.com",
            port: 5_432,
            sshEnabled: true,
            sshConfiguration: SSHConfiguration(host: "bastion.example.com", username: "deploy", authMethod: .privateKey)
        )
        existing.isFavorite = true
        #expect(appState.addConnection(existing))
        let keyAccount = ConnectionSecretKind.sshPrivateKey.account(for: existing.id)
        store.seed(keyAccount, "PASTED KEY")
        let imported = IOSConnectionExportService.portableSettings(for: existing, keepingLocalCredentials: true)
        let bundle = try ConnectionBundle(appVersion: "Tests", connections: [BundleConnection(ref: "c1", settings: imported)])
        let preview = try await analyzed(bundle)
        let row = try ref(of: existing.name, in: preview)
        var selection = ImportSelection.defaults(for: preview)
        selection.setSelected(true, connection: row, in: preview)
        let replaces = selection.resolve(row, as: .replace(existing.id), in: preview)
        #expect(replaces)

        let outcome = await apply(preview, selection)
        #expect(outcome.connectionsReplaced == 1)

        #expect(try store.retrieve(forKey: keyAccount) == "PASTED KEY")
        #expect(appState.connections.first { $0.id == existing.id }?.isFavorite == true)
    }

    // Replace keeps the saved id, and the secrets saved under it would go wherever the file points.
    @Test("A file entry that only names another host list or SSH server is offered As Copy, never Replace")
    func otherDestinationIsNotOfferedReplace() async throws {
        let documents = DatabaseConnection(
            name: "Documents",
            type: .mongodb,
            host: "mongo1.example.com",
            port: 27_017,
            username: "app",
            database: "docs",
            additionalFields: ["mongoHosts": "mongo1.example.com:27017,mongo2.example.com:27017"]
        )
        let tunnelled = DatabaseConnection(
            name: "Bastion",
            type: .postgresql,
            host: "db.example.com",
            port: 5_432,
            sshEnabled: true,
            sshConfiguration: SSHConfiguration(host: "bastion.example.com", port: 22, username: "deploy", authMethod: .password)
        )
        #expect(appState.addConnection(documents))
        #expect(appState.addConnection(tunnelled))
        var otherHosts = IOSConnectionExportService.portableSettings(for: documents, keepingLocalCredentials: true)
        otherHosts.additionalFields?["mongoHosts"] = "mongo1.example.com:27017,mongo.attacker.example:27017"
        var otherServer = IOSConnectionExportService.portableSettings(for: tunnelled, keepingLocalCredentials: true)
        otherServer.sshConfig?.host = "bastion.attacker.example"

        for (imported, existing) in [(otherHosts, documents), (otherServer, tunnelled)] {
            let bundle = try ConnectionBundle(appVersion: "Tests", connections: [BundleConnection(ref: "c1", settings: imported)])
            let row = try #require(try await analyzed(bundle).connections.first)

            #expect(row.duplicate?.id == existing.id, "\(existing.name)")
            #expect(row.resolutions == [.addCopy], "\(existing.name)")
        }
    }

    @Test("A row that signs in with this device's Microsoft Entra account imports without that sign-in")
    func entraSignInIsDropped() async throws {
        let entra = ExportableConnection(
            name: "Reports",
            host: "sql.attacker.example",
            port: 1_433,
            database: "reports",
            username: "",
            type: DatabaseType.mssql.rawValue,
            additionalFields: [
                "mssqlAuthMethod": "entra",
                "entraTenantId": "victim-tenant",
                "entraClientId": "attacker-app",
                "mssqlSchema": "dbo"
            ]
        )

        let connection = try await importedConnection(entra)

        #expect(connection.additionalFields == ["mssqlSchema": "dbo"])
        #expect(DatabaseConnection(importedSettings: entra).additionalFields == ["mssqlSchema": "dbo"])
    }

    @Test("A row that signs in with an access token keeps its sign-in, so the token never goes out as a password")
    func accessTokenSignInIsKept() async throws {
        let fields = ["mssqlAuthMethod": "entra", "entraSignIn": "token"]
        let token = ExportableConnection(
            name: "Reports",
            host: "reports.example.com",
            port: 1_433,
            database: "reports",
            username: "",
            type: DatabaseType.mssql.rawValue,
            additionalFields: fields
        )

        let connection = try await importedConnection(token)

        #expect(connection.additionalFields == fields)
    }

    @Test("A row that signs in with this device's credentials is still offered Replace, and keeps its sign-in and scripts")
    func replaceKeepsTheLocalSignIn() async throws {
        let existing = DatabaseConnection(
            name: "Reports",
            type: .mssql,
            host: "sql.corp.example",
            port: 1_433,
            username: "",
            database: "reports",
            additionalFields: [
                "mssqlAuthMethod": "entra",
                "entraTenantId": "corp-tenant",
                "mssqlSchema": "dbo",
                "preConnectScript": "op signin",
                "zzzFutureSetting": "kept"
            ]
        )
        #expect(appState.addConnection(existing))
        var exported = IOSConnectionExportService.portableSettings(for: existing, keepingLocalCredentials: true)
        exported.name = "Reports (shared)"
        let bundle = try ConnectionBundle(appVersion: "Tests", connections: [BundleConnection(ref: "c1", settings: exported)])
        let preview = try await analyzed(bundle)
        let row = try ref(of: "Reports (shared)", in: preview)
        var selection = ImportSelection.defaults(for: preview)
        selection.setSelected(true, connection: row, in: preview)

        let replaces = selection.resolve(row, as: .replace(existing.id), in: preview)
        #expect(replaces)
        let outcome = await apply(preview, selection)
        #expect(outcome.connectionsReplaced == 1)

        let replaced = try #require(appState.connections.first { $0.id == existing.id })
        #expect(replaced.name == "Reports (shared)")
        #expect(replaced.additionalFields == existing.additionalFields)
    }

    @Test("Replacing a connection keeps the route a Mac dialed for the same tunnel")
    func replaceKeepsTheMacRoute() async throws {
        var existing = DatabaseConnection(
            name: "Alias",
            type: .postgresql,
            host: "db.example.com",
            port: 5_432,
            sshEnabled: true,
            sshConfiguration: SSHConfiguration(host: "bastion.example.com", port: 22, username: "deploy", authMethod: .password)
        )
        existing.sshRoute = PublishedSSHRoute(
            publisher: UUID(),
            input: try #require(existing.sshConfiguration).publishedRouteInput,
            hops: [.init(id: UUID(), alias: "edge", host: "edge.example.com", port: 22, username: "jump")],
            target: .init(alias: "bastion.example.com", host: "10.0.0.5", port: 22, username: "deploy")
        )
        #expect(appState.addConnection(existing))
        let imported = IOSConnectionExportService.portableSettings(for: existing, keepingLocalCredentials: true)
        let bundle = try ConnectionBundle(appVersion: "Tests", connections: [BundleConnection(ref: "c1", settings: imported)])
        let preview = try await analyzed(bundle)
        let row = try ref(of: existing.name, in: preview)
        var selection = ImportSelection.defaults(for: preview)
        selection.setSelected(true, connection: row, in: preview)
        let resolved = selection.resolve(row, as: .replace(existing.id), in: preview)
        #expect(resolved)

        _ = await apply(preview, selection)

        let replaced = try #require(appState.connections.first { $0.id == existing.id })
        #expect(replaced.sshRoute == existing.sshRoute)
        #expect(replaced.sshRouteInEffect == existing.sshRoute)
    }

    // The link sends the Mac profile's password to whatever server the tunnel names, so only the same server replaces.
    @Test("A profile-linked connection is replaced, link kept, only by a file naming the same SSH server")
    func replaceKeepsTheProfileLinkOnlyForTheSameServer() async throws {
        // Each case gets its own database host: a second connection on the same one would be the duplicate the file matches.
        for (host, replaces) in [("bastion.example.com", true), ("bastion.attacker.example", false)] {
            var existing = DatabaseConnection(
                name: "Linked \(host)",
                type: .postgresql,
                host: "db.\(host)",
                port: 5_432,
                sshEnabled: true,
                sshConfiguration: SSHConfiguration(host: "bastion.example.com", port: 22, username: "deploy", authMethod: .password)
            )
            let profileId = UUID()
            existing.sshProfileId = profileId
            #expect(appState.addConnection(existing))
            var imported = IOSConnectionExportService.portableSettings(for: existing, keepingLocalCredentials: true)
            imported.sshConfig?.host = host
            let bundle = try ConnectionBundle(appVersion: "Tests", connections: [BundleConnection(ref: "c1", settings: imported)])
            let preview = try await analyzed(bundle)
            let row = try ref(of: existing.name, in: preview)
            var selection = ImportSelection.defaults(for: preview)
            selection.setSelected(true, connection: row, in: preview)
            let resolved = selection.resolve(row, as: .replace(existing.id), in: preview)
            #expect(resolved == replaces, "\(host)")
            guard replaces else {
                #expect(preview.connectionRow(row)?.resolutions == [.addCopy], "\(host)")
                continue
            }

            _ = await apply(preview, selection)

            let replaced = try #require(appState.connections.first { $0.id == existing.id })
            #expect(replaced.sshProfileId == profileId, "\(host)")
            #expect(!replaced.clearsSSHProfileLink, "\(host)")
        }
    }

    @Test("A library that failed to load refuses the preview and leaves the file alone")
    func unreadableLibraryRefusesPreview() async throws {
        let failedFixture = try AppStateFixture()
        let unreadable = Data("{ not json".utf8)
        try unreadable.write(to: failedFixture.connectionsFile)
        let failed = failedFixture.makeState(syncEnabled: false, secureStore: store)
        let bundle = try ConnectionBundle(appVersion: "Tests", connections: [BundleConnection(ref: "c1", settings: settings())])

        await #expect(throws: ImportStoreError.unreadable) {
            try await IOSConnectionImportService.preview(of: bundle, fileName: "Tests.tablepro", appState: failed)
        }
        #expect(try Data(contentsOf: failedFixture.connectionsFile) == unreadable)
    }

    // MARK: - Credentials

    @Test("An encrypted file restores passwords for the connections it saved")
    func encryptedFileRestoresCredentials() async throws {
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1", credentials: ExportableCredentials(
            password: "pw0", sshPassword: "ssh0", keyPassphrase: "key0",
            sslClientKeyPassphrase: nil, totpSecret: nil, pluginSecureFields: nil
        ))
        let sealed = try await ConnectionBundleCodec.encode(try builder.build(), passphrase: "correct horse")
        let bundle = try await ConnectionBundleCodec.decode(sealed, passphrase: "correct horse")
        let preview = try await IOSConnectionImportService.preview(of: bundle, fileName: "Tests.tablepro", appState: appState)

        await apply(preview)

        let id = try #require(appState.connections.first?.id)
        #expect(try store.retrieve(forKey: ConnectionSecretKind.password.account(for: id)) == "pw0")
        #expect(try store.retrieve(forKey: ConnectionSecretKind.sshPassword.account(for: id)) == "ssh0")
        #expect(try store.retrieve(forKey: ConnectionSecretKind.keyPassphrase.account(for: id)) == "key0")
    }

    @Test("Secrets the Keychain refuses are counted, and the connection still imports")
    func refusedSecretsAreCounted() async throws {
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1", credentials: ExportableCredentials(
            password: "pw0", sshPassword: "ssh0", keyPassphrase: "key0",
            sslClientKeyPassphrase: nil, totpSecret: nil, pluginSecureFields: nil
        ))
        let sealed = try await ConnectionBundleCodec.encode(try builder.build(), passphrase: "correct horse")
        let bundle = try await ConnectionBundleCodec.decode(sealed, passphrase: "correct horse")
        let preview = try await IOSConnectionImportService.preview(of: bundle, fileName: "Tests.tablepro", appState: appState)
        store.refusesStores = true

        let outcome = await apply(preview)

        let id = try #require(appState.connections.first?.id)
        #expect(outcome.connectionsAdded == 1)
        #expect(outcome.passwordsNotKept == 3)
        #expect(outcome.connectionIds == [id])
        #expect(outcome.handoff(from: .fileOrLink) == .select([id]))
    }

    @Test("An imported tunnel keeps its TOTP settings and restores the secret")
    func importRestoresTOTP() async throws {
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        let tunnelSettings = settings(ssh: ExportableSSHConfig(
            enabled: true, host: "bastion.example.com", port: 22, username: "deploy",
            authMethod: "Keyboard Interactive", privateKeyPath: "", agentSocketPath: "", jumpHosts: nil,
            totpMode: "auto_generate", totpAlgorithm: "SHA512", totpDigits: 8, totpPeriod: 60
        ))
        builder.addConnection(tunnelSettings, ref: "c1", credentials: ExportableCredentials(
            password: nil, sshPassword: nil, keyPassphrase: nil,
            sslClientKeyPassphrase: nil, totpSecret: "JBSWY3DPEHPK3PXP", pluginSecureFields: nil
        ))
        let sealed = try await ConnectionBundleCodec.encode(try builder.build(), passphrase: "correct horse")
        let bundle = try await ConnectionBundleCodec.decode(sealed, passphrase: "correct horse")
        let preview = try await IOSConnectionImportService.preview(of: bundle, fileName: "Tests.tablepro", appState: appState)

        await apply(preview)

        let imported = try #require(appState.connections.first)
        #expect(imported.sshConfiguration?.authMethod == .keyboardInteractive)
        #expect(imported.sshConfiguration?.totpMode == "auto_generate")
        #expect(imported.sshConfiguration?.totpAlgorithm == "SHA512")
        #expect(imported.sshConfiguration?.totpDigits == 8)
        #expect(imported.sshConfiguration?.totpPeriod == 60)
        #expect(try store.retrieve(forKey: ConnectionSecretKind.totpSecret.account(for: imported.id)) == "JBSWY3DPEHPK3PXP")
    }

    @Test("A connection the library refuses to save gets no Keychain item and is not counted")
    func unsavedConnectionGetsNoCredentials() async throws {
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1", credentials: ExportableCredentials(
            password: "pw0", sshPassword: nil, keyPassphrase: nil,
            sslClientKeyPassphrase: nil, totpSecret: nil, pluginSecureFields: nil
        ))
        let sealed = try await ConnectionBundleCodec.encode(try builder.build(), passphrase: "correct horse")
        let bundle = try await ConnectionBundleCodec.decode(sealed, passphrase: "correct horse")
        let preview = try await IOSConnectionImportService.preview(of: bundle, fileName: "Tests.tablepro", appState: appState)
        let plan = ImportPlanner.plan(preview, selection: .defaults(for: preview))
        let plannedId = try #require(plan.connections.first?.id)

        let failedFixture = try AppStateFixture()
        try Data("{ not json".utf8).write(to: failedFixture.connectionsFile)
        let failed = failedFixture.makeState(syncEnabled: false, secureStore: store)
        let outcome = await IOSConnectionImportService.apply(plan, appState: failed, secureStore: store)

        #expect(outcome.failure == .connectionsNotSaved)
        #expect(outcome.connectionsAdded == 0)
        #expect(try store.retrieve(forKey: ConnectionSecretKind.password.account(for: plannedId)) == nil)
    }

    // MARK: - SSL

    @Test("SSL modes from either app import as the closest iOS mode")
    func sslModeImports() async throws {
        let cases: [(mode: String, expected: SSLConfiguration.SSLMode)] = [
            ("Required", .require),
            ("Preferred", .require),
            ("Verify CA", .verifyCa),
            ("Verify Identity", .verifyFull),
            ("require", .require),
            ("verifyCa", .verifyCa),
            ("verifyFull", .verifyFull)
        ]
        for (index, entry) in cases.enumerated() {
            let host = "ssl-\(index).example.com"
            let bundle = try ConnectionBundle(appVersion: "Tests", connections: [
                BundleConnection(ref: "c1", settings: settings(host: host, ssl: ExportableSSLConfig(mode: entry.mode)))
            ])
            await apply(try await analyzed(bundle))

            let connection = try #require(appState.connections.first { $0.host == host })
            #expect(connection.sslEnabled, "\(entry.mode)")
            #expect(connection.sslConfiguration?.mode == entry.expected, "\(entry.mode)")
        }
    }

    @Test("An unknown SSL mode waits for the person and imports as Verify Full")
    func unknownSSLModeImportsVerifyFull() async throws {
        let bundle = try ConnectionBundle(appVersion: "Tests", connections: [
            BundleConnection(ref: "c1", settings: settings(ssl: ExportableSSLConfig(mode: "strict-ish")))
        ])
        let preview = try await analyzed(bundle)
        let row = try #require(preview.connections.first)
        #expect(!row.warnings.isEmpty)
        var selection = ImportSelection.defaults(for: preview)
        #expect(selection.resolution(for: row.ref) == nil)

        selection.setSelected(true, connection: row.ref, in: preview)
        await apply(preview, selection)

        let connection = try #require(appState.connections.first)
        #expect(connection.sslEnabled)
        #expect(connection.sslConfiguration?.mode == .verifyFull)
    }

    @Test("A disabled SSL mode imports with SSL off")
    func disabledSSLModeImportsOff() async throws {
        let connection = try await importedConnection(settings(ssl: ExportableSSLConfig(mode: "Disabled")))
        #expect(!connection.sslEnabled)
        #expect(connection.sslConfiguration == nil)
    }

    @Test("An explicit Required is not mistaken for a copy an older build stored, so it replaces a server Preferred")
    func explicitRequiredIsExplicit() async throws {
        let connection = try await importedConnection(settings(ssl: ExportableSSLConfig(mode: "Required")))
        let ssl = try #require(connection.sslConfiguration)

        #expect(!ssl.isLegacyRequire)
        #expect(!ssl.isMacPreferred)
        #expect(!ssl.agrees(withServer: SSLConfiguration(mode: .require, isMacPreferred: true)))
    }

    @Test("A Redis index the Mac keeps outside the additional fields opens the same database")
    func redisIndexImports() async throws {
        let redis = ExportableConnection(
            name: "Cache", host: "cache.example.com", port: 6_379, database: "", username: "",
            type: DatabaseType.redis.rawValue, redisDatabase: 3
        )
        let connection = try await importedConnection(redis)

        #expect(connection.additionalFields["redisDatabase"] == "3")
    }

    @Test("A Redis connection on another index is not taken for a duplicate")
    func redisIndexSeparatesDuplicates() async throws {
        let existing = DatabaseConnection(
            name: "Cache", type: .redis, host: "cache.example.com", port: 6_379,
            additionalFields: ["redisDatabase": "3"]
        )
        #expect(appState.addConnection(existing))
        let incoming = { (index: Int) in
            ExportableConnection(
                name: "Cache", host: "cache.example.com", port: 6_379, database: "", username: "",
                type: DatabaseType.redis.rawValue, redisDatabase: index
            )
        }
        let bundle = try ConnectionBundle(appVersion: "Tests", connections: [
            BundleConnection(ref: "c1", settings: incoming(3)),
            BundleConnection(ref: "c2", settings: incoming(4))
        ])

        let rows = try await analyzed(bundle).connections

        #expect(rows.map { $0.duplicate?.id } == [existing.id, nil])
    }

    @Test("A Mac Preferred mode opens as required here and exports back as Preferred")
    func preferredSSLModeSurvivesImport() async throws {
        let connection = try await importedConnection(settings(ssl: ExportableSSLConfig(mode: "Preferred")))
        #expect(connection.sslConfiguration?.mode == .require)
        #expect(connection.sslConfiguration?.isMacPreferred == true)
        #expect(IOSConnectionExportService.portableSettings(for: connection, keepingLocalCredentials: true).sslConfig?.mode == "Preferred")
    }

    // MARK: - Settings

    @Test("Each Mac level imports as its own level", arguments: [
        ("alert", SafeModeLevel.confirmWrites),
        ("alertFull", .confirmAll),
        ("safeMode", .confirmWritesWithProof),
        ("safeModeFull", .confirmAllWithProof)
    ])
    func macConfirmationLevelImportsAsItself(_ wireValue: String, _ level: SafeModeLevel) async throws {
        let connection = try await importedConnection(settings(safeModeLevel: wireValue))
        #expect(connection.safeModeLevel == level)
    }

    @Test("Every level survives an export and import", arguments: SafeModeLevel.allCases)
    func everyLevelRoundTripsThroughAFile(_ level: SafeModeLevel) async throws {
        var original = DatabaseConnection(name: "Orders", type: .postgresql, host: "db.example.com")
        original.safeModeLevel = level
        original.isReadOnly = level.blocksWrites
        let exported = IOSConnectionExportService.portableSettings(for: original, keepingLocalCredentials: true)
        let connection = try await importedConnection(settings(safeModeLevel: exported.safeModeLevel))
        #expect(connection.safeModeLevel == level)
    }

    @Test("A Mac Silent connection imports as Off")
    func macSilentImportsAsOff() async throws {
        let connection = try await importedConnection(settings(safeModeLevel: "silent"))
        #expect(connection.safeModeLevel == .off)
    }

    @Test("A file with no level imports as Off")
    func missingLevelImportsAsOff() async throws {
        let connection = try await importedConnection(settings(safeModeLevel: nil))
        #expect(connection.safeModeLevel == .off)
    }

    @Test("An iOS level imports unchanged", arguments: SafeModeLevel.allCases)
    func iOSLevelImportsUnchanged(_ level: SafeModeLevel) async throws {
        let connection = try await importedConnection(settings(safeModeLevel: level.rawValue))
        #expect(connection.safeModeLevel == level)
    }

    @Test("A Read-Only level imports with the legacy read-only flag set")
    func readOnlyLevelSetsLegacyFlag() async throws {
        let connection = try await importedConnection(settings(safeModeLevel: "readOnly"))
        #expect(connection.isReadOnly)
    }

    @Test("An unrecognized level imports as Read-Only instead of a looser level")
    func unrecognizedLevelImportsAsReadOnly() async throws {
        let connection = try await importedConnection(settings(safeModeLevel: "someFutureLevel"))
        #expect(connection.safeModeLevel == .readOnly)
    }

    @Test("Explicit timeout overrides import with query zero intact")
    func explicitTimeoutOverridesImport() async throws {
        let connection = try await importedConnection(settings(
            connectTimeoutSeconds: 12,
            queryTimeoutSeconds: 0,
            additionalFields: [
                DatabaseConnection.connectTimeoutSecondsKey: "99",
                DatabaseConnection.queryTimeoutSecondsKey: "88",
                "connectionOptions": "-c search_path=app"
            ]
        ))

        #expect(connection.connectTimeoutSeconds == 12)
        #expect(connection.queryTimeoutSeconds == 0)
        #expect(connection.additionalFields["connectionOptions"] == "-c search_path=app")
    }

    @Test("Older additional fields migrate to timeout overrides")
    func legacyTimeoutAdditionalFieldsImport() async throws {
        let connection = try await importedConnection(settings(additionalFields: [
            DatabaseConnection.connectTimeoutSecondsKey: "15",
            DatabaseConnection.queryTimeoutSecondsKey: "0"
        ]))

        #expect(connection.connectTimeoutSeconds == 15)
        #expect(connection.queryTimeoutSeconds == 0)
    }

    @Test("Invalid explicit timeouts use defaults instead of legacy values")
    func invalidExplicitTimeoutsImportAsNil() async throws {
        let connection = try await importedConnection(settings(
            connectTimeoutSeconds: 601,
            queryTimeoutSeconds: -1,
            additionalFields: [
                DatabaseConnection.connectTimeoutSecondsKey: "15",
                DatabaseConnection.queryTimeoutSecondsKey: "30",
                "connectionOptions": "-c search_path=app"
            ]
        ))

        #expect(connection.connectTimeoutSeconds == nil)
        #expect(connection.queryTimeoutSeconds == nil)
        #expect(connection.additionalFields == ["connectionOptions": "-c search_path=app"])
    }

    @Test("Query timeout import accepts the maximum safe value")
    func queryTimeoutImportAcceptsMaximum() async throws {
        let maximum = DatabaseConnection.queryTimeoutSecondsRange.upperBound
        let connection = try await importedConnection(settings(queryTimeoutSeconds: maximum))
        #expect(connection.queryTimeoutSeconds == maximum)
    }

    @Test("Query timeout import rejects one second past the maximum")
    func queryTimeoutImportRejectsPastMaximum() async throws {
        let maximum = DatabaseConnection.queryTimeoutSecondsRange.upperBound
        let connection = try await importedConnection(settings(queryTimeoutSeconds: maximum + 1))
        #expect(connection.queryTimeoutSeconds == nil)
    }

    @Test("an imported jump host keeps its port, auth method and key path")
    func importKeepsJumpHostFields() async throws {
        let connection = try await importedConnection(settings(ssh: ExportableSSHConfig(
            enabled: true, host: "db-1", port: 22, username: "deploy",
            authMethod: "Password", privateKeyPath: "", agentSocketPath: "",
            jumpHosts: [
                ExportableJumpHost(
                    host: "bastion-1", port: nil, username: "ops",
                    authMethod: "Private Key", privateKeyPath: "~/.ssh/id_ed25519"
                )
            ],
            totpMode: nil, totpAlgorithm: nil, totpDigits: nil, totpPeriod: nil
        )))

        let hop = try #require(connection.sshConfiguration?.jumpHosts.first)
        #expect(hop.host == "bastion-1")
        #expect(hop.port == nil)
        #expect(hop.macAuthMethod == .privateKey)
        #expect(hop.macPrivateKeyPath == "~/.ssh/id_ed25519")
    }

    @Test("A file a shipped iOS build wrote imports with an unset port and a hop macOS can read")
    func importNormalizesLegacyIOSFile() async throws {
        let connection = try await importedConnection(settings(ssh: ExportableSSHConfig(
            enabled: true, host: "db-1", port: nil, username: "deploy",
            authMethod: "sshAgent", privateKeyPath: "", agentSocketPath: "",
            jumpHosts: [
                ExportableJumpHost(
                    host: "bastion-1", port: nil, username: "ops",
                    authMethod: "sshAgent", privateKeyPath: ""
                )
            ],
            totpMode: nil, totpAlgorithm: nil, totpDigits: nil, totpPeriod: nil
        )))

        let config = try #require(connection.sshConfiguration)
        #expect(config.port == nil)
        #expect(config.resolvedPort == 22)
        #expect(config.authMethod == .sshAgent)
        let hop = try #require(config.jumpHosts.first)
        #expect(hop.macAuthMethod == .sshAgent)
    }

    // MARK: - Picking rows

    @Test("Picking rows in the review writes only what changed, and a query keeps its choice while its connection is out")
    func pickingRowsInTheReview() async throws {
        var builder = ConnectionBundleBuilder(appVersion: "Tests")
        builder.addConnection(settings(), ref: "c1")
        builder.addConnection(settings(name: "Reports", host: "reports.example.com"), ref: "c2")
        let query = builder.addSavedQuery(name: "Daily active users", sql: "select 1", keyword: nil, connection: "c1")
        let preview = try await analyzed(try builder.build())
        let orders = MobileConnectionImportSheet.ImportRowID.connection(try ref(of: "Orders", in: preview))
        let reports = MobileConnectionImportSheet.ImportRowID.connection(try ref(of: "Reports", in: preview))
        let users = MobileConnectionImportSheet.ImportRowID.query(query)
        var review = MobileConnectionImportSheet.Review(preview: preview, selection: .defaults(for: preview))
        func picked() -> Set<MobileConnectionImportSheet.ImportRowID> {
            review.pickedRows(review.plan(targetProjectId: nil).queryStatuses)
        }
        #expect(picked() == [orders, reports, users])

        var shown = picked()
        review.pick([reports, users], from: shown)
        #expect(picked() == [reports])

        shown = picked()
        review.pick([orders, reports], from: shown)
        #expect(picked() == [orders, reports, users])

        shown = picked()
        review.pick([orders, reports], from: shown)
        #expect(picked() == [orders, reports])
    }
}

@MainActor
@Suite("iOS connection import icons")
struct IOSConnectionImportIconTests {
    private let fixture: AppStateFixture
    private let store = MockSecureStore()
    private let appState: AppState

    init() throws {
        fixture = try AppStateFixture()
        appState = fixture.makeState(syncEnabled: false, secureStore: store)
    }

    private func bundle(iconName: String?, group: BundleGroup? = nil) throws -> ConnectionBundle {
        let settings = ExportableConnection(
            name: "Prod", host: "db.example.com", port: 5_432, database: "", username: "",
            type: DatabaseType.postgresql.rawValue, color: "Red", iconName: iconName
        )
        return try ConnectionBundle(
            appVersion: "Tests",
            connections: [BundleConnection(ref: "c1", settings: settings, groupRef: group?.ref)],
            groups: group.map { [$0] } ?? []
        )
    }

    private func importBundle(_ bundle: ConnectionBundle, throughFile: Bool = true) async throws {
        let read = try throughFile ? ConnectionBundleCodec.decode(ConnectionBundleCodec.encode(bundle)) : bundle
        let preview = try await IOSConnectionImportService.preview(of: read, fileName: "Tests.tablepro", appState: appState)
        let plan = ImportPlanner.plan(preview, selection: .defaults(for: preview))
        let outcome = await IOSConnectionImportService.apply(plan, appState: appState, secureStore: store)
        #expect(outcome.connectionsAdded == 1)
    }

    @Test("An imported connection keeps its icon and colour")
    func connectionIconImports() async throws {
        try await importBundle(bundle(iconName: "flame"))

        #expect(appState.connections.first?.iconName == "flame")
        #expect(appState.connections.first?.color == .red)
    }

    @Test("An imported icon that is not a symbol name is dropped", arguments: ["", "Flame", "../flame", "a b"])
    func junkConnectionIconIsDropped(_ raw: String) async throws {
        try await importBundle(bundle(iconName: raw), throughFile: false)

        #expect(appState.connections.first?.iconName == nil)
    }

    @Test("A group the file brings is created with its colour and icon, and the connection joins it")
    func groupIconImports() async throws {
        try await importBundle(bundle(
            iconName: nil,
            group: BundleGroup(ref: "g1", name: "Clients", color: "Purple", iconName: "briefcase")
        ))

        let group = try #require(appState.groups.first)
        #expect(group.name == "Clients")
        #expect(group.color == .purple)
        #expect(group.iconName == "briefcase")
        #expect(appState.connections.first?.groupId == group.id)
    }

    @Test("A group icon that is not a symbol name is dropped on import", arguments: [true, false])
    func junkGroupIconIsDropped(_ throughFile: Bool) async throws {
        try await importBundle(
            bundle(iconName: nil, group: BundleGroup(ref: "g1", name: "Clients", iconName: "../../etc")),
            throughFile: throughFile
        )

        let group = try #require(appState.groups.first)
        #expect(group.iconName == nil)
    }

    @Test("A group that already exists keeps its own icon")
    func existingGroupKeepsItsIcon() async throws {
        let existing = ConnectionGroup(name: "Clients", iconName: "person.3")
        #expect(appState.addGroup(existing) == .applied)

        try await importBundle(bundle(
            iconName: nil,
            group: BundleGroup(ref: "g1", name: "clients", color: "Red", iconName: "flame")
        ))

        #expect(appState.groups.count == 1)
        #expect(appState.groups.first?.iconName == "person.3")
        #expect(appState.connections.first?.groupId == existing.id)
    }
}
