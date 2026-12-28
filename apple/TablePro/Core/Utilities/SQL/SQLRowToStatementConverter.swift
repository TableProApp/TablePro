import Foundation
import TableProAutocomplete
import TableProPluginKit

// Grid rows as INSERT and UPDATE text to run, by the rules the grid's own save follows: a server-owned column is never
// assigned, a row with no key is matched on every column through the row-match policy, and the WHERE clause names the
// row as stored, not as edited.
internal struct SQLRowToStatementConverter {
    // The grid stages a default as the keyword DEFAULT marked as SQL, and a stored value can read the same, so only a
    // cell in `defaultedColumns` is the default. A cell in `expressionColumns` goes out unquoted; other text is a literal.
    internal struct SourceRow {
        internal let values: [PluginCellValue]
        internal let storedValues: [PluginCellValue]
        internal let isPendingInsert: Bool
        internal let defaultedColumns: Set<Int>
        internal let expressionColumns: Set<Int>
        // See `PluginQueryResult.valueTypes`.
        internal let valueTypes: [Int: String]

        internal init(
            values: [PluginCellValue],
            storedValues: [PluginCellValue]? = nil,
            isPendingInsert: Bool = false,
            defaultedColumns: Set<Int> = [],
            expressionColumns: Set<Int> = [],
            valueTypes: [Int: String] = [:]
        ) {
            self.values = values
            self.storedValues = storedValues ?? values
            self.isPendingInsert = isPendingInsert
            self.defaultedColumns = defaultedColumns
            self.expressionColumns = expressionColumns
            self.valueTypes = valueTypes
        }
    }

    internal let tableName: String
    internal let columns: [String]
    // By position, as the server spells them.
    private let columnTypeNames: [String?]
    internal let primaryKeyColumns: [String]
    internal let databaseType: DatabaseType
    private let schemaName: String?
    private let unwritableColumns: Set<String>
    // An identity takes DEFAULT even where it refuses a value, so a row of only defaults can name it.
    private let identityColumns: Set<String>
    private let rowMatchPolicy: RowMatchPolicy
    private let settableColumns: [String]?
    private let quoteIdentifierFn: (String) -> String
    private let escapeStringFn: (String) -> String
    private let typedLiteralFn: ((_ value: PluginCellValue, _ type: String) -> String?)?
    private let rowUpdateFn: ((_ table: String, _ assignments: String, _ predicate: String) -> String?)?
    // Rows can share the key, so the row is found by every column while the key still stays out of SET.
    private let matchesEveryColumn: Bool

    init(
        tableName: String,
        schemaName: String? = nil,
        columns: [String],
        columnTypeNames: [String?] = [],
        primaryKeyColumns: [String],
        databaseType: DatabaseType,
        unwritableColumns: Set<String> = [],
        identityColumns: Set<String> = [],
        rowMatchPolicy: RowMatchPolicy = .none,
        settableColumns: [String]? = nil,
        dialect: SQLDialectDescriptor? = nil,
        quoteIdentifier: ((String) -> String)? = nil,
        escapeStringLiteral: ((String) -> String)? = nil,
        typedLiteral: ((_ value: PluginCellValue, _ type: String) -> String?)? = nil,
        identifierSpelling: SQLIdentifierSpelling? = nil,
        rowUpdateStatement: ((_ table: String, _ assignments: String, _ predicate: String) -> String?)? = nil,
        matchesEveryColumn: Bool = false
    ) throws {
        self.tableName = tableName
        self.rowUpdateFn = rowUpdateStatement
        self.typedLiteralFn = typedLiteral
        self.matchesEveryColumn = matchesEveryColumn
        self.schemaName = schemaName
        self.columns = columns
        self.columnTypeNames = columnTypeNames
        self.primaryKeyColumns = primaryKeyColumns
        self.databaseType = databaseType
        self.unwritableColumns = unwritableColumns
        self.identityColumns = identityColumns
        self.rowMatchPolicy = rowMatchPolicy
        self.settableColumns = settableColumns

        let quote: (String) -> String
        if let quoteIdentifier, let escapeStringLiteral {
            quote = quoteIdentifier
            self.escapeStringFn = escapeStringLiteral
        } else {
            let resolvedDialect = try resolveSQLDialect(for: databaseType, explicit: dialect)
            quote = quoteIdentifier ?? quoteIdentifierFromDialect(resolvedDialect, databaseType: databaseType)
            self.escapeStringFn = escapeStringLiteral
                ?? escapeStringLiteralFromDialect(resolvedDialect, databaseType: databaseType)
        }
        if let identifierSpelling {
            self.quoteIdentifierFn = { identifierSpelling.statementName($0, quotedBy: quote) }
        } else {
            self.quoteIdentifierFn = quote
        }
    }

