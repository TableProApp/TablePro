//
//  StoredRowReadTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// Runs every text on a real SQLite, so the values it reads back are the server's own.
private final class SQLiteDriver: PluginDriverStub, @unchecked Sendable {
    let database: SQLiteItemsTable

    init(_ database: SQLiteItemsTable) {
        self.database = database
    }

    func execute(query: String) async throws -> PluginQueryResult {
        try await executeParameterized(query: query, parameters: [])
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        let rows = try database.run(query, parameters.map { $0.asAny })
        let columns = (rows.first ?? []).indices.map { "c\($0)" }
        return PluginQueryResult(
            columns: columns, columnTypeNames: columns.map { _ in "TEXT" }, rows: rows, rowsAffected: database.changes, executionTime: 0
        )
    }

    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        try await execute(query: query)
    }

    func sessionTransactionState() async -> PluginSessionTransactionState { .unknown }
    func beginTransaction(mode: PluginTransactionAccessMode) async throws { try database.run("BEGIN") }
    func commitTransaction() async throws { try database.run("COMMIT") }
    func rollbackTransaction() async throws { try database.run("ROLLBACK") }
}

@MainActor
struct StoredRowReadTests {
    private static let columns = ["id", "price", "note"]
    private static let target = DataWriteTarget(database: "main", schema: nil, table: "items")
    private static let types = ["id": "TEXT", "price": "NUMERIC(10,2)", "note": "TEXT"]

    private static func operation(
        _ kind: RowWriteKind,
        before: [PluginCellValue]? = nil,
        after: [PluginCellValue]?,
        wrote: [String],
        key: [String] = ["id"],
        refusal: RewindRefusal? = nil
    ) -> RowWriteOperation {
        RowWriteOperation(
            kind: kind, target: target, columns: columns, primaryKeyColumns: key,
            preImage: before, postImage: after, writtenColumns: wrote, refusal: refusal
        )
    }

    private static func read(
        _ operations: [RowWriteOperation],
        databaseType: DatabaseType = .sqlite,
        types: [String: String] = StoredRowReadTests.types
    ) throws -> StoredRowRead? {
        let statements = try SQLStatementGenerator(
            tableName: "items", columns: columns, primaryKeyColumns: operations.first?.primaryKeyColumns ?? [],
            databaseType: databaseType, columnTypeNames: types, quoteIdentifier: { "\"\($0)\"" }
        )
        return StoredRowRead(
            operations: operations, databaseType: databaseType, columnTypeNames: types, statements: statements
        )
    }

