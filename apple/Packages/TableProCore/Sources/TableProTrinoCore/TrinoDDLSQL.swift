import Foundation

public struct TrinoColumnSpec: Sendable, Equatable {
    public let name: String
    public let type: String
    public let nullable: Bool
    public let comment: String?

    public init(name: String, type: String, nullable: Bool, comment: String?) {
        self.name = name
        self.type = type
        self.nullable = nullable
        self.comment = comment
    }
}

public enum TrinoDDLSQL {
    public static func columnDefinition(_ column: TrinoColumnSpec) -> String? {
        guard TrinoTypeMapper.isWritable(column.type) else { return nil }
        var definition = "\(TrinoIntrospectionSQL.quoteIdentifier(column.name)) \(column.type)"
        if !column.nullable {
            definition += " NOT NULL"
        }
        if let comment = column.comment, !comment.isEmpty {
            definition += " COMMENT \(TrinoIntrospectionSQL.quoteLiteral(comment))"
        }
        return definition
    }

    public static func createTable(
        qualifiedTable: String,
        columns: [TrinoColumnSpec],
        tableComment: String?,
        ifNotExists: Bool
    ) -> String? {
        let definitions = columns.compactMap(columnDefinition)
        guard !columns.isEmpty, definitions.count == columns.count else { return nil }
        let existsClause = ifNotExists ? "IF NOT EXISTS " : ""
        let body = definitions.joined(separator: ",\n  ")
        var statement = "CREATE TABLE \(existsClause)\(qualifiedTable) (\n  \(body)\n)"
        if let tableComment, !tableComment.isEmpty {
            statement += " COMMENT \(TrinoIntrospectionSQL.quoteLiteral(tableComment))"
        }
        return statement
    }

    public static func addColumn(qualifiedTable: String, column: TrinoColumnSpec) -> String? {
        columnDefinition(column).map { "ALTER TABLE \(qualifiedTable) ADD COLUMN \($0)" }
    }

    public static func dropColumn(qualifiedTable: String, name: String) -> String {
        "ALTER TABLE \(qualifiedTable) DROP COLUMN \(TrinoIntrospectionSQL.quoteIdentifier(name))"
    }

    public static func renameColumn(qualifiedTable: String, from: String, to: String) -> String {
        "ALTER TABLE \(qualifiedTable) RENAME COLUMN "
            + "\(TrinoIntrospectionSQL.quoteIdentifier(from)) TO \(TrinoIntrospectionSQL.quoteIdentifier(to))"
    }

    public static func setColumnType(qualifiedTable: String, name: String, type: String) -> String? {
        guard TrinoTypeMapper.isWritable(type) else { return nil }
        return "ALTER TABLE \(qualifiedTable) ALTER COLUMN \(TrinoIntrospectionSQL.quoteIdentifier(name)) SET DATA TYPE \(type)"
    }

    /// Nil when nothing changed, or when the server has no statement for part of the change:
    /// `requiresUnsupportedNotNull`, `requiresUnsupportedComment` and `TrinoTypeMapper.isWritable` say which part.
    public static func modifyColumn(
        qualifiedTable: String,
        old: TrinoColumnSpec,
        new: TrinoColumnSpec,
        flavor: TrinoServerFlavor
    ) -> [String]? {
        guard !requiresUnsupportedNotNull(old: old, new: new, flavor: flavor),
              !requiresUnsupportedComment(old: old, new: new, flavor: flavor) else { return nil }
        var statements: [String] = []
        if old.name != new.name {
            statements.append(renameColumn(qualifiedTable: qualifiedTable, from: old.name, to: new.name))
        }
        if old.type != new.type {
            guard let statement = setColumnType(qualifiedTable: qualifiedTable, name: new.name, type: new.type) else {
                return nil
            }
            statements.append(statement)
        }
        if old.nullable != new.nullable {
            let action = new.nullable ? "DROP" : "SET"
            let name = TrinoIntrospectionSQL.quoteIdentifier(new.name)
            statements.append("ALTER TABLE \(qualifiedTable) ALTER COLUMN \(name) \(action) NOT NULL")
        }
        if old.comment != new.comment {
            statements.append(setColumnComment(qualifiedTable: qualifiedTable, name: new.name, comment: new.comment))
        }
        return statements.isEmpty ? nil : statements
    }

    /// Trino's grammar has `DROP NOT NULL` and no `SET NOT NULL`. Presto's has both.
    public static func requiresUnsupportedNotNull(
        old: TrinoColumnSpec,
        new: TrinoColumnSpec,
        flavor: TrinoServerFlavor
    ) -> Bool {
        flavor == .trino && old.nullable && !new.nullable
    }

    /// Presto has no `COMMENT ON`.
    public static func requiresUnsupportedComment(
        old: TrinoColumnSpec,
        new: TrinoColumnSpec,
        flavor: TrinoServerFlavor
    ) -> Bool {
        flavor == .presto && old.comment != new.comment
    }

    public static func setColumnComment(qualifiedTable: String, name: String, comment: String?) -> String {
        let reference = "\(qualifiedTable).\(TrinoIntrospectionSQL.quoteIdentifier(name))"
        return "COMMENT ON COLUMN \(reference) IS \(commentValue(comment))"
    }

    public static func setTableComment(qualifiedTable: String, comment: String?) -> String {
        "COMMENT ON TABLE \(qualifiedTable) IS \(commentValue(comment))"
    }

    public static func setViewComment(qualifiedView: String, comment: String?) -> String {
        "COMMENT ON VIEW \(qualifiedView) IS \(commentValue(comment))"
    }

    public static func objectComment(qualifiedName: String, objectType: String, comment: String?) -> String? {
        switch objectType.uppercased() {
        case "TABLE":
            return setTableComment(qualifiedTable: qualifiedName, comment: comment)
        case "VIEW":
            return setViewComment(qualifiedView: qualifiedName, comment: comment)
        default:
            return nil
        }
    }

    private static func commentValue(_ comment: String?) -> String {
        guard let comment, !comment.isEmpty else { return "NULL" }
        return TrinoIntrospectionSQL.quoteLiteral(comment)
    }
}