    private var qualifiedTable: String {
        SchemaQualifiedName.render(name: tableName, schema: schemaName, databaseType: databaseType, quote: quoteIdentifierFn)
    }

    // MARK: - INSERT

    internal func generateInserts(rows: some Sequence<SourceRow>) -> String {
        var unreadable = 0
        var statements: [String] = []
        statements.reserveCapacity(rows.underestimatedCount)
        for row in rows {
            unreadable += unreadableValueCount(in: row)
            if let statement = insertStatement(row: row) { statements.append(statement) }
        }
        return UnreadableTextTally.leadingComment(count: unreadable, before: statements.joined(separator: "\n"))
    }

    // A column the server owns, or one the row leaves to its default, stays out, so the copy inserts what a save would.
    private func insertedCells(of row: SourceRow) -> [(Int, (String, PluginCellValue))] {
        zip(columns.indices, zip(columns, row.values)).filter { index, cell in
            !unwritableColumns.contains(cell.0) && !row.defaultedColumns.contains(index)
        }
    }

    // A staged expression is the user's SQL, not text the server sent.
    private func unreadableValueCount(in row: SourceRow) -> Int {
        insertedCells(of: row).filter { index, cell in
            !row.expressionColumns.contains(index) && RowMatchPolicy.holdsUnreadableText(cell.1, databaseType: databaseType)
        }.count
    }

    private func insertStatement(row: SourceRow) -> String? {
        let written = insertedCells(of: row)
        guard !written.isEmpty else {
            let firstWritable = columns.first { !unwritableColumns.contains($0) || identityColumns.contains($0) }
                .map(quoteIdentifierFn)
            return AllDefaultsInsert.sql(
                into: qualifiedTable, databaseTypeId: databaseType.rawValue, firstWritableColumn: firstWritable
            ).map { "\($0);" }
        }
        let columnList = written.map { quoteIdentifierFn($0.1.0) }.joined(separator: ", ")
        let values = written.map { index, cell in
            formatValue(cell.1, at: index, in: row)
        }.joined(separator: ", ")
        return "INSERT INTO \(qualifiedTable) (\(columnList)) VALUES (\(values));"
    }

    // Every column is written, one row to a line, so a long script still reads and edits a row at a time.
    internal func insertScript(rows: [[PluginCellValue]], rowsPerStatement: Int) -> String {
        guard !columns.isEmpty, !rows.isEmpty else { return "" }
        let header = "INSERT INTO \(qualifiedTable) (\(columns.map(quoteIdentifierFn).joined(separator: ", "))) VALUES"
        let size = max(1, rowsPerStatement)
        var statements: [String] = []
        var start = 0
        while start < rows.count {
            let batch = rows[start..<min(start + size, rows.count)]
            let tuples = batch.map { row in "(\(row.enumerated().map { formatValue($1, at: $0) }.joined(separator: ", ")))" }
            statements.append(size == 1
                ? "\(header) \(tuples[0]);"
                : "\(header)\n  \(tuples.joined(separator: ",\n  "));")
            start += size
        }
        return statements.joined(separator: "\n")
    }

    // MARK: - UPDATE

    internal func generateUpdates(rows: some Sequence<SourceRow>) -> String {
        rows.compactMap(updateStatement).joined(separator: "\n")
    }

    // Nothing for a row the table does not hold yet, a NULL key, a row with nothing to assign, text the server sent
    // unreadable in the match or in SET, or a keyless table with a column no match can compare: leaving it out would
    // change rows that differ only in it.
    private func updateStatement(row: SourceRow) -> String? {
        guard !row.isPendingInsert, let whereClause = rowMatch(storedValues: row.storedValues) else { return nil }
        let assigned = assignedColumns(for: row)
        guard !assigned.contains(where: { _, index in
            !row.defaultedColumns.contains(index) && !row.expressionColumns.contains(index)
                && RowMatchPolicy.holdsUnreadableText(value(at: index, in: row), databaseType: databaseType)
        }) else { return nil }
        let assignments = assigned.map { column, index in
            guard !row.defaultedColumns.contains(index) else { return "\(quoteIdentifierFn(column)) = DEFAULT" }
            return "\(quoteIdentifierFn(column)) = \(formatValue(value(at: index, in: row), at: index, in: row))"
        }.joined(separator: ", ")
        guard !assignments.isEmpty else { return nil }
        let statement = rowUpdateFn?(qualifiedTable, assignments, whereClause)
            ?? "UPDATE \(qualifiedTable) SET \(assignments) WHERE \(whereClause)"
        return statement + ";"
    }