    private static func adapter(_ database: SQLiteItemsTable) -> PluginDriverAdapter {
        PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .sqlite), pluginDriver: SQLiteDriver(database))
    }

    // What the save's record holds once `statements` ran.
    private func save(
        _ operations: [RowWriteOperation],
        running statements: [String],
        on database: SQLiteItemsTable
    ) async throws -> [RowWriteOperation] {
        var plan = DataWritePlan(
            scope: DatabaseScope(connectionId: UUID(), database: "main", schema: nil),
            databaseType: .sqlite,
            steps: zip(operations, statements).map { operation, sql in
                DataWriteStep(
                    kind: .rowWrite, statement: ParameterizedStatement(sql: sql, parameters: []),
                    expectedRowCount: 1, rowKind: operation.kind
                )
            },
            rowOperations: operations
        )
        plan.storedRowRead = try Self.read(operations)
        let run = try await DataWriteExecutor.run(plan, commitMode: .automatic, on: Self.adapter(database))
        return StoredRowRead.recording(run.storedRows, in: operations)
    }

    private func outcomes(of operations: [RowWriteOperation], on database: SQLiteItemsTable) throws -> [RewindRowOutcome] {
        let planner = RewindPlanner(
            record: RewindRecord(
                id: UUID(), historyId: nil, connectionId: UUID(), databaseType: .sqlite, target: Self.target,
                capturedAt: Date(timeIntervalSince1970: 0), generatedColumns: [], identityColumns: [],
                columnTypeNames: Self.types, operations: operations
            ),
            factory: RowChangeStatementFactory(
                tableName: "items", schemaName: nil, columns: Self.columns, primaryKeyColumns: ["id"],
                databaseType: .sqlite, pluginDriver: nil
            ),
            queryBuilder: TableQueryBuilder(
                databaseType: .sqlite,
                dialect: PluginManager.shared.sqlDialect(for: .sqlite),
                pagination: .offset,
                dialectQuote: SQLEscaping.quoteIdentifier
            )
        )
        let current = try planner.readQueries().flatMap { try database.run($0) }.map { RewindCurrentRow(values: $0) }
        return try planner.plan(currentRows: current).rows.map { $0.outcome }
    }

    @Test("An edit the server stores in another form can still be restored")
    func respelledEditRestores() async throws {
        let database = try SQLiteItemsTable("id TEXT PRIMARY KEY, price NUMERIC(10,2), note TEXT", rows: [["a", "3", "n"]])
        let edit = Self.operation(.update, before: ["a", "3", "n"], after: ["a", "12.50", "n"], wrote: ["price"])

        let saved = try await save([edit], running: ["UPDATE items SET price = '12.50' WHERE id = 'a'"], on: database)

        #expect(saved.first?.postImage == ["a", "12.5", "n"])
        #expect(try outcomes(of: [edit], on: database) == [.changedSinceSave])
        #expect(try outcomes(of: saved, on: database) == [.willRestore])
    }

    @Test("A row someone else changed after the save is still left alone")
    func laterChangeIsKept() async throws {
        let database = try SQLiteItemsTable("id TEXT PRIMARY KEY, price NUMERIC(10,2), note TEXT", rows: [["a", "3", "n"]])
        let edit = Self.operation(.update, before: ["a", "3", "n"], after: ["a", "12.50", "n"], wrote: ["price"])
        let saved = try await save([edit], running: ["UPDATE items SET price = '12.50' WHERE id = 'a'"], on: database)

        try database.run("UPDATE items SET price = 13 WHERE id = 'a'")

        #expect(try outcomes(of: saved, on: database) == [.changedSinceSave])
    }

    @Test("A new row whose key the server stores in another form is found, and its restore can remove it")
    func respelledKeyIsFound() async throws {
        let database = try SQLiteItemsTable("id TEXT PRIMARY KEY COLLATE NOCASE, price NUMERIC(10,2), note TEXT", rows: [])
        try database.run("""
            CREATE TRIGGER lower_id AFTER INSERT ON items WHEN NEW.id <> lower(NEW.id) COLLATE BINARY
            BEGIN UPDATE items SET id = lower(NEW.id) WHERE id = NEW.id; END
            """)
        let insert = Self.operation(.insert, after: ["AB", "1.50", "n"], wrote: Self.columns)

        let saved = try await save([insert], running: ["INSERT INTO items VALUES ('AB', '1.50', 'n')"], on: database)

        #expect(saved.first?.postImage == ["ab", "1.5", "n"])
        #expect(try outcomes(of: saved, on: database) == [.willRestore])
    }

    @Test("Every row of a large save on a two-column key gets its own values back")
    func readsTwoColumnKeysInGroups() async throws {
        let count = 1_000
        let rows = (0..<count).map { index -> [PluginCellValue] in [.text("k\(index)"), .text("\(index)"), .text("n\(index)")] }
        let database = try SQLiteItemsTable("id TEXT, price NUMERIC, note TEXT, PRIMARY KEY (id, price)", rows: rows)
        let operations = rows.map { row in
            Self.operation(
                .update, before: [row[0], row[1], "old"], after: row, wrote: ["note"], key: ["id", "price"]
            )
        }
        let read = try #require(try Self.read(operations))

        let stored = try await read.run(on: Self.adapter(database))

        #expect(read.queries.count == 10)
        #expect(stored.count == count)
        #expect(stored[999] == [0: "k999", 1: "999", 2: "n999"])
    }

    @Test("An edit reads back only its key and the columns it wrote")
    func editReadsWhatItWrote() throws {
        let edit = Self.operation(.update, before: ["a", "3", "n"], after: ["a", "12.50", "n"], wrote: ["price"])
        let query = try #require(try Self.read([edit])?.queries.first)

        #expect(query.columns == [0, 1])
        #expect(!query.statement.sql.contains("\"note\""))
    }

    @Test("A key holding the word NULL, spaces or a quote is compared as the text it is")
    func keyTextIsExact() async throws {
        let keys: [PluginCellValue] = ["NULL", " a ", "o'k", ""]
        let rows = keys.map { [$0, "1", "n"] }
        let database = try SQLiteItemsTable("id TEXT PRIMARY KEY, price NUMERIC(10,2), note TEXT", rows: rows)
        let read = try #require(try Self.read(rows.map { Self.operation(.insert, after: $0, wrote: Self.columns) }))

        let stored = try await read.run(on: Self.adapter(database))

        #expect((0..<keys.count).compactMap { stored[$0]?[0] } == keys)
    }

    @Test("Rows a restore refuses, deletes and rows sharing a key are not read back")
    func skipsRowsWithNothingToRead() throws {
        let edit = Self.operation(.update, before: ["a", "3", "n"], after: ["a", "4", "n"], wrote: ["price"])
        let refused = Self.operation(
            .update, before: ["b", "3", "n"], after: ["b", "4", "n"], wrote: ["price"], refusal: .serverComputedValue
        )
        let delete = Self.operation(.delete, before: ["c", "3", "n"], after: nil, wrote: Self.columns)

        #expect(try Self.read([refused, delete]) == nil)
        #expect(try Self.read([edit, edit]) == nil)
        #expect(try Self.read([refused, delete, edit])?.queries.first?.operations == [2])
    }

    @Test("PostgreSQL gets numbered placeholders, one to name each row and one to find it")
    func postgresRead() throws {
        let edit = Self.operation(.update, before: ["7", "3", "n"], after: ["7", "4", "n"], wrote: ["price"])

        let postgres = try #require(try Self.read([edit], databaseType: .postgresql)?.queries.first?.statement)
        #expect(postgres.sql.hasPrefix("SELECT CASE WHEN (\"id\" = $1) THEN 0 END AS tablepro_key, \"id\", \"price\" FROM "))
        #expect(postgres.sql.hasSuffix(" WHERE (\"id\" = $2)"))
    }

    @Test("A number SQLite keeps as a number in a column with no type is found by the text it reads as")
    func untypedNumberKeyIsFound() async throws {
        let database = try SQLiteItemsTable("id PRIMARY KEY, price NUMERIC(10,2), note TEXT", rows: [])
        try database.run("INSERT INTO items VALUES (5, 3, 'n')")
        let edit = Self.operation(.update, before: ["5", "3", "n"], after: ["5", "12.50", "n"], wrote: ["price"])

        let saved = try await save([edit], running: ["UPDATE items SET price = '12.50' WHERE id = 5"], on: database)

        #expect(saved.first?.postImage == ["5", "12.5", "n"])
    }

    @Test("Two keys SQLite holds equal name one row, which neither operation takes its values from")
    func equalKeysAreNotRead() async throws {
        let database = try SQLiteItemsTable(
            "id NUMERIC PRIMARY KEY ON CONFLICT REPLACE, price NUMERIC(10,2), note TEXT", rows: [["7", "3", "n"]]
        )
        let move = Self.operation(.update, before: ["7", "3", "n"], after: ["1", "12.50", "n"], wrote: ["id", "price"])
        let insert = Self.operation(.insert, after: ["01", "900", "m"], wrote: Self.columns)

        let saved = try await save(
            [move, insert],
            running: ["UPDATE items SET id = '1', price = '12.50' WHERE id = 7", "INSERT INTO items VALUES ('01', '900', 'm')"],
            on: database
        )

        #expect(saved == [move, insert])
    }

    @Test("A row that a computed one replaced does not take its values")
    func rowReplacedByAComputedOneKeepsWhatWasSent() async throws {
        let database = try SQLiteItemsTable(
            "id TEXT COLLATE NOCASE PRIMARY KEY ON CONFLICT REPLACE, price NUMERIC(10,2), note TEXT", rows: []
        )
        let insert = Self.operation(.insert, after: ["abc", "12.50", "n"], wrote: Self.columns)
        let computed = Self.operation(
            .insert, after: ["ABC", "900", "CURRENT_TIMESTAMP"], wrote: Self.columns, refusal: .serverComputedValue
        )

        let saved = try await save(
            [insert, computed],
            running: ["INSERT INTO items VALUES ('abc', '12.50', 'n')", "INSERT INTO items VALUES ('ABC', '900', CURRENT_TIMESTAMP)"],
            on: database
        )

        #expect(saved == [insert, computed])
    }

    @Test("Nothing is read when a row that is not read back may have taken a deleted row's key", arguments: [
        DatabaseType.sqlite, .postgresql, .mysql,
    ])
    func reusedKeysStopTheRead(databaseType: DatabaseType) throws {
        let edit = Self.operation(.update, before: ["3", "3", "n"], after: ["3", "4", "n"], wrote: ["price"])
        let delete = Self.operation(.delete, before: ["1", "3", "n"], after: nil, wrote: Self.columns)
        let assigned = Self.operation(.insert, after: [.null, "9", "m"], wrote: Self.columns, refusal: .serverAssignedKey)

        #expect(try Self.read([edit, delete], databaseType: databaseType) != nil)
        #expect(try Self.read([edit, assigned], databaseType: databaseType) != nil)
        #expect(try Self.read([edit, delete, assigned], databaseType: databaseType) == nil)
    }

    @Test("A row replaced through a second unique column does not lend its number's new owner to the edit")
    func rowReplacedThroughAnotherColumnKeepsWhatWasSent() async throws {
        let database = try SQLiteItemsTable(
            "id INTEGER PRIMARY KEY, price NUMERIC(10,2), note TEXT UNIQUE ON CONFLICT REPLACE",
            rows: [["1", "1", "a"], ["2", "3", "b"]]
        )
        let edit = Self.operation(.update, before: ["2", "3", "b"], after: ["2", "12.50", "b"], wrote: ["price"])
        let rename = Self.operation(.update, before: ["1", "1", "a"], after: ["1", "1", "b"], wrote: ["note"])
        let insert = Self.operation(.insert, after: [.null, "900", "c"], wrote: Self.columns, refusal: .serverAssignedKey)

        let saved = try await save(
            [edit, rename, insert],
            running: [
                "UPDATE items SET price = '12.50' WHERE id = 2", "UPDATE items SET note = 'b' WHERE id = 1",
                "INSERT INTO items (price, note) VALUES ('900', 'c')",
            ],
            on: database
        )

        #expect(saved == [edit, rename, insert])
    }

    @Test("A temporary table that hides the saved one leaves the record with what was sent")
    func shadowingTemporaryTableIsNotRead() async throws {
        let database = try SQLiteItemsTable("id INTEGER PRIMARY KEY, price NUMERIC(10,2), note TEXT", rows: [])
        let insert = Self.operation(.insert, after: ["1", "12.50", "n"], wrote: Self.columns)
        try database.run("CREATE TEMP TABLE items (id INTEGER PRIMARY KEY, price NUMERIC, note UNIQUE ON CONFLICT REPLACE)")

        let saved = try await save([insert], running: ["INSERT INTO items VALUES ('1', '12.50', 'n')"], on: database)

        #expect(saved == [insert])
    }

    @Test("A new MySQL row with the key 0 is not read, since the server numbers it itself")
    func zeroKeyIsNotReadOnMySQL() throws {
        let insert = Self.operation(.insert, after: ["0", "1", "n"], wrote: Self.columns)
        let edit = Self.operation(.update, before: ["0", "3", "n"], after: ["0", "4", "n"], wrote: ["price"])

        #expect(try Self.read([insert], databaseType: .mysql) == nil)
        #expect(try Self.read([edit], databaseType: .mysql) != nil)
        #expect(try Self.read([insert], databaseType: .postgresql) != nil)
    }

    @Test("A MySQL FLOAT keeps the value that was sent, since the read would cut it")
    func mysqlFloatIsNotRead() throws {
        let edit = Self.operation(
            .update, before: ["1", "3", "n"], after: ["1", "16777216", "m"], wrote: ["price", "note"]
        )
        let types = ["id": "INT", "price": "FLOAT", "note": "TEXT"]

        #expect(try Self.read([edit], databaseType: .mysql, types: types)?.queries.first?.columns == [0, 2])
        #expect(try Self.read([edit], databaseType: .postgresql, types: types)?.queries.first?.columns == [0, 1, 2])
        #expect(try Self.read([edit], databaseType: .mysql, types: ["id": "FLOAT"]) == nil)
    }

    @Test("Nothing is read when the key columns changed order after the save was planned")
    func reorderedKeyIsNotRead() throws {
        let edit = Self.operation(
            .update, before: ["1", "2", "n"], after: ["1", "2", "m"], wrote: ["note"], key: ["id", "price"]
        )
        let factory = RowChangeStatementFactory(
            tableName: "items", schemaName: nil, columns: Self.columns, primaryKeyColumns: ["price", "id"],
            databaseType: .mysql, pluginDriver: nil
        )

        #expect(factory.storedRowRead(for: [edit], identityColumns: []) == nil)
    }

    @Test("A key the server computes is not read, and one it only numbers is")
    func computedKeyIsNotRead() throws {
        let edit = Self.operation(.update, before: ["1", "3", "n"], after: ["1", "4", "n"], wrote: ["price"])
        let factory = RowChangeStatementFactory(
            tableName: "items", schemaName: nil, columns: Self.columns, primaryKeyColumns: ["id"],
            generatedColumns: ["id"], databaseType: .postgresql, pluginDriver: nil
        )

        #expect(factory.storedRowRead(for: [edit], identityColumns: []) == nil)
        #expect(factory.storedRowRead(for: [edit], identityColumns: ["id"]) != nil)
    }

    @Test("A new row whose key the server chose does not keep an edit in the same save from being read back")
    func serverAssignedKeyDoesNotStopTheRead() async throws {
        let database = try SQLiteItemsTable("id TEXT PRIMARY KEY, price NUMERIC(10,2), note TEXT", rows: [["a", "3", "n"]])
        let edit = Self.operation(.update, before: ["a", "3", "n"], after: ["a", "12.50", "n"], wrote: ["price"])
        let insert = Self.operation(
            .insert, after: ["hex(randomblob(4))", "1", "m"], wrote: Self.columns, refusal: .serverAssignedKey
        )

        let saved = try await save(
            [edit, insert],
            running: ["UPDATE items SET price = '12.50' WHERE id = 'a'", "INSERT INTO items VALUES (hex(randomblob(4)), '1', 'm')"],
            on: database
        )

        #expect(saved.first?.postImage == ["a", "12.5", "n"])
    }

    @Test("A row that is no longer there leaves the whole record with what was sent")
    func missingRowKeepsWhatWasSent() async throws {
        let database = try SQLiteItemsTable("id TEXT PRIMARY KEY, price NUMERIC(10,2), note TEXT", rows: [["a", "3", "n"]])
        let edits = ["a", "b"].map { key in
            Self.operation(
                .update, before: [.text(key), "3", "n"], after: [.text(key), "4.0", "n"], wrote: ["price"]
            )
        }
        let read = try #require(try Self.read(edits))

        let stored = try await read.run(on: Self.adapter(database))

        #expect(stored.isEmpty)
    }

    @Test("An engine that does not count the rows an update reached is not read")
    func engineWithoutCountsIsSkipped() throws {
        let edit = Self.operation(.update, before: ["a", "3", "n"], after: ["a", "4", "n"], wrote: ["price"])
        #expect(try Self.read([edit], databaseType: .clickhouse) == nil)
    }

    @Test("A new row the table ignored does not take the values of the row already under its key")
    func ignoredInsertKeepsWhatWasSent() async throws {
        let database = try SQLiteItemsTable(
            "id TEXT PRIMARY KEY ON CONFLICT IGNORE, price NUMERIC(10,2), note TEXT", rows: [["a", "3", "theirs"]]
        )
        let insert = Self.operation(.insert, after: ["a", "4", "n"], wrote: Self.columns)

        let saved = try await save([insert], running: ["INSERT INTO items VALUES ('a', '4', 'n')"], on: database)

        #expect(saved == [insert])
        #expect(try outcomes(of: saved, on: database) == [.changedSinceSave])
    }

    @Test("A new row that replaced one the same save edited does not lend it its values")
    func replacedRowKeepsWhatWasSent() async throws {
        let database = try SQLiteItemsTable(
            "id NUMERIC PRIMARY KEY ON CONFLICT REPLACE, price NUMERIC(10,2), note TEXT", rows: [["1", "3", "n"]]
        )
        let edit = Self.operation(.update, before: ["1", "3", "n"], after: ["1", "12.50", "n"], wrote: ["price"])
        let insert = Self.operation(.insert, after: ["01", "900", "m"], wrote: Self.columns)

        let saved = try await save(
            [edit, insert],
            running: ["UPDATE items SET price = '12.50' WHERE id = 1", "INSERT INTO items VALUES ('01', '900', 'm')"],
            on: database
        )

        #expect(saved == [edit, insert])
    }

    @Test("A row moved to a new key is read under it")
    func movedKeyIsRead() async throws {
        let database = try SQLiteItemsTable("id TEXT PRIMARY KEY, price NUMERIC(10,2), note TEXT", rows: [["a", "3", "n"]])
        let move = Self.operation(.update, before: ["a", "3", "n"], after: ["b", "1.50", "n"], wrote: ["id", "price"])

        let saved = try await save([move], running: ["UPDATE items SET id = 'b', price = '1.50' WHERE id = 'a'"], on: database)
        #expect(saved.first?.postImage == ["b", "1.5", "n"])
    }

    @Test("A text key that names a boolean is not read as the number SQLite keeps for it")
    func booleanWordKeyIsText() async throws {
        let database = try SQLiteItemsTable(
            "id BOOLEAN PRIMARY KEY, price NUMERIC(10,2), note TEXT", rows: [["yes", "3", "n"], ["1", "4", "n"]]
        )
        let edit = Self.operation(.update, before: ["yes", "3", "n"], after: ["yes", "12.50", "n"], wrote: ["price"])
        let types = ["id": "BOOLEAN", "price": "NUMERIC(10,2)", "note": "TEXT"]
        let read = try #require(try Self.read([edit], types: types))

        let stored = try await read.run(on: Self.adapter(database))

        #expect(stored == [0: [0: "yes", 1: "3"]])
    }

    @Test("A server that still shows the old values leaves the record with what was sent")
    func lateServerKeepsWhatWasSent() {
        let edit = Self.operation(.update, before: ["a", "3", "n"], after: ["a", "4", "n"], wrote: ["price"])
        #expect(StoredRowRead.recording([0: [0: "a", 1: "3"]], in: [edit]) == [edit])
    }

    @Test("A value the server made too large to keep refuses the row")
    func largeStoredValueRefuses() {
        let edit = Self.operation(.update, before: ["a", "3", "n"], after: ["a", "3", "m"], wrote: ["note"])
        let large = PluginCellValue.text(String(repeating: "x", count: RowWriteOperationBuilder.maximumCapturedValueBytes + 1))
        #expect(StoredRowRead.recording([0: [0: "a", 2: large]], in: [edit]).first?.refusal == .valueTooLarge)
    }

    @Test("A row written in steps keeps the server's value in the last step that wrote it")
    func lastStepHoldsTheStoredValue() {
        var edit = Self.operation(.update, before: ["a", "3", "n"], after: ["a", "12.5", "m"], wrote: ["price", "note"])
        edit.steps = [
            RowWriteStep(order: 0, columns: [1, 2], before: ["3", "n"], after: ["9", "m"]),
            RowWriteStep(order: 1, columns: [1], before: ["9"], after: ["12.5"]),
        ]

        let saved = StoredRowRead.recording([0: [0: "a", 1: "12.50", 2: "M"]], in: [edit]).first

        #expect(saved?.postImage == ["a", "12.50", "M"])
        #expect(saved?.steps?.map { $0.after } == [["9", "M"], ["12.50"]])
    }
}
