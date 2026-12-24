import Foundation
import TableProMSSQLCore
import Testing

struct MSSQLComputedColumnTests {
    private static let total = MSSQLComputedColumn(expression: "[price]*[qty]", isPersisted: false)
    private static let persisted = MSSQLComputedColumn(expression: "[price]*[qty]", isPersisted: true)
    private static let unread = MSSQLComputedColumn(expression: nil, isPersisted: false)

    private static func reason(
        from old: MSSQLComputedColumn?,
        to new: MSSQLComputedColumn?,
        changesName: Bool = false,
        changesDefinition: Bool = false
    ) -> String? {
        MSSQLComputedColumn.changeRefusal(
            column: "total", from: old, to: new, changesName: changesName, changesDefinition: changesDefinition
        )?.reason
    }

    @Test("The formula is written in one pair of parentheses, with NOT NULL only beside PERSISTED")
    func clause() throws {
        #expect(try Self.total.clause(column: "total", isNullable: false) == "AS ([price]*[qty])")
        #expect(try Self.persisted.clause(column: "total", isNullable: true) == "AS ([price]*[qty]) PERSISTED")
        #expect(try Self.persisted.clause(column: "total", isNullable: false) == "AS ([price]*[qty]) PERSISTED NOT NULL")
    }

    @Test("A formula that is not one expression, or was not read, is refused by its own reason")
    func unwritable() {
        #expect(throws: MSSQLDefinitionRefusal.computedColumn("total")) {
            try MSSQLComputedColumn(expression: "1) DROP TABLE t; --", isPersisted: false)
                .clause(column: "total", isNullable: true)
        }
        #expect(throws: MSSQLDefinitionRefusal.unreadComputedColumn("total")) {
            try Self.unread.clause(column: "total", isNullable: true)
        }
        #expect(MSSQLComputedColumn(expression: "", isPersisted: false) == Self.unread)
        #expect(MSSQLDefinitionRefusal.unreadComputedColumn("total").reason.contains("VIEW DEFINITION"))
    }

    @Test("PERSISTED is the only part of a computed column that can change in place")
    func persistedChanges() {
        #expect(Self.reason(from: Self.total, to: Self.persisted) == nil)
        #expect(Self.reason(from: Self.persisted, to: Self.total) == nil)
        #expect(Self.reason(from: Self.total, to: Self.total) == nil)
        #expect(MSSQLComputedColumn.persistedStatement(qualifiedTable: "[dbo].[t]", column: "a]b", isPersisted: true)
            == "ALTER TABLE [dbo].[t] ALTER COLUMN [a]]b] ADD PERSISTED")
        #expect(MSSQLComputedColumn.persistedStatement(qualifiedTable: "[dbo].[t]", column: "total", isPersisted: false)
            == "ALTER TABLE [dbo].[t] ALTER COLUMN [total] DROP PERSISTED")
    }

    @Test("Every other change is refused, each with a reason that names the column")
    func refusedChanges() {
        let reasons = [
            Self.reason(from: nil, to: Self.total),
            Self.reason(from: Self.total, to: nil),
            Self.reason(from: Self.total, to: MSSQLComputedColumn(expression: "[price]", isPersisted: false)),
            Self.reason(from: Self.total, to: Self.total, changesName: true),
            Self.reason(from: Self.total, to: Self.total, changesDefinition: true),
            Self.reason(from: Self.unread, to: Self.total),
        ]
        #expect(reasons.allSatisfy { $0?.contains("total") == true })
        #expect(Set(reasons.compactMap { $0 }).count == reasons.count)
        #expect(Self.reason(from: Self.unread, to: Self.unread) == Self.reason(from: Self.unread, to: Self.total))
        #expect(Self.reason(from: nil, to: nil, changesName: true, changesDefinition: true) == nil)
    }
}
