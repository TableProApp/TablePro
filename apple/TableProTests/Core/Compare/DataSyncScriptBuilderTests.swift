//
//  DataSyncScriptBuilderTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing
import XCTest

@testable import TablePro

// `sqlLiteral(for:)` lives only in a protocol extension, so it is statically dispatched and
// cannot be overridden here. These tests assert against the shared default, which emits
// numeric-looking text bare unless the target column type says the value is not a number.
private final class PlanQuotingDriver: PluginDriverStub, @unchecked Sendable {
    private let opening: String
    private let closing: String

    init(opening: String = "`", closing: String = "`") {
        self.opening = opening
        self.closing = closing
    }

    func quoteIdentifier(_ name: String) -> String { "\(opening)\(name)\(closing)" }

    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }
}

private final class MutationUpdateDriver: PluginDriverStub, @unchecked Sendable {
    func quoteIdentifier(_ name: String) -> String { "`\(name)`" }

    func rowUpdateStatement(table: String, assignments: String, predicate: String) -> String? {
        "ALTER TABLE \(table) UPDATE \(assignments) WHERE \(predicate) SETTINGS mutations_sync = 1"
    }

    func rowDeleteStatement(table: String, predicate: String?) -> String? {
        predicate.map { "ALTER TABLE \(table) DELETE WHERE \($0) SETTINGS mutations_sync = 1" }
    }
}

private enum PlanSyncFixture {
    static let defaultColumns = [
        CompareColumn(name: "id", sourceType: "INTEGER", targetType: "INTEGER"),
        CompareColumn(name: "name", sourceType: "VARCHAR(100)", targetType: "VARCHAR(100)")
    ]

    static func makeOptions(insert: Bool = true, update: Bool = true, delete: Bool = true) -> DataCompareOptions {
        var options = DataCompareOptions()
        options.insertMissingRows = insert
        options.updateDifferingRows = update
        options.deleteExtraRows = delete
        return options
    }

    static func makePlan(
        table: String = "users",
        schema: String? = nil,
        targetSchema: String? = nil,
        columns: [CompareColumn] = PlanSyncFixture.defaultColumns,
        keys: [String] = ["id"],
        excluded: Set<String> = []
    ) -> DataComparePlan {
        DataComparePlan(
            table: table,
            schema: schema,
            targetSchema: targetSchema,
            columns: columns,
            scope: DataTableScope(keyColumns: keys, excludedColumns: excluded),
            isEnabled: true
        )
    }

    static func driver(for databaseType: DatabaseType) -> PlanQuotingDriver {
        switch databaseType {
        case .mssql:
            return PlanQuotingDriver(opening: "[", closing: "]")
        case .postgresql, .pglite, .dameng:
            return PlanQuotingDriver(opening: "\"", closing: "\"")
        default:
            return PlanQuotingDriver()
        }
    }

    static func makeBuilder(
        plan: DataComparePlan = PlanSyncFixture.makePlan(),
        databaseType: DatabaseType = .mysql,
        sourceDatabaseType: DatabaseType? = nil,
        options: DataCompareOptions = PlanSyncFixture.makeOptions()
    ) -> DataSyncScriptBuilder {
        DataSyncScriptBuilder(
            targetDriver: driver(for: databaseType),
            targetDatabaseType: databaseType,
            sourceDatabaseType: sourceDatabaseType,
            options: options,
            plan: plan
        )
    }

    static func build(
        _ entries: [RowDiffEntry],
        plan: DataComparePlan = PlanSyncFixture.makePlan(),
        databaseType: DatabaseType = .mysql,
        options: DataCompareOptions = PlanSyncFixture.makeOptions()
    ) -> [SyncStatement] {
        makeBuilder(plan: plan, databaseType: databaseType, options: options).build(entries: entries)
    }

    static func insertEntry(_ values: [String: PluginCellValue], key: String = "1") -> RowDiffEntry {
        RowDiffEntry(kind: .insert, keyDescription: key, sourceRow: DataRow(values: values), targetRow: nil)
    }

    static func deleteEntry(_ values: [String: PluginCellValue], key: String = "1") -> RowDiffEntry {
        RowDiffEntry(kind: .delete, keyDescription: key, sourceRow: nil, targetRow: DataRow(values: values))
    }

    static func updateEntry(
        source: [String: PluginCellValue],
        target: [String: PluginCellValue],
        changed: [String],
        key: String = "1"
    ) -> RowDiffEntry {
        let sourceRow = DataRow(values: source)
        let targetRow = DataRow(values: target)
        return RowDiffEntry(
            kind: .update,
            keyDescription: key,
            sourceRow: sourceRow,
            targetRow: targetRow,
            cellDifferences: changed.map {
                CellDifference(
                    column: $0,
                    rule: .exactValue,
                    sourceValue: sourceRow.value(for: $0),
                    targetValue: targetRow.value(for: $0)
                )
            }
        )
    }

    // One row of each kind, handed over out of order, so a test can assert the buckets and the
    // order they flatten in at the same time.
    static func mixedEntries() -> [RowDiffEntry] {
        [
            deleteEntry(["id": .text("3"), "name": .text("z")], key: "3"),
            updateEntry(
                source: ["id": .text("2"), "name": .text("a")],
                target: ["id": .text("2"), "name": .text("b")],
                changed: ["name"],
                key: "2"
            ),
            insertEntry(["id": .text("1"), "name": .text("c")], key: "1")
        ]
    }

    static func verbs(_ statements: [SyncStatement]) -> [String] {
        statements.map { String($0.sql.prefix(6)) }
    }
}

final class DataSyncScriptBuilderTests: XCTestCase {
    func testInsertQuotesIdentifiersAndEscapesValues() {
        let entry = PlanSyncFixture.insertEntry(["id": .text("1"), "name": .text("O'Hara")])

        let statements = PlanSyncFixture.build([entry])

        XCTAssertEqual(statements.map(\.sql), ["INSERT INTO `users` (`id`, `name`) VALUES (1, 'O''Hara')"])
    }

    func testInsertQualifiesWithTheSchemaWhenTheTableHasOne() {
        let entry = PlanSyncFixture.insertEntry(["id": .text("1"), "name": .text("a")])

        let statements = PlanSyncFixture.build([entry], plan: PlanSyncFixture.makePlan(schema: "app"))

        XCTAssertEqual(statements.map(\.sql), ["INSERT INTO `app`.`users` (`id`, `name`) VALUES (1, 'a')"])
    }

