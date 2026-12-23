import Foundation

public struct TeradataColumnSpec: Sendable, Equatable {
    public let name: String
    public let type: String
    public let isNullable: Bool
    public let defaultValue: String?
    public let isIdentity: Bool
    public let comment: String?

    public init(
        name: String,
        type: String,
        isNullable: Bool = true,
        defaultValue: String? = nil,
        isIdentity: Bool = false,
        comment: String? = nil
    ) {
        self.name = name
        self.type = type
        self.isNullable = isNullable
        self.defaultValue = defaultValue.flatMap { $0.isEmpty ? nil : $0 }
        self.isIdentity = isIdentity
        self.comment = comment.flatMap { $0.isEmpty ? nil : $0 }
    }
}

/// The statements that put a column in place. Teradata refuses a request that holds a second statement next to a DDL
/// one, so each entry is sent on its own.
public enum TeradataColumnStatements {
    public static func definition(_ column: TeradataColumnSpec) -> String {
        var parts = [TeradataSchemaQueries.quoteIdentifier(column.name), column.type]
        if column.isIdentity {
            parts.append("GENERATED ALWAYS AS IDENTITY")
        }
        if let defaultValue = column.defaultValue {
            parts.append("DEFAULT \(defaultValue)")
        }
        if !column.isNullable {
            parts.append("NOT NULL")
        }
        return parts.joined(separator: " ")
    }

    public static func add(qualifiedTable: String, column: TeradataColumnSpec) -> [String] {
        ["ALTER TABLE \(qualifiedTable) ADD \(definition(column))"]
            + TeradataSchemaQueries.columnCommentStatements(
                qualifiedTable: qualifiedTable,
                comments: [(column: column.name, comment: column.comment)]
            )
    }

    /// `ADD` on a column that exists changes the attributes it names and leaves the rest, so only what changed is
    /// written. Allowing NULL has to be a request of its own, and comes first so the default can be taken away after it.
    public static func modify(
        qualifiedTable: String,
        old: TeradataColumnSpec,
        new: TeradataColumnSpec
    ) -> [String] {
        let name = TeradataSchemaQueries.quoteIdentifier(new.name)
        var statements: [String] = []
        if old.name != new.name {
            let oldName = TeradataSchemaQueries.quoteIdentifier(old.name)
            statements.append("ALTER TABLE \(qualifiedTable) RENAME \(oldName) TO \(name)")
        }
        if !old.isNullable, new.isNullable {
            statements.append("ALTER TABLE \(qualifiedTable) ADD \(name) NULL")
        }
        var attributes: [String] = []
        if old.type != new.type {
            attributes.append(new.type)
        }
        if old.defaultValue != new.defaultValue {
            attributes.append("DEFAULT \(new.defaultValue ?? "NULL")")
        }
        if old.isNullable, !new.isNullable {
            attributes.append("NOT NULL")
        }
        if !attributes.isEmpty {
            statements.append("ALTER TABLE \(qualifiedTable) ADD \(name) \(attributes.joined(separator: " "))")
        }
        if old.comment != new.comment {
            statements.append(TeradataSchemaQueries.columnCommentStatement(
                qualifiedTable: qualifiedTable, column: new.name, comment: new.comment
            ))
        }
        return statements
    }

    /// Whether the change takes a default off a column that refuses NULL. `DEFAULT NULL` is the only way Teradata has to
    /// remove one, and it takes that only on a nullable column.
    public static func removesDefaultOfRequiredColumn(old: TeradataColumnSpec, new: TeradataColumnSpec) -> Bool {
        old.defaultValue != nil && new.defaultValue == nil && !new.isNullable
    }
}
