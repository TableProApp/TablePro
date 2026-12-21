import Foundation
import TableProDamengCore
import TableProPluginKit

extension DamengPluginDriver {
    func generateRowWrites(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>
    ) throws -> [PluginRowWrite]? {
        try generateRowWrites(
            table: table,
            schema: schema,
            columns: columns,
            primaryKeyColumns: primaryKeyColumns,
            changes: changes,
            insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices,
            insertedRowIndices: insertedRowIndices,
            context: PluginRowWriteContext()
        )
    }

    func generateRowWrites(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>,
        context: PluginRowWriteContext
    ) throws -> [PluginRowWrite]? {
        let qualifiedTable = qualifiedName(schema: schema, object: table)
        var writes: [PluginRowWrite] = []
        for change in changes {
            switch change.type {
            case .insert:
                guard insertedRowIndices.contains(change.rowIndex), let row = insertedRowData[change.rowIndex],
                      let write = insertWrite(table: qualifiedTable, columns: columns, values: row, change: change, context: context)
                else { continue }
                writes.append(write)
            case .update:
                guard !change.cellChanges.isEmpty else { continue }
                // Measured on DM8: an identity column refuses any new value (-2664).
                if let owned = change.cellChanges.first(where: { context.serverOwnedColumns.contains($0.columnName) }) {
                    throw PluginRowWriteRefusal(
                        rowIndex: change.rowIndex,
                        reason: String(
                            format: String(localized: "The server fills in %@, so it cannot be given a value."),
                            owned.columnName
                        )
                    )
                }
                let expressions = change.expressionColumns ?? []
                var parameters: [PluginCellValue] = []
                let assignments = change.cellChanges.map { cell -> String in
                    let column = quoteIdentifier(cell.columnName)
                    if change.isColumnDefault(cell.columnIndex) { return "\(column) = DEFAULT" }
                    if expressions.contains(cell.columnIndex), case .text(let sql) = cell.newValue { return "\(column) = \(sql)" }
                    parameters.append(cell.newValue)
                    return "\(column) = ?"
                }
                let match = try rowMatch(
                    table: qualifiedTable, columns: columns, primaryKeyColumns: primaryKeyColumns, change: change, context: context
                )
                // Measured on DM8: the count takes in a row already holding the value and leaves out rows a trigger writes.
                writes.append(PluginRowWrite(
                    statement: "UPDATE \(qualifiedTable) SET \(assignments.joined(separator: ", ")) WHERE \(match.predicate) AND ROWNUM = 1",
                    parameters: parameters + match.parameters,
                    rowIndices: [change.rowIndex],
                    lookup: match.lookup,
                    expectedRowCount: 1
                ))
            case .delete:
                guard deletedRowIndices.contains(change.rowIndex) else { continue }
                let match = try rowMatch(
                    table: qualifiedTable, columns: columns, primaryKeyColumns: primaryKeyColumns, change: change, context: context
                )
                writes.append(PluginRowWrite(
                    statement: "DELETE FROM \(qualifiedTable) WHERE \(match.predicate) AND ROWNUM = 1",
                    parameters: match.parameters,
                    rowIndices: [change.rowIndex],
                    lookup: match.lookup,
                    expectedRowCount: 1
                ))
            }
        }
        return writes
    }

    func generateIdentityPreservingInsert(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        rows: [[PluginCellValue]]
    ) -> [(statement: String, parameters: [PluginCellValue])]? {
        let qualifiedTable = qualifiedName(schema: schema, object: table)
        let names = columns.map(quoteIdentifier)
        return rows.compactMap { row in
            let values = Array(row.prefix(names.count))
            guard !values.isEmpty else { return nil }
            let statement = DamengRowWriteStatements.identityPreservingInsert(
                table: qualifiedTable,
                columns: Array(names.prefix(values.count)),
                values: values.map { _ in "?" },
                literal: stringLiteral
            )
            return (statement, values)
        }
    }

