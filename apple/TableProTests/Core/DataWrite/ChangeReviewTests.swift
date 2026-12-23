//
//  ChangeReviewTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// What Review Changes lists, held against the plan Save runs.
@MainActor
struct ChangeReviewTests {
    private static let columns = ["id", "name", "email"]

    private static func manager(
        primaryKeyColumns: [String] = ["id"],
        databaseType: DatabaseType = .mysql,
        driver: (any PluginDatabaseDriver)? = nil
    ) -> DataChangeManager {
        let manager = DataChangeManager()
        manager.configureForTable(
            tableName: "users",
            columns: columns,
            primaryKeyColumns: primaryKeyColumns,
            databaseType: databaseType,
            generatedColumns: []
        )
        manager.pluginDriver = driver
        return manager
    }

    private static func plan(
        _ manager: DataChangeManager,
        databaseType: DatabaseType = .mysql,
        tableOperations: [String] = [],
        prologue: [String] = [],
        epilogue: [String] = []
    ) throws -> DataWritePlan {
        let build = try manager.buildRowWrites(
            database: "shop", schema: nil, containsTableOperation: !tableOperations.isEmpty
        )
        var plan = DataWritePlan(
            scope: DatabaseScope(connectionId: UUID(), database: "shop", schema: nil),
            databaseType: databaseType,
            steps: build.steps + tableOperations.map {
                DataWriteStep(kind: .tableOperation, statement: ParameterizedStatement(sql: $0, parameters: []))
            },
            rowOperations: build.operations,
            prologue: prologue,
            epilogue: epilogue
        )
        plan.rowTable = build.table
        return plan
    }

    private static func rename(_ id: Int, on manager: DataChangeManager, to name: PluginCellValue = "new") {
        manager.recordCellChange(
            rowID: .existing(id), columnIndex: 1, columnName: "name",
            oldValue: "old", newValue: name, originalRow: [.text("\(id)"), "old", .null]
        )
    }

    private static func delete(_ id: Int, on manager: DataChangeManager) {
        manager.recordRowDeletion(rowID: .existing(id), originalRow: [.text("\(id)"), "old", .null])
    }

    // MARK: - The same rows and SQL as the save

    @Test("Rows and statements come in the order Save runs them, each row beside its own statement")
    func rowsFollowTheSave() throws {
        let manager = Self.manager()
        Self.rename(3, on: manager)
        Self.delete(1, on: manager)
        manager.recordRowInsertion(rowID: .inserted(UUID()), values: ["9", "Ann", "a@b.c"])
        let plan = try Self.plan(manager)

        let review = plan.changeReview()

        #expect(review.statements == plan.displayStatements)
        #expect(review.items.compactMap { $0.row?.kind } == [.update, .delete, .insert])
        #expect(plan.steps.compactMap(\.rowKind) == [.update, .delete, .insert])
        #expect(review.items.map { review.statements(of: $0) } == plan.stepDisplayStatements)
        #expect(review.items[0].row?.source.change.rowID == .existing(3))
        #expect(review.sections.map { $0.table?.target.table } == ["users"])
        #expect(review.sections[0].summary == PendingChangeSummary(added: 1, edited: 1, deleted: 1))
    }

    @Test("Foreign key toggles, table operations and staged objects are listed around the rows, in their order")
    func otherStatementsKeepTheirPlace() throws {
        let manager = Self.manager()
        Self.rename(1, on: manager)
        let plan = try Self.plan(
            manager, tableOperations: ["TRUNCATE TABLE logs"], prologue: ["SET a = 0"], epilogue: ["SET a = 1"]
        )

        let review = plan.changeReview(followedBy: ["DROP TYPE mood"])

        #expect(review.statements == plan.displayStatements + ["DROP TYPE mood"])
        #expect(review.items.flatMap { review.statements(of: $0) } == review.statements)
        #expect(review.sections.map { $0.table == nil } == [true, false, true])
        #expect(review.sections.map(\.positions) == [0 ..< 1, 1 ..< 2, 2 ..< 5])
        #expect(review.holdsRows)
    }

    @Test("A plan without row edits has no rows to list")
    func tableOperationsAloneHoldNoRows() {
        let plan = DataWritePlan(
            scope: DatabaseScope(connectionId: UUID(), database: "shop", schema: nil),
            databaseType: .mysql,
            steps: [DataWriteStep(kind: .tableOperation, statement: ParameterizedStatement(sql: "DROP TABLE a", parameters: []))]
        )

        #expect(!plan.changeReview().holdsRows)
        #expect(plan.changeReview().statements == ["DROP TABLE a"])
    }

