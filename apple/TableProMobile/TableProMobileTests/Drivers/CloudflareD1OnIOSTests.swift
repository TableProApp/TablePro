import Foundation
import TableProDatabase
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import Testing

struct CloudflareD1OnIOSTests {
    private static let base = "/client/v4/accounts/acc123/d1/database"
    private static let appUUID = "8a1f3f6e-0c2d-4b7a-9e51-2f4c6d8b0a13"
    private static let archiveUUID = "5c9e2b71-3d4a-4f86-a0b2-7e1d9c3f5a64"

    // An account holding `app` and `archive`; every query answers `raw`.
    private func account(raw: String = D1Wire.rows([], "[]")) -> D1Stub.Script {
        D1Stub.Script { exchange in
            switch (exchange.method, exchange.path) {
            case ("GET", "\(Self.base)/app"), ("GET", "\(Self.base)/\(Self.appUUID)"):
                return D1Stub.Reply(body: D1Wire.database("app", uuid: Self.appUUID))
            case ("GET", "\(Self.base)/archive"), ("GET", "\(Self.base)/\(Self.archiveUUID)"):
                return D1Stub.Reply(body: D1Wire.database("archive", uuid: Self.archiveUUID))
            case ("POST", let path) where path.hasSuffix("/raw"):
                return D1Stub.Reply(body: raw)
            default:
                return D1Stub.Reply(status: 404, body: D1Wire.notFound)
            }
        }
    }

    private func plugin(
        database: String = "app",
        token: String = "token",
        accountId: String = "acc123",
        script: D1Stub.Script
    ) -> CloudflareD1PluginDriver {
        CloudflareD1PluginDriver(
            config: DriverConnectionConfig(
                host: "", port: 0, username: "", password: token, database: database,
                additionalFields: [CloudflareD1Plugin.accountIdFieldId: accountId]
            ),
            sessionConfiguration: script.configuration
        )
    }

    private func connection(database: String = "app") -> DatabaseConnection {
        DatabaseConnection(
            name: "Edge", type: .cloudflareD1, host: "", port: 0, database: database,
            additionalFields: [CloudflareD1Plugin.accountIdFieldId: "acc123"]
        )
    }

    private var connectContext: ErrorContext {
        ErrorContext(operation: "connect", databaseType: .cloudflareD1, host: "")
    }

    // MARK: - Factory

    // D1's plugin writes no rows of its own, so a row writer would fail every edit; an empty host would be probed for
    // Local Network permission.
    @Test("The factory opens D1 as a plain plugin driver, with no host to ask Local Network permission for")
    func factoryOpensD1() throws {
        let opened = try IOSDriverFactory().createDriver(for: connection(), password: "token")

        let driver = try #require(opened as? CloudflareD1BackedDriver)
        #expect(!(opened is any DriverRowWriting))
        #expect(driver.dialedHosts.isEmpty)
        #expect(driver.supportsTransactions == false)
        #expect(IOSDriverFactory.refusal(for: connection()) == nil)
        #expect(!IOSDriverFactory().opensCatalogConnections(for: connection()))
    }

    @Test("The factory hands the plugin the account, the token and the database the connection stores")
    func factoryCarriesTheConnection() async throws {
        let script = account()
        let factory = IOSDriverFactory(apiSessionConfiguration: { script.configuration })

        let driver = try factory.createDriver(for: connection(), password: "secret-token")
        try await driver.connect()

        let lookup = try #require(script.exchanges.first)
        #expect(lookup.method == "GET")
        #expect(lookup.path == "\(Self.base)/app")
        #expect(lookup.authorization == "Bearer secret-token")
        #expect(driver.currentDatabase == "app")
    }

    @Test("D1 is offered, opens here, takes rows from Shortcuts, and has no port")
    @MainActor
    func typeIsListed() {
        #expect(DatabaseType.mobileSupportedTypes.contains(.cloudflareD1))
        #expect(IOSDriverFactory.supportedTypeList.contains(.cloudflareD1))
        #expect(IntentDatabaseSession.supportsTabularInsert(.cloudflareD1))
        #expect(DatabaseType.cloudflareD1.mobileDisplayName == "Cloudflare D1")
        #expect(DatabaseType.cloudflareD1.defaultPort == "")
    }