    private var keyColumnsPresent: Bool {
        !primaryKeyColumns.isEmpty && primaryKeyColumns.allSatisfy(columns.contains)
    }

    // A key column is assigned only when its value was edited, so an unchanged natural key is not restated.
    // A key is set only when it changed.
    private func assignedColumns(for row: SourceRow) -> [(column: String, index: Int)] {
        let keys = keyColumnsPresent ? Set(primaryKeyColumns) : []
        return (settableColumns ?? columns).compactMap { column -> (column: String, index: Int)? in
            guard !unwritableColumns.contains(column), let index = columns.firstIndex(of: column) else { return nil }
            if keys.contains(column), !row.expressionColumns.contains(index) {
                let stored = row.storedValues.indices.contains(index) ? row.storedValues[index] : .null
                guard value(at: index, in: row) != stored else { return nil }
            }
            return (column, index)
        }
    }

    private func value(at index: Int, in row: SourceRow) -> PluginCellValue {
        row.values.indices.contains(index) ? row.values[index] : .null
    }

    private func rowMatch(storedValues: [PluginCellValue]) -> String? {
        guard primaryKeyColumns.isEmpty || keyColumnsPresent || matchesEveryColumn else { return nil }
        if keyColumnsPresent, !matchesEveryColumn {
            // A SQL Server sql_variant key holding the integer 1 and one holding N'1' write the same literal.
            guard !primaryKeyColumns.contains(where: rowMatchPolicy.excludedColumns.contains) else { return nil }
            let conditions = primaryKeyColumns.compactMap { key -> String? in
                guard let index = columns.firstIndex(of: key), storedValues.indices.contains(index),
                      !storedValues[index].isNull,
                      !RowMatchPolicy.holdsUnreadableText(storedValues[index], databaseType: databaseType) else { return nil }
                let value = rowMatchPolicy.matchedValue(storedValues[index], for: key)
                return "\(quoteIdentifierFn(key)) = \(formatValue(value, at: index))"
            }
            return conditions.count == primaryKeyColumns.count ? conditions.joined(separator: " AND ") : nil
        }

        guard columns.allSatisfy({ !rowMatchPolicy.excludedColumns.contains($0) }),
              !storedValues.contains(where: { RowMatchPolicy.holdsUnreadableText($0, databaseType: databaseType) }) else {
            return nil
        }
        let conditions = columns.enumerated().map { index, column -> String in
            let value = rowMatchPolicy.matchedValue(
                storedValues.indices.contains(index) ? storedValues[index] : .null, for: column
            )
            let compared = rowMatchPolicy.matchExpression(
                for: column, quoted: quoteIdentifierFn(column), value: value, databaseType: databaseType
            )
            guard !value.isNull else { return "\(compared) IS NULL" }
            let literal = rowMatchPolicy.textColumns.contains(column) ? formatValue(value) : formatValue(value, at: index)
            return "\(compared) = \(literal)"
        }
        return conditions.isEmpty ? nil : conditions.joined(separator: " AND ")
    }

    // MARK: - Literals

    // A marked cell is written raw only when the engine's vocabulary holds its text exactly.
    private func formatValue(_ value: PluginCellValue, at index: Int, in row: SourceRow) -> String {
        guard !row.expressionColumns.contains(index) else {
            if case .text(let sql) = value, CellExpressionVocabulary.isCanonical(sql, for: databaseType) { return sql }
            return formatValue(value)
        }
        return row.valueTypes[index].flatMap { typedLiteralFn?(value, $0) } ?? formatValue(value, at: index)
    }

    private func formatValue(_ value: PluginCellValue, at index: Int) -> String {
        guard !value.isNull, columnTypeNames.indices.contains(index), let type = columnTypeNames[index] else {
            return formatValue(value)
        }
        return typedLiteralFn?(value, type) ?? formatValue(value)
    }

    private func formatValue(_ value: PluginCellValue) -> String {
        switch value {
        case .null:
            return "NULL"
        case .text(let s):
            return "\(SQLStringLiteralPrefix.forDatabaseType(databaseType))'\(escapeStringFn(s))'"
        case .bytes(let data):
            return formatBinaryLiteral(data)
        }
    }

    private func formatBinaryLiteral(_ data: Data) -> String {
        CompareSQLLiteral.binaryLiteral(for: data, databaseType: databaseType) ?? "X'\(data.uppercaseHex())'"
    }
}
