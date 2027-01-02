//
//  SQLiteRebuildScriptTests.swift
//  SQLiteDriverTests
//

import Foundation
import TableProPluginKit
import Testing

// The script is run as a person runs a copied one: in a tool that stops at the first error, and in one that carries on.
struct SQLiteRebuildScriptTests {
    private let path = FileManager.default.temporaryDirectory
        .appendingPathComponent("sqlite-script-\(UUID().uuidString).db").path

    private static let schema = [
        "CREATE TABLE pets (id INTEGER PRIMARY KEY, name TEXT, code TEXT)",
        "CREATE UNIQUE INDEX pets_code ON pets (code)",
        "CREATE TRIGGER pets_log AFTER UPDATE ON pets BEGIN INSERT INTO log VALUES ('pet'); END",
        "CREATE TABLE log (what TEXT)",
        "CREATE TABLE visits (id INTEGER PRIMARY KEY, pet INTEGER REFERENCES pets (id) ON DELETE CASCADE)",
        "CREATE VIEW names AS SELECT name FROM pets"
    ]
    private static let rows = ["INSERT INTO pets VALUES (1, 'Rex', '7'), (2, 'Ada', '8')", "INSERT INTO visits VALUES (10, 1), (11, 2)"]

    private func connect() async throws -> SQLitePluginDriver {
        let driver = SQLitePluginDriver(config: DriverConnectionConfig(
            host: "", port: 0, username: "", password: "", database: path
        ))
        try await driver.connect()
        _ = try await driver.execute(query: "PRAGMA foreign_keys = on")
        return driver
    }

    private func run(_ statements: [String], on driver: SQLitePluginDriver, stops: Bool = true) async -> Int {
        var failed = 0
        for statement in statements {
            do {
                _ = try await driver.execute(query: statement)
            } catch {
                failed += 1
                if stops { break }
            }
        }
        return failed
    }

    private func fill(_ extra: [String] = []) async throws {
        let driver = try await connect()
        defer { driver.disconnect() }
        #expect(await run(Self.schema + Self.rows + extra, on: driver) == 0)
    }

    // Read on a connection of its own, which sees only what was committed.
    private func contents() async throws -> [[[String?]]] {
        let driver = try await connect()
        defer { driver.disconnect() }
        var contents: [[[String?]]] = []
        for query in [
            "SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name", "SELECT * FROM pets ORDER BY id",
            "SELECT * FROM visits ORDER BY id", "SELECT * FROM log"
        ] {
            contents.append(try await driver.execute(query: query).rows.map { $0.map(\.asText) })
        }
        return contents
    }

    private static let nameRequired = PluginTableRespecification(
        alteredColumns: [PluginColumnAlteration(column: "name", isNullable: false)]
    )

    private static let nameIndex = RebuildAddition(
        statements: ["CREATE INDEX pets_name ON pets (name)"], indexes: ["pets_name"]
    )

    private static func code(as type: String) -> PluginTableRespecification {
        PluginTableRespecification(alteredColumns: [PluginColumnAlteration(column: "code", type: type)])
    }

    private func script(
        _ change: PluginTableRespecification,
        of table: String = "pets",
        on driver: SQLitePluginDriver,
        adding added: RebuildAddition = RebuildAddition()
    ) async throws -> [String] {
        let plan = try await driver.generateTableRebuildPlan(table: table, schema: nil, respecification: change)
        return try #require(plan).scriptStatements(adding: added)
    }

    enum Refusal: CaseIterable {
        case null, indexMadeAgain, nameTaken, tableChanged, brokenKeyElsewhere, keyMovedElsewhere, keyAddedSince