    func testUpdateSetsNonKeyColumnsAndKeysTheWhereClause() {
        let entry = PlanSyncFixture.updateEntry(
            source: ["id": .text("1"), "name": .text("new")],
            target: ["id": .text("1"), "name": .text("old")],
            changed: ["name"]
        )

        let statements = PlanSyncFixture.build([entry])

        XCTAssertEqual(statements.map(\.sql), ["UPDATE `users` SET `name` = 'new' WHERE `id` = 1"])
    }

    func testUpdateAndDeleteTakeTheTargetDriversOwnForm() {
        let entry = PlanSyncFixture.updateEntry(
            source: ["id": .text("1"), "name": .text("new")],
            target: ["id": .text("1"), "name": .text("old")],
            changed: ["name"]
        )
        let builder = DataSyncScriptBuilder(
            targetDriver: MutationUpdateDriver(),
            targetDatabaseType: .clickhouse,
            options: PlanSyncFixture.makeOptions(),
            plan: PlanSyncFixture.makePlan()
        )

        let statements = builder.build(entries: [
            entry,
            PlanSyncFixture.deleteEntry(["id": .text("2"), "name": .text("gone")], key: "2"),
        ])

        XCTAssertEqual(statements.map(\.sql), [
            "ALTER TABLE `users` UPDATE `name` = 'new' WHERE `id` = 1 SETTINGS mutations_sync = 1",
            "ALTER TABLE `users` DELETE WHERE `id` = 2 SETTINGS mutations_sync = 1",
        ])
        XCTAssertTrue(statements[1].isRefusedByDefault)
    }

    func testUpdateLeavesOutAnUnchangedImmutableColumnAndKeepsAChangedOne() {
        let plan = PlanSyncFixture.makePlan(columns: [
            CompareColumn(name: "id", targetType: "UInt32"),
            CompareColumn(name: "ts", targetType: "UInt32"),
            CompareColumn(name: "name", targetType: "String")
        ])
        let builder = DataSyncScriptBuilder(
            targetDriver: MutationUpdateDriver(),
            targetDatabaseType: .clickhouse,
            options: PlanSyncFixture.makeOptions(),
            plan: plan,
            immutableColumns: ["TS"]
        )
        let unchanged = PlanSyncFixture.updateEntry(
            source: ["id": .text("1"), "ts": .text("5"), "name": .text("new")],
            target: ["id": .text("1"), "ts": .text("5"), "name": .text("old")],
            changed: ["name"]
        )
        let changed = PlanSyncFixture.updateEntry(
            source: ["id": .text("2"), "ts": .text("6"), "name": .text("same")],
            target: ["id": .text("2"), "ts": .text("7"), "name": .text("same")],
            changed: ["ts"],
            key: "2"
        )

        XCTAssertEqual(builder.build(entries: [unchanged, changed]).map(\.sql), [
            "ALTER TABLE `users` UPDATE `name` = 'new' WHERE `id` = 1 SETTINGS mutations_sync = 1",
            "ALTER TABLE `users` UPDATE `ts` = 6, `name` = 'same' WHERE `id` = 2 SETTINGS mutations_sync = 1",
        ])
    }

    func testUpdateIsSkippedWhenEveryColumnIsAnUnchangedKey() {
        let plan = PlanSyncFixture.makePlan(columns: [CompareColumn(name: "id", targetType: "INTEGER")])
        let entry = PlanSyncFixture.updateEntry(source: ["id": .text("1")], target: ["id": .text("1")], changed: [])

        XCTAssertTrue(PlanSyncFixture.build([entry], plan: plan).isEmpty)
    }

    func testCompositeKeyProducesConjunctionInWhereClause() {
        let plan = PlanSyncFixture.makePlan(
            columns: [
                CompareColumn(name: "tenant", targetType: "VARCHAR(20)"),
                CompareColumn(name: "id", targetType: "INTEGER"),
                CompareColumn(name: "name", targetType: "VARCHAR(100)")
            ],
            keys: ["tenant", "id"]
        )
        let entry = PlanSyncFixture.updateEntry(
            source: ["tenant": .text("a"), "id": .text("1"), "name": .text("new")],
            target: ["tenant": .text("a"), "id": .text("1"), "name": .text("old")],
            changed: ["name"],
            key: "a, 1"
        )

        let statements = PlanSyncFixture.build([entry], plan: plan)

        XCTAssertEqual(
            statements.map(\.sql),
            ["UPDATE `users` SET `name` = 'new' WHERE `tenant` = 'a' AND `id` = 1"]
        )
    }

    func testDeleteIsKeyedAndCarriesARefusedDataLossHazard() throws {
        let entry = PlanSyncFixture.deleteEntry(["id": .text("7"), "name": .text("x")], key: "7")

        let statements = PlanSyncFixture.build([entry])

        XCTAssertEqual(statements.map(\.sql), ["DELETE FROM `users` WHERE `id` = 7"])
        let delete = try XCTUnwrap(statements.first)
        XCTAssertTrue(delete.isRefusedByDefault, "a delete must be held back until it is allowed")
        XCTAssertEqual(delete.hazards.map(\.kind), [.dataLoss])
    }

    func testNullKeyUsesIsNullRatherThanEquality() {
        let entry = PlanSyncFixture.deleteEntry(["id": .null, "name": .text("x")], key: "NULL")

        let statements = PlanSyncFixture.build([entry])

        XCTAssertEqual(statements.map(\.sql), ["DELETE FROM `users` WHERE `id` IS NULL"])
    }

    func testNullValueIsWrittenAsANullLiteralOnInsert() {
        let entry = PlanSyncFixture.insertEntry(["id": .text("1"), "name": .null])

        let statements = PlanSyncFixture.build([entry])

        XCTAssertEqual(statements.map(\.sql), ["INSERT INTO `users` (`id`, `name`) VALUES (1, NULL)"])
    }

    func testNullValueIsAssignedAsANullLiteralOnUpdate() {
        let entry = PlanSyncFixture.updateEntry(
            source: ["id": .text("1"), "name": .null],
            target: ["id": .text("1"), "name": .text("old")],
            changed: ["name"]
        )

        let statements = PlanSyncFixture.build([entry])

        XCTAssertEqual(statements.map(\.sql), ["UPDATE `users` SET `name` = NULL WHERE `id` = 1"])
    }

    func testDisabledActionsProduceNoStatements() {
        let options = PlanSyncFixture.makeOptions(insert: false, update: false, delete: false)

        let statements = PlanSyncFixture.build(PlanSyncFixture.mixedEntries(), options: options)

        XCTAssertTrue(statements.isEmpty)
    }