    @Test("Rows one DELETE removes are listed one by one, each with that statement")
    func batchedDeletesShareTheirStatement() throws {
        let manager = Self.manager()
        for id in 1 ... 3 { Self.delete(id, on: manager) }

        let review = try Self.plan(manager).changeReview()

        #expect(review.statements.count == 1)
        #expect(review.items.compactMap { $0.row?.source.change.rowID } == [.existing(1), .existing(2), .existing(3)])
        #expect(review.items.allSatisfy { $0.rowsWrittenTogether == 3 })
        #expect(review.items.allSatisfy { review.statements(of: $0) == review.statements })
        #expect(review.sections[0].summary.deleted == 3)
    }

    @Test("A row edited around a delete is listed at each of its steps and counted once")
    func rowEditedInTwoSteps() throws {
        let (manager, _) = EditAroundADelete.manager()
        EditAroundADelete.record(on: manager)
        let plan = try Self.plan(manager)

        let review = plan.changeReview()

        #expect(review.items.compactMap { $0.row?.kind } == [.update, .delete, .update])
        #expect(review.items.compactMap { $0.row?.changedCells.map(\.column) } == [["name"], [], ["email"]])
        #expect(review.items.map { review.statements(of: $0) } == plan.stepDisplayStatements)
        #expect(review.sections[0].summary == PendingChangeSummary(added: 0, edited: 1, deleted: 1))
    }

