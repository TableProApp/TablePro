//
//  RowChangeStatementFactoryCoverageTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private struct UnrelatedDriverError: Error, LocalizedError {
    var errorDescription: String? { "socket closed" }
}

@MainActor
struct RowChangeStatementFactoryCoverageTests {
    private let columns = ["_id", "name"]

    private func factory(
        table: String = "items",
        columns: [String]? = nil,
        primaryKeyColumns: [String] = ["_id"],
        databaseType: DatabaseType = DatabaseType(rawValue: "MongoDB"),
        driver: (any PluginDatabaseDriver)?
    ) -> RowChangeStatementFactory {
        RowChangeStatementFactory(
            tableName: table,
            schemaName: nil,
            columns: columns ?? self.columns,
            primaryKeyColumns: primaryKeyColumns,
            databaseType: databaseType,
            pluginDriver: driver
        )
    }

    private func nameEdit(row: Int = 0) -> RowChange {
        RowChange(
            rowID: .existing(row),
            type: .update,
            cellChanges: [CellChange(columnIndex: 1, columnName: "name", oldValue: "a", newValue: "z")],
            originalRow: [.text("\(row)"), "a"]
        )
    }

    private func writesOnlyUpdates() -> RowWriteStubDriver {
        RowWriteStubDriver { changes, _, _, _ in
            changes.filter { $0.type == .update }.map {
                PluginRowWrite(statement: "updateOne(\($0.rowIndex))", rowIndices: [$0.rowIndex])
            }
        }
    }

    // MARK: - A driver that adopts generateRowWrites

