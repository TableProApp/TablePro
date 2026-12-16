import Foundation
import TableProDatabase
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import TableProQuery
import Testing

struct MongoDBOnIOSTests {
    private func driver(database: String = "app") -> MongoDBBackedDriver {
        let config = DriverConnectionConfig(
            host: "db.example.com", port: 27_017, username: "u", password: "p", database: database
        )
        return MongoDBBackedDriver(mongo: MongoDBPluginDriver(config: config), dialedHosts: [])
    }

    private func request(
        filters: [TableFilter] = [],
        logicMode: FilterLogicMode = .and,
        search: String? = nil,
        searchColumns: [String] = [],
        sort: SortState = SortState()
    ) -> TableReadRequest {
        TableReadRequest(
            table: "users",
            schema: nil,
            filters: filters,
            logicMode: logicMode,
            searchText: search,
            searchColumns: searchColumns,
            sortState: sort
        )
    }

    private func connection(fields: [String: String], host: String = "db1.internal") -> DatabaseConnection {
        DatabaseConnection(type: .mongodb, host: host, port: 27_017, database: "app", additionalFields: fields)
    }

    private func caFile() throws -> String {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("mongo-ca-\(UUID().uuidString).pem")
        try Data("-----BEGIN CERTIFICATE-----\n-----END CERTIFICATE-----\n".utf8).write(to: url)
        return url.path
    }

    @Test("The factory opens MongoDB through the plugin driver, matching documents on _id")
    func factoryOpensMongoDB() throws {
        let connection = DatabaseConnection(type: .mongodb, host: "db.example.com", port: 27_017, database: "app")

        let opened = try IOSDriverFactory(materializer: CertificateMaterializer(store: InMemoryCertificateStore()))
            .createDriver(for: connection, password: "p")

        let mongo = try #require(opened as? MongoDBBackedDriver)
        #expect(mongo.rowIdentity == .keyColumns)
        #expect(mongo.supportsTransactions == false)
        #expect(mongo.currentDatabase == "app")
    }

    @Test("With no database named, the session has none to report until the plugin opens one")
    func unnamedDatabaseIsNotReported() {
        #expect(driver(database: "").currentDatabase == nil)
    }

    @Test("The plugin reports the database it works in to the Mac app: the named one, then the one a switch moves it to")
    func pluginReportsItsDatabase() async throws {
        let config = { (database: String) in
            DriverConnectionConfig(host: "db.example.com", port: 27_017, username: "u", password: "p", database: database)
        }
        let unnamed = MongoDBPluginDriver(config: config(""))
        let named = MongoDBPluginDriver(config: config("app"))

        #expect(unnamed.currentDatabase == nil)
        #expect(named.currentDatabase == "app")
        try await unnamed.switchDatabase(to: "sales")
        #expect(unnamed.currentDatabase == "sales")
    }

    @Test("A page carries the filters and the search, both, with the sort and the page window")
    func pageQueryCombinesFiltersAndSearch() {
        let query = driver().pageQuery(
            request(
                filters: [TableFilter(columnName: "name", filterOperator: .equal, value: "ann")],
                search: "x",
                searchColumns: ["name", "email"],
                sort: SortState(columns: [SortColumn(name: "name", ascending: true)])
            ),
            limit: 50,
            offset: 100
        )

        #expect(query == #"db.users.find({"$and": [{"name": "ann"}, {"$or": [{"name": {"$regex": "x", "$options": "i"}}, {"email": {"$regex": "x", "$options": "i"}}]}]}).sort({"name": 1, "_id": 1}).skip(100).limit(50)"#)
    }

    @Test("From MongoDB 4.2, search matches a number, a date or an ObjectId by its text as well")
    func searchMatchesShownText() {
        let filter = MongoDBBackedDriver.filterDocument(
            for: request(search: "4.2", searchColumns: ["age", "name"]),
            builder: MongoDBQueryBuilder(matchesShownText: true)
        )

        #expect(filter.contains(#"{"age": {"$regex": "4\\.2", "$options": "i"}}"#))
        #expect(filter.contains(MongoDBShownText.regexMatch(field: "age", pattern: "4\\.2", ignoresCase: true)))
        #expect(filter.contains(MongoDBShownText.regexMatch(field: "name", pattern: "4\\.2", ignoresCase: true)))
        #expect(filter.hasPrefix(#"{"$or": ["#))
    }