    func testEachActionToggleGatesOnlyItsOwnKind() {
        let options = PlanSyncFixture.makeOptions(update: false)

        let statements = PlanSyncFixture.build(PlanSyncFixture.mixedEntries(), options: options)

        XCTAssertEqual(PlanSyncFixture.verbs(statements), ["INSERT", "DELETE"])
    }

    func testIdenticalAndConflictRowsNeverProduceStatements() {
        let identical = RowDiffEntry(
            kind: .identical,
            keyDescription: "1",
            sourceRow: DataRow(values: ["id": .text("1"), "name": .text("a")]),
            targetRow: DataRow(values: ["id": .text("1"), "name": .text("a")])
        )
        let conflict = RowDiffEntry(
            kind: .conflict,
            keyDescription: "2",
            sourceRow: DataRow(values: ["id": .text("2"), "name": .text("a")]),
            targetRow: DataRow(values: ["id": .text("2"), "name": .text("b")])
        )

        XCTAssertTrue(PlanSyncFixture.build([identical, conflict]).isEmpty)
    }

    func testInsertsComeBeforeUpdatesWhichComeBeforeDeletes() {
        let statements = PlanSyncFixture.build(PlanSyncFixture.mixedEntries())

        XCTAssertEqual(PlanSyncFixture.verbs(statements), ["INSERT", "UPDATE", "DELETE"])
    }

    // Every row statement targets exactly one keyed row, so the executor can catch a predicate
    // that reached none or several.
    func testEveryRowStatementExpectsExactlyOneAffectedRow() {
        let statements = PlanSyncFixture.build(PlanSyncFixture.mixedEntries())

        XCTAssertEqual(statements.map(\.expectedRowCount), [1, 1, 1])
    }
}

final class DataSyncScriptBuilderPlanTests: XCTestCase {
    // The source table lives in `staging` and the target in `public`, so qualifying with the
    // source schema would aim every write at the table the comparison read from.
    func testStatementsAreQualifiedWithTheTargetSchemaNeverTheSourceSchema() {
        let plan = PlanSyncFixture.makePlan(schema: "staging", targetSchema: "public")

        let statements = PlanSyncFixture.build(
            PlanSyncFixture.mixedEntries(), plan: plan, databaseType: .postgresql
        )

        XCTAssertEqual(statements.map(\.sql), [
            #"INSERT INTO "public"."users" ("id", "name") VALUES (1, 'c')"#,
            #"UPDATE "public"."users" SET "name" = 'a' WHERE "id" = 2"#,
            #"DELETE FROM "public"."users" WHERE "id" = 3"#
        ])
        XCTAssertFalse(statements.contains { $0.sql.contains("staging") })
    }

    // The run-wide options carry no key list at all, so the plan's own scope is the only place a
    // key predicate can come from.
    func testUpdateAndDeleteAreGeneratedFromThePlansKeyColumns() {
        var options = DataCompareOptions()
        options.deleteExtraRows = true
        let plan = PlanSyncFixture.makePlan(
            table: "accounts",
            columns: [
                CompareColumn(name: "account_id", targetType: "BIGINT"),
                CompareColumn(name: "balance", targetType: "DECIMAL(10,2)")
            ],
            keys: ["account_id"]
        )
        let entries = [
            PlanSyncFixture.updateEntry(
                source: ["account_id": .text("42"), "balance": .text("12.50")],
                target: ["account_id": .text("42"), "balance": .text("9.00")],
                changed: ["balance"],
                key: "42"
            ),
            PlanSyncFixture.deleteEntry(["account_id": .text("77"), "balance": .text("0")], key: "77")
        ]

        let statements = PlanSyncFixture.build(entries, plan: plan, options: options)

        XCTAssertEqual(statements.map(\.sql), [
            "UPDATE `accounts` SET `balance` = 12.50 WHERE `account_id` = 42",
            "DELETE FROM `accounts` WHERE `account_id` = 77"
        ])
    }

    // Without a key there is no predicate that names one row, so an unkeyed table can only be
    // inserted into.
    func testUpdateAndDeleteAreSkippedWhenThePlanHasNoKeyColumns() {
        let plan = PlanSyncFixture.makePlan(keys: [])

        let statements = PlanSyncFixture.build(PlanSyncFixture.mixedEntries(), plan: plan)

        XCTAssertEqual(PlanSyncFixture.verbs(statements), ["INSERT"])
    }

    // A bare `007` in a VARCHAR column is stored as `7`, and the source column type is not the
    // one that decides: the value lands in the target's column.
    func testTextValuesAreTypedByTheTargetColumnType() {
        let plan = PlanSyncFixture.makePlan(
            columns: [
                CompareColumn(name: "id", targetType: "INTEGER"),
                CompareColumn(name: "code", sourceType: "INTEGER", targetType: "VARCHAR(10)"),
                CompareColumn(name: "qty", sourceType: "VARCHAR(10)", targetType: "INTEGER")
            ]
        )
        let entry = PlanSyncFixture.insertEntry(["id": .text("1"), "code": .text("007"), "qty": .text("7")])

        let statements = PlanSyncFixture.build([entry], plan: plan)

        XCTAssertEqual(
            statements.map(\.sql),
            ["INSERT INTO `users` (`id`, `code`, `qty`) VALUES (1, '007', 7)"]
        )
    }

    func testTargetColumnTypeFallsBackToTheSourceTypeWhenTheTargetHasNone() {
        let plan = PlanSyncFixture.makePlan(
            columns: [
                CompareColumn(name: "id", targetType: "INTEGER"),
                CompareColumn(name: "code", sourceType: "VARCHAR(10)")
            ]
        )
        let entry = PlanSyncFixture.insertEntry(["id": .text("1"), "code": .text("007")])

        let statements = PlanSyncFixture.build([entry], plan: plan)

        XCTAssertEqual(statements.map(\.sql), ["INSERT INTO `users` (`id`, `code`) VALUES (1, '007')"])
    }

    // A bare `007` against a VARCHAR key widens the predicate to every row MySQL coerces to 7.
    func testNumericLookingTextKeyIsQuotedInThePredicate() {
        let plan = PlanSyncFixture.makePlan(
            columns: [
                CompareColumn(name: "code", targetType: "VARCHAR(10)"),
                CompareColumn(name: "name", targetType: "VARCHAR(100)")
            ],
            keys: ["code"]
        )
        let entry = PlanSyncFixture.deleteEntry(["code": .text("007"), "name": .text("x")], key: "007")

        let statements = PlanSyncFixture.build([entry], plan: plan)

        XCTAssertEqual(statements.map(\.sql), ["DELETE FROM `users` WHERE `code` = '007'"])
    }