        var rows: [String] {
            switch self {
            case .null: ["INSERT INTO pets VALUES (3, NULL, '9')"]
            case .indexMadeAgain: ["INSERT INTO pets VALUES (3, 'Bo', '007')"]
            case .nameTaken: ["CREATE TABLE _tablepro_rebuild_pets (id, name, code)"]
            case .tableChanged, .keyAddedSince: []
            case .brokenKeyElsewhere: [
                "CREATE TABLE tags (code INTEGER REFERENCES pets (code))", "INSERT INTO tags VALUES (7)"
            ]
            // As many rows are broken after the change as before it, in another table.
            case .keyMovedElsewhere: [
                "CREATE TABLE tags (code INTEGER REFERENCES pets (code))", "INSERT INTO tags VALUES (7)",
                "CREATE TABLE marks (code REFERENCES pets (code))", "PRAGMA foreign_keys = off",
                "UPDATE pets SET code = x'39' WHERE id = 2", "INSERT INTO marks VALUES ('9')"
            ]
            }
        }

        var change: PluginTableRespecification {
            switch self {
            case .indexMadeAgain, .keyAddedSince: code(as: "INTEGER")
            // The key compares '7' with 7 only while the column it points at is TEXT.
            case .brokenKeyElsewhere, .keyMovedElsewhere: code(as: "BLOB")
            default: nameRequired
            }
        }
    }

    @Test("A script that fails changes nothing, whether or not the tool stops", arguments: Refusal.allCases, [true, false])
    func failureChangesNothing(refusal: Refusal, stops: Bool) async throws {
        try await fill(refusal.rows)
        let driver = try await connect()
        defer { driver.disconnect() }
        let script = try await script(refusal.change, on: driver)
        if refusal == .tableChanged {
            #expect(await run(["CREATE INDEX pets_name ON pets (name)"], on: driver) == 0)
        }
        if refusal == .keyAddedSince {
            #expect(await run(["CREATE TABLE tags (code REFERENCES pets (code))"], on: driver) == 0)
        }
        let before = try await contents()

        #expect(await run(script, on: driver, stops: stops) > 0)

        if stops { _ = await run(["ROLLBACK"], on: driver) }
        #expect(try await contents() == before)
    }

    @Test("An index the same save adds is undone with a rebuild that failed", arguments: [true, false])
    func addedIndexGoesWithTheRebuild(stops: Bool) async throws {
        try await fill(Refusal.null.rows)
        let before = try await contents()
        let driver = try await connect()
        defer { driver.disconnect() }
        let script = try await script(Self.nameRequired, on: driver, adding: Self.nameIndex)

        #expect(await run(script, on: driver, stops: stops) > 0)

        if stops { _ = await run(["ROLLBACK"], on: driver) }
        #expect(try await contents() == before)
    }

    @Test("An added index that fails undoes the rebuild too", arguments: [true, false])
    func addedIndexThatFails(stops: Bool) async throws {
        try await fill(["INSERT INTO pets VALUES (3, 'Rex', '9')"])
        let before = try await contents()
        let driver = try await connect()
        defer { driver.disconnect() }
        let script = try await script(
            Self.nameRequired, on: driver,
            adding: RebuildAddition(statements: ["CREATE UNIQUE INDEX pets_name ON pets (name)"], indexes: ["pets_name"])
        )

        #expect(await run(script, on: driver, stops: stops) > 0)

        if stops { _ = await run(["ROLLBACK"], on: driver) }
        #expect(try await contents() == before)
    }

    @Test("A UNIQUE the new table declares refuses the copy and changes nothing", arguments: [true, false])
    func refusedByTheNewTable(stops: Bool) async throws {
        try await fill(["DROP INDEX pets_code", "INSERT INTO pets VALUES (3, 'Bo', '7')"])
        let before = try await contents()
        let driver = try await connect()
        defer { driver.disconnect() }
        let script = try await script(Self.nameRequired, on: driver)
            .map { $0.replacingOccurrences(of: "code TEXT", with: "code TEXT UNIQUE") }

        #expect(await run(script, on: driver, stops: stops) > 0)

        if stops { _ = await run(["ROLLBACK"], on: driver) }
        #expect(try await contents() == before)
    }

