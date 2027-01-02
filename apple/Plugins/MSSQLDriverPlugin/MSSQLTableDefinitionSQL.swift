//
//  MSSQLTableDefinitionSQL.swift
//  MSSQLDriverPlugin
//
//  The `CREATE TABLE`, column, index and foreign key clauses the driver writes. Pure, so what a
//  copied table's DDL says is pinned by a test without a FreeTDS connection.
//

import Foundation
import TableProMSSQLCore
import TableProPluginKit
import TableProSQLQuoting

nonisolated enum MSSQLTableDefinitionSQL {
    static func createTable(_ definition: PluginCreateTableDefinition, schema: String) -> String? {
        guard let createTable = createTableStatement(definition, schema: schema),
              let indexes = indexStatements(definition, schema: schema) else { return nil }
        var sql = createTable + ";"
        if !indexes.isEmpty {
            sql += "\n\n" + indexes.joined(separator: ";\n") + ";"
        }
        return sql
    }

    /// Column descriptions ride only here: ``createTable(_:schema:)`` keeps the shape an older app
    /// already sends.
    static func createTableStatements(_ definition: PluginCreateTableDefinition, schema: String) -> [String]? {
        guard let createTable = createTableStatement(definition, schema: schema),
              let indexes = indexStatements(definition, schema: schema) else { return nil }
        let descriptions = definition.columns.compactMap { column -> String? in
            guard let comment = column.comment, !comment.isEmpty else { return nil }
            return columnDescriptionStatement(
                schema: schema, table: definition.tableName, column: column.name, comment: comment
            )
        }
        return [createTable] + indexes + descriptions
    }

    private static func createTableStatement(_ definition: PluginCreateTableDefinition, schema: String) -> String? {
        guard !definition.columns.isEmpty else { return nil }

        let primaryKey = primaryKeyClause(for: definition.indexes)
        let primaryKeyColumns = definition.columns.filter(\.isPrimaryKey)
        let inlinePrimaryKey = primaryKeyColumns.count == 1 ? primaryKey : nil
        var parts: [String] = []
        for column in definition.columns {
            guard let part = columnDefinition(column, inlinePrimaryKey: inlinePrimaryKey) else { return nil }
            parts.append(part)
        }

        if primaryKeyColumns.count > 1 {
            let columns = primaryKeyColumns.map { quoteIdentifier($0.name) }.joined(separator: ", ")
            parts.append("\(primaryKey) (\(columns))")
        }

        for foreignKey in definition.foreignKeys {
            guard let part = foreignKeyDefinition(foreignKey, defaultSchema: schema) else { return nil }
            parts.append(part)
        }

        let table = qualifiedTable(definition.tableName, schema: schema)
        return "CREATE TABLE \(table) (\n  " + parts.joined(separator: ",\n  ") + "\n)"
    }

    private static func indexStatements(_ definition: PluginCreateTableDefinition, schema: String) -> [String]? {
        let table = qualifiedTable(definition.tableName, schema: schema)
        let indexes = definition.indexes.filter { $0.whereClause != MSSQLSchemaQueries.unreadIndexFilter }
        let statements = indexes.compactMap { indexDefinition($0, qualifiedTable: table) }
        return statements.count == indexes.count ? statements : nil
    }

    // MARK: - Descriptions

    /// SQL Server keeps a comment as the `MS_Description` extended property. Adding one that exists
    /// fails, and so does dropping one that does not, so both are guarded in the same batch.
    static func commentStatement(objectType: String, schema: String, object: String, comment: String?) -> String? {
        let kind: String
        switch objectType.uppercased() {
        case "TABLE": kind = "TABLE"
        case "VIEW": kind = "VIEW"
        default: return nil
        }
        return commentStatement(schema: schema, kind: kind, object: object, column: nil, comment: comment)
    }

    static func columnCommentStatement(schema: String, table: String, column: String, comment: String?) -> String {
        commentStatement(schema: schema, kind: "TABLE", object: table, column: column, comment: comment)
    }

    private static func commentStatement(
        schema: String,
        kind: String,
        object: String,
        column: String?,
        comment: String?
    ) -> String {
        let target = descriptionTarget(schema: schema, kind: kind, object: object, column: column)
        let source = descriptionSource(schema: schema, kind: kind, object: object, column: column)
        let exists = "IF EXISTS (SELECT 1 FROM \(source))"
        guard let comment, !comment.isEmpty else {
            return "\(exists)\n    EXEC sys.sp_dropextendedproperty @name = N'MS_Description', \(target)"
        }
        let value = "@value = \(MSSQLStringLiteral.quoted(comment))"
        return """
            \(exists)
                EXEC sys.sp_updateextendedproperty @name = N'MS_Description', \(value), \(target)
            ELSE
                EXEC sys.sp_addextendedproperty @name = N'MS_Description', \(value), \(target)
            """
    }

    /// The column is new, so there is no description to update yet.
    static func columnDescriptionStatement(schema: String, table: String, column: String, comment: String) -> String {
        let target = descriptionTarget(schema: schema, kind: "TABLE", object: table, column: column)
        return "EXEC sys.sp_addextendedproperty @name = N'MS_Description', "
            + "@value = \(MSSQLStringLiteral.quoted(comment)), \(target)"
    }

    static func descriptionQuery(schema: String, objectKind: String, object: String) -> String {
        let source = descriptionSource(schema: schema, kind: objectKind, object: object, column: nil)
        return "SELECT CAST(value AS NVARCHAR(MAX)) FROM \(source)"
    }

    private static func descriptionSource(schema: String, kind: String, object: String, column: String?) -> String {
        let level2 = column.map { "N'COLUMN', \(MSSQLStringLiteral.quoted($0))" } ?? "NULL, NULL"
        return "sys.fn_listextendedproperty(N'MS_Description', N'SCHEMA', \(MSSQLStringLiteral.quoted(schema)), "
            + "N'\(kind)', \(MSSQLStringLiteral.quoted(object)), \(level2))"
    }

    private static func descriptionTarget(schema: String, kind: String, object: String, column: String?) -> String {
        var target = "@level0type = N'SCHEMA', @level0name = \(MSSQLStringLiteral.quoted(schema)), "
            + "@level1type = N'\(kind)', @level1name = \(MSSQLStringLiteral.quoted(object))"
        if let column {
            target += ", @level2type = N'COLUMN', @level2name = \(MSSQLStringLiteral.quoted(column))"
        }
        return target
    }

    /// A table holds one clustered index, and a primary key is clustered unless it says otherwise.
    /// So when another index on the table is `CLUSTERED`, as a copied SQL Server table's can be, the
    /// key has to be written `NONCLUSTERED` or the server refuses that index with "Cannot create more
    /// than one clustered index".
    static func primaryKeyClause(for indexes: [PluginIndexDefinition]) -> String {
        let hasClusteredIndex = indexes.contains { $0.indexType?.uppercased().hasPrefix("CLUSTERED") == true }
        return hasClusteredIndex ? "PRIMARY KEY NONCLUSTERED" : "PRIMARY KEY"
    }

    // Nil when `refusal(for:)` names a reason. `inlinePrimaryKey` is written after the table's only key column.
    static func columnDefinition(_ column: PluginColumnDefinition, inlinePrimaryKey: String?) -> String? {
        let key = column.isPrimaryKey ? inlinePrimaryKey.map { " \($0)" } ?? "" : ""
        if let computed = computed(column) {
            guard let clause = try? computed.clause(column: column.name, isNullable: column.isNullable) else { return nil }
            return "\(quoteIdentifier(column.name)) \(clause)\(key)"
        }
        guard MSSQLDefinitionText.isColumnType(column.dataType) else { return nil }
        var definition = "\(quoteIdentifier(column.name)) \(column.dataType)"
        if let identity = identity(of: column) {
            guard let clause = identity.clause else { return nil }
            definition += " \(clause)"
        }
        definition += column.isNullable ? " NULL" : " NOT NULL"
        if let defaultValue = column.defaultValue, defaultValue != MSSQLSchemaQueries.unreadDefault {
            guard let expression = MSSQLDefinitionText.expression(defaultValue) else { return nil }
            definition += " DEFAULT \(expression)"
        }
        return definition + key
    }

    // MARK: - Computed columns

    static func computed(_ column: PluginColumnDefinition) -> MSSQLComputedColumn? {
        guard column.generationKind != nil || column.generationExpression != nil else { return nil }
        return MSSQLComputedColumn(
            expression: column.generationExpression, isPersisted: column.generationKind == .stored
        )
    }

    static func computedChangeRefusal(
        from old: PluginColumnDefinition,
        to new: PluginColumnDefinition
    ) -> MSSQLDefinitionRefusal? {
        let oldComputed = computed(old)
        let newComputed = computed(new)
        // NOT NULL goes with PERSISTED, so dropping one drops the other and the formula decides again.
        let dropsPersisted = oldComputed?.isPersisted == true && newComputed?.isPersisted == false
        return MSSQLComputedColumn.changeRefusal(
            column: old.name,
            from: oldComputed,
            to: newComputed,
            changesName: old.name != new.name,
            changesDefinition: old.dataType != new.dataType
                || old.defaultValue != new.defaultValue
                || (old.isNullable != new.isNullable && !dropsPersisted)
                || columnAlteration(from: old, to: new).changesCollation
        )
    }

    // Nil when `computedChangeRefusal(from:to:)` names a reason, or there is nothing to write.
    static func modifyComputedColumn(
        from old: PluginColumnDefinition,
        to new: PluginColumnDefinition,
        table: String,
        schema: String
    ) -> String? {
        guard computedChangeRefusal(from: old, to: new) == nil,
              let oldComputed = computed(old), let newComputed = computed(new)
        else { return nil }
        var statements: [String] = []
        if oldComputed.isPersisted != newComputed.isPersisted {
            statements.append(MSSQLComputedColumn.persistedStatement(
                qualifiedTable: qualifiedTable(table, schema: schema),
                column: new.name,
                isPersisted: newComputed.isPersisted
            ))
        }
        if (old.comment ?? "") != (new.comment ?? "") {
            statements.append(columnCommentStatement(
                schema: schema, table: table, column: new.name, comment: new.comment
            ))
        }
        return statements.isEmpty ? nil : statements.joined(separator: ";\n")
    }

    // ALTER COLUMN also runs when only the collation changes, since it is the one statement that sets it.
    static func columnAlteration(
        from old: PluginColumnDefinition,
        to new: PluginColumnDefinition
    ) -> (writesType: Bool, changesCollation: Bool, collation: String?) {
        let collation = MSSQLSchemaQueries.alterColumnCollation(
            type: new.dataType, collation: new.collation, previous: old.collation
        )
        let changesCollation = collation.map { $0 != old.collation } ?? false
        let writesType = old.dataType != new.dataType || old.isNullable != new.isNullable || changesCollation
        return (writesType, changesCollation, collation)
    }

    // A column the user just added states no seed or increment.
    static func identity(of column: PluginColumnDefinition) -> MSSQLIdentity? {
        guard column.autoIncrement else { return nil }
        return column.identity.map { MSSQLIdentity(seed: $0.seed, increment: $0.increment) } ?? .serverDefault
    }

    static func refusal(
        for column: PluginColumnDefinition,
        writesType: Bool = true,
        writesDefault: Bool = true,
        writesIdentity: Bool = true,
        collation: String? = nil
    ) -> String? {
        if let computed = computed(column) {
            do {
                _ = try computed.clause(column: column.name, isNullable: column.isNullable)
                return nil
            } catch {
                return error.localizedDescription
            }
        }
        if writesType, !MSSQLDefinitionText.isColumnType(column.dataType) {
            return MSSQLDefinitionRefusal.columnType(column.name, column.dataType).reason
        }
        if let collation, !MSSQLDefinitionText.isCollationName(collation) {
            return MSSQLDefinitionRefusal.collation(column.name, collation).reason
        }
        if writesIdentity, let identity = identity(of: column), identity.clause == nil {
            return MSSQLDefinitionRefusal.identity(column.name, identity.specification).reason
        }
        // A new table is created without a default that isn't readable, so that one isn't refused here.
        if writesDefault, let value = column.defaultValue, value != MSSQLSchemaQueries.unreadDefault,
           MSSQLDefinitionText.expression(value) == nil {
            return MSSQLDefinitionRefusal.columnDefault(column.name).reason
        }
        return nil
    }

    static func indexDefinition(_ index: PluginIndexDefinition, qualifiedTable: String) -> String? {
        let statement = MSSQLSchemaQueries.indexStatement(
            name: index.name, qualifiedTable: qualifiedTable, kind: MSSQLDefinitionText.indexKind(index.indexType),
            isUnique: index.isUnique, keyColumns: index.columns, includedColumns: index.includedColumns ?? [],
            descendingColumns: Set(index.descendingColumns ?? [])
        )
        guard let filter = index.whereClause, !filter.isEmpty else { return statement }
        guard filter != MSSQLSchemaQueries.unreadIndexFilter else { return nil }
        return MSSQLDefinitionText.expression(filter).map { "\(statement) WHERE \($0)" }
    }

    // Every change creates the index again, a rename too, and `indexDefinition` writes none of these options.
    static func optionsRefusal(for index: PluginIndexDefinition) -> String? {
        guard let spelling = index.ddlMethodAndKeys else { return nil }
        return String(
            format: String(localized: "Index %1$@ uses %2$@. Changing it here would lose that, so change it in SQL instead."),
            index.name, MSSQLSchemaQueries.indexOptions(inSpelling: spelling)
        )
    }

    // The referenced table is schema-qualified: unqualified, it resolves against the login's default schema.
    static func foreignKeyDefinition(_ foreignKey: PluginForeignKeyDefinition, defaultSchema: String) -> String? {
        guard let onDelete = MSSQLDefinitionText.referentialAction(foreignKey.onDelete),
              let onUpdate = MSSQLDefinitionText.referentialAction(foreignKey.onUpdate)
        else { return nil }
        let columns = foreignKey.columns.map { quoteIdentifier($0) }.joined(separator: ", ")
        let referencedColumns = foreignKey.referencedColumns.map { quoteIdentifier($0) }.joined(separator: ", ")
        let referencedSchema = foreignKey.referencedSchema.flatMap { $0.isEmpty ? nil : $0 } ?? defaultSchema
        let referencedTable = qualifiedTable(foreignKey.referencedTable, schema: referencedSchema)
        let constraint = foreignKey.name.isEmpty ? "" : "CONSTRAINT \(quoteIdentifier(foreignKey.name)) "
        var definition = "\(constraint)FOREIGN KEY (\(columns)) REFERENCES \(referencedTable)"
        if !referencedColumns.isEmpty {
            definition += " (\(referencedColumns))"
        }
        if onDelete != "NO ACTION" {
            definition += " ON DELETE \(onDelete)"
        }
        if onUpdate != "NO ACTION" {
            definition += " ON UPDATE \(onUpdate)"
        }
        return definition
    }

    static func qualifiedTable(_ table: String, schema: String) -> String {
        "\(quoteIdentifier(schema)).\(quoteIdentifier(table))"
    }

    static func quoteIdentifier(_ name: String) -> String {
        SQLQuoting.identifier(name, quote: .bracket)
    }
}