    @Test("Each engine has the Mac's connection shape", arguments: [
        (DatabaseType.cloudflareD1, ConnectionMode.apiOnly),
        (.sqlite, .fileBased),
        (.duckdb, .fileBased),
        (.mysql, .network),
        (.clickhouse, .network)
    ])
    func connectionShape(type: DatabaseType, mode: ConnectionMode) {
        #expect(type.connectionMode == mode)
        #expect(type.isLocalFile == (mode == .fileBased))
    }

    // MARK: - Values

    // Before, every JSON shape but a number, a string or null read as NULL (measured), so a BLOB looked empty.
    @Test("Each value D1 sends keeps its value: bytes as bytes, a boolean as 1, any other JSON as its text")
    func valuesKeepTheirShape() async throws {
        let script = account(raw: D1Wire.rows(
            ["blob", "empty", "flag", "object", "big", "real", "text", "nothing"],
            #"[[[0,1,2,255],[],true,{"a":1},9007199254740991,2.5,"x",null]]"#
        ))
        let d1 = plugin(script: script)
        try await d1.connect()

        let result = try await d1.execute(query: "SELECT * FROM shapes")

        let expected: [[PluginCellValue]] = [[
            .bytes(Data([0, 1, 2, 255])), .bytes(Data()), "1", #"{"a":1}"#, "9007199254740991", "2.5", "x", .null
        ]]
        #expect(result.rows == expected)
    }

    // D1 sends 9007199254740993 as 9007199254740992, so two keys one apart read as the same row.
    @Test("A read with a number D1 may have rounded is sent again for its digits")
    func roundedIntegerIsReadAgain() async throws {
        let script = D1Stub.Script { exchange in
            guard exchange.method == "POST" else {
                return D1Stub.Reply(body: D1Wire.database("app", uuid: Self.appUUID))
            }
            let isSecond = exchange.sql?.contains("CAST(c0 AS TEXT)") == true
            let rows = isSecond
                ? #"[["9007199254740993","5",1e+18],["9007199254740992",null,0.5]]"#
                : "[[9007199254740992,5,1000000000000000000],[9007199254740992,null,0.5]]"
            return D1Stub.Reply(body: D1Wire.rows(["id", "n", "r"], rows))
        }
        let d1 = plugin(script: script)
        try await d1.connect()

        let result = try await d1.execute(query: "SELECT * FROM big ORDER BY id DESC; -- newest")

        #expect(result.columns == ["id", "n", "r"])
        #expect(result.rows.map { $0[0] } == ["9007199254740993", "9007199254740992"])
        #expect(result.rows.map { $0[1] } == ["5", .null])
        #expect(result.statusMessage == nil)
        #expect(script.sentSQL.count == 2)
        #expect(script.sentSQL.last?.contains("AS MATERIALIZED (SELECT * FROM big ORDER BY id DESC") == true)
    }

    @Test("A read whose numbers D1 keeps is sent once")
    func exactIntegerIsReadOnce() async throws {
        let script = account(raw: D1Wire.rows(["id"], "[[9007199254740991]]"))
        let d1 = plugin(script: script)
        try await d1.connect()

        let result = try await d1.execute(query: "SELECT id FROM big")

        #expect(result.rows == [["9007199254740991"]])
        #expect(script.sentSQL == ["SELECT id FROM big"])
    }

    @Test("A write that returns a rounded number runs once and says how to see the number whole")
    func roundedReturningRunsOnce() async throws {
        let script = account(raw: D1Wire.rows(["id"], "[[9007199254740992]]"))
        let d1 = plugin(script: script)
        try await d1.connect()

        let result = try await d1.execute(query: "INSERT INTO big VALUES (1) RETURNING id")

        #expect(script.sentSQL.count == 1)
        #expect(result.rows == [["≈9007199254740992"]])
        #expect(result.statusMessage?.contains("CAST(id AS TEXT)") == true)
    }

    // A `SELECT` from `pragma_optimize` answers `"changed_db": true` (measured).
    @Test("A SELECT that changed the database, or ran beside another statement, is not sent again")
    func changingSelectRunsOnce() async throws {
        let changed = D1Wire.rows(["id"], "[[9007199254740992]]", changedDb: true)
        let plain = #"{"results":{"columns":["id"],"rows":[[9007199254740992]]},"meta":{"changed_db":false},"success":true}"#
        let several = #"{"result":[\#(plain),\#(plain)],"success":true,"errors":[],"messages":[]}"#
        for answer in [changed, several] {
            let script = account(raw: answer)
            let d1 = plugin(script: script)
            try await d1.connect()

            let result = try await d1.execute(query: "SELECT id FROM big")

            #expect(script.sentSQL == ["SELECT id FROM big"])
            #expect(result.rows == [["≈9007199254740992"]])
        }
    }