    @Test("A constraint that ignores or replaces a conflict loses no row", arguments: ["IGNORE", "REPLACE"])
    func conflictClauseKeepsTheRows(clause: String) async throws {
        try await fill([
            "CREATE TABLE tags (id INTEGER PRIMARY KEY, code TEXT UNIQUE ON CONFLICT \(clause))",
            "INSERT INTO tags VALUES (1, '7'), (2, '007')"
        ])
        let driver = try await connect()
        defer { driver.disconnect() }
        let plan = try await driver.generateTableRebuildPlan(
            table: "tags", schema: nil, respecification: Self.code(as: "INTEGER")
        )

        #expect(await run(try #require(plan).statements, on: driver) == 1)
        #expect(try await driver.execute(query: "SELECT * FROM tags").rows.count == 2)
    }

    @Test("Rows that were broken before the change don't stop the script, and a new key counts every one")
    func rowsThatWereBrokenBefore() async throws {
        try await fill(["PRAGMA foreign_keys = off", "INSERT INTO visits VALUES (12, 99)"])
        let driver = try await connect()
        defer { driver.disconnect() }
        #expect(await run(try await script(Self.code(as: "BLOB"), on: driver), on: driver) == 0)

        let key = PluginForeignKeyDefinition(
            name: "", columns: ["name"], referencedTable: "log", referencedColumns: ["what"]
        )
        #expect(await run(["CREATE UNIQUE INDEX log_what ON log (what)"], on: driver) == 0)
        let before = try await contents()
        let keyed = try await script(PluginTableRespecification(addedForeignKeys: [key]), on: driver)
        #expect(await run(keyed, on: driver, stops: false) > 0)
        #expect(try await contents() == before)
    }

    private static func key(_ column: String, to parent: String) -> PluginForeignKeyDefinition {
        PluginForeignKeyDefinition(name: "", columns: [column], referencedTable: parent, referencedColumns: ["id"])
    }

    @Test("A table with a key SQLite can't check is left out, and the others are still checked")
    func keyToColumnsThatArentUnique() async throws {
        try await fill([
            "CREATE TABLE other (x)",
            "CREATE TABLE tags (pet INTEGER REFERENCES pets (id), x REFERENCES other (x))"
        ])
        let driver = try await connect()
        defer { driver.disconnect() }
        let plan = try #require(
            try await driver.generateTableRebuildPlan(table: "pets", schema: nil, respecification: Self.code(as: "BLOB"))
        )