    func generateCreateTableStatements(definition: PluginCreateTableDefinition, schema: String?) -> [String]? {
        guard !definition.columns.isEmpty else { return nil }
        let table = qualifiedName(schema: schema, object: definition.tableName)
        let primaryKeys = definition.columns.filter(\.isPrimaryKey)
        let inlinePrimaryKey = primaryKeys.count == 1
        var definitions: [String] = []
        for column in definition.columns {
            guard let sql = DamengDDLStatements.columnDefinition(
                ddlColumn(column), inlinePrimaryKey: inlinePrimaryKey, quote: quoteIdentifier
            ) else { return nil }
            definitions.append(sql)
        }
        if primaryKeys.count > 1 {
            definitions.append("PRIMARY KEY (\(primaryKeys.map { quoteIdentifier($0.name) }.joined(separator: ", ")))")
        }
        definitions.append(contentsOf: definition.foreignKeys.map(foreignKeyDefinition))
        let createTable = "CREATE TABLE \(table) (\n    " + definitions.joined(separator: ",\n    ") + "\n)"
        let indexes = definition.indexes.map { indexDefinition($0, table: table) }
        let comments = definition.columns.compactMap { column -> String? in
            guard let comment = column.comment, !comment.isEmpty else { return nil }
            return DamengDDLStatements.columnComment(
                comment, column: column.name, table: table, quote: quoteIdentifier, literal: stringLiteral
            )
        }
        return [createTable] + indexes + comments
    }

    func generateColumnDefinitionSQL(column: PluginColumnDefinition) -> String? {
        DamengDDLStatements.columnDefinition(ddlColumn(column), inlinePrimaryKey: false, quote: quoteIdentifier)
    }

    func generateIndexDefinitionSQL(index: PluginIndexDefinition, tableName: String?) -> String? {
        indexDefinition(index, table: tableName.map { qualifiedName(schema: nil, object: $0) } ?? "\"table\"")
    }

    func generateForeignKeyDefinitionSQL(fk: PluginForeignKeyDefinition) -> String? {
        foreignKeyDefinition(fk)
    }

    // A comment rides on the same save, after the column it describes.
    func generateAddColumnSQL(table: String, schema: String?, column: PluginColumnDefinition) -> String? {
        let statements = DamengDDLStatements.addColumn(
            ddlColumn(column),
            table: qualifiedName(schema: schema, object: table),
            quote: quoteIdentifier,
            literal: stringLiteral
        )
        return statements.isEmpty ? nil : statements.joined(separator: ";\n")
    }

    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? {
        switch operation {
        case .addColumn(let column):
            return columnTextRefusal(column) ?? identityRefusal(column)
        case .modifyColumn(let old, let new):
            switch DamengDDLStatements.identityChange(from: ddlColumn(old), to: ddlColumn(new)) {
            case .addedOrRemoved:
                return String(localized: "Dameng cannot add IDENTITY to an existing column or remove it from one.")
            case .seedOrIncrement:
                return String(localized: "Dameng cannot change the seed or increment of an existing IDENTITY column.")
            case nil:
                return columnTextRefusal(new)
            }
        default:
            return nil
        }
    }

    private func identityRefusal(_ column: PluginColumnDefinition) -> String? {
        guard !DamengDDLStatements.hasWritableIdentity(ddlColumn(column)) else { return nil }
        return String(
            format: String(localized: "The identity seed and increment of column %@ could not be read."), column.name
        )
    }

    private func columnTextRefusal(_ column: PluginColumnDefinition) -> String? {
        guard !DamengDDLStatements.isSingleFragment(type: column.dataType, defaultValue: column.defaultValue) else {
            return nil
        }
        return String(
            format: String(
                localized: "Column %@ has a type, default, generation expression or check that is not one SQL expression."
            ),
            column.name
        )
    }

    func generateModifyColumnSQL(
        table: String,
        schema: String?,
        oldColumn: PluginColumnDefinition,
        newColumn: PluginColumnDefinition
    ) -> String? {
        let statements = DamengDDLStatements.modifyColumn(
            from: ddlColumn(oldColumn),
            to: ddlColumn(newColumn),
            table: qualifiedName(schema: schema, object: table),
            quote: quoteIdentifier,
            literal: stringLiteral
        )
        return statements.isEmpty ? nil : statements.joined(separator: ";\n")
    }