    @Test("A driver that doesn't say which statement writes which row has each row shown with all of them")
    func unattributedStatementsAreShared() throws {
        let mongo = DatabaseType.mongodb
        let driver = LegacyStatementStubDriver(generator: DocumentStyleGenerator.statements)
        let manager = Self.manager(databaseType: mongo, driver: driver)
        Self.rename(1, on: manager)
        Self.rename(2, on: manager)
        let plan = try Self.plan(manager, databaseType: mongo, tableOperations: ["db.logs.drop()"])

        let review = plan.changeReview()

        #expect(review.statements == ["updateOne(0)", "updateOne(1)", "db.logs.drop()"])
        #expect(review.items.map { review.statements(of: $0) } == [
            ["updateOne(0)", "updateOne(1)"], ["updateOne(0)", "updateOne(1)"], ["db.logs.drop()"]
        ])
        #expect(review.items.map(\.rowsWrittenTogether) == [2, 2, 0])
    }

    @Test("Several statements for one row stay together, and one that writes no row is listed by itself")
    func driverStatementsKeepTheirRows() throws {
        let redis = DatabaseType.redis
        let driver = RowWriteStubDriver { changes, _, _, _ in
            [PluginRowWrite(statement: "SELECT 1", rowIndices: [])]
                + changes.flatMap { change in
                    [
                        PluginRowWrite(statement: "RENAME \(change.rowIndex)", rowIndices: [change.rowIndex]),
                        PluginRowWrite(statement: "SET \(change.rowIndex)", rowIndices: [change.rowIndex])
                    ]
                }
        }
        let manager = Self.manager(databaseType: redis, driver: driver)
        Self.rename(1, on: manager)
        Self.rename(2, on: manager)

        let review = try Self.plan(manager, databaseType: redis).changeReview()

        #expect(review.items.map { $0.row == nil } == [true, false, false])
        #expect(review.items.map { review.statements(of: $0) } == [
            ["SELECT 1"], ["RENAME 0", "SET 0"], ["RENAME 1", "SET 1"]
        ])
    }

    // MARK: - What a row shows

    @Test("An update shows the old and the new value of each changed column, and is named by its key")
    func updateShowsOldAndNewValues() throws {
        let manager = Self.manager()
        Self.rename(7, on: manager, to: "")
        manager.recordCellChange(
            rowID: .existing(7), columnIndex: 2, columnName: "email",
            oldValue: .null, newValue: .text("NULL"), originalRow: ["7", "", .null]
        )

        let row = try #require(try Self.plan(manager).changeReview().items.first?.row)

        #expect(row.changedCells.map(\.column) == ["name", "email"])
        #expect(row.changedCells.map(\.old.value) == [.text("old"), .null])
        #expect(row.changedCells.map(\.new.value) == [.text(""), .text("NULL")])
        #expect(row.namingCells.map(\.column) == ["id"])
        #expect(row.storedCells.map(\.value.value) == [.text("7")])
    }

    @Test("A changed key names the row by the key the statement looks for")
    func changedKeyKeepsTheOldName() throws {
        let manager = Self.manager()
        manager.recordCellChange(
            rowID: .existing(1), columnIndex: 0, columnName: "id",
            oldValue: "1", newValue: "8", originalRow: ["1", "old", .null]
        )

        let row = try #require(try Self.plan(manager).changeReview().items.first?.row)

        #expect(row.namingCells.map(\.value.value) == [.text("1")])
        #expect(row.changedCells.map(\.new.value) == [.text("8")])
    }

    @Test("A row of a table without a key is named by its first values and shows the whole row it matches")
    func keylessRowIsNamedByItsValues() throws {
        let manager = Self.manager(primaryKeyColumns: [])
        Self.delete(4, on: manager)

        let row = try #require(try Self.plan(manager).changeReview().items.first?.row)

        #expect(row.namingCells.map(\.column) == ["id", "name"])
        #expect(row.storedCells.map(\.column) == Self.columns)
    }

    @Test("A new row whose key the server fills in is named by the values it has")
    func newRowWithADefaultKey() throws {
        let manager = Self.manager()
        manager.recordRowInsertion(
            rowID: .inserted(UUID()), values: [.columnDefault, "Ann", .null], expressionColumns: [0]
        )

        let row = try #require(try Self.plan(manager).changeReview().items.first?.row)

        #expect(row.namingCells.map(\.column) == ["name"])
        #expect(row.storedCells.map { ReviewedValueText($0.value, nullDisplay: "NULL").text } == ["DEFAULT", "Ann", "NULL"])
    }

    // The driver is handed a default spelled `__DEFAULT__`, which the user never typed.
    @Test("A default a driver writes is shown as the default, not as the driver's spelling of it")
    func driverDefaultIsShownAsStaged() throws {
        let mongo = DatabaseType.mongodb
        let driver = RowWriteStubDriver { changes, _, _, _ in
            changes.map { PluginRowWrite(statement: "write(\($0.rowIndex))", rowIndices: [$0.rowIndex]) }
        }
        let manager = Self.manager(databaseType: mongo, driver: driver)
        manager.recordRowInsertion(
            rowID: .inserted(UUID()), values: [.columnDefault, "Ann", .null], expressionColumns: [0]
        )

        let row = try #require(try Self.plan(manager, databaseType: mongo).changeReview().items.first?.row)

        #expect(row.storedCells.first?.value == ReviewedValue(value: .columnDefault, isExpression: true))
    }

    @Test("A value left on the server is shown as not loaded, never as NULL")
    func unloadedValueIsNotNull() throws {
        let page = TableRows.from(
            queryRows: [["1", "old", .null]],
            columns: Self.columns,
            columnTypes: [.integer(rawType: "INT"), .text(rawType: "VARCHAR"), .blob(rawType: "LONGBLOB")],
            unloadedCells: [0: [2: 5_242_880]]
        )
        let loaded = try #require(page.materializedRow(at: 0))
        let manager = Self.manager()
        manager.recordRowDeletion(rowID: loaded.id, originalRow: Array(loaded.values))

        let review = try Self.plan(manager).changeReview(cells: ChangeReviewCells(page))
        let email = try #require(review.items.first?.row?.storedCells.last)

        #expect(email.value.unloaded?.byteCount == 5_242_880)
        #expect(ReviewedValueText(email.value, nullDisplay: "NULL").text != "NULL")
    }

    @Test("Thousands of rows a driver can't tell apart keep one range of statements each")
    func manySharedRowsStaySmall() throws {
        let mongo = DatabaseType.mongodb
        let driver = LegacyStatementStubDriver { changes, _, _, _ in
            changes.map { (statement: "updateOne(\($0.rowIndex))", parameters: []) }
        }
        let manager = Self.manager(databaseType: mongo, driver: driver)
        for id in 0 ..< 2_000 { Self.rename(id, on: manager) }

        let review = try Self.plan(manager, databaseType: mongo).changeReview()

        #expect(review.items.count == 2_000)
        #expect(review.items.allSatisfy { $0.statementRanges == [0 ..< 2_000] })
    }
}