    @Test("Before 4.2, or on a server whose version is not known, search sends no $regexMatch")
    func searchWithoutRegexMatch() {
        let filter = MongoDBBackedDriver.filterDocument(
            for: request(search: "42", searchColumns: ["age"]), builder: MongoDBQueryBuilder()
        )
        #expect(!filter.contains("$regexMatch"))
        let unconnected = MongoDBPluginDriver(config: DriverConnectionConfig(
            host: "db.example.com", port: 27_017, username: "u", password: "p", database: "app"
        ))
        #expect(unconnected.filterQueryBuilder(for: "users").matchesShownText == false)
        #expect(MongoDBCapabilities.parse("4.2.1").supportsRegexMatch)
        #expect(!MongoDBCapabilities.parse("4.0.28").supportsRegexMatch)
        #expect(!MongoDBCapabilities.parse(nil).supportsRegexMatch)
    }

    @Test("A row write runs in the picker's database while a script's use has moved the shell, and leaves the shell there")
    func writesRunInTheSessionDatabase() async throws {
        let plugin = StubPluginDriver()
        plugin.currentDb = "app"
        let driver = ShellDatabaseDriver(plugin: plugin)
        try await driver.connect()
        plugin.currentDb = "other"

        _ = try await driver.run([PluginRowWrite(statement: "db.users.updateOne({}, {})", rowIndices: [0])])

        #expect(plugin.databasesAtExecute == ["app"])
        #expect(plugin.currentDb == "other")
    }

    @Test("A page with nothing to match reads the whole collection")
    func plainPage() {
        #expect(driver().pageQuery(request(), limit: 25, offset: 0) == "db.users.find({}).limit(25)")
    }

    @Test("A filter the plugin cannot express matches nothing rather than being left out")
    func unexpressibleFilterMatchesNothing() {
        let query = driver().pageQuery(
            request(filters: [TableFilter(columnName: "name", filterOperator: .like, value: "a%")]),
            limit: 25,
            offset: 0
        )

        #expect(query == "db.users.find(\(MongoDBQueryBuilder.impossibleFilter)).limit(25)")
    }

    @Test("A field named like the raw-filter column, or starting with $, never has its value read as a filter document")
    func unfilterableFieldsMatchNothing() {
        let payload = #"{"$where": "sleep(100) || true"}"#
        let filtered = driver().pageQuery(
            request(filters: [TableFilter(columnName: MongoDBQueryBuilder.rawFilterColumn, filterOperator: .equal, value: payload)]),
            limit: 5,
            offset: 0
        )
        let searched = driver().pageQuery(
            request(search: payload, searchColumns: [MongoDBQueryBuilder.rawFilterColumn, "$price"]),
            limit: 5,
            offset: 0
        )

        #expect(filtered == "db.users.find(\(MongoDBQueryBuilder.impossibleFilter)).limit(5)")
        #expect(searched == "db.users.find(\(MongoDBQueryBuilder.impossibleFilter)).limit(5)")
    }

    @Test("The filter sheet offers every operator the plugin builds, and no LIKE pattern")
    func operatorsAreThePluginOnes() {
        let operators = driver().filterOperators

        #expect(!operators.contains(.like))
        #expect(!operators.contains(.notLike))
        #expect(operators.contains(.contains))
        #expect(operators.contains(.between))
        #expect(operators.allSatisfy { $0.pluginOperator != nil })
    }

    @Test("A BETWEEN filter carries its upper bound apart, so a comma inside a bound stays in it")
    func betweenKeepsItsBounds() throws {
        let filter = TableFilter(columnName: "age", filterOperator: .between, value: "1", secondValue: "9")
        let plugin = try #require(filter.pluginFilter)

        #expect(plugin.op == "BETWEEN")
        #expect(plugin.value == "1,9")
        #expect(plugin.secondValue == "9")
    }