    func generateDropColumnSQL(table: String, schema: String?, columnName: String) -> String? {
        "ALTER TABLE \(qualifiedName(schema: schema, object: table)) DROP COLUMN \(quoteIdentifier(columnName))"
    }

    func generateAddIndexSQL(table: String, schema: String?, index: PluginIndexDefinition) -> String? {
        indexDefinition(index, table: qualifiedName(schema: schema, object: table))
    }

    func generateDropIndexSQL(table: String, schema: String?, indexName: String) -> String? {
        "DROP INDEX \(qualifiedName(schema: schema, object: indexName))"
    }

    func generateAddForeignKeySQL(table: String, schema: String?, fk: PluginForeignKeyDefinition) -> String? {
        "ALTER TABLE \(qualifiedName(schema: schema, object: table)) ADD \(foreignKeyDefinition(fk))"
    }

    func generateDropForeignKeySQL(table: String, schema: String?, constraintName: String) -> String? {
        DamengDDLStatements.dropConstraint(
            name: constraintName, table: qualifiedName(schema: schema, object: table), quote: quoteIdentifier
        )
    }

    func generateAddCheckConstraintSQL(
        table: String,
        schema: String?,
        constraint: PluginCheckConstraintDefinition
    ) -> String? {
        DamengDDLStatements.addCheckConstraint(
            name: constraint.name,
            expression: constraint.expression,
            table: qualifiedName(schema: schema, object: table),
            quote: quoteIdentifier
        )
    }

    func generateDropCheckConstraintSQL(table: String, schema: String?, constraintName: String) -> String? {
        DamengDDLStatements.dropConstraint(
            name: constraintName, table: qualifiedName(schema: schema, object: table), quote: quoteIdentifier
        )
    }

    func generateRenameCheckConstraintSQL(table: String, schema: String?, from oldName: String, to newName: String) -> String? {
        DamengDDLStatements.renameConstraint(
            from: oldName, to: newName, table: qualifiedName(schema: schema, object: table), quote: quoteIdentifier
        )
    }

    func generateModifyPrimaryKeySQL(
        table: String,
        schema: String?,
        oldColumns: [String],
        newColumns: [String],
        constraintName: String?
    ) -> [String]? {
        let qualifiedTable = qualifiedName(schema: schema, object: table)
        var statements: [String] = []
        if !oldColumns.isEmpty {
            if let constraintName, !constraintName.isEmpty {
                statements.append("ALTER TABLE \(qualifiedTable) DROP CONSTRAINT \(quoteIdentifier(constraintName))")
            } else {
                statements.append("ALTER TABLE \(qualifiedTable) DROP PRIMARY KEY")
            }
        }
        if !newColumns.isEmpty {
            let columns = newColumns.map(quoteIdentifier).joined(separator: ", ")
            statements.append("ALTER TABLE \(qualifiedTable) ADD PRIMARY KEY (\(columns))")
        }
        return statements.isEmpty ? nil : statements
    }

    func createTriggerTemplate(table: String, schema: String?) -> String? {
        DamengDDLStatements.triggerTemplate(schema: effectiveSchema(schema), table: table, quote: quoteIdentifier)
    }

    func generateDropTriggerSQL(name: String, table: String, schema: String?) -> String? {
        DamengDDLStatements.dropTrigger(name: name, schema: effectiveSchema(schema), quote: quoteIdentifier)
    }

    func generateDropRoutineSQL(name: String, signature: String?, schema: String?, isFunction: Bool) -> String? {
        DamengDDLStatements.dropRoutine(
            name: name, schema: effectiveSchema(schema), isFunction: isFunction, quote: quoteIdentifier
        )
    }

    func createSequenceTemplate() -> String? {
        DamengDDLStatements.sequenceTemplate
    }

    // Measured on DM8 8.1: a CREATE OR REPLACE the server refuses (syntax, missing table) leaves the trigger, procedure
    // or view as it was; one that only fails to compile replaces it with an invalid object, as on Oracle.
    var triggerEditUsesReplace: Bool { true }