    @Test("A driver that names nothing for a new row refuses the whole save")
    func driverLeavingOutANewRowRefusesTheSave() {
        let inserted = RowID.inserted(UUID())
        let changes = [nameEdit(), RowChange(rowID: inserted, type: .insert)]

        #expect(throws: DataWriteError.changesNotWritable(table: "items", unwritten: UnwrittenRowCounts(inserts: 1))) {
            _ = try factory(driver: writesOnlyUpdates()).statements(
                for: changes, insertedRowData: [inserted: [.null, .null]], insertedRowIDs: [inserted]
            )
        }
    }

    @Test("The refusal says which kind of change cannot be written, and how many")
    func coverageRefusalNamesTheKindAndCount() {
        let error = DataWriteError.changesNotWritable(table: "items", unwritten: UnwrittenRowCounts(inserts: 1))
        #expect(error.errorDescription == "Cannot save changes to “items”. The driver cannot write a new row.")

        let several = DataWriteError.changesNotWritable(
            table: "items", unwritten: UnwrittenRowCounts(updates: 2, deletes: 1)
        )
        #expect(
            several.errorDescription
                == "Cannot save changes to “items”. The driver cannot write 2 edited rows. The driver cannot delete a row marked for deletion."
        )
        #expect(several.recoverySuggestion?.hasPrefix("Nothing was saved") == true)
    }

    @Test("A driver's refusal reaches the user with its reason and the kind of change it refused")
    func driverRefusalReachesTheUser() throws {
        let inserted = RowID.inserted(UUID())
        let driver = RowWriteStubDriver { _, _, _, _ in
            throw PluginRowWriteRefusal(rowIndex: 1, reason: "A document needs at least one field.")
        }

        do {
            _ = try factory(driver: driver).statements(
                for: [nameEdit(), RowChange(rowID: inserted, type: .insert)],
                insertedRowData: [inserted: [.null, .null]],
                insertedRowIDs: [inserted]
            )
            Issue.record("the save was not refused")
        } catch let error as DataWriteError {
            #expect(error == .changeRefused(table: "items", kind: .insert, reason: "A document needs at least one field."))
            #expect(error.errorDescription == "Cannot save the new row in “items”. A document needs at least one field.")
        }
    }

    @Test("Any other error a driver throws while writing still refuses the save")
    func unrelatedDriverErrorRefusesTheSave() {
        let driver = RowWriteStubDriver { _, _, _, _ in throw UnrelatedDriverError() }

        #expect(throws: DataWriteError.changeRefused(table: "items", kind: nil, reason: "socket closed")) {
            _ = try factory(driver: driver).statements(for: [nameEdit()])
        }
    }

    @Test("A write naming a row that is not in the save covers nothing")
    func aWriteNamingNoPendingChangeCoversNothing() {
        let driver = RowWriteStubDriver { _, _, _, _ in
            [PluginRowWrite(statement: "updateOne(7)", rowIndices: [7])]
        }

        #expect(throws: DataWriteError.changesNotWritable(table: "items", unwritten: UnwrittenRowCounts(updates: 1))) {
            _ = try factory(driver: driver).statements(for: [nameEdit()])
        }
    }

    @Test("A driver that writes every change gets its statements back as written")
    func completeDriverWriteIsKept() throws {
        let statements = try factory(driver: writesOnlyUpdates()).statements(for: [nameEdit(row: 0), nameEdit(row: 1)])
        #expect(statements.map(\.sql) == ["updateOne(0)", "updateOne(1)"])
    }

    // MARK: - A driver built before generateRowWrites

    @Test("A driver built before row writes is still held to every change, which is the save from #3132")
    func driverBuiltBeforeRowWritesIsHeldToEveryChange() {
        let driver = LegacyStatementStubDriver(generator: DocumentStyleGenerator.statements)
        let inserted = RowID.inserted(UUID())

        #expect(throws: DataWriteError.changesNotWritable(table: "items", unwritten: UnwrittenRowCounts(inserts: 1))) {
            _ = try factory(driver: driver).statements(
                for: [nameEdit(), RowChange(rowID: inserted, type: .insert)],
                insertedRowData: [inserted: [.null, .null]],
                insertedRowIDs: [inserted]
            )
        }
    }

    @Test("A driver built before row writes runs exactly the statements it batched itself")
    func driverBuiltBeforeRowWritesKeepsItsOwnStatements() throws {
        let driver = LegacyStatementStubDriver(generator: DocumentStyleGenerator.statements)
        let deletes = [
            RowChange(rowID: .existing(0), type: .delete, originalRow: ["0", "a"]),
            RowChange(rowID: .existing(1), type: .delete, originalRow: ["1", "b"]),
            RowChange(rowID: .existing(2), type: .delete, originalRow: ["2", "c"])
        ]

        let statements = try factory(driver: driver).statements(
            for: deletes, deletedRowIDs: [.existing(0), .existing(1), .existing(2)]
        )

        #expect(statements.map(\.sql) == ["deleteMany(3)"])
    }

    @Test("The default for an older driver hands each per-change call only that change's row")
    func defaultStaysLinearInTheSizeOfTheSave() throws {
        let driver = LegacyStatementStubDriver(generator: DocumentStyleGenerator.statements)
        let rowCount = 2_000
        let rowIDs = (0..<rowCount).map { _ in RowID.inserted(UUID()) }
        var rowData: [RowID: [PluginCellValue]] = [:]
        for rowID in rowIDs {
            rowData[rowID] = ["x", "y"]
        }

        let statements = try factory(driver: driver).statements(
            for: rowIDs.map { RowChange(rowID: $0, type: .insert) },
            insertedRowData: rowData,
            insertedRowIDs: Set(rowIDs)
        )

        #expect(statements.count == rowCount)
        #expect(driver.generateCallCount == rowCount + 1)
        #expect(driver.rowsHanded == rowCount * 3 * 2)
    }

    @Test("The default asks about each change once, however many values it edits")
    func defaultAsksAboutEachChangeOnce() throws {
        let driver = LegacyStatementStubDriver(generator: DocumentStyleGenerator.statements)
        let rowCount = 1_000
        let edits = (0..<rowCount).map { row in
            RowChange(
                rowID: .existing(row),
                type: .update,
                cellChanges: [
                    CellChange(columnIndex: 1, columnName: "name", oldValue: "a", newValue: "z"),
                    CellChange(columnIndex: 2, columnName: "note", oldValue: "b", newValue: "y")
                ],
                originalRow: [.text("\(row)"), "a", "b"]
            )
        }

        let statements = try factory(columns: ["_id", "name", "note"], driver: driver).statements(for: edits)

        #expect(statements.count == rowCount)
        #expect(driver.generateCallCount == 1 + rowCount)
        #expect(driver.cellsHanded == rowCount * 2 * 2)
    }

    // The refusal RedisDriverTests' `collectionValueBesideTtlRefusesTheRow` pins for this edit.
    @Test("A Redis Value edit on a list key refuses the save even beside a TTL edit it could write")
    func redisMixedEditRefusesTheValueItWouldDrop() {
        let reason = "The value of a list key cannot be edited in the grid. Change it with a command in the query editor."
        let driver = RowWriteStubDriver { _, _, _, _ in
            throw PluginRowWriteRefusal(rowIndex: 0, reason: reason)
        }
        let edit = RowChange(
            rowID: .existing(0),
            type: .update,
            cellChanges: [
                CellChange(columnIndex: 4, columnName: "Value", oldValue: "[\"a\"]", newValue: "[\"b\"]"),
                CellChange(columnIndex: 2, columnName: "TTL", oldValue: "-1", newValue: "60")
            ],
            originalRow: ["mylist", "list", "-1", "1", "[\"a\"]"]
        )

        #expect(throws: DataWriteError.changeRefused(table: "0", kind: .update, reason: reason)) {
            _ = try factory(
                table: "0", columns: ["Key", "Type", "TTL", "Length", "Value"],
                databaseType: .redis, driver: driver
            ).statements(for: [edit])
        }
    }

    @Test("A driver built before row writes that returns nil still hands generation to the host")
    func legacyNilStillMeansTheHostGenerates() throws {
        let driver = LegacyStatementStubDriver { _, _, _, _ in nil }

        let statements = try factory(databaseType: .mysql, driver: driver).statements(for: [nameEdit()])

        #expect(statements.map(\.sql) == ["UPDATE \"items\" SET \"name\" = ? WHERE \"_id\" = ?"])
    }

    // MARK: - Ownership

    @Test("A driver that refuses the ownership probe still owns statement generation")
    func ownershipProbeTreatsARefusalAsDriverOwned() {
        let refusing = RowWriteStubDriver { _, _, _, _ in
            throw PluginRowWriteRefusal(rowIndex: 0, reason: "no")
        }
        #expect(factory(driver: refusing).pluginOwnsStatementGeneration)
        #expect(factory(driver: writesOnlyUpdates()).pluginOwnsStatementGeneration)
        #expect(!factory(driver: LegacyStatementStubDriver { _, _, _, _ in nil }).pluginOwnsStatementGeneration)
        #expect(!factory(driver: nil).pluginOwnsStatementGeneration)
    }

    // MARK: - The host generator

    @Test("A new row the host has no statement for is refused rather than dropped from the save")
    func hostAllDefaultsInsertItCannotSpellIsRefused() throws {
        let engine = DatabaseType(rawValue: "ProbeEngine")
        let hostOnly = LegacyStatementStubDriver { _, _, _, _ in nil }
        let inserted = RowID.inserted(UUID())
        let allDefaults: [PluginCellValue] = [.columnDefault, .columnDefault]
        let changes = [nameEdit(), RowChange(rowID: inserted, type: .insert, expressionColumns: [0, 1])]

        let generator = try SQLStatementGenerator(
            tableName: "t", columns: columns, primaryKeyColumns: ["_id"], databaseType: engine,
            quoteIdentifier: hostOnly.quoteIdentifier
        )
        let generated = generator.generateAttributedStatements(
            from: changes, insertedRowData: [inserted: allDefaults], deletedRowIDs: [], insertedRowIDs: [inserted]
        )
        #expect(generated.map(\.kind) == [.update])

        #expect(throws: DataWriteError.rowsNotIdentifiable("t", .insert)) {
            _ = try factory(table: "t", databaseType: engine, driver: hostOnly).statements(
                for: changes, insertedRowData: [inserted: allDefaults], insertedRowIDs: [inserted]
            )
        }
    }

    @Test("A host delete statement carries every row it deletes")
    func hostDeleteBatchNamesEveryRow() throws {
        let rows: [RowID] = [.existing(0), .existing(1), .existing(2)]
        let deletes = rows.enumerated().map { offset, rowID in
            RowChange(rowID: rowID, type: .delete, originalRow: [.text("\(offset)"), "n"])
        }

        let written = try factory(databaseType: .mysql, driver: nil).rowWriteStatements(
            for: deletes, deletedRowIDs: Set(rows)
        )

        guard case .counted(let statements) = written else {
            Issue.record("the host's statements came back uncounted")
            return
        }
        #expect(statements.count == 1)
        #expect(statements.first?.rowIDs == rows)
        #expect(statements.first?.rowCount == 3)
    }

    @Test("An update with nothing to write is not a pending change")
    func updateWithNoCellsIsNotPending() throws {
        let empty = RowChange(rowID: .existing(0), type: .update, originalRow: ["0", "a"])
        let statements = try factory(databaseType: .mysql, driver: nil).statements(for: [empty])
        #expect(statements.isEmpty)
    }

    // MARK: - The save plan

    @Test("A driver's statements on a keyed table run with no row count to hold the server to")
    func buildRowWritesDoesNotCountAKeyedDriverStatement() throws {
        let manager = DataChangeManager()
        manager.configureForTable(
            tableName: "items", columns: columns, primaryKeyColumns: ["_id"],
            databaseType: DatabaseType(rawValue: "MongoDB"), generatedColumns: []
        )
        manager.pluginDriver = writesOnlyUpdates()
        manager.recordCellChange(
            rowID: .existing(0), columnIndex: 1, columnName: "name",
            oldValue: "a", newValue: "z", originalRow: ["0", "a"]
        )

        let build = try manager.buildRowWrites(database: "d", schema: nil, containsTableOperation: false)

        #expect(build.steps.map(\.statement.sql) == ["updateOne(0)"])
        #expect(build.steps.allSatisfy { $0.expectedRowCount == nil && !$0.countsMatchedRows })
    }

    @Test("A driver's own matched-row count reaches the save plan as the count the step is held to")
    func buildRowWritesTakesTheDriversMatchedRowCount() throws {
        let manager = DataChangeManager()
        manager.configureForTable(
            tableName: "items", columns: columns, primaryKeyColumns: ["_id"],
            databaseType: .snowflake, generatedColumns: []
        )
        manager.pluginDriver = RowWriteStubDriver { changes, _, _, _ in
            changes.map { PluginRowWrite(statement: "updateOne(\($0.rowIndex))", rowIndices: [$0.rowIndex], expectedRowCount: 1) }
        }
        manager.recordCellChange(
            rowID: .existing(0), columnIndex: 1, columnName: "name",
            oldValue: "a", newValue: "z", originalRow: ["0", "a"]
        )

        let build = try manager.buildRowWrites(database: "d", schema: nil, containsTableOperation: false)

        #expect(build.steps.map(\.expectedRowCount) == [1])
        #expect(build.steps.allSatisfy { $0.countsMatchedRows && !$0.matchesRowsWithoutKey })
    }

    @Test("A driver's count never raises the one row the host holds a keyless statement to")
    func driverCountNeverLoosensTheKeylessHold() throws {
        let driver = RowWriteStubDriver { changes, _, _, _ in
            changes.map { PluginRowWrite(statement: "updateOne(\($0.rowIndex))", rowIndices: [$0.rowIndex], expectedRowCount: 3) }
        }
        let written = try factory(primaryKeyColumns: [], databaseType: .mssql, driver: driver)
            .rowWriteStatements(for: [nameEdit()])

        let steps = DataWriteStep.rowWrites(written, tableName: "items", primaryKeyColumns: [])

        #expect(steps.map(\.expectedRowCount) == [1])
        #expect(steps.allSatisfy { $0.matchesRowsWithoutKey && $0.countsMatchedRows })
    }

    @Test("A keyless driver statement with a lookup is still held to its one row")
    func keylessLookupKeepsTheOneRowHold() throws {
        let driver = RowWriteStubDriver { changes, _, _, _ in
            changes.map {
                PluginRowWrite(
                    statement: "updateOne(\($0.rowIndex))",
                    rowIndices: [$0.rowIndex],
                    lookup: PluginRowLookup(query: "findTwo(\($0.rowIndex))", parameters: [], rowCount: 1, pinsRows: false),
                    expectedRowCount: 1
                )
            }
        }
        let written = try factory(primaryKeyColumns: [], databaseType: .mssql, driver: driver)
            .rowWriteStatements(for: [nameEdit()])

        let steps = DataWriteStep.rowWrites(written, tableName: "items", primaryKeyColumns: [])

        #expect(steps.map(\.expectedRowCount) == [1])
        #expect(steps.allSatisfy { $0.matchesRowsWithoutKey && $0.lookup != nil })
    }

    @Test("A driver's keyed statement through a view is held to its one row")
    func buildRowWritesHoldsAKeyedDriverStatementThroughAView() throws {
        let manager = DataChangeManager()
        manager.configureForTable(
            tableName: "v_items", columns: columns, primaryKeyColumns: ["_id"],
            databaseType: .mssql, generatedColumns: []
        )
        manager.pluginDriver = writesOnlyUpdates()
        manager.recordCellChange(
            rowID: .existing(0), columnIndex: 1, columnName: "name",
            oldValue: "a", newValue: "z", originalRow: ["0", "a"]
        )

        let build = try manager.buildRowWrites(
            database: "d", schema: nil, containsTableOperation: false, writesThroughView: true
        )

        #expect(build.steps.map(\.expectedRowCount) == [1])
        #expect(build.steps.allSatisfy { !$0.matchesRowsWithoutKey })
    }

    @Test("A keyless driver statement is not held where the engine reports no real count")
    func keylessDriverStatementOnAnEngineWithoutCountsIsNotHeld() throws {
        let written = try factory(
            primaryKeyColumns: [], databaseType: .snowflake, driver: writesOnlyUpdates()
        ).rowWriteStatements(for: [nameEdit()])

        guard case .driverWritten(let statements) = written else {
            Issue.record("the driver's statements came back as the host's")
            return
        }
        #expect(statements.map(\.keylessRowCount) == [nil])
    }

    // The PluginKit default puts every row a legacy driver wrote on its first statement, so that list is not a count.
    @Test("A driver statement that names several rows is not held to them")
    func driverStatementNamingSeveralRowsIsNotHeld() throws {
        let driver = LegacyStatementStubDriver(generator: DocumentStyleGenerator.statements)
        let written = try factory(primaryKeyColumns: [], databaseType: .mssql, driver: driver)
            .rowWriteStatements(for: [nameEdit(row: 0), nameEdit(row: 1)])

        guard case .driverWritten(let statements) = written else {
            Issue.record("the driver's statements came back as the host's")
            return
        }
        #expect(statements.count == 2)
        #expect(statements.allSatisfy { $0.keylessRowCount == nil })
    }

    @Test("A driver that writes only the first edit of a row edited around a delete refuses the save")
    func aDriverThatWritesOneRunOfARowRefusesTheSave() {
        let driver = RowWriteStubDriver { changes, _, _, _ in
            let firstUpdate = changes.first { $0.type == .update }?.rowIndex
            return changes.compactMap { change in
                guard change.type != .update || change.rowIndex == firstUpdate else { return nil }
                return PluginRowWrite(statement: "write(\(change.rowIndex))", rowIndices: [change.rowIndex])
            }
        }
        let (manager, _) = EditAroundADelete.manager(table: "items", databaseType: DatabaseType(rawValue: "MongoDB"))
        manager.pluginDriver = driver
        EditAroundADelete.record(on: manager)

        #expect(throws: DataWriteError.changesNotWritable(table: "items", unwritten: UnwrittenRowCounts(updates: 1))) {
            _ = try manager.generateSQL()
        }
    }

    @Test("A refusal counts the rows it cannot write, not the edits of each")
    func aRefusalCountsRowsNotRuns() {
        let driver = RowWriteStubDriver { changes, _, _, _ in
            changes.filter { $0.type == .delete }.map {
                PluginRowWrite(statement: "deleteOne(\($0.rowIndex))", rowIndices: [$0.rowIndex])
            }
        }
        let (manager, _) = EditAroundADelete.manager(table: "items", databaseType: DatabaseType(rawValue: "MongoDB"))
        manager.pluginDriver = driver
        EditAroundADelete.record(on: manager)

        #expect(throws: DataWriteError.changesNotWritable(table: "items", unwritten: UnwrittenRowCounts(updates: 1))) {
            _ = try manager.generateSQL()
        }
    }

    @Test("Review Changes and Save both refuse the same mixed set")
    func buildRowWritesRefusesWhatGenerateSQLRefuses() {
        let manager = DataChangeManager()
        manager.configureForTable(
            tableName: "items", columns: columns, primaryKeyColumns: ["_id"],
            databaseType: DatabaseType(rawValue: "MongoDB"), generatedColumns: []
        )
        manager.pluginDriver = LegacyStatementStubDriver(generator: DocumentStyleGenerator.statements)
        manager.recordCellChange(
            rowID: .existing(0), columnIndex: 1, columnName: "name",
            oldValue: "a", newValue: "z", originalRow: ["0", "a"]
        )
        manager.recordRowInsertion(rowID: .inserted(UUID()), values: [.null, .null])

        let expected = DataWriteError.changesNotWritable(table: "items", unwritten: UnwrittenRowCounts(inserts: 1))
        #expect(throws: expected) { _ = try manager.generateSQL() }
        #expect(throws: expected) {
            _ = try manager.buildRowWrites(database: "d", schema: nil, containsTableOperation: false)
        }
    }
}