    // Two keys that matched under a case-insensitive collation still differ byte for byte, so the
    // predicate has to carry the target's spelling while SET carries the source's.
    func testUpdateMatchesTheTargetKeyAndAssignsTheSourceKeyWhenItDiffers() {
        let plan = keyedByCode()
        let entry = PlanSyncFixture.updateEntry(
            source: ["code": .text("ABC"), "name": .text("new")],
            target: ["code": .text("abc"), "name": .text("old")],
            changed: ["code", "name"],
            key: "ABC"
        )

        let statements = PlanSyncFixture.build([entry], plan: plan)

        XCTAssertEqual(
            statements.map(\.sql),
            ["UPDATE `users` SET `name` = 'new', `code` = 'ABC' WHERE `code` = 'abc'"]
        )
    }

    func testUnchangedKeyIsNeverAssignedInSet() {
        let plan = keyedByCode()
        let entry = PlanSyncFixture.updateEntry(
            source: ["code": .text("abc"), "name": .text("new")],
            target: ["code": .text("abc"), "name": .text("old")],
            changed: ["name"],
            key: "abc"
        )

        let statements = PlanSyncFixture.build([entry], plan: plan)

        XCTAssertEqual(statements.map(\.sql), ["UPDATE `users` SET `name` = 'new' WHERE `code` = 'abc'"])
    }

    // An excluded column is left out of the comparison so an `updated_at` does not make every row
    // read as different. It is still carried across.
    func testExcludedColumnIsStillWrittenOnInsertAndUpdate() {
        let plan = PlanSyncFixture.makePlan(
            columns: [
                CompareColumn(name: "id", targetType: "INTEGER"),
                CompareColumn(name: "name", targetType: "VARCHAR(100)"),
                CompareColumn(name: "updated_at", targetType: "TIMESTAMP")
            ],
            excluded: ["updated_at"]
        )
        let entries = [
            PlanSyncFixture.insertEntry([
                "id": .text("1"), "name": .text("a"), "updated_at": .text("2026-01-01 10:00:00")
            ]),
            PlanSyncFixture.updateEntry(
                source: ["id": .text("2"), "name": .text("b"), "updated_at": .text("2026-02-02 10:00:00")],
                target: ["id": .text("2"), "name": .text("c"), "updated_at": .text("2026-01-01 00:00:00")],
                changed: ["name"],
                key: "2"
            )
        ]

        let statements = PlanSyncFixture.build(entries, plan: plan)

        XCTAssertEqual(statements.map(\.sql), [
            "INSERT INTO `users` (`id`, `name`, `updated_at`) VALUES (1, 'a', '2026-01-01 10:00:00')",
            "UPDATE `users` SET `name` = 'b', `updated_at` = '2026-02-02 10:00:00' WHERE `id` = 2"
        ])
    }

    // The engine rejects an explicit value for a generated column, so it is read and compared but
    // never written.
    func testColumnGeneratedOnTheTargetIsNeverWritten() {
        let plan = generatedNameUpper()
        let entries = [
            PlanSyncFixture.insertEntry(["id": .text("1"), "name": .text("a"), "name_upper": .text("A")]),
            PlanSyncFixture.updateEntry(
                source: ["id": .text("2"), "name": .text("b"), "name_upper": .text("B")],
                target: ["id": .text("2"), "name": .text("c"), "name_upper": .text("C")],
                changed: ["name", "name_upper"],
                key: "2"
            )
        ]

        let statements = PlanSyncFixture.build(entries, plan: plan)

        XCTAssertEqual(statements.map(\.sql), [
            "INSERT INTO `users` (`id`, `name`) VALUES (1, 'a')",
            "UPDATE `users` SET `name` = 'b' WHERE `id` = 2"
        ])
    }

    func testUpdateIsSkippedWhenOnlyAGeneratedColumnDiffers() {
        let plan = PlanSyncFixture.makePlan(
            columns: [
                CompareColumn(name: "id", targetType: "INTEGER"),
                CompareColumn(name: "total", targetType: "INTEGER", isGeneratedOnTarget: true)
            ]
        )
        let entry = PlanSyncFixture.updateEntry(
            source: ["id": .text("1"), "total": .text("9")],
            target: ["id": .text("1"), "total": .text("8")],
            changed: ["total"]
        )

        XCTAssertTrue(PlanSyncFixture.build([entry], plan: plan).isEmpty)
    }

    private func keyedByCode() -> DataComparePlan {
        PlanSyncFixture.makePlan(
            columns: [
                CompareColumn(name: "code", targetType: "VARCHAR(10)"),
                CompareColumn(name: "name", targetType: "VARCHAR(100)")
            ],
            keys: ["code"]
        )
    }

    private func generatedNameUpper() -> DataComparePlan {
        PlanSyncFixture.makePlan(
            columns: [
                CompareColumn(name: "id", targetType: "INTEGER"),
                CompareColumn(name: "name", targetType: "VARCHAR(100)"),
                CompareColumn(name: "name_upper", targetType: "VARCHAR(100)", isGeneratedOnTarget: true)
            ]
        )
    }
}