    @Test("An export stops rather than write a rounded number")
    func exportRefusesRoundedNumbers() async throws {
        let script = account(raw: D1Wire.rows(["id"], "[[9007199254740992]]", changedDb: true))
        let d1 = plugin(script: script)
        try await d1.connect()

        await #expect(throws: (any Error).self) {
            for try await _ in d1.streamRows(query: "SELECT id FROM big") {}
        }
    }

    @Test("When the second read is refused, the rounded numbers are shown as rounded")
    func refusedSecondReadMarksTheNumbers() async throws {
        let script = D1Stub.Script { exchange in
            guard exchange.method == "POST" else {
                return D1Stub.Reply(body: D1Wire.database("app", uuid: Self.appUUID))
            }
            guard exchange.sql?.contains("tablepro_read") != true else {
                return D1Stub.Reply(status: 400, body: #"{"result":[],"success":false,"errors":[{"code":7500,"message":"too long"}]}"#)
            }
            return D1Stub.Reply(body: D1Wire.rows(["id", "n"], "[[9007199254740992,5]]"))
        }
        let d1 = plugin(script: script)
        try await d1.connect()

        let result = try await d1.execute(query: "SELECT id, n FROM big")

        #expect(result.rows == [["≈9007199254740992", "5"]])
        #expect(result.statusMessage != nil)
    }

    @Test("A second read that gets no answer in time keeps the rows of the first")
    func lostSecondReadKeepsTheRows() async throws {
        let script = D1Stub.Script { exchange in
            guard exchange.method == "POST" else {
                return D1Stub.Reply(body: D1Wire.database("app", uuid: Self.appUUID))
            }
            guard exchange.sql?.contains("tablepro_read") != true else {
                return D1Stub.Reply(body: "", failure: .timedOut)
            }
            return D1Stub.Reply(body: D1Wire.rows(["id"], "[[9007199254740992]]"))
        }
        let d1 = plugin(script: script)
        try await d1.connect()

        let result = try await d1.execute(query: "SELECT id FROM big")

        #expect(result.rows == [["≈9007199254740992"]])
    }

    // MARK: - Rounded numbers in a write

    @Test("A write that carries a number shown as rounded is refused before it is sent", arguments: [
        ("UPDATE big SET t = ? WHERE id = ?", ["x", "≈9007199254740992"]),
        ("INSERT INTO big (id) VALUES (?)", ["≈-9007199254740992"]),
        ("INSERT INTO big (id) VALUES (?)", ["≈9.223372036854776e+18"]),
        ("WITH a AS (SELECT 1) DELETE FROM big WHERE id = ?", ["≈9007199254740992"]),
        ("DELETE FROM big WHERE id IN (1, '≈9007199254740992')", []),
        ("SELECT 1; REPLACE INTO big VALUES ('≈9007199254740992')", []),
    ] as [(String, [String])])
    func roundedNumberIsNotWritten(sql: String, values: [String]) async throws {
        let script = account()
        let d1 = plugin(script: script)
        try await d1.connect()

        await #expect(throws: (any Error).self) {
            try await d1.executeParameterized(query: sql, parameters: values.map { .text($0) })
        }
        if values.isEmpty {
            await #expect(throws: (any Error).self) { try await d1.executeBatch(queries: ["SELECT 1", sql]) }
        }

        #expect(script.sentSQL.isEmpty)
    }

    @Test("A text that only holds the sign is saved, and a read may look for a rounded number", arguments: [
        ("INSERT INTO notes VALUES (?)", ["≈5"]),
        ("INSERT INTO notes VALUES (?)", ["≈ 9007199254740992"]),
        ("INSERT INTO notes VALUES (?)", ["about ≈9007199254740992"]),
        ("INSERT INTO notes VALUES (?)", ["≈9007199254740992 rows"]),
        ("INSERT INTO notes VALUES (?)", ["≈09007199254740992"]),
        ("INSERT INTO notes VALUES ('it''s ≈9007199254740992')", []),
        ("SELECT * FROM notes WHERE t = ?", ["≈9007199254740992"]),
        ("SELECT * FROM notes WHERE t = '≈9007199254740992'", []),
    ] as [(String, [String])])
    func textWithTheSignIsSent(sql: String, values: [String]) async throws {
        let script = account(raw: D1Wire.rows(["id"], "[[1]]"))
        let d1 = plugin(script: script)
        try await d1.connect()

        _ = try await d1.executeParameterized(query: sql, parameters: values.map { .text($0) })

        #expect(script.sentSQL.first?.hasPrefix(sql) == true)
    }

    // MARK: - Table pages

    private func pagedTable(_ name: String, isTable: Bool = true) -> D1Stub.Script {
        D1Stub.Script { exchange in
            guard exchange.method == "POST", let sql = exchange.sql else {
                return D1Stub.Reply(body: D1Wire.database("app", uuid: Self.appUUID))
            }
            if sql.contains("pragma_table_xinfo") {
                let definition = isTable ? #""CREATE TABLE t (id INTEGER PRIMARY KEY, t TEXT, n NUMERIC AS (id * 2))""# : "null"
                let hidden = isTable ? 2 : 0
                return D1Stub.Reply(body: D1Wire.rows(
                    ["cid", "name", "type", "notnull", "dflt_value", "pk", "hidden", "definition"],
                    """
                    [[0,"id","INTEGER",1,null,1,0,\(definition)],[1,"t","TEXT",0,null,0,0,\(definition)],
                    [2,"n","NUMERIC",0,null,0,\(hidden),\(definition)]]
                    """
                ))
            }
            if sql.contains("\"gone\"") || sql.contains("tablepro_digits") && name == "renamed" {
                return D1Stub.Reply(
                    status: 400,
                    body: #"{"result":[],"success":false,"errors":[{"code":7500,"message":"no such column: renamed.n"}]}"#
                )
            }
            guard sql.contains("tablepro_digits") else {
                return D1Stub.Reply(body: D1Wire.rows(["id", "t", "n"], #"[[1,"a",100000000000000000]]"#))
            }
            return D1Stub.Reply(body: D1Wire.rows(
                ["id", "t", "n", "tablepro_digits_0", "tablepro_digits_1"],
                #"[[9007199254740992,"a",100000000000000000,"9007199254740993",null],[1,"b",2,null,null]]"#
            ))
        }
    }

    @Test("A table page reads its large integers whole in one request", arguments: ["*", #""id", "t", "n""#])
    func tablePageIsOneRead(selected: String) async throws {
        let script = pagedTable("paged")
        let d1 = plugin(script: script)
        try await d1.connect()
        _ = try await d1.fetchColumns(table: "paged", schema: nil)
        let before = script.sentSQL.count

        let result = try await d1.execute(query: #"SELECT \#(selected) FROM "paged" ORDER BY "id" LIMIT 200 OFFSET 0"#)

        #expect(script.sentSQL.count == before + 1)
        #expect(result.columns == ["id", "t", "n"])
        #expect(result.rows == [["9007199254740993", "a", "100000000000000000"], ["1", "b", "2"]])
        #expect(result.statusMessage == nil)
        #expect(script.sentSQL.last?.hasSuffix(#" FROM "paged" ORDER BY "id" LIMIT 200 OFFSET 0"#) == true)
        #expect(script.sentSQL.last?.contains(#""paged"."t""#) == false)
    }

    @Test("A table's generated columns are listed with their expression")
    func generatedColumnIsListed() async throws {
        let d1 = plugin(script: pagedTable("generated"))
        try await d1.connect()

        let columns = try await d1.fetchColumns(table: "generated", schema: nil)

        #expect(columns.map(\.name) == ["id", "t", "n"])
        #expect(columns.map(\.isGenerated) == [false, false, true])
        #expect(columns.last?.generationExpression == "id * 2")
        #expect(columns.last?.generationKind == .virtual)
    }

    @Test("A table that changed since its columns were read is read as written")
    func changedTableIsReadAsWritten() async throws {
        let script = pagedTable("renamed")
        let d1 = plugin(script: script)
        try await d1.connect()
        _ = try await d1.fetchColumns(table: "renamed", schema: nil)

        let page = #"SELECT * FROM "renamed" LIMIT 200 OFFSET 0"#
        _ = try await d1.execute(query: page)
        let before = script.sentSQL.count
        _ = try await d1.execute(query: page)

        #expect(script.sentSQL[before...].first == page)
    }

    @Test("A filter with a mistake in it leaves the next page at one request")
    func refusedFilterKeepsTheColumns() async throws {
        let script = pagedTable("filtered")
        let d1 = plugin(script: script)
        try await d1.connect()
        _ = try await d1.fetchColumns(table: "filtered", schema: nil)
        await #expect(throws: (any Error).self) {
            try await d1.execute(query: #"SELECT * FROM "filtered" WHERE "gone" = 1 LIMIT 200 OFFSET 0"#)
        }
        let before = script.sentSQL.count

        _ = try await d1.execute(query: #"SELECT * FROM "filtered" LIMIT 200 OFFSET 0"#)

        #expect(script.sentSQL.count == before + 1)
        #expect(script.sentSQL.last?.contains("tablepro_digits") == true)
    }

    // A page names each column up to four times, and SQLite computes a view's expression each time.
    @Test("A view's page is sent as written")
    func viewPageIsSentAsWritten() async throws {
        let script = pagedTable("computed", isTable: false)
        let d1 = plugin(script: script)
        try await d1.connect()
        let columns = try await d1.fetchColumns(table: "computed", schema: nil)
        let page = #"SELECT * FROM "computed" LIMIT 200 OFFSET 0"#

        _ = try await d1.execute(query: page)

        #expect(columns.map(\.name) == ["id", "t", "n"])
        #expect(script.sentSQL.dropFirst().first == page)
    }

    // MARK: - Writes

    @Test("A write counts the rows it changed itself, not those of its triggers")
    func writeCountsItsOwnRows() async throws {
        let script = D1Stub.Script { exchange in
            guard exchange.method == "POST" else {
                return D1Stub.Reply(body: D1Wire.database("app", uuid: Self.appUUID))
            }
            return D1Stub.Reply(body: #"""
                {"result":[{"results":{"columns":[],"rows":[]},"meta":{"changes":3},"success":true},
                {"results":{"columns":["changes()"],"rows":[[1]]},"meta":{"changes":0},"success":true}],
                "success":true,"errors":[],"messages":[]}
                """#)
        }
        let d1 = plugin(script: script)
        try await d1.connect()

        let result = try await d1.executeParameterized(query: "UPDATE t SET a = ? WHERE id = ?", parameters: ["x", "1"])

        #expect(result.rowsAffected == 1)
        #expect(script.sentSQL == ["UPDATE t SET a = ? WHERE id = ?; SELECT changes()"])
    }

    @Test("A SQL error reads as SQLite wrote it", arguments: [
        ("no such table: t: SQLITE_ERROR", "no such table: t"),
        (
            "UNIQUE constraint failed: t.id: SQLITE_CONSTRAINT (extended: SQLITE_CONSTRAINT_PRIMARYKEY)",
            "UNIQUE constraint failed: t.id"
        ),
        ("no such column: SQLITE_x", "no such column: SQLITE_x"),
        ("no entry in /accounts/ may change: SQLITE_CONSTRAINT", "no entry in /accounts/ may change"),
    ])
    func errorLosesItsResultCode(sent: String, shown: String) async throws {
        let error = try await refusal(status: 400, code: 7_500, message: sent)

        #expect(error.message == shown)
    }

    @Test("An address Cloudflare can't route is not repeated")
    func unroutableAddressIsNotRepeated() async throws {
        let error = try await refusal(
            status: 400, code: 7_003,
            message: "Could not route to /client/v4/accounts/Bearer%20abc/d1/database/x/raw, perhaps your object identifier is invalid?"
        )

        #expect(!error.message.contains("Bearer"))
        #expect(!error.message.isEmpty)
    }

    // D1 answers 429 for this too, and waiting for the next minute would not help.
    @Test("A statement past D1's CPU time is not taken for too many requests")
    func cpuLimitIsNotARateLimit() async throws {
        let limit = "D1 DB exceeded its CPU time limit and was reset."
        let overLimit = try await refusal(status: 429, code: 7_429, message: limit)
        let tooMany = try await refusal(status: 429, code: 10_429, message: "Too many requests")

        #expect(overLimit.message == limit)
        #expect(tooMany.message != "Too many requests")
    }

    private func refusal(status: Int, code: Int, message: String) async throws -> D1HttpError {
        let script = D1Stub.Script { exchange in
            guard exchange.method == "POST" else {
                return D1Stub.Reply(body: D1Wire.database("app", uuid: Self.appUUID))
            }
            let body = #"{"result":[],"success":false,"errors":[{"code":\#(code),"message":"\#(message)"}],"messages":[]}"#
            return D1Stub.Reply(status: status, body: body)
        }
        let d1 = plugin(script: script)
        try await d1.connect()
        return try #require(await #expect(throws: D1HttpError.self) { try await d1.execute(query: "SELECT 1") })
    }

    @Test("A statement from a task a Stop already cancelled never reaches D1")
    func cancelledStatementNeverSends() async throws {
        let script = account()
        let d1 = plugin(script: script)
        try await d1.connect()
        let before = script.exchanges.count

        let sent = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await d1.execute(query: "DELETE FROM users")
        }

        await #expect(throws: CancellationError.self) { try await sent.value }
        #expect(script.exchanges.count == before)
    }

    @Test("A BLOB reaches the grid as a binary cell")
    func blobIsABinaryCell() async throws {
        let script = account(raw: D1Wire.rows(["id", "blob"], "[[1,[0,1,255]]]"))
        let driver = CloudflareD1BackedDriver(d1: plugin(script: script))
        try await driver.connect()

        var cells: [Cell] = []
        for try await element in driver.executeStreaming(query: "SELECT * FROM files", options: StreamOptions(maxRows: 10)) {
            if case .row(let row) = element { cells += row.cells }
        }

        guard cells.count == 2, case .binary(let count, _) = cells[1] else {
            Issue.record("the BLOB should arrive as a binary cell")
            return
        }
        #expect(count == 3)
    }

    // MARK: - Databases

    @Test("A connection that stores its database's UUID reports the database by name, after one lookup")
    func uuidConnectionReportsTheName() async throws {
        let script = account()
        let driver = CloudflareD1BackedDriver(d1: plugin(database: Self.appUUID, script: script))

        try await driver.connect()

        #expect(driver.currentDatabase == "app")
        #expect(script.exchanges.map { $0.path } == ["\(Self.base)/\(Self.appUUID)"])
    }

    // Behind PluginBackedDriver a stale name would make each catalog read switch back, so writes went to the old one.
    @Test("After a switch the driver reports the new database, and every later request goes to it")
    func switchMovesEveryRequest() async throws {
        let script = account()
        let driver = CloudflareD1BackedDriver(d1: plugin(script: script))
        try await driver.connect()

        try await driver.switchDatabase(to: "archive")
        _ = try await driver.fetchTables(schema: nil)
        _ = try await driver.execute(query: "SELECT 1")

        #expect(driver.currentDatabase == "archive")
        let queries = script.exchanges.filter { $0.method == "POST" }.map { $0.path }
        #expect(queries.count >= 2)
        #expect(queries.allSatisfy { $0 == "\(Self.base)/\(Self.archiveUUID)/raw" })
    }

    @Test("The account's databases are read page by page, until the count D1 reports")
    func listFollowsTheTotalCount() async throws {
        let script = D1Stub.Script { exchange in
            switch exchange.query["page"] ?? "" {
            case "1": return D1Stub.Reply(body: D1Wire.list(["a", "b"], total: 3))
            case "2": return D1Stub.Reply(body: D1Wire.list(["c"], total: 3))
            default: return D1Stub.Reply(body: D1Wire.list([], total: 3))
            }
        }

        let databases = try await CloudflareD1PluginDriver.listDatabases(
            accountId: "acc123", apiToken: "token", sessionConfiguration: script.configuration
        )

        #expect(databases.map { $0.name } == ["a", "b", "c"])
        #expect(script.exchanges.map { $0.query["page"] } == ["1", "2"])
        #expect(script.exchanges.allSatisfy { $0.query["per_page"] == "10000" })
    }

    @Test("A database the account does not hold is named in the error")
    func missingDatabaseIsNamed() async {
        let d1 = plugin(database: "missing", script: account())

        let thrown = await #expect(throws: (any Error).self) { try await d1.connect() }

        #expect(thrown?.localizedDescription
            == String(format: String(localized: "Database “%@” not found in account"), "missing"))
    }

    // MARK: - Errors

    @Test("A token D1 refuses keeps its own error and asks for the token and account, never a username")
    func refusedTokenIsAuth() async throws {
        let script = D1Stub.Script { _ in D1Stub.Reply(status: 401, body: D1Wire.authFailure) }
        let d1 = plugin(script: script)

        let thrown = await #expect(throws: (any Error).self) { try await d1.connect() }
        let error = try #require(thrown)
        let classified = ErrorClassifier.classify(error, context: connectContext)

        #expect(error.localizedDescription == String(localized: "Authentication failed. Check your API token and Account ID."))
        #expect(classified.category == .auth)
        #expect(classified.recovery == String(localized: "Check the API token and account of this connection."))
    }

    // A record synced without password sync arrives with no token.
    @Test("A connection missing its token or its account asks for them", arguments: [("", "acc123"), ("token", "")])
    func missingCredentialIsAuth(token: String, accountId: String) async throws {
        let script = account()
        let d1 = plugin(token: token, accountId: accountId, script: script)

        let thrown = await #expect(throws: (any Error).self) { try await d1.connect() }
        let classified = ErrorClassifier.classify(try #require(thrown), context: connectContext)

        #expect(classified.category == .auth)
        #expect(classified.recovery == String(localized: "Check the API token and account of this connection."))
        #expect(script.exchanges.isEmpty)
    }

    // MARK: - Bounded reads

    // D1 fails a result over 50 MB from 2026-11-04, so the editor's row cap is sent with the read.
    @Test("A read with no limit of its own is sent with one row past the cap, then trimmed and marked truncated")
    func boundedReadAppendsALimit() async throws {
        let script = account(raw: D1Wire.rows(["id"], "[[1],[2],[3]]"))
        let d1 = plugin(script: script)
        try await d1.connect()

        let bounded = try await d1.executeBoundedQuery(query: "SELECT * FROM events;", rowCap: 2)

        let result = try #require(bounded)
        #expect(script.sentSQL.last == "SELECT * FROM events\nLIMIT 3")
        #expect(result.rows == [["1"], ["2"]])
        #expect(result.isTruncated)
    }

    @Test("A table named fetch is no FETCH clause, so the read is still bounded")
    func tableNamedFetchIsBounded() async throws {
        let script = account(raw: D1Wire.rows(["id"], "[[1]]"))
        let d1 = plugin(script: script)
        try await d1.connect()

        _ = try await d1.executeBoundedQuery(query: "SELECT * FROM fetch", rowCap: 2)

        #expect(script.sentSQL.last == "SELECT * FROM fetch\nLIMIT 3")
    }

    @Test("A comment after the terminator stays out of the bounded statement")
    func commentAfterTerminatorIsDropped() async throws {
        let script = account(raw: D1Wire.rows(["id"], "[[1]]"))
        let d1 = plugin(script: script)
        try await d1.connect()

        _ = try await d1.executeBoundedQuery(query: "SELECT * FROM events; -- note", rowCap: 2)

        #expect(script.sentSQL.last == "SELECT * FROM events\nLIMIT 3")
    }

    @Test("A read that states its own limit is sent as written")
    func explicitLimitIsKept() async throws {
        let script = account(raw: D1Wire.rows(["id"], "[[1]]"))
        let d1 = plugin(script: script)
        try await d1.connect()

        _ = try await d1.executeBoundedQuery(query: "SELECT * FROM events LIMIT 5", rowCap: 2)

        #expect(script.sentSQL.last == "SELECT * FROM events LIMIT 5")
    }

    // Measured on sqlite3: `VALUES (1),(2)` with a LIMIT appended is a syntax error.
    @Test("A statement a LIMIT cannot follow is left to the plain path", arguments: [
        "VALUES (1), (2)", "PRAGMA table_info(events)", "INSERT INTO events VALUES (1)",
        "SELECT 1 UNION ALL VALUES (2)", "WITH t AS (SELECT 1) SELECT * FROM t UNION VALUES (2)"
    ])
    func unboundableStatementIsNotBounded(query: String) async throws {
        let script = account()
        let d1 = plugin(script: script)
        try await d1.connect()

        let bounded = try await d1.executeBoundedQuery(query: query, rowCap: 2)

        #expect(bounded == nil)
        #expect(script.sentSQL.isEmpty)
    }
}

// MARK: - Wire

private enum D1Wire {
    static func database(_ name: String, uuid: String) -> String {
        #"{"result":{"uuid":"\#(uuid)","name":"\#(name)","version":"production","created_at":"2026-01-01T00:00:00Z"},"success":true,"errors":[],"messages":[]}"#
    }

    static func rows(_ columns: [String], _ rows: String, changedDb: Bool = false) -> String {
        let names = columns.map { "\"\($0)\"" }.joined(separator: ",")
        return #"{"result":[{"results":{"columns":[\#(names)],"rows":\#(rows)},"meta":{"duration":0.1,"changes":0,"changed_db":\#(changedDb)},"success":true}],"success":true,"errors":[],"messages":[]}"#
    }

    static func list(_ names: [String], total: Int) -> String {
        let databases = names.map { #"{"uuid":"\#(UUID().uuidString.lowercased())","name":"\#($0)"}"# }.joined(separator: ",")
        return #"{"result":[\#(databases)],"success":true,"errors":[],"messages":[],"result_info":{"page":1,"per_page":10000,"count":\#(names.count),"total_count":\#(total)}}"#
    }

    static let notFound = #"{"result":null,"success":false,"errors":[{"code":7404,"message":"The database could not be found"}],"messages":[]}"#

    static let authFailure = #"{"result":null,"success":false,"errors":[{"code":10000,"message":"Authentication error"}],"messages":[]}"#
}

// Answers each request from the script its session was made for, so cases running at once never share replies.
private final class D1Stub: URLProtocol, @unchecked Sendable {
    struct Reply: Sendable {
        var status = 200
        var body: String
        var failure: URLError.Code?
    }

    struct Exchange: Sendable {
        let method: String
        let path: String
        let query: [String: String]
        let authorization: String?
        let sql: String?
    }

    final class Script: @unchecked Sendable {
        typealias Respond = @Sendable (Exchange) -> Reply

        fileprivate let id = UUID().uuidString
        private let respond: Respond
        private let lock = NSLock()
        private var recorded: [Exchange] = []

        init(_ respond: @escaping Respond) {
            self.respond = respond
            D1Stub.register(self)
        }

        var exchanges: [Exchange] {
            lock.withLock { recorded }
        }

        var sentSQL: [String] {
            exchanges.compactMap { $0.sql }
        }

        var configuration: URLSessionConfiguration {
            let configuration = URLSessionConfiguration.ephemeral
            configuration.protocolClasses = [D1Stub.self]
            configuration.httpAdditionalHeaders = [D1Stub.routeHeader: id]
            return configuration
        }

        fileprivate func reply(to exchange: Exchange) -> Reply {
            lock.withLock { recorded.append(exchange) }
            return respond(exchange)
        }
    }

    private static let routeHeader = "X-D1-Stub-Route"
    private static let lock = NSLock()
    nonisolated(unsafe) private static var scripts: [String: Script] = [:]

    fileprivate static func register(_ script: Script) {
        lock.withLock { scripts[script.id] = script }
    }

    private static func script(for request: URLRequest) -> Script? {
        guard let id = request.value(forHTTPHeaderField: routeHeader) else { return nil }
        return lock.withLock { scripts[id] }
    }

    // URLSession hands a custom protocol the body as a stream, not as httpBody.
    private static func body(of request: URLRequest) -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4_096)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            guard count > 0 else { break }
            data.append(buffer, count: count)
        }
        return data
    }

    private static func exchange(for request: URLRequest, url: URL) -> Exchange {
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        let json = try? JSONSerialization.jsonObject(with: body(of: request)) as? [String: Any]
        return Exchange(
            method: request.httpMethod ?? "GET",
            path: url.path,
            query: Dictionary(items.map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { _, last in last }),
            authorization: request.value(forHTTPHeaderField: "Authorization"),
            sql: json?["sql"] as? String
                ?? (json?["batch"] as? [[String: Any]])?.compactMap { $0["sql"] as? String }.joined(separator: "; ")
        )
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let script = Self.script(for: request), let url = request.url else {
            client?.urlProtocol(self, didFailWithError: URLError(.resourceUnavailable))
            return
        }
        let reply = script.reply(to: Self.exchange(for: request, url: url))
        if let failure = reply.failure {
            client?.urlProtocol(self, didFailWithError: URLError(failure))
            return
        }
        guard let response = HTTPURLResponse(
            url: url, statusCode: reply.status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"]
        ) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(reply.body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