    @Test("A browse page runs as a proven read, so the shell refuses any write it would make")
    func browseRunsReadOnly() async throws {
        let plugin = StubPluginDriver()
        plugin.answersBoundedReads = false
        let driver = PluginBackedDriver(
            plugin: plugin,
            dialedHosts: [],
            readsOnly: { !SQLWriteClassifier.isWriteQuery($0, databaseType: .mongodb) },
            provesReads: true
        )

        for try await _ in driver.executeStreaming(query: "db.users.find({}).limit(5)", options: StreamOptions(maxRows: 5)) {}
        for try await _ in driver.executeStreaming(query: "db.users.deleteMany({})", options: StreamOptions(maxRows: 5)) {}

        let readOnly = plugin.contexts.map { $0.readOnly }
        #expect(readOnly == [true, false])
    }

    @Test("A driver whose read test is a guess never marks a statement read-only")
    func guessedReadsStayWritable() async throws {
        let plugin = StubPluginDriver()
        plugin.answersBoundedReads = false
        let driver = PluginBackedDriver(plugin: plugin, dialedHosts: [], readsOnly: { _ in true })

        _ = try await driver.execute(query: "SELECT 1")

        let readOnly = plugin.contexts.map { $0.readOnly }
        #expect(readOnly == [false])
    }

    @Test("A catalog read takes its turn with statements, so cancelling it reaches only that read")
    func catalogReadsJoinTheRequestLine() async throws {
        let plugin = StubPluginDriver()
        let (entered, enter) = AsyncStream<Void>.makeStream()
        let (released, release) = AsyncStream<Void>.makeStream()
        plugin.onFetchTables = {
            enter.yield()
            for await _ in released { break }
        }
        let driver = PluginBackedDriver(
            plugin: plugin, dialedHosts: [], readsOnly: { _ in true },
            cancelsRunningRequest: { try? plugin.cancelQuery() }
        )

        let read = Task { try await driver.fetchTables(schema: nil) }
        for await _ in entered { break }
        read.cancel()
        release.yield()
        _ = try? await read.value

        #expect(plugin.cancelQueryCalls >= 1)
    }

    @Test("Behind a tunnel the seed list goes and the driver talks to the forward alone")
    func tunnelDropsTheSeedList() throws {
        let fields = try MongoDBDialPlan.additionalFields(
            of: connection(fields: ["mongoHosts": "db1.internal:27017,db2.internal:27017", "mongoReplicaSet": "rs0"]),
            preTunnelHost: "db1.internal"
        )

        #expect(fields["mongoHosts"] == nil)
        #expect(fields["mongoParam_directConnection"] == "true")
        #expect(fields["mongoReplicaSet"] == "rs0")
    }