final class DataSyncScriptBuilderIdentityTests: XCTestCase {
    // PostgreSQL and SQL Server both reject an assignment to a `GENERATED ALWAYS` identity column.
    func testIdentityAlwaysColumnIsExcludedFromUpdateSet() {
        let plan = PlanSyncFixture.makePlan(
            targetSchema: "public",
            columns: [
                CompareColumn(name: "id", targetType: "BIGINT"),
                CompareColumn(name: "row_no", targetType: "BIGINT", targetIdentity: .always),
                CompareColumn(name: "name", targetType: "VARCHAR(100)")
            ]
        )
        let entry = PlanSyncFixture.updateEntry(
            source: ["id": .text("1"), "row_no": .text("5"), "name": .text("new")],
            target: ["id": .text("1"), "row_no": .text("9"), "name": .text("old")],
            changed: ["row_no", "name"]
        )

        let statements = PlanSyncFixture.build([entry], plan: plan, databaseType: .postgresql)

        XCTAssertEqual(statements.map(\.sql), [#"UPDATE "public"."users" SET "name" = 'new' WHERE "id" = 1"#])
    }

    func testPostgresFamilyInsertIntoAnIdentityAlwaysColumnOverridesTheSystemValue() {
        let entry = PlanSyncFixture.insertEntry(["id": .text("1"), "name": .text("a")])

        for databaseType in [DatabaseType.postgresql, .pglite] {
            let statements = PlanSyncFixture.build(
                [entry], plan: identityPlan(targetSchema: "public"), databaseType: databaseType
            )

            XCTAssertEqual(
                statements.map(\.sql),
                [#"INSERT INTO "public"."users" ("id", "name") OVERRIDING SYSTEM VALUE VALUES (1, 'a')"#],
                databaseType.rawValue
            )
        }
    }

    // A `BY DEFAULT` identity accepts an explicit value on its own, so the override would only be
    // noise.
    func testPostgresInsertIntoAByDefaultIdentityColumnIsPlain() {
        let plan = identityPlan(targetSchema: "public", identity: .byDefault)
        let entry = PlanSyncFixture.insertEntry(["id": .text("1"), "name": .text("a")])

        let statements = PlanSyncFixture.build([entry], plan: plan, databaseType: .postgresql)

        XCTAssertEqual(statements.map(\.sql), [#"INSERT INTO "public"."users" ("id", "name") VALUES (1, 'a')"#])
    }

    func testSQLServerBracketsTheInsertsWithAPairedIdentityInsertToggle() throws {
        let plan = identityPlan(schema: "sales", targetSchema: "dbo", type: "INT", textType: "NVARCHAR(50)")
        let entries = [
            PlanSyncFixture.insertEntry(["id": .text("1"), "name": .text("a")], key: "1"),
            PlanSyncFixture.insertEntry(["id": .text("2"), "name": .text("b")], key: "2"),
            PlanSyncFixture.updateEntry(
                source: ["id": .text("3"), "name": .text("new")],
                target: ["id": .text("3"), "name": .text("old")],
                changed: ["name"],
                key: "3"
            )
        ]

        let statements = PlanSyncFixture.build(entries, plan: plan, databaseType: .mssql)

        XCTAssertEqual(statements.map(\.sql), [
            "SET IDENTITY_INSERT [dbo].[users] ON",
            "INSERT INTO [dbo].[users] ([id], [name]) VALUES (1, N'a')",
            "INSERT INTO [dbo].[users] ([id], [name]) VALUES (2, N'b')",
            "SET IDENTITY_INSERT [dbo].[users] OFF",
            "UPDATE [dbo].[users] SET [name] = N'new' WHERE [id] = 3"
        ])
        let open = try XCTUnwrap(statements.first)
        let close = try XCTUnwrap(statements.first { $0.sql.hasSuffix("OFF") })
        guard case .opens(let openScope, let closingSQL)? = open.sessionEffect else {
            XCTFail("the ON statement must open a session scope")
            return
        }
        guard case .closes(let closeScope)? = close.sessionEffect else {
            XCTFail("the OFF statement must close the session scope")
            return
        }
        XCTAssertEqual(openScope, closeScope)
        XCTAssertEqual(closingSQL, close.sql)
        XCTAssertEqual(statements.map(\.expectedRowCount), [nil, 1, 1, nil, 1])
    }

    // DM8 takes an explicit identity value only under IDENTITY_INSERT ON and with a column list (-2723 otherwise).
    func testDamengBracketsTheInsertsWithAPairedIdentityInsertToggle() {
        let plan = identityPlan(targetSchema: "SYSDBA", type: "INT")
        let entries = [
            PlanSyncFixture.insertEntry(["id": .text("1"), "name": .text("a")], key: "1"),
            PlanSyncFixture.insertEntry(["id": .text("2"), "name": .text("b")], key: "2")
        ]

        let statements = PlanSyncFixture.build(entries, plan: plan, databaseType: .dameng)

        XCTAssertEqual(statements.map(\.sql), [
            #"SET IDENTITY_INSERT "SYSDBA"."users" ON"#,
            #"INSERT INTO "SYSDBA"."users" ("id", "name") VALUES (1, 'a')"#,
            #"INSERT INTO "SYSDBA"."users" ("id", "name") VALUES (2, 'b')"#,
            #"SET IDENTITY_INSERT "SYSDBA"."users" OFF"#
        ])
        guard case .opens(let openScope, let closingSQL)? = statements.first?.sessionEffect,
              case .closes(let closeScope)? = statements.last?.sessionEffect else {
            XCTFail("the ON and OFF statements must open and close one session scope")
            return
        }
        XCTAssertEqual(openScope, closeScope)
        XCTAssertEqual(closingSQL, statements.last?.sql)
    }

    // SQL Server allows `IDENTITY_INSERT` on one table at a time, so two tables cannot share a scope.
    func testIdentityInsertScopesDifferPerTable() throws {
        let entry = PlanSyncFixture.insertEntry(["id": .text("1"), "name": .text("a")])
        let plans = [
            identityPlan(targetSchema: "dbo", type: "INT", textType: "NVARCHAR(50)"),
            identityPlan(table: "orders", targetSchema: "dbo", type: "INT", textType: "NVARCHAR(50)"),
            identityPlan(targetSchema: "audit", type: "INT", textType: "NVARCHAR(50)")
        ]

        let scopes = try plans.map { plan -> String in
            let statements = PlanSyncFixture.build([entry], plan: plan, databaseType: .mssql)
            return try XCTUnwrap(openScope(of: statements), "the ON statement must open a session scope")
        }

        XCTAssertEqual(Set(scopes).count, 3, "each table and schema needs its own scope: \(scopes)")
    }

    func testSQLServerWritesNoIdentityInsertBracketWhenNothingIsInserted() {
        let plan = identityPlan(targetSchema: "dbo", type: "INT", textType: "NVARCHAR(50)")
        let entries = [
            PlanSyncFixture.updateEntry(
                source: ["id": .text("3"), "name": .text("new")],
                target: ["id": .text("3"), "name": .text("old")],
                changed: ["name"],
                key: "3"
            ),
            PlanSyncFixture.deleteEntry(["id": .text("4"), "name": .text("x")], key: "4")
        ]

        let statements = PlanSyncFixture.build(entries, plan: plan, databaseType: .mssql)

        XCTAssertEqual(PlanSyncFixture.verbs(statements), ["UPDATE", "DELETE"])
        XCTAssertFalse(statements.contains { $0.sql.contains("IDENTITY_INSERT") })
    }

    func testDisabledInsertsLeaveNoIdentityInsertBracketBehind() {
        let plan = identityPlan(targetSchema: "dbo", type: "INT", textType: "NVARCHAR(50)")
        let entry = PlanSyncFixture.insertEntry(["id": .text("1"), "name": .text("a")])
        let options = PlanSyncFixture.makeOptions(insert: false)

        let statements = PlanSyncFixture.build([entry], plan: plan, databaseType: .mssql, options: options)

        XCTAssertTrue(statements.isEmpty)
    }

    func testSQLServerTableWithoutAnIdentityColumnIsNotBracketed() {
        let plan = PlanSyncFixture.makePlan(
            targetSchema: "dbo",
            columns: [
                CompareColumn(name: "id", targetType: "INT"),
                CompareColumn(name: "name", targetType: "NVARCHAR(50)")
            ]
        )
        let entry = PlanSyncFixture.insertEntry(["id": .text("1"), "name": .text("a")])

        let statements = PlanSyncFixture.build([entry], plan: plan, databaseType: .mssql)

        XCTAssertEqual(statements.map(\.sql), ["INSERT INTO [dbo].[users] ([id], [name]) VALUES (1, N'a')"])
    }

    // A generated column is never written, so its identity cannot need an override either.
    func testGeneratedIdentityColumnNeitherOverridesNorIsWritten() {
        let plan = PlanSyncFixture.makePlan(
            targetSchema: "public",
            columns: [
                CompareColumn(name: "id", targetType: "BIGINT"),
                CompareColumn(
                    name: "row_no", targetType: "BIGINT", isGeneratedOnTarget: true, targetIdentity: .always
                ),
                CompareColumn(name: "name", targetType: "VARCHAR(100)")
            ]
        )
        let entry = PlanSyncFixture.insertEntry([
            "id": .text("1"), "row_no": .text("5"), "name": .text("a")
        ])

        let statements = PlanSyncFixture.build([entry], plan: plan, databaseType: .postgresql)

        XCTAssertEqual(statements.map(\.sql), [#"INSERT INTO "public"."users" ("id", "name") VALUES (1, 'a')"#])
    }

    private func openScope(of statements: [SyncStatement]) -> String? {
        guard case .opens(let scope, _)? = statements.first?.sessionEffect else { return nil }
        return scope
    }

    private func identityPlan(
        table: String = "users",
        schema: String? = nil,
        targetSchema: String? = nil,
        identity: IdentityKind = .always,
        type: String = "BIGINT",
        textType: String = "VARCHAR(100)"
    ) -> DataComparePlan {
        PlanSyncFixture.makePlan(
            table: table,
            schema: schema,
            targetSchema: targetSchema,
            columns: [
                CompareColumn(name: "id", targetType: type, targetIdentity: identity),
                CompareColumn(name: "name", targetType: textType)
            ]
        )
    }
}

final class DataSyncScriptBuilderColumnTests: XCTestCase {
    // PostgreSQL rejects `X'8950'` with "column is of type bytea but expression is of type bit".
    func testBinaryValuesUseTheTargetEnginesSpelling() {
        let statements = PlanSyncFixture.build(
            [binaryInsert()], plan: binaryPlan(targetSchema: "public"), databaseType: .postgresql
        )

        XCTAssertEqual(
            statements.map(\.sql),
            [#"INSERT INTO "public"."files" ("id", "blob") VALUES (1, decode('8950', 'hex'))"#]
        )
    }

    func testBitStringEnginesKeepTheirOwnSpelling() {
        let statements = PlanSyncFixture.build([binaryInsert()], plan: binaryPlan())

        XCTAssertEqual(statements.map(\.sql), ["INSERT INTO `files` (`id`, `blob`) VALUES (1, X'8950')"])
    }

    func testSQLServerWritesBinaryAsAZeroXLiteral() {
        let statements = PlanSyncFixture.build(
            [binaryInsert()],
            plan: binaryPlan(targetSchema: "dbo", blobType: "VARBINARY(MAX)"),
            databaseType: .mssql
        )

        XCTAssertEqual(statements.map(\.sql), ["INSERT INTO [dbo].[files] ([id], [blob]) VALUES (1, 0x8950)"])
    }

    // DM8 stores `X'8950'` as the integer 35152 and reads a bare `0x` as a syntax error.
    func testDamengWritesBinaryAsAZeroXLiteralAndEmptyAsAnEmptyString() {
        let plan = binaryPlan(targetSchema: "SYSDBA", blobType: "VARBINARY(100)")
        let empty = PlanSyncFixture.insertEntry(["id": .text("2"), "blob": .bytes(Data())], key: "2")

        let statements = PlanSyncFixture.build([binaryInsert(), empty], plan: plan, databaseType: .dameng)

        XCTAssertEqual(statements.map(\.sql), [
            #"INSERT INTO "SYSDBA"."files" ("id", "blob") VALUES (1, 0x8950)"#,
            #"INSERT INTO "SYSDBA"."files" ("id", "blob") VALUES (2, '')"#
        ])
    }

    // The three buckets exist so a caller can interleave several tables in dependency order. A
    // flat per-table inserts+updates+deletes is only correct for one table.
    func testStatementsAreBucketedByKind() {
        var statements = DataSyncStatements()
        XCTAssertTrue(statements.isEmpty)
        let builder = PlanSyncFixture.makeBuilder()

        for entry in PlanSyncFixture.mixedEntries() {
            builder.append(entry, into: &statements)
        }
        builder.finish(&statements)

        XCTAssertEqual(statements.inserts.map(\.sql), ["INSERT INTO `users` (`id`, `name`) VALUES (1, 'c')"])
        XCTAssertEqual(statements.updates.map(\.sql), ["UPDATE `users` SET `name` = 'a' WHERE `id` = 2"])
        XCTAssertEqual(statements.deletes.map(\.sql), ["DELETE FROM `users` WHERE `id` = 3"])
        XCTAssertFalse(statements.isEmpty)
        XCTAssertEqual(PlanSyncFixture.verbs(statements.flattened), ["INSERT", "UPDATE", "DELETE"])
    }

    func testFinishBracketsOnlyTheInsertBucket() {
        var statements = DataSyncStatements()
        let builder = PlanSyncFixture.makeBuilder(plan: identityFilesPlan(), databaseType: .mssql)

        for entry in PlanSyncFixture.mixedEntries() {
            builder.append(entry, into: &statements)
        }
        builder.finish(&statements)

        XCTAssertEqual(statements.inserts.map(\.sql), [
            "SET IDENTITY_INSERT [dbo].[files] ON",
            "INSERT INTO [dbo].[files] ([id], [name]) VALUES (1, N'c')",
            "SET IDENTITY_INSERT [dbo].[files] OFF"
        ])
        XCTAssertEqual(statements.updates.map(\.sql), ["UPDATE [dbo].[files] SET [name] = N'a' WHERE [id] = 2"])
        XCTAssertEqual(statements.deletes.map(\.sql), ["DELETE FROM [dbo].[files] WHERE [id] = 3"])
    }

    func testFinishAddsNothingWhenTheInsertBucketIsEmpty() {
        var statements = DataSyncStatements()
        let builder = PlanSyncFixture.makeBuilder(plan: identityFilesPlan(), databaseType: .mssql)
        let entry = PlanSyncFixture.deleteEntry(["id": .text("3"), "name": .text("z")], key: "3")

        builder.append(entry, into: &statements)
        builder.finish(&statements)

        XCTAssertTrue(statements.inserts.isEmpty)
        XCTAssertEqual(statements.deletes.count, 1)
    }

    private func binaryInsert() -> RowDiffEntry {
        PlanSyncFixture.insertEntry(["id": .text("1"), "blob": .bytes(Data([0x89, 0x50]))])
    }

    private func binaryPlan(targetSchema: String? = nil, blobType: String = "BLOB") -> DataComparePlan {
        PlanSyncFixture.makePlan(
            table: "files",
            targetSchema: targetSchema,
            columns: [
                CompareColumn(name: "id", targetType: "INTEGER"),
                CompareColumn(name: "blob", targetType: blobType)
            ]
        )
    }

    private func identityFilesPlan() -> DataComparePlan {
        PlanSyncFixture.makePlan(
            table: "files",
            targetSchema: "dbo",
            columns: [
                CompareColumn(name: "id", targetType: "INT", targetIdentity: .always),
                CompareColumn(name: "name", targetType: "NVARCHAR(50)")
            ]
        )
    }
}

// PostgreSQL reads a bit string as its digits and MySQL a BIT as its number, so a source value is respelled for the
// target: written as it came, 00000101 lands in MySQL as 101.
struct DataSyncBitRespellingTests {
    private func columns(from source: SQLTypeFamily, to target: SQLTypeFamily) -> [CompareColumn] {
        [
            CompareColumn(name: "id", sourceType: "int", targetType: "int", sourceFamily: source, targetFamily: target),
            CompareColumn(name: "flags", sourceType: "bit(8)", targetType: "bit(8)", sourceFamily: source, targetFamily: target)
        ]
    }

    @Test
    func aPostgresBitStringIsWrittenIntoMySQLAsItsNumber() {
        let statements = PlanSyncFixture.build(
            [
                PlanSyncFixture.insertEntry(["id": .text("1"), "flags": .text("00000101")]),
                PlanSyncFixture.updateEntry(
                    source: ["id": .text("2"), "flags": .text("00000110")],
                    target: ["id": .text("2"), "flags": .text("5")],
                    changed: ["flags"],
                    key: "2"
                )
            ],
            plan: PlanSyncFixture.makePlan(columns: columns(from: .postgres, to: .mysql)),
            databaseType: .mysql
        )
        let sql = statements.map { $0.sql }
        #expect(sql == [
            "INSERT INTO `users` (`id`, `flags`) VALUES (1, 5)",
            "UPDATE `users` SET `flags` = 6 WHERE `id` = 2"
        ])
    }

    @Test
    func aMySQLBitIsWrittenIntoPostgresAsItsDigits() {
        let statements = PlanSyncFixture.build(
            [PlanSyncFixture.insertEntry(["id": .text("1"), "flags": .text("5")])],
            plan: PlanSyncFixture.makePlan(columns: columns(from: .mysql, to: .postgres)),
            databaseType: .postgresql
        )
        #expect(statements.first?.sql.contains("'00000101'") == true)
    }

    @Test
    func aKeyReadFromTheTargetIsNotRespelled() {
        let plan = PlanSyncFixture.makePlan(columns: columns(from: .postgres, to: .mysql), keys: ["flags"])
        let statements = PlanSyncFixture.build(
            [PlanSyncFixture.deleteEntry(["id": .text("1"), "flags": .text("5")])],
            plan: plan,
            databaseType: .mysql
        )
        #expect(statements.first?.sql == "DELETE FROM `users` WHERE `flags` = 5")
    }
}

// A cross-engine Data Sync reshapes a value to what the target reads, the same coercion Object Copy and
// Table Transfer apply. Within one engine nothing is reshaped.
struct DataSyncCrossEngineCoercionTests {
    private func insert(_ values: [String: PluginCellValue], columns: [CompareColumn], to databaseType: DatabaseType) -> String? {
        PlanSyncFixture.build(
            [PlanSyncFixture.insertEntry(values)],
            plan: PlanSyncFixture.makePlan(columns: columns),
            databaseType: databaseType
        ).first?.sql
    }

    @Test("A PostgreSQL boolean written into a MySQL TINYINT becomes 1, not 't'")
    func postgresBooleanBecomesNumber() throws {
        let sql = try #require(insert(
            ["id": .text("1"), "active": .text("t")],
            columns: [
                CompareColumn(name: "id", sourceType: "integer", targetType: "int", sourceFamily: .postgres, targetFamily: .mysql),
                CompareColumn(name: "active", sourceType: "boolean", targetType: "tinyint(1)", sourceFamily: .postgres, targetFamily: .mysql)
            ],
            to: .mysql
        ))
        // MySQL reads both 1 and '1' as 1; the point is the PostgreSQL `t` spelling is gone.
        #expect(!sql.contains("'t'"))
        #expect(sql.contains("(1, 1)") || sql.contains("(1, '1')"))
    }

    @Test("A MySQL zero-date written into PostgreSQL becomes NULL, which PostgreSQL accepts")
    func mysqlZeroDateBecomesNull() {
        let sql = insert(
            ["id": .text("1"), "created": .text("0000-00-00")],
            columns: [
                CompareColumn(name: "id", sourceType: "int", targetType: "integer", sourceFamily: .mysql, targetFamily: .postgres),
                CompareColumn(name: "created", sourceType: "date", targetType: "date", sourceFamily: .mysql, targetFamily: .postgres)
            ],
            to: .postgresql
        )
        #expect(sql?.contains("NULL") == true)
        #expect(sql?.contains("0000-00-00") == false)
    }

    @Test("A PostgreSQL timestamptz written into a MySQL DATETIME loses the zone the target cannot hold")
    func postgresZonedTimestampLosesZone() {
        let sql = insert(
            ["id": .text("1"), "ts": .text("2024-01-01 10:00:00+07")],
            columns: [
                CompareColumn(name: "id", sourceType: "integer", targetType: "int", sourceFamily: .postgres, targetFamily: .mysql),
                CompareColumn(name: "ts", sourceType: "timestamptz", targetType: "datetime", sourceFamily: .postgres, targetFamily: .mysql)
            ],
            to: .mysql
        )
        #expect(sql?.contains("2024-01-01 10:00:00") == true)
        #expect(sql?.contains("+07") == false)
    }

    @Test("A PostgreSQL array written into a MySQL JSON column becomes a JSON array")
    func postgresArrayBecomesJSON() {
        let sql = insert(
            ["id": .text("1"), "tags": .text("{1,2,3}")],
            columns: [
                CompareColumn(name: "id", sourceType: "integer", targetType: "int", sourceFamily: .postgres, targetFamily: .mysql),
                CompareColumn(name: "tags", sourceType: "integer[]", targetType: "json", sourceFamily: .postgres, targetFamily: .mysql)
            ],
            to: .mysql
        )
        #expect(sql?.contains("[1,2,3]") == true)
        #expect(sql?.contains("{1,2,3}") == false)
    }

    // The gate that keeps a same-engine sync from reshaping a value it already reads correctly.
    @Test("A same-engine MySQL zero-date is written as it came, never turned into NULL")
    func sameEngineZeroDateIsNotCoerced() {
        let sql = insert(
            ["id": .text("1"), "created": .text("0000-00-00")],
            columns: [
                CompareColumn(name: "id", sourceType: "int", targetType: "int", sourceFamily: .mysql, targetFamily: .mysql),
                CompareColumn(name: "created", sourceType: "date", targetType: "date", sourceFamily: .mysql, targetFamily: .mysql)
            ],
            to: .mysql
        )
        #expect(sql?.contains("0000-00-00") == true)
        #expect(sql?.contains("NULL") == false)
    }
}

struct CompareDataColumnMatchTests {
    private func column(_ name: String, identity: IdentityKind? = nil) -> PluginColumnInfo {
        PluginColumnInfo(name: name, dataType: "integer", identityKind: identity)
    }

    @Test("A source column takes the target column spelled the same, even when another differs only in case")
    func exactSpellingWins() {
        let matched = CompareRunner.targetColumns(
            matching: [column("ID")], in: [column("id"), column("ID", identity: .always)]
        )
        #expect(matched["ID"]?.name == "ID")
        #expect(matched["ID"]?.identityKind == .always)
    }

    @Test("A case-folded match counts only when it is the only one")
    func foldedMatchMustBeUnique() {
        let matched = CompareRunner.targetColumns(
            matching: [column("Id"), column("Name")], in: [column("id"), column("ID"), column("name")]
        )
        #expect(matched["Id"] == nil)
        #expect(matched["Name"]?.name == "name")
    }
}

struct DataSyncUnreadableTextTests {
    private let key: PluginCellValue = .text("A\u{FFFD}B")

    private var plan: DataComparePlan {
        PlanSyncFixture.makePlan(
            columns: [
                CompareColumn(name: "code", targetType: "VARCHAR(10)"),
                CompareColumn(name: "name", targetType: "VARCHAR(100)")
            ],
            keys: ["code"]
        )
    }

    private var update: RowDiffEntry {
        PlanSyncFixture.updateEntry(
            source: ["code": key, "name": .text("new")],
            target: ["code": key, "name": .text("old")],
            changed: ["name"],
            key: "A\u{FFFD}B"
        )
    }

    private func refused(_ statements: [SyncStatement], as kind: SyncHazardKind = .notSupportedByTarget) -> Bool {
        !statements.isEmpty && statements.allSatisfy { statement in
            statement.isRefusedByDefault && statement.hazards.contains { $0.kind == kind }
        }
    }

    @Test("A SQL Server target refuses an update or delete by a key holding U+FFFD")
    func sqlServerTarget() {
        let delete = PlanSyncFixture.deleteEntry(["code": key, "name": .text("old")], key: "A\u{FFFD}B")
        let statements = PlanSyncFixture.makeBuilder(plan: plan, databaseType: .mssql).build(entries: [update, delete])
        #expect(statements.count == 2)
        #expect(refused(statements))
    }

    @Test("A key a SQL Server source read with U+FFFD refuses the update it pairs on another engine")
    func sqlServerSource() {
        let builder = PlanSyncFixture.makeBuilder(plan: plan, databaseType: .postgresql, sourceDatabaseType: .mssql)
        #expect(refused(builder.build(entries: [update])))
    }

    @Test("A value a SQL Server source read with U+FFFD is not written to the target")
    func sqlServerSourceValue() {
        let builder = PlanSyncFixture.makeBuilder(plan: plan, databaseType: .postgresql, sourceDatabaseType: .mssql)
        let insert = PlanSyncFixture.insertEntry(["code": .text("A"), "name": .text("Ren\u{FFFD}")], key: "A")
        let update = PlanSyncFixture.updateEntry(
            source: ["code": .text("A"), "name": .text("Ren\u{FFFD}")],
            target: ["code": .text("A"), "name": .text("old")],
            changed: ["name"],
            key: "A"
        )
        #expect(refused(builder.build(entries: [insert, update]), as: .dataLoss))
    }

    @Test("An update over SQL Server target text read with U+FFFD carries a warning, not a refusal")
    func sqlServerTargetValue() {
        let builder = PlanSyncFixture.makeBuilder(plan: plan, databaseType: .mssql, sourceDatabaseType: .postgresql)
        let update = PlanSyncFixture.updateEntry(
            source: ["code": .text("A"), "name": .text("Ren")],
            target: ["code": .text("A"), "name": .text("Ren\u{FFFD}")],
            changed: ["name"],
            key: "A"
        )
        let statements = builder.build(entries: [update])
        #expect(statements.count == 1)
        #expect(statements.allSatisfy { !$0.isRefusedByDefault })
        #expect(statements.first?.hazards.contains { $0.kind == .dataLoss && $0.severity == .warning } == true)
    }

    @Test("Other engines keep U+FFFD as text that names its row")
    func otherEngines() {
        let builder = PlanSyncFixture.makeBuilder(plan: plan, databaseType: .postgresql, sourceDatabaseType: .mysql)
        #expect(builder.build(entries: [update]).first?.hazards == [])
    }
}
