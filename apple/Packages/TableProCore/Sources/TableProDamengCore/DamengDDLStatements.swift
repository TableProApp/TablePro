import Foundation
import TableProSQLGrammar

public struct DamengDDLColumn: Sendable, Equatable {
    public var name: String
    public var dataType: String
    public var defaultValue: String?
    public var isNullable: Bool
    public var autoIncrement: Bool
    // Nil on a column the user just added, which is written as IDENTITY(1,1).
    public var identity: DamengIdentity?
    public var isPrimaryKey: Bool
    public var comment: String?

    public init(
        name: String,
        dataType: String,
        defaultValue: String? = nil,
        isNullable: Bool = true,
        autoIncrement: Bool = false,
        isPrimaryKey: Bool = false,
        comment: String? = nil
    ) {
        self.init(
            name: name,
            dataType: dataType,
            defaultValue: defaultValue,
            isNullable: isNullable,
            autoIncrement: autoIncrement,
            identity: nil,
            isPrimaryKey: isPrimaryKey,
            comment: comment
        )
    }

    public init(
        name: String,
        dataType: String,
        defaultValue: String? = nil,
        isNullable: Bool = true,
        autoIncrement: Bool = false,
        identity: DamengIdentity?,
        isPrimaryKey: Bool = false,
        comment: String? = nil
    ) {
        self.name = name
        self.dataType = dataType
        self.defaultValue = defaultValue
        self.isNullable = isNullable
        self.autoIncrement = autoIncrement
        self.identity = identity
        self.isPrimaryKey = isPrimaryKey
        self.comment = comment
    }

    var effectiveIdentity: DamengIdentity? {
        autoIncrement ? identity ?? DamengIdentity(seed: "1", increment: "1") : nil
    }
}

public enum DamengIdentityChange: Sendable, Equatable {
    case addedOrRemoved
    case seedOrIncrement
}

// `table` arrives qualified and quoted. `quote` and `literal` are the driver's own, so a literal follows the session's
// BACKSLASH_ESCAPE mode.
public enum DamengDDLStatements {
    public static let sequenceTemplate = """
        CREATE SEQUENCE sequence_name
            INCREMENT BY 1
            START WITH 1
            NOCYCLE
            CACHE 20;
        """

    // The statement takes a type and a default as SQL, whether the catalog or the user wrote them, so each has to be one
    // type or one expression.
    public static func isSingleFragment(type: String, defaultValue: String?) -> Bool {
        let databaseTypeId = DamengTableDDL.databaseTypeId
        guard SQLExpressionFragment.isSingleType(type, databaseTypeId: databaseTypeId) else { return false }
        guard let defaultValue = nonEmpty(defaultValue) else { return true }
        return SQLExpressionFragment.isSingleExpression(defaultValue, databaseTypeId: databaseTypeId)
    }

    // Digits rather than `Int64`: SQL Server has a `decimal(38,0)` identity, and a copy carries its seed here.
    public static func hasWritableIdentity(_ column: DamengDDLColumn) -> Bool {
        guard let identity = column.effectiveIdentity else { return true }
        return [identity.seed, identity.increment].allSatisfy { text in
            let scalars = text.unicodeScalars
            let digits = scalars.first == "-" || scalars.first == "+" ? scalars.dropFirst() : scalars[...]
            return !digits.isEmpty && digits.allSatisfy { ("0"..."9").contains($0) }
        }
    }

    // Nil when `hasWritableIdentity` is false.
    public static func columnDefinition(
        _ column: DamengDDLColumn,
        inlinePrimaryKey: Bool,
        quote: (String) -> String
    ) -> String? {
        guard hasWritableIdentity(column) else { return nil }
        var definition = "\(quote(column.name)) \(column.dataType.uppercased())"
        if let identity = column.effectiveIdentity {
            definition += " IDENTITY(\(identity.seed),\(identity.increment))"
        }
        if let defaultValue = nonEmpty(column.defaultValue) {
            definition += " DEFAULT \(defaultValue)"
        }
        if !column.isNullable {
            definition += " NOT NULL"
        }
        if inlinePrimaryKey, column.isPrimaryKey {
            definition += " PRIMARY KEY"
        }
        return definition
    }

    public static func addColumn(
        _ column: DamengDDLColumn,
        table: String,
        quote: (String) -> String,
        literal: (String) -> String
    ) -> [String] {
        guard let definition = columnDefinition(column, inlinePrimaryKey: false, quote: quote) else { return [] }
        var statements = ["ALTER TABLE \(table) ADD \(definition)"]
        if let comment = nonEmpty(column.comment) {
            statements.append(columnComment(comment, column: column.name, table: table, quote: quote, literal: literal))
        }
        return statements
    }