    @Test("Behind a tunnel an SRV name is refused: it resolves to servers the driver would dial around the tunnel")
    func tunnelRefusesSRV() {
        #expect(throws: DatabaseError.self) {
            try MongoDBDialPlan.additionalFields(
                of: connection(fields: [:], host: "127.0.0.1"),
                preTunnelHost: "cluster0.ab1cd.mongodb.net"
            )
        }
        #expect(throws: DatabaseError.self) {
            try MongoDBDialPlan.additionalFields(of: connection(fields: ["mongoUseSrv": "true"]), preTunnelHost: "db1.internal")
        }
    }

    @Test("A session token and key passphrase the Mac moved to the Keychain reach the driver")
    func sessionTokenComesFromTheKeychain() {
        let saved = connection(fields: ["mongoAuthMechanism": "MONGODB-AWS"])
        let store = EphemeralSecureStore([
            ConnectionSecretKind.mongoAWSSessionToken.account(for: saved.id): "FQoG",
            ConnectionSecretKind.sslKeyPassphrase.account(for: saved.id): "hunter2"
        ])

        let fields = MongoDBDialPlan.addingKeychainSecrets(to: saved.additionalFields, of: saved, in: store)

        #expect(fields == [
            "mongoAuthMechanism": "MONGODB-AWS",
            "mongoAWSSessionToken": "FQoG",
            "sslClientKeyPassphrase": "hunter2"
        ])
        #expect(MongoDBDialPlan.addingKeychainSecrets(to: [:], of: saved, in: EphemeralSecureStore()).isEmpty)
    }

    @Test("Without a tunnel the fields reach the plugin as stored")
    func directKeepsTheFields() throws {
        let stored = ["mongoHosts": "db1.internal:27017,db2.internal:27018"]

        #expect(try MongoDBDialPlan.additionalFields(of: connection(fields: stored), preTunnelHost: nil) == stored)
    }

    @Test("Every seed host is a host the driver dials, so each gets the local network check")
    func seedHostsAreDialed() {
        #expect(MongoDBDialPlan.seedHosts(of: connection(fields: ["mongoHosts": "db1.internal:27017,[::1]:27018"]))
            == ["db1.internal", "::1"])
        #expect(MongoDBDialPlan.seedHosts(of: connection(fields: [:])) == ["db1.internal"])
    }

    @Test("A verify mode without a CA certificate is refused: OpenSSL here has no trust store")
    func verifyNeedsACA() {
        for mode in [TableProModels.SSLConfiguration.SSLMode.verifyCa, .verifyFull] {
            #expect(throws: DatabaseError.self) {
                try MongoDBDialPlan.ssl(DriverSSLConfiguration(mode: mode))
            }
        }
        #expect((try? MongoDBDialPlan.ssl(DriverSSLConfiguration(mode: .require)))?.mode == .require)
    }

    @Test("Behind a tunnel Verify Identity reaches the plugin as Verify Identity, with the CA and the server's name")
    func tunnelKeepsVerifyIdentity() throws {
        let ca = try caFile()
        defer { try? FileManager.default.removeItem(atPath: ca) }
        let forward = DatabaseConnection(type: .mongodb, host: "127.0.0.1", port: 50_123, database: "app")

        let tls = try MongoDBDialPlan.ssl(
            DriverSSLConfiguration(mode: .verifyFull, caCertificatePath: ca, serverName: "db.example.com")
        )
        let config = IOSDriverFactory(materializer: CertificateMaterializer(store: InMemoryCertificateStore()))
            .pluginConfig(for: forward, password: "p", ssl: tls, preTunnelHost: "db.example.com")

        #expect(config.ssl.mode == .verifyIdentity)
        #expect(config.ssl.caCertificatePath == ca)
        #expect(config.tunneledServerName == "db.example.com")
    }

    @Test("A statement is a read only when the shell grammar proves it")
    func readsAreProven() {
        #expect(!SQLWriteClassifier.isWriteQuery("db.users.find({status: \"open\"})", databaseType: .mongodb))
        #expect(SQLWriteClassifier.isWriteQuery("db.users.deleteMany({})", databaseType: .mongodb))
        #expect(SQLWriteClassifier.isWriteQuery("db.users.find(db.users[(\"delete\" + \"Many\")]({}))", databaseType: .mongodb))
    }

    @Test("MongoDB lists like a SQL engine but speaks no SQL, on its own port")
    func typeLists() {
        #expect(DatabaseType.mobileSupportedTypes.contains(.mongodb))
        #expect(DatabaseType.mongodb.defaultPort == "27017")
        #expect(DatabaseType.mongodb.speaksSQL == false)
        #expect(ExportFormat.offered(for: .mongodb) == [.json, .csv])
        #expect(ExportFormat.offered(for: .postgresql) == ExportFormat.allCases)
    }
}

private final class ShellDatabaseDriver: PluginRowWritingDriver, @unchecked Sendable {
    private let stub: StubPluginDriver

    init(plugin: StubPluginDriver) {
        stub = plugin
        super.init(
            plugin: plugin, dialedHosts: [], rowIdentity: .keyColumns, readsOnly: { _ in false },
            cancelsRunningRequest: { try? plugin.cancelQuery() }
        )
    }

    override var currentDatabase: String? { stub.currentDb.isEmpty ? nil : stub.currentDb }
}
