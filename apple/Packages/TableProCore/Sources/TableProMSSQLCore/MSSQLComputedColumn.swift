import Foundation
import TableProSQLQuoting

public struct MSSQLComputedColumn: Sendable, Equatable {
    // Nil where the catalog gave none, which is what a login without VIEW DEFINITION on the table reads.
    public let expression: String?
    public let isPersisted: Bool

    public init(expression: String?, isPersisted: Bool) {
        self.expression = expression.flatMap { $0.isEmpty ? nil : $0 }
        self.isPersisted = isPersisted
    }

    // What follows the column's name. Its type is the formula's, and NOT NULL is allowed only with PERSISTED.
    public func clause(column: String, isNullable: Bool) throws -> String {
        guard let expression else { throw MSSQLDefinitionRefusal.unreadComputedColumn(column) }
        guard let formula = MSSQLDefinitionText.expression(expression) else {
            throw MSSQLDefinitionRefusal.computedColumn(column)
        }
        guard isPersisted else { return "AS \(formula)" }
        return "AS \(formula) PERSISTED" + (isNullable ? "" : " NOT NULL")
    }

    // ALTER COLUMN takes a computed column only to add or drop PERSISTED, and sp_rename takes none. Nil stands for an
    // ordinary column.
    public static func changeRefusal(
        column: String,
        from old: MSSQLComputedColumn?,
        to new: MSSQLComputedColumn?,
        changesName: Bool,
        changesDefinition: Bool
    ) -> MSSQLDefinitionRefusal? {
        switch (old, new) {
        case (nil, nil):
            return nil
        case (nil, _?):
            return refusal(
                String(localized: """
                    SQL Server cannot turn the existing column %@ into a computed one. Drop the column and add it again.
                    """),
                column
            )
        case (_?, nil):
            return refusal(
                String(localized: """
                    SQL Server cannot turn computed column %@ into an ordinary one. Drop the column and add it again.
                    """),
                column
            )
        case let (old?, new?):
            guard let oldExpression = old.expression, let newExpression = new.expression else {
                return .unreadComputedColumn(column)
            }
            guard oldExpression == newExpression else {
                return refusal(
                    String(localized: """
                        SQL Server cannot change the formula of computed column %@. Drop the column and add it again.
                        """),
                    column
                )
            }
            guard !changesName else {
                return refusal(
                    String(localized: "SQL Server cannot rename computed column %@. Drop the column and add it again."),
                    column
                )
            }
            guard !changesDefinition else {
                return refusal(
                    String(localized: """
                        Computed column %@ takes its type, nullability and collation from its formula and cannot have \
                        a default, so SQL Server cannot change them.
                        """),
                    column
                )
            }
            return nil
        }
    }

    public static func persistedStatement(qualifiedTable: String, column: String, isPersisted: Bool) -> String {
        "ALTER TABLE \(qualifiedTable) ALTER COLUMN \(SQLQuoting.identifier(column, quote: .bracket)) "
            + (isPersisted ? "ADD PERSISTED" : "DROP PERSISTED")
    }

    private static func refusal(_ format: String, _ column: String) -> MSSQLDefinitionRefusal {
        MSSQLDefinitionRefusal(reason: String(format: format, column))
    }
}