        #expect(plan.verifications.map(\.sql) == ["PRAGMA foreign_key_check(\"pets\")", "PRAGMA foreign_key_check(\"visits\")"])
        #expect(plan.caveats.contains { $0.contains(" tags,") })
        #expect(await run(plan.scriptStatements, on: driver) == 0)
    }

    @Test("A row that broke the old key doesn't excuse one that breaks the key in its place", arguments: [true, false])
    func keyMovedToAnotherColumn(stops: Bool) async throws {
        try await fill([
            "PRAGMA foreign_keys = off",
            "CREATE TABLE tags (id INTEGER PRIMARY KEY, a, b, FOREIGN KEY (a) REFERENCES pets (id))",
            "INSERT INTO tags VALUES (1, 98, 99)"
        ])
        let before = try await contents()
        let driver = try await connect()
        defer { driver.disconnect() }
        let script = try await script(
            PluginTableRespecification(
                addedForeignKeys: [Self.key("b", to: "pets")], droppedForeignKeys: [Self.key("a", to: "pets")]
            ),
            of: "tags", on: driver
        )

        #expect(await run(script, on: driver, stops: stops) > 0)

        if stops { _ = await run(["ROLLBACK"], on: driver) }
        #expect(try await contents() == before)
    }

    @Test(
        "A column that becomes the rowid keeps its values, and a NULL in it stops the change",
        arguments: ["id INT PRIMARY KEY, v", "id INT, v, PRIMARY KEY (id DESC)"]
    )
    func columnThatBecomesTheRowid(columns: String) async throws {
        try await fill(["CREATE TABLE tags (\(columns))", "INSERT INTO tags VALUES (50, 'a'), (70, 'b')"])
        let driver = try await connect()
        defer { driver.disconnect() }
        let change = PluginTableRespecification(alteredColumns: [PluginColumnAlteration(column: "id", type: "INTEGER")])
        let plan = try #require(try await driver.generateTableRebuildPlan(table: "tags", schema: nil, respecification: change))

        #expect(await run(["INSERT INTO tags VALUES (NULL, 'c')"], on: driver) == 0)
        #expect(await run(["BEGIN"] + plan.statements, on: driver) == 1)
        _ = await run(["ROLLBACK"], on: driver)
        #expect(await run(plan.scriptStatements, on: driver, stops: false) > 0)
        #expect(try await driver.execute(query: "SELECT id FROM tags WHERE v = 'c'").rows.first?.first?.asText == nil)

        #expect(await run(["DELETE FROM tags WHERE id IS NULL"], on: driver) == 0)
        #expect(await run(plan.scriptStatements, on: driver) == 0)
        let ids = try await driver.execute(query: "SELECT id, _rowid_ FROM tags ORDER BY id").rows.map { $0.map(\.asText) }
        #expect(ids == [["50", "50"], ["70", "70"]])
    }

    @Test("A descending key is no rowid, so a NULL in it stays")
    func descendingKeyKeepsItsNull() async throws {
        try await fill(["CREATE TABLE tags (id INT PRIMARY KEY DESC, v)", "INSERT INTO tags VALUES (NULL, 'a')"])
        let driver = try await connect()
        defer { driver.disconnect() }
        let change = PluginTableRespecification(alteredColumns: [PluginColumnAlteration(column: "id", type: "INTEGER")])

        #expect(await run(try await script(change, of: "tags", on: driver), on: driver) == 0)

        #expect(try await driver.execute(query: "SELECT * FROM tags WHERE id IS NULL").rows.count == 1)
    }

    @Test("An index whose text ends in an open comment refuses the change, and one that ends in `--` is made again")
    func indexThatEndsInAComment() async throws {
        try await fill([
            "CREATE TABLE tags (id INTEGER PRIMARY KEY, v)", "CREATE INDEX tags_v ON tags (v) -- each",
            "CREATE TABLE marks (id INTEGER PRIMARY KEY, v)", "CREATE INDEX marks_v ON marks (v) /* open"
        ])
        let driver = try await connect()
        defer { driver.disconnect() }
        let change = PluginTableRespecification(alteredColumns: [PluginColumnAlteration(column: "v", type: "TEXT")])

        #expect(try await driver.generateTableRebuildPlan(table: "marks", schema: nil, respecification: change) == nil)
        let whole = try await script(change, of: "tags", on: driver).joined(separator: ";\n")
        let statements = whole.components(separatedBy: "CREATE INDEX tags_v ON tags (v) -- each\n;\n")
        #expect(statements.count == 2)
        #expect(await run(try await script(change, of: "tags", on: driver), on: driver) == 0)
        #expect(try await driver.execute(query: "SELECT name FROM sqlite_master WHERE name = 'tags_v'").rows.count == 1)
    }

    @Test("A column that hides a name of the rowid doesn't stop the rows from keeping theirs", arguments: ["oid", "rowid", "_rowid_"])
    func columnNamedAsTheRowid(name: String) async throws {
        try await fill([
            "CREATE TABLE tags (\(name) TEXT, v TEXT)", "INSERT INTO tags VALUES ('a', '1'), ('b', '2')",
            "DELETE FROM tags WHERE v = '1'"
        ])
        let driver = try await connect()
        defer { driver.disconnect() }
        let change = PluginTableRespecification(alteredColumns: [PluginColumnAlteration(column: "v", type: "INTEGER")])

        #expect(await run(try await script(change, of: "tags", on: driver), on: driver) == 0)

        let free = name == "rowid" ? "oid" : "rowid"
        let rows = try await driver.execute(query: "SELECT \(free), \(name) FROM tags").rows.map { $0.map(\.asText) }
        #expect(rows == [["2", "b"]])
    }

    @Test("In a transaction that was already open the script changes nothing", arguments: [true, false])
    func insideAnOpenTransaction(stops: Bool) async throws {
        try await fill()
        let before = try await contents()
        let driver = try await connect()
        defer { driver.disconnect() }
        let script = try await script(Self.nameRequired, on: driver)

        #expect(await run(["BEGIN"] + script, on: driver, stops: stops) > 0)

        _ = await run(["ROLLBACK"], on: driver)
        #expect(try await contents() == before)
    }

    // An interrupt or a disk error makes SQLite roll back by itself, and what follows has no transaction.
    // In a transaction that was open before, it takes the script's own notes along.
    @Test(
        "A rollback in place of any statement changes nothing in a tool that carries on",
        arguments: [true, false], [true, false]
    )
    func rollbackAnywhere(inATransaction: Bool, keysOn: Bool) async throws {
        let change = PluginTableRespecification(
            droppedColumns: ["note", "extra"], renamedColumns: ["name": "label"],
            alteredColumns: Self.code(as: "INTEGER").alteredColumns
        )
        try await fill([
            "ALTER TABLE pets ADD COLUMN note TEXT", "ALTER TABLE pets ADD COLUMN extra TEXT",
            "CREATE INDEX pets_old ON pets (name)"
        ])
        let before = try await contents()
        let driver = try await connect()
        defer { driver.disconnect() }
        let script = try await script(
            change, on: driver,
            adding: RebuildAddition(
                statements: ["DROP INDEX pets_old", "CREATE INDEX pets_label ON pets (label)"], indexes: ["pets_label"]
            )
        )
        let opening = ["PRAGMA foreign_keys = \(keysOn ? "on" : "off")"] + (inATransaction ? ["BEGIN"] : [])
        let begin = try #require(script.firstIndex(of: "BEGIN"))
        let check = try #require(script.lastIndex { $0.hasPrefix("INSERT OR ROLLBACK") })

        for position in (inATransaction ? begin : begin + 1)..<check where !script[position].hasPrefix("SAVEPOINT") {
            var interrupted = script
            interrupted[position] = "ROLLBACK"
            #expect(await run(opening + interrupted, on: driver, stops: false) > 0)
            _ = await run(["ROLLBACK"], on: driver)
            #expect(try await contents() == before, "instead of \(script[position])")
        }
        #expect(await run(script, on: driver) == 0)
    }

    @Test("After an error the script's first lines are right: ROLLBACK and the pragmas leave nothing changed")
    func stoppedAnywhere() async throws {
        try await fill()
        let before = try await contents()
        let driver = try await connect()
        defer { driver.disconnect() }
        let script = try await script(
            Self.code(as: "INTEGER"), on: driver, adding: Self.nameIndex
        )
        let commit = try #require(script.firstIndex(of: "COMMIT"))

        for position in 0...commit {
            #expect(await run(script.prefix(position) + ["SELECT * FROM missing"], on: driver) == 1)
            _ = await run(["ROLLBACK"] + script[(commit + 1)...].dropLast(), on: driver, stops: false)
            #expect(try await contents() == before, "at \(script[position])")
            #expect(try await driver.execute(query: "PRAGMA foreign_keys").rows.first?.first?.asText == "1")
        }
    }

    @Test("A script that runs through leaves what the same plan leaves when the app runs it")
    func matchesTheSave() async throws {
        let change = PluginTableRespecification(
            addedColumns: [PluginColumnDefinition(name: "age", dataType: "INTEGER")],
            renamedColumns: ["name": "label"],
            alteredColumns: Self.code(as: "INTEGER").alteredColumns
        )
        try await fill()
        let driver = try await connect()
        defer { driver.disconnect() }
        let plan = try #require(
            try await driver.generateTableRebuildPlan(table: "pets", schema: nil, respecification: change)
        )

        let asTheApp = plan.prologue + ["BEGIN"] + plan.statements + plan.verifications.map(\.sql) + ["ROLLBACK"] + plan.epilogue
        #expect(await run(asTheApp, on: driver) == 0)
        #expect(await run(plan.scriptStatements, on: driver) == 0)

        let after = try await contents()
        #expect(after[1] == [["1", "Rex", "7", nil], ["2", "Ada", "8", nil]])
        #expect(after[2].count == 2)
        #expect(after[0].compactMap { $0[1] } == ["pets_code", "log", "pets", "visits", "pets_log", "names"])
        #expect(try await driver.execute(query: "SELECT label FROM pets").rows.count == 2)
        #expect(try await driver.execute(query: "PRAGMA foreign_keys").rows.first?.first?.asText == "1")
        #expect(try await driver.execute(query: "SELECT name FROM temp.sqlite_master").rows.isEmpty)
    }

    private func reorderForAServer(on driver: SQLitePluginDriver) async throws -> [String] {
        let plan = try await SQLiteColumnReorderPlanner.plan(
            tableName: "pets", desiredOrder: ["id", "code", "name"], isRunnable: false,
            execute: { try await driver.execute(query: $0) }
        )
        return try #require(plan).scriptStatements(adding: Self.nameIndex)
    }

    private static func runnableLines(_ script: [String]) -> [String] {
        script.flatMap { $0.components(separatedBy: "\n") }.filter { !$0.hasPrefix("--") }
    }

    @Test("Where no transaction lasts, the script deletes nothing until its dashes are removed")
    func deletesNothingByItself() async throws {
        try await fill([
            "DROP TABLE visits", "DROP VIEW names", "CREATE INDEX pets_both ON pets (name, code) -- for the list"
        ])
        let driver = try await connect()
        defer { driver.disconnect() }

        let script = try await reorderForAServer(on: driver)

        #expect(script.contains { $0.hasSuffix("-- DROP TABLE \"pets\";") })
        #expect(script.contains("-- CREATE INDEX pets_both ON pets (name, code) -- for the list\n-- ;"))
        #expect(script.last == "-- CREATE INDEX pets_name ON pets (name)")
        let drops = try #require(script.firstIndex { $0.hasPrefix("-- Go on only if") })
        #expect(Self.runnableLines(Array(script[drops...])).isEmpty)
        let runs = Self.runnableLines(script)
        #expect(!runs.contains { $0.hasPrefix("DROP") || $0.hasPrefix("ALTER") || $0.hasPrefix("PRAGMA") })
        #expect(await run(script.filter { !Self.runnableLines([$0]).isEmpty }, on: driver) == 0)
        #expect(try await driver.execute(query: "SELECT * FROM _tablepro_rebuild_pets").rows.count == 2)
        #expect(try await driver.execute(query: "SELECT * FROM pets").rows.count == 2)
    }

    @Test("A statement is as it was once its dashes are removed")
    func dashesLeaveTheTextAlone() async throws {
        let trigger = "CREATE TRIGGER pets_note AFTER INSERT ON pets BEGIN INSERT INTO log VALUES ('a\n\nb\r\n-- c'); END"
        try await fill(["DROP TABLE visits", "DROP VIEW names", trigger])
        let driver = try await connect()
        defer { driver.disconnect() }

        let script = try await reorderForAServer(on: driver)

        let dashed = try #require(script.first { $0.hasPrefix("-- CREATE TRIGGER pets_note") })
        #expect(Self.runnableLines([dashed]).isEmpty)
        #expect(dashed.dropFirst(3).replacingOccurrences(of: "\n-- ", with: "\n", options: .literal) == trigger + ";")
    }

    @Test("Where the keys can't be turned off, a table that others need gets a script that only reads")
    func namesWhatNeedsTheTable() async throws {
        try await fill(["CREATE TRIGGER gone AFTER DELETE ON visits BEGIN UPDATE pets SET name = '' WHERE id = old.pet; END"])
        let driver = try await connect()
        defer { driver.disconnect() }

        let script = try await reorderForAServer(on: driver)

        #expect(Self.runnableLines(script).isEmpty)
        #expect(script.first?.contains("-- table visits, trigger gone, view names\n") == true)
    }
}