    var replacesDefinitionsInPlace: Bool { true }

    func truncateTableStatements(table: String, schema: String?, cascade: Bool) -> [String]? {
        ["TRUNCATE TABLE \(qualifiedName(schema: schema, object: table))"]
    }

    func dropObjectStatement(name: String, objectType: String, schema: String?, cascade: Bool) -> String? {
        let normalizedType: String
        switch objectType.uppercased() {
        case "VIEW":
            normalizedType = "VIEW"
        case "MATERIALIZED VIEW":
            normalizedType = "MATERIALIZED VIEW"
        default:
            normalizedType = "TABLE"
        }
        let suffix = cascade && normalizedType == "TABLE" ? " CASCADE" : ""
        return "DROP \(normalizedType) \(qualifiedName(schema: schema, object: name))\(suffix)"
    }

    func defaultExportQuery(table: String, schema: String?) -> String? {
        "SELECT * FROM \(qualifiedName(schema: schema, object: table))"
    }

    // Tables only: the comment is read from `ALL_TABLES`, which has no row for a view. DM8 takes only a string literal
    // after IS, so an empty one is what removes the comment.
    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String? {
        guard objectType.uppercased() == "TABLE" else { return nil }
        return "COMMENT ON TABLE \(qualifiedName(schema: schema, object: name)) IS \(stringLiteral(comment ?? ""))"
    }

    // A default-marked column is left out rather than written as DEFAULT: it takes its default either way, and an
    // identity column refuses DEFAULT (-2871).
    private func insertWrite(
        table: String,
        columns: [String],
        values: [PluginCellValue],
        change: PluginRowChange,
        context: PluginRowWriteContext
    ) -> PluginRowWrite? {
        guard !columns.isEmpty else { return nil }
        let expressions = change.expressionColumns ?? []
        let defaults = change.defaultColumns ?? []
        var names: [String] = []
        var placeholders: [String] = []
        var parameters: [PluginCellValue] = []
        var defaultedColumn: String?
        for (index, (column, value)) in zip(columns, values).enumerated()
        where !context.serverOwnedColumns.contains(column) {
            if defaults.contains(index) {
                defaultedColumn = defaultedColumn ?? quoteIdentifier(column)
                continue
            }
            names.append(quoteIdentifier(column))
            if expressions.contains(index), case .text(let sql) = value {
                placeholders.append(sql)
            } else {
                placeholders.append("?")
                parameters.append(value)
            }
        }
        let statement = DamengRowWriteStatements.insert(
            table: table, columns: names, values: placeholders, defaultedColumn: defaultedColumn
        )
        return PluginRowWrite(statement: statement, parameters: parameters, rowIndices: [change.rowIndex])
    }

    // ROWNUM = 1 picks one of the rows a keyless match finds, which need not be the one edited, so a keyless change
    // first has to find exactly one row.
    private func rowMatch(
        table: String,
        columns: [String],
        primaryKeyColumns: [String],
        change: PluginRowChange,
        context: PluginRowWriteContext
    ) throws -> (predicate: String, parameters: [PluginCellValue], lookup: PluginRowLookup?) {
        var parameters: [PluginCellValue] = []
        let predicate = try rowPredicate(
            columns: columns, primaryKeyColumns: primaryKeyColumns, change: change, context: context, parameters: &parameters
        )
        let lookup = primaryKeyColumns.isEmpty
            ? PluginRowLookup(
                query: "SELECT 1 FROM \(table) WHERE \(predicate) AND ROWNUM <= 2",
                parameters: parameters,
                rowCount: 1,
                pinsRows: false
            )
            : nil
        return (predicate, parameters, lookup)
    }

