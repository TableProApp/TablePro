//
//  ClickHouseDMLStatementTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

// A ClickHouse row has no key that names it, so every update and delete matches the whole row it was read with,
// finds it with a lookup right before the write, and is pinned to the part the lookup found.
struct ClickHouseDMLStatementTests {
    private let table = "users"
    private let columns = ["id", "name"]

    private var driver: ClickHousePluginDriver {
        ClickHousePluginDriver(config: DriverConnectionConfig(
            host: "localhost",
            port: 8_123,
            username: "default",
            password: "",
            database: "default",
            ssl: SSLConfiguration(),
            additionalFields: [:]
        ))
    }

    private var waitingDriver: ClickHousePluginDriver {
        let driver = driver
        driver.serverProfile = .testing(writableSettings: [.mutationsSync])
        return driver
    }

    private func writes(
        _ changes: [PluginRowChange],
        driver: ClickHousePluginDriver? = nil,
        columns: [String]? = nil,
        primaryKeyColumns: [String] = ["id"],
        inserted: [Int: [PluginCellValue]] = [:],
        deleted: Set<Int> = [],
        types: [String: String] = [:]
    ) throws -> [PluginRowWrite]? {
        var context = PluginRowWriteContext()
        context.columnTypeNames = types
        return try (driver ?? waitingDriver).generateRowWrites(
            table: table,
            schema: nil,
            columns: columns ?? self.columns,
            primaryKeyColumns: primaryKeyColumns,
            changes: changes,
            insertedRowData: inserted,
            deletedRowIndices: deleted,
            insertedRowIndices: Set(inserted.keys),
            context: context
        )
    }

    private func update(row: Int = 0, original: [PluginCellValue] = ["1", "Alice"], to name: PluginCellValue = "Bob")
        -> PluginRowChange {
        PluginRowChange(
            rowIndex: row,
            type: .update,
            cellChanges: [(columnIndex: 1, columnName: "name", oldValue: original[1], newValue: name)],
            originalRow: original
        )
    }

    private func delete(row: Int, original: [PluginCellValue]) -> PluginRowChange {
        PluginRowChange(rowIndex: row, type: .delete, cellChanges: [], originalRow: original)
    }

