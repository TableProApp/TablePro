//
//  RowWriteOperationBuilderTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing
@testable import TablePro

struct RowWriteOperationBuilderTests {
    private let columns = ["id", "name", "updated_at"]
    private let target = DataWriteTarget(database: "shop", schema: nil, table: "users")

    private func operations(
        changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]] = [:],
        deletedRowIDs: Set<RowID> = [],
        insertedRowIDs: Set<RowID> = [],
        primaryKeyColumns: [String] = ["id"],
        generatedColumns: Set<String> = [],
        containsTableOperation: Bool = false,
        writesThroughView: Bool = false,
        databaseType: DatabaseType? = nil
    ) -> [RowWriteOperation] {
        RowWriteOperationBuilder.operations(
            from: changes,
            insertedRowData: insertedRowData,
            deletedRowIDs: deletedRowIDs,
            insertedRowIDs: insertedRowIDs,
            target: target,
            columns: columns,
            primaryKeyColumns: primaryKeyColumns,
            generatedColumns: generatedColumns,
            containsTableOperation: containsTableOperation,
            writesThroughView: writesThroughView,
            databaseType: databaseType
        )
    }

    private func cellEdit(
        column: String, index: Int, from old: PluginCellValue, to new: PluginCellValue, isExpression: Bool = false
    ) -> RowChange {
        RowChange(
            rowID: .existing(0),
            type: .update,
            cellChanges: [
                CellChange(columnIndex: index, columnName: column, oldValue: old, newValue: new, newIsExpression: isExpression),
            ],
            originalRow: ["7", "Ada", "2026-01-01"]
        )
    }

    @Test("A SQL Server row read with U+FFFD stores a refusal every build reads, and the record names why")
    func unreadableTextStoresAReadableRefusal() throws {
        let edit = RowChange(
            rowID: .existing(0),
            type: .update,
            cellChanges: [
                CellChange(columnIndex: 1, columnName: "name", oldValue: "Ren\u{FFFD}", newValue: "Grace", newIsExpression: false),
            ],
            originalRow: ["7", "Ren\u{FFFD}", "2026-01-01"]
        )
        let stored = operations(changes: [edit], databaseType: .mssql)
        #expect(stored.first?.refusal == .valueTooLarge)
        #expect(operations(changes: [edit], databaseType: .postgresql).first?.refusal == nil)
        let unrelated = RowChange(
            rowID: .existing(0),
            type: .update,
            cellChanges: [
                CellChange(columnIndex: 2, columnName: "updated_at", oldValue: "2026-01-01", newValue: "2026-02-01", newIsExpression: false),
            ],
            originalRow: ["7", "Ren\u{FFFD}", "2026-01-01"]
        )
        #expect(operations(changes: [unrelated], databaseType: .mssql).first?.refusal == nil)

        let record = RewindRecord(
            id: UUID(),
            historyId: nil,
            connectionId: UUID(),
            databaseType: .mssql,
            target: target,
            capturedAt: Date(timeIntervalSince1970: 0),
            generatedColumns: [],
            identityColumns: [],
            operations: stored,
            writtenThroughView: nil
        )
        let operation = try #require(stored.first)
        #expect(record.refusal(of: operation) == .unreadableText)
        let text = try #require(String(bytes: try JSONEncoder().encode(record), encoding: .utf8))
        #expect(!text.contains("unreadableText"))
    }

    @Test("A sql_variant value is rewound only with the type it held, since its text does not say which")
    func typedValueNeedsItsType() throws {
        let variantEdit = cellEdit(column: "name", index: 1, from: "Ada", to: "1")
        let otherEdit = cellEdit(column: "updated_at", index: 2, from: "2026-01-01", to: "2026-02-01")
        let variantTypeNames = ["id": "int", "name": "sql_variant", "updated_at": "datetime2"]
        let plainTypeNames = ["id": "int", "name": "nvarchar", "updated_at": "datetime2"]
        func record(
            _ databaseType: DatabaseType, _ operations: [RowWriteOperation], typeNames: [String: String]? = nil
        ) -> RewindRecord {
            RewindRecord(
                id: UUID(),
                historyId: nil,
                connectionId: UUID(),
                databaseType: databaseType,
                target: target,
                capturedAt: Date(timeIntervalSince1970: 0),
                generatedColumns: [],
                identityColumns: [],
                columnTypeNames: typeNames ?? variantTypeNames,
                operations: operations,
                writtenThroughView: nil
            )
        }

        let variant = try #require(operations(changes: [variantEdit], databaseType: .mssql).first)
        let other = try #require(operations(changes: [otherEdit], databaseType: .mssql).first)
        let postgres = try #require(operations(changes: [variantEdit], databaseType: .postgresql).first)

        #expect(record(.mssql, [variant]).refusal(of: variant) == .typedValue)
        #expect(record(.mssql, [other]).refusal(of: other) == nil)
        #expect(record(.mssql, [other], typeNames: plainTypeNames).refusal(of: other) == nil)
        let keyed = ["id": "sql_variant", "name": "nvarchar", "updated_at": "datetime2"]
        #expect(record(.mssql, [other], typeNames: keyed).refusal(of: other) == .typedValue)

        let recorded = [variant].recording(valueTypes: [0: [1: "varchar|0|0|10|Latin1_General_CI_AS"]])[0]
        #expect(record(.mssql, [recorded]).refusal(of: recorded) == nil)
        let decoded = try JSONDecoder().decode(RowWriteOperation.self, from: JSONEncoder().encode(recorded))
        #expect(decoded == recorded)

        let wasNull = try #require(operations(changes: [
            RowChange(
                rowID: .existing(0), type: .update,
                cellChanges: [CellChange(columnIndex: 1, columnName: "name", oldValue: .null, newValue: "1", newIsExpression: false)],
                originalRow: ["7", .null, "2026-01-01"]
            ),
        ], databaseType: .mssql).first)
        #expect(record(.mssql, [wasNull]).refusal(of: wasNull) == nil)
        #expect(record(.postgresql, [postgres]).refusal(of: postgres) == nil)
    }

    @Test("An edit records the row on both sides and names only the column it wrote")
    func updateCapturesBothImages() {
        let result = operations(changes: [cellEdit(column: "name", index: 1, from: "Ada", to: "Grace")])

        #expect(result.count == 1)
        #expect(result.first?.kind == .update)
        #expect(result.first?.preImage == ["7", "Ada", "2026-01-01"])
        #expect(result.first?.postImage == ["7", "Grace", "2026-01-01"])
        #expect(result.first?.writtenColumns == ["name"])
        #expect(result.first?.isReversible == true)
    }

    @Test("A table with no primary key cannot be restored")
    func noPrimaryKeyIsRefused() {
        let result = operations(
            changes: [cellEdit(column: "name", index: 1, from: "Ada", to: "Grace")],
            primaryKeyColumns: []
        )
        #expect(result.first?.refusal == .noPrimaryKey)
    }

    @Test("A value the server computes leaves no after-image, so the row is refused")
    func serverComputedValueIsRefused() {
        let now = operations(
            changes: [cellEdit(column: "updated_at", index: 2, from: "2026-01-01", to: "NOW()", isExpression: true)]
        )
        #expect(now.first?.refusal == .serverComputedValue)

        let marker = operations(
            changes: [cellEdit(column: "updated_at", index: 2, from: "2026-01-01", to: .columnDefault, isExpression: true)]
        )
        #expect(marker.first?.refusal == .serverComputedValue)

        let text = operations(
            changes: [cellEdit(column: "updated_at", index: 2, from: "2026-01-01", to: "__DEFAULT__")]
        )
        #expect(text.first?.refusal == nil)
    }

    @Test("A generated column cannot be written back")
    func generatedColumnIsRefused() {
        let result = operations(
            changes: [cellEdit(column: "name", index: 1, from: "Ada", to: "Grace")],
            generatedColumns: ["name"]
        )
        #expect(result.first?.refusal == .serverComputedValue)
    }

    @Test("A value past the capture limit is not kept")
    func oversizedValueIsRefused() {
        let huge = String(repeating: "x", count: RowWriteOperationBuilder.maximumCapturedValueBytes + 1)
        let result = operations(changes: [cellEdit(column: "name", index: 1, from: "Ada", to: .text(huge))])
        #expect(result.first?.refusal == .valueTooLarge)
    }

    @Test("A save that also truncates or drops a table is refused whole")
    func destructiveTableOperationRefusesEveryRow() {
        let result = operations(
            changes: [cellEdit(column: "name", index: 1, from: "Ada", to: "Grace")],
            containsTableOperation: true
        )
        #expect(result.first?.refusal == .destructiveTableOperation)
    }

    @Test("A delete through a view stores a refusal every shipped build can read")
    func deleteThroughViewIsRefused() {
        let change = RowChange(rowID: .existing(0), type: .delete, originalRow: ["7", "Ada", "2026-01-01"])
        let result = operations(changes: [change], deletedRowIDs: [.existing(0)], writesThroughView: true)

        #expect(result.first?.refusal == .identityNotPreservable)
    }

    @Test("A delete keeps the whole row")
    func deleteCapturesTheRow() {
        let change = RowChange(rowID: .existing(0), type: .delete, originalRow: ["7", "Ada", "2026-01-01"])
        let result = operations(changes: [change], deletedRowIDs: [.existing(0)])

        #expect(result.first?.kind == .delete)
        #expect(result.first?.preImage == ["7", "Ada", "2026-01-01"])
        #expect(result.first?.postImage == nil)
        #expect(result.first?.isReversible == true)
    }

    @Test("An insert whose key the server chooses cannot be taken back")
    func serverAssignedKeyIsRefused() {
        let change = RowChange(rowID: .existing(0), type: .insert)
        let withMarker = operations(
            changes: [RowChange(rowID: .existing(0), type: .insert, expressionColumns: [0])],
            insertedRowData: [.existing(0): [.columnDefault, "Ada", "2026-01-01"]],
            insertedRowIDs: [.existing(0)]
        )
        #expect(withMarker.first?.refusal == .serverAssignedKey)

        let withNull = operations(
            changes: [change],
            insertedRowData: [.existing(0): [.null, "Ada", "2026-01-01"]],
            insertedRowIDs: [.existing(0)]
        )
        #expect(withNull.first?.refusal == .serverAssignedKey)
    }

    @Test("Text that reads like a function but is not marked as SQL is a value, so the edit stays reversible")
    func unmarkedFunctionTextIsAValue() {
        let result = operations(changes: [cellEdit(column: "name", index: 1, from: "Ada", to: "NOW()")])
        #expect(result.first?.refusal == nil)
        #expect(result.first?.postImage == ["7", "NOW()", "2026-01-01"])
    }

    @Test("A new row whose key is SQL gets its key from the server")
    func expressionKeyIsServerAssigned() {
        let result = operations(
            changes: [RowChange(rowID: .existing(0), type: .insert, expressionColumns: [0])],
            insertedRowData: [.existing(0): ["now()", "Ada", "2026-01-01"]],
            insertedRowIDs: [.existing(0)]
        )
        #expect(result.first?.refusal == .serverAssignedKey)
    }

    @Test("A new row with SQL in another column is server computed")
    func expressionValueIsServerComputed() {
        let result = operations(
            changes: [RowChange(rowID: .existing(0), type: .insert, expressionColumns: [2])],
            insertedRowData: [.existing(0): ["7", "Ada", "now()"]],
            insertedRowIDs: [.existing(0)]
        )
        #expect(result.first?.refusal == .serverComputedValue)

        let literal = operations(
            changes: [RowChange(rowID: .existing(0), type: .insert)],
            insertedRowData: [.existing(0): ["7", "Ada", "now()"]],
            insertedRowIDs: [.existing(0)]
        )
        #expect(literal.first?.refusal == nil)
    }

    @Test("The record keeps the order the rows were changed in after an earlier change is cancelled")
    func recordFollowsEditOrder() {
        var pending = PendingChanges()
        pending.recordCellChange(
            rowID: .existing(0), columnIndex: 1, columnName: "name",
            oldValue: "Ada", newValue: "Grace", originalRow: ["7", "Ada", "2026-01-01"]
        )
        pending.recordRowDeletion(rowID: .existing(1), originalRow: ["8", "Bo", "2026-01-01"])
        let inserted = RowID.inserted(UUID())
        pending.recordRowInsertion(rowID: inserted, values: ["9", "Bo", "2026-01-01"])
        pending.recordCellChange(
            rowID: .existing(0), columnIndex: 1, columnName: "name", oldValue: "Grace", newValue: "Ada"
        )
        #expect(pending.changes.map { $0.type } == [.insert, .delete])

        let result = operations(
            changes: pending.changes,
            insertedRowData: pending.insertedRowData,
            deletedRowIDs: pending.deletedRowIDs,
            insertedRowIDs: pending.insertedRowIDs
        )

        #expect(result.map { $0.kind } == [.delete, .insert])
    }

    @Test("A row edited around another change is one operation with its net images and both steps")
    func aRowEditedInTwoRunsIsOneOperationWithBothSteps() throws {
        var pending = PendingChanges()
        pending.recordCellChange(
            rowID: .existing(0), columnIndex: 1, columnName: "name",
            oldValue: "Ada", newValue: "Grace", originalRow: ["7", "Ada", "2026-01-01"]
        )
        pending.recordRowDeletion(rowID: .existing(1), originalRow: ["8", "Bo", "2026-01-01"])
        pending.recordCellChange(
            rowID: .existing(0), columnIndex: 2, columnName: "updated_at",
            oldValue: "2026-01-01", newValue: "2026-02-02", originalRow: ["7", "Grace", "2026-01-01"]
        )

        let result = operations(
            changes: pending.changes,
            deletedRowIDs: pending.deletedRowIDs
        )

        #expect(result.map { $0.kind } == [.update, .delete])
        let update = try #require(result.first)
        #expect(update.preImage == ["7", "Ada", "2026-01-01"])
        #expect(update.postImage == ["7", "Grace", "2026-02-02"])
        #expect(update.order == 0)
        let steps = try #require(update.steps)
        #expect(steps.map { $0.order } == [0, 2])
        #expect(steps.map { $0.columns } == [[1], [2]])
        #expect(steps.map { $0.after } == [["Grace"], ["2026-02-02"]])
        #expect(result.last?.order == 1)
        #expect(result.last?.steps == nil)
    }

    @Test("An insert carrying its own key is reversible")
    func userSuppliedKeyIsReversible() {
        let result = operations(
            changes: [RowChange(rowID: .existing(0), type: .insert)],
            insertedRowData: [.existing(0): ["7", "Ada", "2026-01-01"]],
            insertedRowIDs: [.existing(0)]
        )
        #expect(result.first?.refusal == nil)
        #expect(result.first?.postImage == ["7", "Ada", "2026-01-01"])
    }
}
