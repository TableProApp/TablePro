//
//  ForeignKeyJumpTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
private final class FollowRecorder {
    var followed: [(value: String, table: String)] = []
}

@MainActor
struct ForeignKeyJumpTests {
    private static let customer = ForeignKeyInfo(
        name: "fk_orders_customer",
        column: "customer_id",
        referencedTable: "customers",
        referencedColumn: "id"
    )

    private func makeField(
        rows: [[String?]] = [["13"]],
        foreignKeys: [String: ForeignKeyInfo] = ["customer_id": ForeignKeyJumpTests.customer],
        unloadedCells: [Set<Int>] = [],
        binaryColumns: Set<Int> = []
    ) throws -> FieldEditState {
        let state = MultiRowEditState()
        state.configure(
            rowIDs: rows.indices.map { .existing($0) },
            allRows: rows,
            unloadedCells: unloadedCells,
            columns: ["customer_id"],
            columnTypes: [.integer(rawType: "INT")],
            foreignKeys: foreignKeys,
            binaryColumns: binaryColumns
        )
        return try #require(state.fields.first)
    }

    @Test("A foreign key field goes to the referenced table's row with its value")
    func jumpFollowsTheKey() throws {
        let recorder = FollowRecorder()
        let field = try makeField()

        let jump = try #require(ForeignKeyJump(field: field, among: [field]) { recorder.followed.append(($0, $1.referencedTable)) })
        jump.perform()

        #expect(field.foreignKey == Self.customer)
        #expect(jump.title == String(format: String(localized: "Go to %1$@ %2$@"), "customers", "13"))
        #expect(recorder.followed.count == 1)
        #expect(recorder.followed.first?.value == "13")
        #expect(recorder.followed.first?.table == "customers")
    }

    private func tenantFields(_ rows: [[String?]], columns: [String] = ["customer_id", "tenant_id"]) -> [FieldEditState] {
        let state = MultiRowEditState()
        state.configure(
            rowIDs: rows.indices.map { .existing($0) },
            allRows: rows,
            columns: columns,
            columnTypes: columns.map { _ in .integer(rawType: "INT") },
            foreignKeys: ForeignKeyConstraintSpan.byColumn([
                ForeignKeyInfo(name: "fk", column: "customer_id", referencedTable: "customers", referencedColumn: "id"),
                ForeignKeyInfo(name: "fk", column: "tenant_id", referencedTable: "customers", referencedColumn: "tenant")
            ])
        )
        return state.fields
    }

    @Test("A key of several columns goes with the row's other columns, and nowhere from a NULL or rows that disagree")
    func compositeKeyJump() throws {
        var followed: [JSONForeignKeyRef] = []
        func jump(_ fields: [FieldEditState]) throws -> ForeignKeyJump? {
            ForeignKeyJump(field: try #require(fields.first), among: fields) { followed.append($1) }
        }

        try #require(try jump(tenantFields([["13", "3"]]))).perform()
        #expect(followed.first?.siblings.map(\.column) == ["tenant_id"])
        #expect(followed.first?.siblings.map(\.value) == [.text("3")])
        #expect(try jump(tenantFields([["13", nil]])) == nil)
        #expect(try jump(tenantFields([["13", "3"], ["13", "4"]])) == nil)

        try #require(try jump(tenantFields([["13"]], columns: ["customer_id"]))).perform()
        #expect(followed.last?.siblings.first?.value == PluginCellValue?.none)
    }

    @Test("A typed key is followed as typed")
    func typedKeyIsFollowed() throws {
        var field = try makeField()
        field.pendingValue = "21"

        #expect(field.followedForeignKeyValue == "21")
    }

    @Test("No jump from NULL, an empty key, rows that disagree, an unread value, or a column with no key")
    func nothingToFollow() throws {
        #expect(try makeField(rows: [[nil]]).followedForeignKeyValue == nil)
        #expect(try makeField(rows: [[""]]).followedForeignKeyValue == nil)
        #expect(try makeField(rows: [["13"], ["14"]]).followedForeignKeyValue == nil)
        #expect(try makeField(unloadedCells: [[0]]).followedForeignKeyValue == nil)
        #expect(try makeField(foreignKeys: [:]).followedForeignKeyValue == nil)
    }

    @Test("No jump from a staged NULL, DEFAULT, SQL expression or removal")
    func stagedValuesAreNotFollowed() throws {
        var pendingNull = try makeField()
        pendingNull.isPendingNull = true
        var pendingDefault = try makeField()
        pendingDefault.isPendingDefault = true
        var expression = try makeField()
        expression.pendingValue = "nextval('customers_id_seq')"
        expression.isPendingExpression = true
        var removal = try makeField()
        removal.isPendingRemoval = true

        for staged in [pendingNull, pendingDefault, expression, removal] {
            #expect(staged.followedForeignKeyValue == nil)
        }
    }

    @Test("Every selected row holding the same key can be followed")
    func agreeingRowsAreFollowed() throws {
        #expect(try makeField(rows: [["13"], ["13"]]).followedForeignKeyValue == "13")
    }

    // A BLOB key read as Latin-1 text matched no row on the referenced table.
    @Test("A binary key offers no jump")
    func binaryKeyIsNotFollowed() throws {
        #expect(try makeField(rows: [["AB"]], binaryColumns: [0]).followedForeignKeyValue == nil)
    }

    @Test("A list with no way to follow a key, as a data file's, offers no jump")
    func noFollowActionNoJump() throws {
        #expect(ForeignKeyJump(field: try makeField(), among: [], follow: nil) == nil)
    }
}