    @Test("An update matches the whole row, not the sorting key, waits for its mutation and is pinned to its part")
    func updateIsPinnedToItsRow() throws {
        let write = try #require(try writes([update()])?.first)

        #expect(write.statement
            == "ALTER TABLE `users` UPDATE `name` = ? WHERE `id` = ? AND `name` = ? AND _part IN (?) SETTINGS mutations_sync = 1")
        #expect(write.parameters == ["Bob", "1", "Alice"])
        #expect(write.rowIndices == [0])
        #expect(write.lookup == PluginRowLookup(
            query: "SELECT _part FROM `users` WHERE `id` = ? AND `name` = ? LIMIT 2",
            parameters: ["1", "Alice"],
            rowCount: 1,
            pinsRows: true,
            check: "SELECT 1 FROM `users` WHERE `id` = ? AND `name` = ? AND NOT ifNull(`name` = ?, 0) LIMIT 1",
            checkParameters: ["1", "Alice", "Bob"]
        ))
    }

    @Test("A delete matches the whole row and is pinned to its part")
    func deleteIsPinnedToItsRow() throws {
        let write = try #require(try writes([delete(row: 0, original: ["1", .null])], deleted: [0])?.first)

        #expect(write.statement
            == "ALTER TABLE `users` DELETE WHERE `id` = ? AND `name` IS NULL AND _part IN (?) SETTINGS mutations_sync = 1")
        #expect(write.parameters == ["1"])
        #expect(write.lookup?.query == "SELECT _part FROM `users` WHERE `id` = ? AND `name` IS NULL LIMIT 2")
        #expect(write.lookup?.rowCount == 1)
        #expect(write.lookup?.check == "SELECT 1 FROM `users` WHERE `id` = ? AND `name` IS NULL LIMIT 1")
    }

    // Measured on 25.8: one ALTER ... DELETE pinned to the parts its lookup found removes exactly those rows.
    @Test("Deleting every copy of an identical row is one write that has to find all of them")
    func identicalDeletesAreOneWrite() throws {
        let row: [PluginCellValue] = ["1", "Alice"]
        let deletes = try #require(try writes(
            [delete(row: 0, original: row), delete(row: 1, original: ["2", "Bob"]), delete(row: 2, original: row)],
            deleted: [0, 1, 2]
        ))

        #expect(deletes.map { $0.rowIndices } == [[0, 2], [1]])
        #expect(deletes[0].statement.contains("AND _part IN (?, ?) SETTINGS"))
        #expect(deletes[0].lookup?.query.hasSuffix(" LIMIT 3") == true)
        #expect(deletes[0].lookup?.rowCount == 2)
    }

    @Test("Rows whose text differs only in its Unicode form are deleted as different rows")
    func unicodeFormsAreNotGrouped() throws {
        let composed: [PluginCellValue] = ["1", .text("caf\u{E9}")]
        let decomposed: [PluginCellValue] = ["1", .text("cafe\u{301}")]

        let deletes = try #require(try writes(
            [delete(row: 0, original: composed), delete(row: 1, original: decomposed)], deleted: [0, 1]
        ))

        #expect(deletes.map { $0.rowIndices } == [[0], [1]])
    }

    @Test("A row deleted and then inserted again with the same values is deleted first")
    func deleteThenInsertKeepsItsOrder() throws {
        let row: [PluginCellValue] = ["1", "Alice"]
        let insert = PluginRowChange(rowIndex: 1, type: .insert, cellChanges: [], originalRow: nil)
        let first = delete(row: 0, original: row)
        let later = delete(row: 2, original: row)

        let ordered = try #require(try writes([first, insert, later], inserted: [1: row], deleted: [0, 2]))

        #expect(ordered.map { $0.rowIndices } == [[0], [1], [2]])
        #expect(ordered.map { $0.statement.hasPrefix("INSERT") } == [false, true, false])
    }

    @Test("A user who may not wait for a mutation gets the lightweight forms, pinned the same way")
    func lightweightFormsWithoutTheSetting() throws {
        let plain = driver
        let update = try #require(try writes([update()], driver: plain)?.first)
        let delete = try #require(try writes([delete(row: 0, original: ["1", "Alice"])], driver: plain, deleted: [0])?.first)

        #expect(update.statement == "UPDATE `users` SET `name` = ? WHERE `id` = ? AND `name` = ? AND _part IN (?)")
        #expect(delete.statement == "DELETE FROM `users` WHERE `id` = ? AND `name` = ? AND _part IN (?)")
    }

    // Measured on 25.8: `j = '{"a":1}'` and `f = 'nan'` match nothing, and their text matches the row.
    @Test("A JSON or float column is matched as the text the grid read, and checked as the server stores it")
    func textMatchedTypes() throws {
        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [(columnIndex: 2, columnName: "score", oldValue: "nan", newValue: "1.50")],
            originalRow: ["1", #"{"a":1}"#, "nan"]
        )
        let write = try #require(try writes(
            [change],
            columns: ["id", "doc", "score"],
            types: ["id": "UInt64", "doc": "JSON", "score": "Nullable(Float64)"]
        )?.first)

        #expect(write.lookup?.query
            == "SELECT _part FROM `users` WHERE `id` = ? AND toString(`doc`) = ? AND toString(`score`) = ? LIMIT 2")
        #expect(write.lookup?.check?.hasSuffix(
            "AND NOT ifNull(toString(`score`) = toString(JSONExtract(?, 'Float64')), 0) LIMIT 1"
        ) == true)
    }

    private func write(_ text: PluginCellValue, to type: String, inserting: Bool = false) throws -> PluginRowWrite {
        let types = ["id": "UInt64", "c": type]
        if inserting {
            let change = PluginRowChange(rowIndex: 3, type: .insert, cellChanges: [], originalRow: nil)
            return try #require(try writes([change], columns: ["id", "c"], inserted: [3: ["1", text]], types: types)?.first)
        }
        let change = PluginRowChange(
            rowIndex: 3,
            type: .update,
            cellChanges: [(columnIndex: 1, columnName: "c", oldValue: .null, newValue: text)],
            originalRow: ["1", .null]
        )
        return try #require(try writes([change], columns: ["id", "c"], types: types)?.first)
    }

    // Measured on 26.3 and 26.8: each of these is stored as another value, with no error.
    @Test("A value the server would store as another one is refused and named", arguments: [
        ("300", "UInt8", "300", "UInt8"),
        ("[1,300]", "Array(UInt8)", "300", "UInt8"),
        ("(1,['2024-02-30'])", "Tuple(a UInt8, b Array(Nullable(Date)))", "2024-02-30", "Date"),
        ("1.239", "Nullable(Decimal(10, 2))", "1.239", "Decimal(10, 2)"),
        ("['a',NULL]", "Array(LowCardinality(String))", "NULL", "String")
    ])
    func misfitIsRefused(text: String, type: String, value: String, named: String) throws {
        for inserting in [true, false] {
            let refusal = try #require(throws: PluginRowWriteRefusal.self) {
                _ = try write(.text(text), to: type, inserting: inserting)
            }
            #expect(refusal.rowIndex == 3)
            for part in [value, named, "column c"] {
                #expect(refusal.reason.contains(part), "\(refusal.reason)")
            }
        }
    }

    // Measured on 26.3 and 26.8: a String cast to Nullable(Int32) stores NULL for `abc`, `1.5` and 2147483648.
    @Test("Text for a Nullable column is cast to the type inside, which fails on text it cannot read")
    func nullableIsCastToTheTypeInside() throws {
        let insert = try write("abc", to: "Nullable(Int32)", inserting: true)
        #expect(insert.statement == "INSERT INTO `users` (`id`, `c`) VALUES (?, CAST(? AS Int32))")
        #expect(insert.parameters == ["1", "abc"])

        let update = try write("abc", to: "Nullable(Enum8('it\\'s' = 1))")
        #expect(update.statement.hasPrefix("ALTER TABLE `users` UPDATE `c` = CAST(? AS Enum8('it\\'s' = 1)) WHERE"))
        #expect(try write("abc", to: "Nullable(String)", inserting: true).statement.hasSuffix("VALUES (?, ?)"))
        #expect(try write(.null, to: "Nullable(Int32)", inserting: true).statement.hasSuffix("VALUES (?, ?)"))
        #expect(try write("", to: "Nullable(Int32)", inserting: true).statement.hasSuffix("VALUES (?, ?)"))
    }

    // Measured on 26.3: a String cast to Float64 stores 1e23 as the float next to it.
    @Test("A float goes out as JSON, in float notation", arguments: [
        ("1e23", "Nullable(Float64)", "Float64", "1e+23"),
        ("-0", "Float64", "Float64", "-0.0"),
        ("0.1", "Float32", "Float32", "0.1"),
        ("-inf", "Float32", "Float32", "\"-inf\""),
        ("[[1, nan],[NULL]]", "Array(Array(Nullable(Float64)))", "Array(Array(Nullable(Float64)))", "[[1.0,\"nan\"],[null]]")
    ])
    func floatIsJSON(text: String, type: String, read: String, json: String) throws {
        let insert = try write(.text(text), to: type, inserting: true)
        #expect(insert.statement == "INSERT INTO `users` (`id`, `c`) VALUES (?, JSONExtract(?, '\(read)'))")
        #expect(insert.parameters == ["1", .text(json)])

        let update = try write(.text(text), to: type)
        #expect(update.statement.hasPrefix("ALTER TABLE `users` UPDATE `c` = JSONExtract(?, '\(read)') WHERE"))
        #expect(update.parameters.first == .text(json))
        #expect(update.lookup?.checkParameters.last == .text(json))
    }

    @Test("A restored row's floats go out the same way, and a value the server held is never refused")
    func restoreWritesFloatsAsJSON() throws {
        var context = PluginRowWriteContext()
        context.columnTypeNames = ["f": "Float64", "n": "UInt8"]
        let restored = try #require(driver.generateIdentityPreservingInsert(
            table: table, schema: nil, columns: ["f", "n"], primaryKeyColumns: [], rows: [["1e23", "300"]],
            absentCells: [:], context: context
        )?.first)

        #expect(restored.statement == "INSERT INTO `users` (`f`, `n`) VALUES (JSONExtract(?, 'Float64'), ?)")
        #expect(restored.parameters == ["1e+23", "300"])
    }

    // `[nan] = [nan]` is false.
    @Test("A row holding an array of floats is found by the array's text")
    func floatArrayIsMatchedAsText() throws {
        let write = try #require(try writes(
            [delete(row: 0, original: ["1", "[nan]"])], deleted: [0], types: ["name": "Array(Float64)"]
        )?.first)

        #expect(write.lookup?.query == "SELECT _part FROM `users` WHERE `id` = ? AND toString(`name`) = ? LIMIT 2")
    }

    // `v = '2024-02-30'` reads the text as March 1.
    @Test("A row holding a Variant or a Dynamic is found by its text", arguments: [
        "Variant(Date, String)", "Array(Dynamic)", "Map(String, Dynamic)", "Tuple(a UInt8, b Variant(Date, String))"
    ])
    func guessedTypesAreMatchedAsText(type: String) throws {
        let write = try #require(try writes(
            [delete(row: 0, original: ["1", "2024-02-30"])], deleted: [0], types: ["name": type]
        )?.first)

        #expect(write.lookup?.query == "SELECT _part FROM `users` WHERE `id` = ? AND toString(`name`) = ? LIMIT 2")
    }

    // Measured on 25.8: toString of a column equals toString(CAST(text AS its type)) whatever spelling the text has.
    @Test("A JSON edit is checked against the value as the server stores it")
    func jsonCheckNormalizes() throws {
        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [(columnIndex: 1, columnName: "doc", oldValue: #"{"a":1}"#, newValue: #"{"a": 2}"#)],
            originalRow: ["1", #"{"a":1}"#]
        )
        let write = try #require(try writes([change], columns: ["id", "doc"], types: ["id": "UInt64", "doc": "JSON"])?.first)

        #expect(write.lookup?.check?.contains("NOT ifNull(toString(`doc`) = toString(CAST(? AS JSON)), 0)") == true)
    }

    // A String cast to a Map is Code 53 on 26.3 and 26.8.
    @Test("A Map is saved and checked as the one element of an array, which a String does cast to")
    func mapIsCastInAnArray() throws {
        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [(columnIndex: 1, columnName: "tags", oldValue: "{'a':1}", newValue: "{'b':2}")],
            originalRow: ["1", "{'a':1}"]
        )
        let write = try #require(try writes(
            [change], columns: ["id", "tags"], types: ["id": "UInt64", "tags": "Map(String, UInt64)"]
        )?.first)

        let cast = "CAST(?, 'Array(Map(String, UInt64))')[1]"
        #expect(write.statement.contains("UPDATE `tags` = \(cast) WHERE"))
        #expect(write.parameters.first == "[{'b':2}]")
        #expect(write.lookup?.check?.contains("NOT ifNull(toString(`tags`) = toString(\(cast)), 0)") == true)
    }

    // Measured on 25.8: equals on AggregateFunction(sum, UInt64) is Code 43, not comparable.
    @Test("A row holding an aggregate state is refused, since it cannot be found again")
    func aggregateStateIsRefused() {
        #expect(throws: PluginRowWriteRefusal.self) {
            _ = try writes([update()], types: ["name": "AggregateFunction(sum, UInt64)"])
        }
    }

    @Test("A column the server computes stays out of the match, since its saved value can be stale")
    func serverOwnedColumnsAreNotMatched() throws {
        var context = PluginRowWriteContext()
        context.serverOwnedColumns = ["total"]
        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [(columnIndex: 1, columnName: "name", oldValue: "Alice", newValue: "Bob")],
            originalRow: ["1", "Alice", "5"]
        )
        let write = try #require(try waitingDriver.generateRowWrites(
            table: table, schema: nil, columns: ["id", "name", "total"], primaryKeyColumns: [], changes: [change],
            insertedRowData: [:], deletedRowIndices: [], insertedRowIndices: [], context: context
        )?.first)

        #expect(write.lookup?.query == "SELECT _part FROM `users` WHERE `id` = ? AND `name` = ? LIMIT 2")
    }

    @Test("A change with no row to match is refused rather than written unfiltered")
    func changeWithoutOriginalRowIsRefused() {
        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [(columnIndex: 1, columnName: "name", oldValue: "a", newValue: "b")],
            originalRow: nil
        )
        #expect(throws: PluginRowWriteRefusal.self) { _ = try writes([change]) }
    }

    @Test("A delete not listed in deletedRowIndices writes nothing, and an empty set is no statement at all")
    func unlistedDeleteIsSkipped() throws {
        #expect(try writes([delete(row: 0, original: ["1", "Alice"])])?.isEmpty == true)
        #expect(try writes([])?.isEmpty == true)
    }

    @Test("An insert stays a plain INSERT, a SQL cell written as SQL and a defaulted column left out")
    func insertStaysPlain() throws {
        var change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)
        change.expressionColumns = [1]
        change.defaultColumns = [2]
        let write = try #require(try writes(
            [change], columns: ["id", "at", "note"], inserted: [0: ["7", "now()", "__DEFAULT__"]]
        )?.first)

        #expect(write.statement == "INSERT INTO `users` (`id`, `at`) VALUES (?, now())")
        #expect(write.parameters == ["7"])
        #expect(write.lookup == nil)
    }

    @Test("The text __DEFAULT__ in a column with no default mark is written as text")
    func unmarkedDefaultTextIsAValue() throws {
        let change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)
        let write = try #require(try writes(
            [change], columns: ["id", "note"], inserted: [0: ["7", "__DEFAULT__"]]
        )?.first)

        #expect(write.statement == "INSERT INTO `users` (`id`, `note`) VALUES (?, ?)")
        #expect(write.parameters == ["7", "__DEFAULT__"])
    }

    @Test("A new row that sets nothing takes every default, named through a column the server does not fill")
    func emptyInsertTakesDefaults() throws {
        var change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)
        change.defaultColumns = [0, 1]
        var context = PluginRowWriteContext()
        context.serverOwnedColumns = ["id"]
        let write = try #require(try waitingDriver.generateRowWrites(
            table: table, schema: nil, columns: columns, primaryKeyColumns: [], changes: [change],
            insertedRowData: [0: ["__DEFAULT__", "__DEFAULT__"]], deletedRowIndices: [], insertedRowIndices: [0],
            context: context
        )?.first)

        #expect(write.statement == "INSERT INTO `users` (`name`) VALUES (DEFAULT)")
    }

    @Test("A SQL cell in an update is written as SQL, and the check compares against it")
    func updateExpression() throws {
        var change = update(to: "now()")
        change.expressionColumns = [1]
        let write = try #require(try writes([change])?.first)

        #expect(write.statement.hasPrefix("ALTER TABLE `users` UPDATE `name` = now() WHERE"))
        #expect(write.parameters == ["1", "Alice"])
        #expect(write.lookup?.check?.contains("NOT ifNull(`name` = now(), 0)") == true)
    }

    @Test("A deleted row goes back with every value it had")
    func restoreInsertsEveryValue() {
        let restored = driver.generateIdentityPreservingInsert(
            table: table, schema: nil, columns: columns, primaryKeyColumns: ["id"], rows: [["1", .null]]
        )

        #expect(restored?.map { $0.statement } == ["INSERT INTO `users` (`id`, `name`) VALUES (?, ?)"])
        #expect(restored?.first?.parameters == ["1", .null])
    }

    @Test("The driver says it writes its own rows, SQL cells and UUID text, and that rows share its primary key")
    func declaresRowWrites() {
        #expect(driver.capabilities.isSuperset(of: [.rowWrites, .cellExpressions, .uuidCellText, .repeatingPrimaryKey]))
    }

    @Test("A keyed update from an import or a sync is a mutation that waits for itself")
    func rowUpdateWaitsForTheMutation() {
        let driver = driver
        driver.serverProfile = .testing(writableSettings: [.mutationsSync])

        let statement = driver.rowUpdateStatement(table: "`db`.`users`", assignments: "`name` = ?", predicate: "`id` = ?")

        #expect(statement == "ALTER TABLE `db`.`users` UPDATE `name` = ? WHERE `id` = ? SETTINGS mutations_sync = 1")
    }

    @Test("A user who may not change mutations_sync gets the plain UPDATE, which never runs in the background", arguments: [
        ClickHouseServerProfile.testing(),
        ClickHouseServerProfile(
            version: nil,
            settingLimits: [.mutationsSync: ClickHouseSettingLimits(max: 0)],
            catalog: []
        ),
    ])
    func rowUpdateWithoutTheSetting(profile: ClickHouseServerProfile) {
        let driver = driver
        driver.serverProfile = profile

        #expect(driver.rowUpdateStatement(table: "`users`", assignments: "`name` = 'b'", predicate: "`id` = 1") == nil)
        #expect(driver.rowDeleteStatement(table: "`users`", predicate: "`id` = 1") == nil)
        #expect(driver.rowDeleteStatement(table: "`users`", predicate: nil) == "TRUNCATE TABLE `users`")
    }

    @Test("A keyed delete from a sync is a waited mutation, and emptying the table truncates it")
    func rowDeleteForms() {
        let driver = driver
        driver.serverProfile = .testing(writableSettings: [.mutationsSync])

        #expect(driver.rowDeleteStatement(table: "`users`", predicate: "`id` = 1")
            == "ALTER TABLE `users` DELETE WHERE `id` = 1 SETTINGS mutations_sync = 1")
        #expect(driver.rowDeleteStatement(table: "`db`.`users`", predicate: nil) == "TRUNCATE TABLE `db`.`users`")
    }

    @Test("The immutable columns are the ones in the sorting, primary or partition key")
    func immutableColumnsQuery() {
        #expect(ClickHousePluginDriver.immutableColumnsSQL(table: "events", schema: "logs") == """
            SELECT name FROM system.columns
            WHERE database = 'logs' AND table = 'events'
            AND (is_in_sorting_key OR is_in_primary_key OR is_in_partition_key)
            """)
    }

    // Issue #5628: `ts = ?` reads the wall-clock text as the first of the two hours it names. The server's index analysis
    // drops granules for a bare `toString(ts) = ?` there (measured on 24.8, 25.8 and 26.3), which left one match of two.
    @Test("A DateTime matches both instants its text names, within a day read in the column's own time zone", arguments: [
        ("DateTime", "DateTime"),
        ("DateTime('America/New_York')", "DateTime('America/New_York')"),
        ("DateTime64(3, 'America/New_York')", "DateTime64(3, 'America/New_York')"),
        ("Nullable(DateTime('America/New_York'))", "DateTime('America/New_York')"),
    ])
    func dateTimeMatchesBothInstants(declared: String, read: String) throws {
        let change = PluginRowChange(
            rowIndex: 2,
            type: .update,
            cellChanges: [(columnIndex: 1, columnName: "hits", oldValue: "7", newValue: "999")],
            originalRow: ["2024-11-03 01:00:00", "7"]
        )
        let write = try #require(try writes(
            [change], columns: ["ts", "hits"], types: ["ts": declared, "hits": "UInt32"]
        )?.first)

        let predicate = "`ts` >= toDateTime64(CAST(? AS \(read)), 0) - INTERVAL 86400 SECOND"
            + " AND `ts` <= toDateTime64(CAST(? AS \(read)), 0) + INTERVAL 86400 SECOND"
            + " AND concat(toString(`ts`), '') = ? AND `hits` = ?"
        let bound: [PluginCellValue] = ["2024-11-03 01:00:00", "2024-11-03 01:00:00", "2024-11-03 01:00:00", "7"]
        #expect(write.statement.contains(" WHERE \(predicate) AND _part IN (?)"))
        #expect(write.parameters == ["999"] + bound)
        #expect(write.lookup?.query == "SELECT _part FROM `users` WHERE \(predicate) LIMIT 2")
        #expect(write.lookup?.parameters == bound)
        #expect(write.lookup?.check?.contains(" WHERE \(predicate) AND NOT ") == true)
        #expect(write.lookup?.checkParameters == bound + ["999"])
    }

    @Test("A LowCardinality DateTime or a type that holds DateTimes matches by text alone, and Date and NULL as before")
    func otherTimeTypes() throws {
        let write = try #require(try writes(
            [delete(row: 0, original: ["['2024-11-03 01:00:00']", "2024-11-03 01:00:00", "2024-11-03", .null, "2024-11-03 01:00:00"])],
            columns: ["times", "latest", "day", "ts", "low"],
            deleted: [0],
            types: [
                "times": "Array(DateTime('America/New_York'))",
                "latest": "SimpleAggregateFunction(max, DateTime('America/New_York'))",
                "day": "Date",
                "ts": "Nullable(DateTime)",
                "low": "LowCardinality(DateTime)",
            ]
        )?.first)

        #expect(write.lookup?.query == "SELECT _part FROM `users` WHERE concat(toString(`times`), '') = ?"
            + " AND concat(toString(`latest`), '') = ? AND `day` = ? AND `ts` IS NULL"
            + " AND concat(toString(`low`), '') = ? LIMIT 2")
    }
}