    // Nothing an ALTER can make, so the rest of the edit would save without it: `modifyColumn` says why.
    public static func identityChange(from old: DamengDDLColumn, to new: DamengDDLColumn) -> DamengIdentityChange? {
        guard old.autoIncrement == new.autoIncrement else { return .addedOrRemoved }
        return old.effectiveIdentity == new.effectiveIdentity ? nil : .seedOrIncrement
    }

    // Measured on DM8 8.1: MODIFY keeps a NOT NULL or a default it is not told to drop, so dropping one is spelled out,
    // and it refuses IDENTITY on every column (-2654 on the identity column, -2664 on any other).
    public static func modifyColumn(
        from old: DamengDDLColumn,
        to new: DamengDDLColumn,
        table: String,
        quote: (String) -> String,
        literal: (String) -> String
    ) -> [String] {
        var statements: [String] = []
        if old.name != new.name {
            statements.append("ALTER TABLE \(table) RENAME COLUMN \(quote(old.name)) TO \(quote(new.name))")
        }
        let oldDefault = nonEmpty(old.defaultValue)
        let newDefault = nonEmpty(new.defaultValue)
        let typeChanged = old.dataType.caseInsensitiveCompare(new.dataType) != .orderedSame
        if typeChanged || old.isNullable != new.isNullable || oldDefault != newDefault {
            var definition = "\(quote(new.name)) \(new.dataType.uppercased())"
            if let newDefault {
                definition += " DEFAULT \(newDefault)"
            } else if oldDefault != nil {
                definition += " DEFAULT NULL"
            }
            if !new.isNullable {
                definition += " NOT NULL"
            } else if !old.isNullable {
                definition += " NULL"
            }
            statements.append("ALTER TABLE \(table) MODIFY \(definition)")
        }
        if nonEmpty(old.comment) != nonEmpty(new.comment) {
            statements.append(columnComment(new.comment, column: new.name, table: table, quote: quote, literal: literal))
        }
        return statements
    }

    // DM8 takes only a string literal after IS, so an empty one is what removes the comment.
    public static func columnComment(
        _ comment: String?,
        column: String,
        table: String,
        quote: (String) -> String,
        literal: (String) -> String
    ) -> String {
        "COMMENT ON COLUMN \(table).\(quote(column)) IS \(literal(comment ?? ""))"
    }

    // An unnamed check gets a server name (`CONS134218873`).
    public static func addCheckConstraint(
        name: String,
        expression: String,
        table: String,
        quote: (String) -> String
    ) -> String? {
        let expression = expression.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !expression.isEmpty else { return nil }
        let constraint = name.isEmpty ? "" : "CONSTRAINT \(quote(name)) "
        return "ALTER TABLE \(table) ADD \(constraint)CHECK (\(expression))"
    }

    public static func dropConstraint(name: String, table: String, quote: (String) -> String) -> String? {
        guard !name.isEmpty else { return nil }
        return "ALTER TABLE \(table) DROP CONSTRAINT \(quote(name))"
    }

    public static func renameConstraint(
        from oldName: String,
        to newName: String,
        table: String,
        quote: (String) -> String
    ) -> String? {
        guard !oldName.isEmpty, !newName.isEmpty else { return nil }
        return "ALTER TABLE \(table) RENAME CONSTRAINT \(quote(oldName)) TO \(quote(newName))"
    }

    public static func triggerTemplate(schema: String, table: String, quote: (String) -> String) -> String {
        """
        CREATE OR REPLACE TRIGGER \(quote(schema)).\(quote("TRIGGER_NAME"))
        BEFORE INSERT ON \(quote(schema)).\(quote(table))
        FOR EACH ROW
        BEGIN
            -- :NEW."column" := ...;
            NULL;
        END;
        """
    }

    // IF EXISTS (measured) because a dump runs these before the object is there to drop.
    public static func dropTrigger(name: String, schema: String, quote: (String) -> String) -> String {
        "DROP TRIGGER IF EXISTS \(quote(schema)).\(quote(name))"
    }

    // DM8 drops either kind under either keyword (measured), so the keyword only says what the user is dropping.
    public static func dropRoutine(
        name: String,
        schema: String,
        isFunction: Bool,
        quote: (String) -> String
    ) -> String {
        "DROP \(isFunction ? "FUNCTION" : "PROCEDURE") IF EXISTS \(quote(schema)).\(quote(name))"
    }

    static func nonEmpty(_ text: String?) -> String? {
        guard let text, !text.isEmpty else { return nil }
        return text
    }
}