    // Measured on DM8: '' and NULL are different values, so an empty text cell matches `= ''` and only a NULL one
    // `IS NULL`, which works on every type.
    private func rowPredicate(
        columns: [String],
        primaryKeyColumns: [String],
        change: PluginRowChange,
        context: PluginRowWriteContext,
        parameters: inout [PluginCellValue]
    ) throws -> String {
        let missing = PluginRowWriteRefusal(
            rowIndex: change.rowIndex,
            reason: String(localized: "The row's loaded values are missing, so it cannot be found again.")
        )
        guard let original = change.originalRow else { throw missing }
        var terms: [(column: String, value: PluginCellValue)] = []
        if primaryKeyColumns.isEmpty {
            for (column, value) in zip(columns, original) {
                guard value.isNull || isComparable(column, value: value, context: context) else {
                    throw PluginRowWriteRefusal(
                        rowIndex: change.rowIndex,
                        reason: String(
                            format: String(localized: "This table has no primary key, and %@ cannot be compared to find the row."),
                            column
                        )
                    )
                }
                terms.append((column, value))
            }
        } else {
            for column in primaryKeyColumns {
                // Dropping a declared key column would leave an under-determined predicate, and ROWNUM = 1 would then
                // write to an arbitrary matching row.
                guard let index = columns.firstIndex(of: column), index < original.count else { throw missing }
                terms.append((column, original[index]))
            }
        }
        guard !terms.isEmpty else { throw missing }
        var conditions: [String] = []
        for term in terms {
            if term.value.isNull {
                conditions.append("\(quoteIdentifier(term.column)) IS NULL")
            } else {
                conditions.append("\(quoteIdentifier(term.column)) = ?")
                parameters.append(term.value)
            }
        }
        return conditions.joined(separator: " AND ")
    }

    // A value of no known type is compared unless it is bytes, which could be a BLOB.
    private func isComparable(_ column: String, value: PluginCellValue, context: PluginRowWriteContext) -> Bool {
        guard !context.rowMatchExcludedColumns.contains(column), !context.rowMatchTextColumns.contains(column) else {
            return false
        }
        guard let typeName = context.columnTypeNames[column] else { return value.asBytes == nil }
        return !DamengRowWriteStatements.isLargeObject(typeName: typeName)
    }

    private func ddlColumn(_ column: PluginColumnDefinition) -> DamengDDLColumn {
        DamengDDLColumn(
            name: column.name,
            dataType: column.dataType,
            defaultValue: column.defaultValue,
            isNullable: column.isNullable,
            autoIncrement: column.autoIncrement,
            identity: column.identity.map { DamengIdentity(seed: $0.seed, increment: $0.increment) },
            isPrimaryKey: column.isPrimaryKey,
            comment: column.comment
        )
    }

    private func indexDefinition(_ index: PluginIndexDefinition, table: String) -> String {
        DamengDDLIndexes.createIndex(
            name: index.name,
            table: table,
            columns: index.columns,
            expressions: Set(index.expressions ?? []),
            isUnique: index.isUnique,
            methodAndKeys: index.ddlMethodAndKeys,
            quote: quoteIdentifier
        )
    }

    private func foreignKeyDefinition(_ foreignKey: PluginForeignKeyDefinition) -> String {
        let columns = foreignKey.columns.map(quoteIdentifier).joined(separator: ", ")
        let referencedColumns = foreignKey.referencedColumns.map(quoteIdentifier).joined(separator: ", ")
        let referencedTable = qualifiedName(schema: foreignKey.referencedSchema, object: foreignKey.referencedTable)
        let constraint = foreignKey.name.isEmpty ? "" : "CONSTRAINT \(quoteIdentifier(foreignKey.name)) "
        let onDelete = foreignKey.onDelete.uppercased() == "NO ACTION" ? "" : " ON DELETE \(foreignKey.onDelete)"
        let references = referencedColumns.isEmpty ? "" : " (\(referencedColumns))"
        return "\(constraint)FOREIGN KEY (\(columns)) REFERENCES \(referencedTable)\(references)\(onDelete)"
    }

    // Through the driver's one escaping seam: `replacingOccurrences` matches whole grapheme clusters, so a quote
    // carrying a combining mark would not be doubled and the value would escape its literal.
    private func stringLiteral(_ value: String) -> String {
        "'\(escapeStringLiteral(value))'"
    }

    private func qualifiedName(schema: String?, object: String) -> String {
        "\(quoteIdentifier(effectiveSchema(schema))).\(quoteIdentifier(object))"
    }
}
