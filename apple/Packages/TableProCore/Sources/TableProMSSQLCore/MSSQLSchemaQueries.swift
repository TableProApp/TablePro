import Foundation
import TableProSQLQuoting

public enum MSSQLTableListingScope: Sendable, Equatable {
    case schema(String)
    case schemas([String])
    case allSchemas
}

public enum MSSQLSchemaQueries {
    public static func escape(_ value: String) -> String {
        MSSQLStringLiteral.escaped(value)
    }

    public static func escapeBracket(_ value: String) -> String {
        var scalars = SQLQuoting.identifier(value, quote: .bracket).unicodeScalars
        scalars.removeFirst()
        scalars.removeLast()
        return String(scalars)
    }

    public static func bracketed(schema: String, table: String) -> String {
        SQLQuoting.identifier(schema, quote: .bracket) + "." + SQLQuoting.identifier(table, quote: .bracket)
    }

    // db-lib's `dbuse` sends a name that starts with `[` and ends with `]` as written, so `[a];DROP TABLE t;--]` runs a
    // second statement. Quoted here, every name reaches it as one identifier.
    public static func dbuseName(_ database: String) -> String {
        SQLQuoting.identifier(database, quote: .bracket)
    }

    // Both views are scoped to a database. `size` counts 8 KB pages and with ANSI_WARNINGS off an int overflow reads NULL.
    public static func databaseMetadata(database: String) -> String {
        let qualified = SQLQuoting.identifier(database, quote: .bracket)
        return """
            SELECT
                (SELECT SUM(CAST(size AS bigint)) * 8192 FROM \(qualified).sys.database_files) AS size_bytes,
                (SELECT COUNT(*) FROM \(qualified).sys.tables) AS table_count
            """
    }

    /// Every database's file size from the server-wide view, for a database whose own catalog cannot be read
    /// because it is offline or the login has no access to it.
    public static let allDatabaseSizes = """
        SELECT d.name, SUM(CAST(mf.size AS bigint)) * 8192 AS size_bytes
        FROM sys.databases d
        LEFT JOIN sys.master_files mf ON d.database_id = mf.database_id
        GROUP BY d.name
        """

    // Rows are `name, type_desc, is_unique, filter_definition, column_name, is_included_column, is_descending_key`.
    public static func indexStatements(
        rows: [[String?]],
        schema: String,
        table: String
    ) throws -> [String] {
        var order: [String] = []
        var keys: [String: [String]] = [:]
        var included: [String: [String]] = [:]
        var kind: [String: String] = [:]
        var unique: [String: Bool] = [:]
        var filter: [String: String] = [:]
        var descending: [String: Set<String>] = [:]

        for row in rows {
            guard let name = row[safe: 0] ?? nil, let column = row[safe: 4] ?? nil else { continue }
            if keys[name] == nil, included[name] == nil {
                order.append(name)
                keys[name] = []
                included[name] = []
                kind[name] = MSSQLDefinitionText.indexKind(row[safe: 1] ?? nil) ?? "NONCLUSTERED"
                unique[name] = (row[safe: 2] ?? nil) == "1"
                if let predicate = row[safe: 3] ?? nil, !predicate.isEmpty {
                    filter[name] = predicate
                }
            }
            if (row[safe: 5] ?? nil) == "1" {
                included[name]?.append(column)
            } else {
                keys[name]?.append(column)
                if (row[safe: 6] ?? nil) == "1" { descending[name, default: []].insert(column) }
            }
        }

        return try order.compactMap { name -> String? in
            guard let keyColumns = keys[name], !keyColumns.isEmpty else { return nil }
            var statement = indexStatement(
                name: name, qualifiedTable: bracketed(schema: schema, table: table),
                kind: kind[name] ?? "NONCLUSTERED", isUnique: unique[name] == true,
                keyColumns: keyColumns, includedColumns: included[name] ?? [], descendingColumns: descending[name] ?? []
            )
            if let predicate = filter[name] {
                guard let expression = MSSQLDefinitionText.expression(predicate) else {
                    throw MSSQLDefinitionRefusal.indexFilter(name)
                }
                statement += " WHERE \(expression)"
            }
            return statement + ";"
        }
    }

    // All of a CREATE INDEX before its WHERE. A columnstore index has no key, and a clustered one names no column.
    public static func indexStatement(
        name: String,
        qualifiedTable: String,
        kind: String?,
        isUnique: Bool,
        keyColumns: [String],
        includedColumns: [String],
        descendingColumns: Set<String>
    ) -> String {
        let prefix = ["CREATE", isUnique ? "UNIQUE" : nil, kind, "INDEX"].compactMap { $0 }.joined(separator: " ")
        let statement = "\(prefix) \(SQLQuoting.identifier(name, quote: .bracket)) ON \(qualifiedTable)"
        switch kind {
        case "CLUSTERED COLUMNSTORE":
            return statement
        case "NONCLUSTERED COLUMNSTORE":
            return "\(statement) \(indexColumns(keyColumns))"
        default:
            let include = includedColumns.isEmpty ? "" : " INCLUDE \(indexColumns(includedColumns))"
            return "\(statement) \(indexColumns(keyColumns, descending: descendingColumns))\(include)"
        }
    }

    private static func indexColumns(_ columns: [String], descending: Set<String> = []) -> String {
        "(" + columns.map {
            SQLQuoting.identifier($0, quote: .bracket) + (descending.contains($0) ? " DESC" : "")
        }.joined(separator: ", ") + ")"
    }

    // The index's columns with the options no field holds, nil where it has none. It is read, never written: `WHERE`
    // goes between the two, and DISABLED isn't an option of CREATE INDEX.
    public static func indexSpelling(_ index: MSSQLIndex) -> String? {
        guard !index.options.isEmpty || index.isDisabled else { return nil }
        let include = index.includedColumns.isEmpty ? nil : "INCLUDE \(indexColumns(index.includedColumns))"
        let keys = indexColumns(index.keyColumns, descending: Set(index.descendingColumns))
        return [keys, include, indexOptions(index)].compactMap { $0 }.joined(separator: " ")
    }

    private static func indexOptions(_ index: MSSQLIndex) -> String {
        let with = index.options.isEmpty ? nil : "WITH (\(index.options.joined(separator: ", ")))"
        return [with, index.isDisabled ? "DISABLED" : nil].compactMap { $0 }.joined(separator: " ")
    }

    public static func indexOptions(inSpelling spelling: String) -> String {
        guard let options = spelling.range(of: ") WITH (", options: .backwards) else { return "DISABLED" }
        return String(spelling[spelling.index(options.lowerBound, offsetBy: 2)...])
    }

    // A column keeps COLLATE only where it differs from `databaseCollation`; nil writes every column's.
    public static func createTableStatement(
        schema: String,
        table: String,
        columns: [MSSQLColumnRow],
        keyConstraints: [MSSQLKeyConstraintRow] = [],
        checkConstraints: [MSSQLCheckConstraintRow] = [],
        foreignKeys: [MSSQLForeignKeyRow] = [],
        databaseCollation: String?
    ) throws -> String {
        var parts = try columns.map { try columnDefinition($0, databaseCollation: databaseCollation) }
        parts += keyConstraintDefinitions(keyConstraints)
        parts += try foreignKeyDefinitions(foreignKeys, schema: schema)
        parts += try checkConstraintDefinitions(checkConstraints, table: table)
        let body = parts.map { "    " + $0 }.joined(separator: ",\n")
        let created = "CREATE TABLE \(bracketed(schema: schema, table: table)) (\n\(body)\n);"
        // CREATE TABLE has no way to declare a check disabled or untrusted, and rows the source let past one would
        // fail the restore, so it is switched off before any row goes in.
        let unchecked = checkConstraints.filter { $0.definition != nil && ($0.isDisabled || $0.isNotTrusted) }
            .map { "ALTER TABLE \(bracketed(schema: schema, table: table)) NOCHECK CONSTRAINT \(SQLQuoting.identifier($0.name, quote: .bracket));" }
        return ([created] + unchecked).joined(separator: "\n")
    }

    // After the rows: a check the source enforced without having checked its rows is turned back on the same way.
    public static func checkConstraintReenableStatements(
        schema: String,
        table: String,
        checkConstraints: [MSSQLCheckConstraintRow]
    ) -> [String] {
        checkConstraints.filter { $0.definition != nil && $0.isNotTrusted && !$0.isDisabled }.map {
            "ALTER TABLE \(bracketed(schema: schema, table: table)) WITH NOCHECK CHECK CONSTRAINT "
                + "\(SQLQuoting.identifier($0.name, quote: .bracket));"
        }
    }

    private static func columnDefinition(_ column: MSSQLColumnRow, databaseCollation: String?) throws -> String {
        let name = SQLQuoting.identifier(column.name, quote: .bracket)
        if column.isComputed {
            let computed = MSSQLComputedColumn(expression: column.computedDefinition, isPersisted: column.isPersisted)
            return try "\(name) \(computed.clause(column: column.name, isNullable: column.isNullable))"
        }
        let type = column.displayType.uppercased()
        guard MSSQLDefinitionText.isColumnType(type) else {
            throw MSSQLDefinitionRefusal.columnType(column.name, type)
        }
        var definition = "\(name) \(type)"
        if let collation = column.collation, collation != databaseCollation {
            guard MSSQLDefinitionText.isCollationName(collation) else {
                throw MSSQLDefinitionRefusal.collation(column.name, collation)
            }
            definition += " COLLATE \(collation)"
        }
        if column.isIdentity {
            let identity = "\(column.identitySeed ?? ""),\(column.identityIncrement ?? "")"
            guard MSSQLDefinitionText.isIdentitySpecification(identity) else {
                throw MSSQLDefinitionRefusal.identity(column.name, identity)
            }
            definition += " IDENTITY(\(identity))"
        }
        definition += column.isNullable ? " NULL" : " NOT NULL"
        if let value = column.defaultValue {
            guard let expression = MSSQLDefinitionText.expression(value) else {
                throw MSSQLDefinitionRefusal.columnDefault(column.name)
            }
            definition += " DEFAULT \(expression)"
        }
        return definition
    }

    private static func keyConstraintDefinitions(_ rows: [MSSQLKeyConstraintRow]) -> [String] {
        let constraints = grouped(rows, by: { $0.name })
        let primaryFirst = constraints.filter { $0.first?.isPrimaryKey == true }
            + constraints.filter { $0.first?.isPrimaryKey != true }
        return primaryFirst.compactMap { keyRows -> String? in
            guard let first = keyRows.first else { return nil }
            var definition = "CONSTRAINT \(SQLQuoting.identifier(first.name, quote: .bracket))"
            definition += first.isPrimaryKey ? " PRIMARY KEY" : " UNIQUE"
            if let kind = MSSQLDefinitionText.indexKind(first.indexKind) {
                definition += " \(kind)"
            }
            let keys = keyRows.map { key in
                SQLQuoting.identifier(key.columnName, quote: .bracket) + (key.isDescending ? " DESC" : "")
            }
            return definition + " (\(keys.joined(separator: ", ")))"
        }
    }

    // A referenced table without a schema resolves against the login's default schema, so it is always qualified.
    private static func foreignKeyDefinitions(_ rows: [MSSQLForeignKeyRow], schema: String) throws -> [String] {
        try grouped(rows, by: { $0.constraintName }).compactMap { keyRows -> String? in
            guard let first = keyRows.first else { return nil }
            guard let onDelete = MSSQLDefinitionText.referentialAction(first.onDelete) else {
                throw MSSQLDefinitionRefusal.foreignKeyAction(first.constraintName, first.onDelete)
            }
            guard let onUpdate = MSSQLDefinitionText.referentialAction(first.onUpdate) else {
                throw MSSQLDefinitionRefusal.foreignKeyAction(first.constraintName, first.onUpdate)
            }
            let columns = keyRows.map { SQLQuoting.identifier($0.columnName, quote: .bracket) }
            let referencedColumns = keyRows.map { SQLQuoting.identifier($0.referencedColumn, quote: .bracket) }
            let referencedSchema = first.referencedSchema.flatMap { $0.isEmpty ? nil : $0 } ?? schema
            var definition: String = "CONSTRAINT \(SQLQuoting.identifier(first.constraintName, quote: .bracket))"
                + " FOREIGN KEY (\(columns.joined(separator: ", ")))"
                + " REFERENCES \(bracketed(schema: referencedSchema, table: first.referencedTable))"
                + " (\(referencedColumns.joined(separator: ", ")))"
            if onDelete != "NO ACTION" { definition += " ON DELETE \(onDelete)" }
            if onUpdate != "NO ACTION" { definition += " ON UPDATE \(onUpdate)" }
            return definition
        }
    }

    // An unreadable definition is left out, as an unreadable default is. `partsNotShownComment` names both.
    private static func checkConstraintDefinitions(_ rows: [MSSQLCheckConstraintRow], table: String) throws -> [String] {
        try rows.compactMap { row -> String? in
            guard let definition = row.definition else { return nil }
            guard let expression = MSSQLDefinitionText.expression(definition) else {
                throw MSSQLDefinitionRefusal.checkConstraint(table)
            }
            return "CONSTRAINT \(SQLQuoting.identifier(row.name, quote: .bracket)) CHECK \(expression)"
        }
    }

    private static func grouped<Row>(_ rows: [Row], by key: (Row) -> String) -> [[Row]] {
        var order: [String] = []
        var groups: [String: [Row]] = [:]
        for row in rows {
            let name = key(row)
            if groups[name] == nil { order.append(name) }
            groups[name, default: []].append(row)
        }
        return order.compactMap { groups[$0] }
    }

    // SQL Server gives a column altered without COLLATE the database default, so a character column restates the
    // collation the new definition carries, or else the one it had.
    public static func alterColumnCollation(type: String, collation: String?, previous: String?) -> String? {
        guard MSSQLDefinitionText.isCharacterType(type) else { return nil }
        return collation.flatMap(nonEmpty) ?? previous.flatMap(nonEmpty)
    }

    // sp_rename reads its first argument as a multipart name, so each part is bracketed before the whole becomes a
    // literal: unbracketed, a schema literally named `[dbo]` names dbo. The new name is one part and stays bare.
    public static func renameColumnStatement(schema: String, table: String, column: String, to newName: String) -> String {
        let path = [schema, table, column].map { SQLQuoting.identifier($0, quote: .bracket) }.joined(separator: ".")
        return "EXEC sp_rename \(MSSQLStringLiteral.quoted(path)), \(MSSQLStringLiteral.quoted(newName)), 'COLUMN'"
    }

    public static func alterColumnStatement(
        qualifiedTable: String,
        column: String,
        type: String,
        collation: String?,
        isNullable: Bool
    ) throws -> String {
        guard MSSQLDefinitionText.isColumnType(type) else {
            throw MSSQLDefinitionRefusal.columnType(column, type)
        }
        var statement = "ALTER TABLE \(qualifiedTable) ALTER COLUMN \(SQLQuoting.identifier(column, quote: .bracket)) \(type)"
        if let collation {
            guard MSSQLDefinitionText.isCollationName(collation) else {
                throw MSSQLDefinitionRefusal.collation(column, collation)
            }
            statement += " COLLATE \(collation)"
        }
        return statement + (isNullable ? " NULL" : " NOT NULL")
    }

    private static func nonEmpty(_ text: String) -> String? {
        text.isEmpty ? nil : text
    }

    public static func qualifiedName(schema: String?, table: String) -> String {
        guard let schema, !schema.isEmpty else {
            return SQLQuoting.identifier(table, quote: .bracket)
        }
        return bracketed(schema: schema, table: table)
    }

    public static func browse(
        schema: String?,
        table: String,
        orderByClause: String,
        offset: Int,
        limit: Int
    ) -> String {
        let target = qualifiedName(schema: schema, table: table)
        return "SELECT * FROM \(target) \(orderByClause) OFFSET \(offset) ROWS FETCH NEXT \(limit) ROWS ONLY"
    }

    public static func filtered(
        schema: String?,
        table: String,
        whereClause: String,
        orderByClause: String,
        offset: Int,
        limit: Int
    ) -> String {
        let target = qualifiedName(schema: schema, table: table)
        var query = "SELECT * FROM \(target)"
        if !whereClause.isEmpty {
            query += " WHERE \(whereClause)"
        }
        query += " \(orderByClause) OFFSET \(offset) ROWS FETCH NEXT \(limit) ROWS ONLY"
        return query
    }

    public static let currentSchema = "SELECT SCHEMA_NAME()"
    public static let serverVersion = "SELECT @@VERSION"
    // What a connect asks, in one round trip: each function above, and `MSSQLPrincipalQueries.currentDatabase`.
    public static let openedSession = "SELECT DB_NAME(), SCHEMA_NAME(), @@VERSION"
    public static let beginTransaction = "BEGIN TRANSACTION"
    public static let commitTransaction = "COMMIT TRANSACTION"
    public static let rollbackTransaction = "ROLLBACK TRANSACTION"
    public static let ping = "SELECT 1"

    public static let databases = "SELECT name FROM sys.databases ORDER BY name"

    /// Unordered, because SQL Server rejects an `ORDER BY` in a subquery and the all-schema table
    /// listing filters by this query.
    internal static let listedSchemaNames = """
        SELECT SCHEMA_NAME FROM INFORMATION_SCHEMA.SCHEMATA
        WHERE SCHEMA_NAME NOT IN (
            'information_schema','sys','db_owner','db_accessadmin',
            'db_securityadmin','db_ddladmin','db_backupoperator',
            'db_datareader','db_datawriter','db_denydatareader',
            'db_denydatawriter','guest'
        )
        """

    public static let schemas = listedSchemaNames + "\nORDER BY SCHEMA_NAME"

    public static func tables(schema: String) -> String {
        tables(in: .schema(schema))
    }

    // The all-schemas scope filters by the `schemas` query itself, so a table is listed here exactly when its schema
    // is listed there. The comment is `MS_Description`, the property Edit Comment writes, joined by name through
    // sys.objects: an OBJECT_ID per row was 1.4 to 1.6 times slower over 3,007 objects on SQL Server 2022.
    public static func tables(in scope: MSSQLTableListingScope) -> String {
        let schemaFilter: String
        let orderBy: String
        switch scope {
        case .schema(let schema):
            schemaFilter = "t.TABLE_SCHEMA = \(MSSQLStringLiteral.quoted(schema))"
            orderBy = "t.TABLE_NAME"
        case .schemas(let schemas):
            schemaFilter = schemas.isEmpty
                ? "1 = 0"
                : "t.TABLE_SCHEMA IN (\(schemas.map(MSSQLStringLiteral.quoted).joined(separator: ", ")))"
            orderBy = "t.TABLE_SCHEMA, t.TABLE_NAME"
        case .allSchemas:
            schemaFilter = "t.TABLE_SCHEMA IN (\n\(listedSchemaNames)\n)"
            orderBy = "t.TABLE_SCHEMA, t.TABLE_NAME"
        }
        return """
            SELECT t.TABLE_NAME, t.TABLE_TYPE, t.TABLE_SCHEMA, CAST(ep.value AS NVARCHAR(MAX)) AS TABLE_COMMENT
            FROM INFORMATION_SCHEMA.TABLES t
            LEFT JOIN sys.schemas s ON s.name = t.TABLE_SCHEMA
            LEFT JOIN sys.objects o ON o.schema_id = s.schema_id AND o.name = t.TABLE_NAME
            LEFT JOIN sys.extended_properties ep
                ON ep.class = 1 AND ep.major_id = o.object_id AND ep.minor_id = 0 AND ep.name = 'MS_Description'
            WHERE \(schemaFilter)
              AND t.TABLE_TYPE IN ('BASE TABLE', 'VIEW')
            ORDER BY \(orderBy)
            """
    }

    // One column per row, in the order `parseColumnRow` reads.
    public static func columns(schema: String, table: String) -> String {
        let s = MSSQLStringLiteral.quoted(schema)
        let t = MSSQLStringLiteral.quoted(table)
        return """
            SELECT
            \(columnSelectList)
            FROM INFORMATION_SCHEMA.COLUMNS c
            \(columnCatalogJoin)
            LEFT JOIN (
                SELECT kcu.COLUMN_NAME
                FROM INFORMATION_SCHEMA.TABLE_CONSTRAINTS tc
                JOIN INFORMATION_SCHEMA.KEY_COLUMN_USAGE kcu
                    ON tc.CONSTRAINT_NAME = kcu.CONSTRAINT_NAME
                    AND tc.TABLE_SCHEMA = kcu.TABLE_SCHEMA
                WHERE tc.CONSTRAINT_TYPE = 'PRIMARY KEY'
                    AND tc.TABLE_SCHEMA = \(s)
                    AND tc.TABLE_NAME = \(t)
            ) pk ON c.COLUMN_NAME = pk.COLUMN_NAME
            WHERE c.TABLE_NAME = \(t)
              AND c.TABLE_SCHEMA = \(s)
            ORDER BY c.ORDINAL_POSITION
            """
    }

    // Each row carries its table name after the columns `parseColumnRow` reads, at `allColumnsTableNameIndex`.
    public static func allColumns(schema: String) -> String {
        let s = MSSQLStringLiteral.quoted(schema)
        return """
            SELECT
            \(columnSelectList),
                c.TABLE_NAME
            FROM INFORMATION_SCHEMA.COLUMNS c
            \(columnCatalogJoin)
            LEFT JOIN (
                SELECT kcu.TABLE_NAME, kcu.COLUMN_NAME
                FROM INFORMATION_SCHEMA.TABLE_CONSTRAINTS tc
                JOIN INFORMATION_SCHEMA.KEY_COLUMN_USAGE kcu
                    ON tc.CONSTRAINT_NAME = kcu.CONSTRAINT_NAME
                    AND tc.TABLE_SCHEMA = kcu.TABLE_SCHEMA
                WHERE tc.CONSTRAINT_TYPE = 'PRIMARY KEY'
                    AND tc.TABLE_SCHEMA = \(s)
            ) pk ON c.TABLE_NAME = pk.TABLE_NAME AND c.COLUMN_NAME = pk.COLUMN_NAME
            WHERE c.TABLE_SCHEMA = \(s)
            ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION
            """
    }

    public static let allColumnsTableNameIndex = 18

    // A `rowversion` column reports its type as `timestamp`, and a system-versioned period or ledger column reports a
    // `GeneratedAlwaysType` above zero. Neither is identity or computed, and the server refuses a written value for
    // both. Before SQL Server 2016 the property does not exist and reads NULL, which is not above zero.
    // `sys.identity_columns` keeps seed and increment as `sql_variant`, read here as text.
    private static let columnSelectList = """
                c.COLUMN_NAME,
                c.DATA_TYPE,
                c.CHARACTER_MAXIMUM_LENGTH,
                c.NUMERIC_PRECISION,
                c.NUMERIC_SCALE,
                c.IS_NULLABLE,
                dc.definition AS COLUMN_DEFAULT,
                COLUMNPROPERTY(\(columnObjectID), c.COLUMN_NAME, 'IsIdentity') AS IS_IDENTITY,
                CASE WHEN pk.COLUMN_NAME IS NOT NULL THEN 1 ELSE 0 END AS IS_PK,
                COLUMNPROPERTY(\(columnObjectID), c.COLUMN_NAME, 'IsComputed') AS IS_COMPUTED,
                CASE
                    WHEN c.DATA_TYPE = 'timestamp' THEN 1
                    WHEN COLUMNPROPERTY(\(columnObjectID), c.COLUMN_NAME, 'GeneratedAlwaysType') > 0 THEN 1
                    ELSE 0
                END AS IS_SERVER_GENERATED,
        \(columnDefinitionSelectList),
                CAST(ep.value AS NVARCHAR(MAX)) AS COLUMN_COMMENT,
                CASE WHEN sc.default_object_id <> 0 THEN 1 ELSE 0 END AS HAS_DEFAULT
        """

    // The parts a CREATE TABLE restates, after the flags every reader takes, read the same way for a `#name` table.
    private static let columnDefinitionSelectList = """
                c.COLLATION_NAME,
                cc.definition AS COMPUTED_DEFINITION,
                cc.is_persisted AS IS_PERSISTED,
                CONVERT(varchar(40), idc.seed_value) AS IDENTITY_SEED,
                CONVERT(varchar(40), idc.increment_value) AS IDENTITY_INCREMENT
        """

    private static let columnObjectID = "OBJECT_ID(QUOTENAME(c.TABLE_SCHEMA) + '.' + QUOTENAME(c.TABLE_NAME))"

    // `INFORMATION_SCHEMA.COLUMNS.COLUMN_DEFAULT` stops at 4,000 characters, which can leave a literal open.
    private static let columnCatalogJoin = """
        LEFT JOIN sys.columns sc ON sc.object_id = \(columnObjectID) AND sc.name = c.COLUMN_NAME
        LEFT JOIN sys.default_constraints dc ON dc.object_id = sc.default_object_id
        LEFT JOIN sys.computed_columns cc ON cc.object_id = sc.object_id AND cc.column_id = sc.column_id
        LEFT JOIN sys.identity_columns idc ON idc.object_id = sc.object_id AND idc.column_id = sc.column_id
        LEFT JOIN sys.extended_properties ep
            ON ep.class = 1 AND ep.major_id = sc.object_id AND ep.minor_id = sc.column_id AND ep.name = 'MS_Description'
        """

    // A `#name` table lives in `tempdb` whatever database the session is on.
    public static func namesTemporaryTable(_ table: String) -> Bool {
        table.hasPrefix("#")
    }

    // `OBJECT_ID` reaches only the calling session's own `#name`, never another session's table of that name.
    public static func temporaryObjectID(_ table: String) -> String {
        "OBJECT_ID(N'tempdb..' + QUOTENAME(\(MSSQLStringLiteral.quoted(table))))"
    }

    // `tempdb.sys.tables` lists every session's tables, each padded with underscores to 116 characters before a
    // 12-digit suffix (measured on SQL Server 2022), so the name is the prefix `OBJECT_ID` resolves back to the row.
    // Trailing underscores of the name itself are lost to the padding, so up to three are tried: every candidate is
    // tried against every session's tables, and trying all 116 took 1.4 s with 300 temporary tables on the server.
    public static let temporaryTables = """
        SELECT LEFT(t.name, n.length) AS name
        FROM tempdb.sys.tables AS t
        CROSS APPLY (
            SELECT TOP (1) c.length
            FROM (VALUES (0), (1), (2), (3)) AS extra(underscores)
            CROSS APPLY (
                SELECT LEN(REPLACE(LEFT(t.name, LEN(t.name) - 12), N'_', N' ')) + extra.underscores AS length
            ) AS c
            WHERE OBJECT_ID(N'tempdb..' + QUOTENAME(LEFT(t.name, c.length))) = t.object_id
            ORDER BY c.length
        ) AS n
        WHERE t.name LIKE N'#[^#]%' AND LEN(t.name) = 128
        ORDER BY name
        """

    // `COLUMNPROPERTY` resolves an object id in the current database and answers NULL for a `tempdb` table, so the
    // flags come from `tempdb.sys.columns`.
    public static func temporaryColumns(table: String) -> String {
        let object = temporaryObjectID(table)
        return """
            SELECT
                c.COLUMN_NAME,
                c.DATA_TYPE,
                c.CHARACTER_MAXIMUM_LENGTH,
                c.NUMERIC_PRECISION,
                c.NUMERIC_SCALE,
                c.IS_NULLABLE,
                dc.definition AS COLUMN_DEFAULT,
                CAST(sc.is_identity AS int) AS IS_IDENTITY,
                CASE WHEN EXISTS (
                    SELECT 1
                    FROM tempdb.sys.indexes i
                    JOIN tempdb.sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id
                    WHERE i.object_id = sc.object_id AND i.is_primary_key = 1 AND ic.column_id = sc.column_id
                ) THEN 1 ELSE 0 END AS IS_PK,
                CAST(sc.is_computed AS int) AS IS_COMPUTED,
                CASE
                    WHEN c.DATA_TYPE = 'timestamp' THEN 1
                    WHEN sc.generated_always_type > 0 THEN 1
                    ELSE 0
                END AS IS_SERVER_GENERATED,
            \(columnDefinitionSelectList)
            FROM tempdb.INFORMATION_SCHEMA.COLUMNS c
            JOIN tempdb.sys.columns sc ON sc.object_id = \(object) AND sc.name = c.COLUMN_NAME
            LEFT JOIN tempdb.sys.default_constraints dc ON dc.object_id = sc.default_object_id
            LEFT JOIN tempdb.sys.computed_columns cc ON cc.object_id = sc.object_id AND cc.column_id = sc.column_id
            LEFT JOIN tempdb.sys.identity_columns idc ON idc.object_id = sc.object_id AND idc.column_id = sc.column_id
            WHERE c.TABLE_NAME = OBJECT_NAME(\(object), DB_ID(N'tempdb'))
            ORDER BY c.ORDINAL_POSITION
            """
    }

    // `sys.index_columns` also lists a column the index only stores, and the partition column of an index on a
    // partitioned table, both with `key_ordinal` 0. Every column of a columnstore index has 0 too, and counts as a key.
    private static let isKeyColumn = "(ic.key_ordinal > 0 OR i.type NOT IN (1, 2))"

    // Rows are `name, is_unique, is_primary_key, column_name, type_desc, filter_definition, has_filter, is_included,
    // is_descending_key, ignore_dup_key, fill_factor, is_padded, is_disabled`, which `indexList` reads.
    public static func indexesWithFilters(schema: String, table: String) -> String {
        let (catalog, object) = catalogObject(schema: schema, table: table)
        return """
            SELECT i.name, i.is_unique, i.is_primary_key, c.name AS column_name, i.type_desc, i.filter_definition,
                   i.has_filter, CASE WHEN \(isKeyColumn) THEN 0 ELSE 1 END AS is_included, ic.is_descending_key,
                   i.ignore_dup_key, i.fill_factor, i.is_padded, i.is_disabled
            FROM \(catalog)sys.indexes i
            JOIN \(catalog)sys.index_columns ic
                ON i.object_id = ic.object_id AND i.index_id = ic.index_id
            JOIN \(catalog)sys.columns c
                ON ic.object_id = c.object_id AND ic.column_id = c.column_id
            WHERE i.object_id = \(object)
              AND i.name IS NOT NULL
              AND (\(isKeyColumn) OR ic.is_included_column = 1)
            ORDER BY i.index_id, ic.key_ordinal, ic.index_column_id
            """
    }

    public static func indexList(rows: [[String?]]) -> [MSSQLIndex] {
        var order: [String] = []
        var byName: [String: MSSQLIndex] = [:]
        for row in rows {
            guard let name = row[safe: 0] ?? nil, let column = row[safe: 3] ?? nil else { continue }
            if byName[name] == nil {
                order.append(name)
                byName[name] = MSSQLIndex(
                    name: name,
                    isUnique: (row[safe: 1] ?? nil) == "1",
                    isPrimary: (row[safe: 2] ?? nil) == "1",
                    kind: (row[safe: 4] ?? nil) ?? "NONCLUSTERED",
                    filter: indexFilter(definition: row[safe: 5] ?? nil, hasFilter: (row[safe: 6] ?? nil) == "1"),
                    options: indexOptions(row),
                    isDisabled: (row[safe: 12] ?? nil) == "1"
                )
            }
            if (row[safe: 7] ?? nil) == "1" {
                byName[name]?.includedColumns.append(column)
            } else {
                byName[name]?.keyColumns.append(column)
                if (row[safe: 8] ?? nil) == "1" { byName[name]?.descendingColumns.append(column) }
            }
        }
        return order.compactMap { byName[$0] }
    }

    // A fill factor of 0 is the server's default.
    private static func indexOptions(_ row: [String?]) -> [String] {
        let fillFactor = (row[safe: 10] ?? nil).flatMap { Int($0) } ?? 0
        return [
            (row[safe: 11] ?? nil) == "1" ? "PAD_INDEX = ON" : nil,
            fillFactor > 0 ? "FILLFACTOR = \(fillFactor)" : nil,
            (row[safe: 9] ?? nil) == "1" ? "IGNORE_DUP_KEY = ON" : nil
        ].compactMap { $0 }
    }

    // What an index list shows for a filter the login isn't told. No SQL is written with it: a plain index in its
    // place, when unique, can refuse the rows.
    public static var unreadIndexFilter: String { String(localized: "Can't be read with this login") }

    // What a column shows for a default whose text the catalog keeps back. Shown as no default, a new row would write
    // NULL over it.
    public static var unreadDefault: String { String(localized: "Can't be read") }

    public static func indexFilter(definition: String?, hasFilter: Bool) -> String? {
        definition ?? (hasFilter ? unreadIndexFilter : nil)
    }

    public static func indexes(schema: String, table: String) -> String {
        let object = MSSQLStringLiteral.quoted(bracketed(schema: schema, table: table))
        return """
            SELECT i.name, i.is_unique, i.is_primary_key, c.name AS column_name
            FROM sys.indexes i
            JOIN sys.index_columns ic
                ON i.object_id = ic.object_id AND i.index_id = ic.index_id
            JOIN sys.columns c
                ON ic.object_id = c.object_id AND ic.column_id = c.column_id
            WHERE i.object_id = OBJECT_ID(\(object))
              AND i.name IS NOT NULL
              AND \(isKeyColumn)
            ORDER BY i.index_id, ic.key_ordinal, ic.index_column_id
            """
    }

    // Rows are what `indexStatements` reads. A primary key's or UNIQUE constraint's index is left out:
    // `createTableStatement` declares the constraint, which builds it.
    public static func indexDefinitions(schema: String, table: String) -> String {
        let object = MSSQLStringLiteral.quoted(bracketed(schema: schema, table: table))
        return """
            SELECT i.name, i.type_desc, i.is_unique, i.filter_definition,
                   c.name AS column_name, CASE WHEN \(isKeyColumn) THEN 0 ELSE 1 END AS is_included,
                   ic.is_descending_key
            FROM sys.indexes i
            JOIN sys.index_columns ic
                ON i.object_id = ic.object_id AND i.index_id = ic.index_id
            JOIN sys.columns c
                ON ic.object_id = c.object_id AND ic.column_id = c.column_id
            WHERE i.object_id = OBJECT_ID(\(object))
              AND i.name IS NOT NULL
              AND i.is_primary_key = 0
              AND i.is_unique_constraint = 0
              AND i.type IN (1, 2, 5, 6)
              AND (\(isKeyColumn) OR ic.is_included_column = 1)
              AND NOT (i.has_filter = 1 AND i.filter_definition IS NULL)
            ORDER BY i.index_id, ic.key_ordinal, ic.index_column_id
            """
    }

    // Rows are `name, type, type_desc, column_name, is_descending_key`, one per key column in key order.
    public static func keyConstraints(schema: String, table: String) -> String {
        let (catalog, object) = catalogObject(schema: schema, table: table)
        return """
            SELECT kc.name, kc.type, i.type_desc, c.name AS column_name, ic.is_descending_key
            FROM \(catalog)sys.key_constraints kc
            JOIN \(catalog)sys.indexes i
                ON i.object_id = kc.parent_object_id AND i.index_id = kc.unique_index_id
            JOIN \(catalog)sys.index_columns ic
                ON ic.object_id = i.object_id AND ic.index_id = i.index_id
            JOIN \(catalog)sys.columns c
                ON c.object_id = ic.object_id AND c.column_id = ic.column_id
            WHERE kc.parent_object_id = \(object)
              AND ic.key_ordinal > 0
            ORDER BY CASE kc.type WHEN 'PK' THEN 0 ELSE 1 END, kc.name, ic.key_ordinal
            """
    }

    // Rows are `name, definition, is_disabled, is_not_trusted`.
    public static func checkConstraints(schema: String, table: String) -> String {
        let (catalog, object) = catalogObject(schema: schema, table: table)
        return """
            SELECT cc.name, cc.definition, cc.is_disabled, cc.is_not_trusted
            FROM \(catalog)sys.check_constraints cc
            WHERE cc.parent_object_id = \(object)
            ORDER BY cc.name
            """
    }

    // Rows are `name, definition, is_not_trusted, column`, one for each column a check reads. Reading
    // `sys.sql_expression_dependencies` without the right to fails the whole read with error 229, and a login that may
    // read it can still get no row. `parent_column_id` is always shown, and is 0 for a check on the table.
    public static func checkConstraintColumns(schema: String, table: String) -> String {
        let object = "OBJECT_ID(\(MSSQLStringLiteral.quoted(bracketed(schema: schema, table: table))))"
        let ownColumn = "COL_NAME(cc.parent_object_id, cc.parent_column_id)"
        return """
            IF HAS_PERMS_BY_NAME(N'sys.sql_expression_dependencies', 'OBJECT', 'SELECT') = 1
                SELECT cc.name, cc.definition, cc.is_not_trusted,
                       COALESCE(COL_NAME(d.referenced_id, d.referenced_minor_id), \(ownColumn))
                FROM sys.check_constraints cc
                LEFT JOIN sys.sql_expression_dependencies d
                    ON d.referencing_id = cc.object_id AND d.referenced_minor_id > 0
                WHERE cc.parent_object_id = \(object)
                ORDER BY cc.name
            ELSE
                SELECT cc.name, cc.definition, cc.is_not_trusted, \(ownColumn)
                FROM sys.check_constraints cc
                WHERE cc.parent_object_id = \(object)
                ORDER BY cc.name
            """
    }

    public static var unreadCheck: String { unreadIndexFilter }

    public static func checkExpression(definition: String?) -> String {
        definition.map(MSSQLDefinitionText.unwrappedExpression) ?? unreadCheck
    }

    // Rows are `part, name`: what the table has and a login without VIEW DEFINITION isn't told the text of. A computed
    // column isn't here, since a table with an unread one is refused. `parent_object_id = 0` is a bound default object.
    public static func partsNotShown(schema: String, table: String) -> String {
        let object = "OBJECT_ID(\(MSSQLStringLiteral.quoted(bracketed(schema: schema, table: table))))"
        return """
            SELECT N'default of column' AS part, c.name
            FROM sys.columns c
            LEFT JOIN sys.default_constraints d ON d.object_id = c.default_object_id
            WHERE c.object_id = \(object) AND c.default_object_id <> 0 AND d.definition IS NULL
              AND NOT EXISTS (
                  SELECT 1 FROM sys.objects b WHERE b.object_id = c.default_object_id AND b.parent_object_id = 0)
            UNION ALL
            SELECT N'check', k.name FROM sys.check_constraints k
            WHERE k.parent_object_id = \(object) AND k.definition IS NULL
            UNION ALL
            SELECT N'index', i.name FROM sys.indexes i
            WHERE i.object_id = \(object) AND i.has_filter = 1 AND i.filter_definition IS NULL
            UNION ALL
            SELECT N'foreign key', f.name FROM sys.foreign_keys f
            WHERE f.parent_object_id = \(object)
              AND NOT EXISTS (SELECT 1 FROM sys.objects r WHERE r.object_id = f.referenced_object_id)
            """
    }

    public static func partsNotShownComment(_ rows: [[String?]], schema: String, table: String) -> String? {
        let parts = rows.compactMap { row -> String? in
            guard let part = row[safe: 0] ?? nil, let name = row[safe: 1] ?? nil else { return nil }
            return "\(part) \(name)"
        }
        guard !parts.isEmpty else { return nil }
        let text = "Warning: the login can't read all of \(schema).\(table), so this is left out: \(parts.joined(separator: ", "))."
        return "-- " + text.components(separatedBy: .newlines).joined(separator: " ")
    }

    // A `#name` table's columns take tempdb's default, not the current database's.
    public static func databaseCollation(forTable table: String) -> String {
        let database = namesTemporaryTable(table) ? "N'tempdb'" : "DB_NAME()"
        return "SELECT CONVERT(nvarchar(128), DATABASEPROPERTYEX(\(database), 'Collation'))"
    }

    // The heap or clustered index partitions only, so a row is not counted once per index.
    public static func approximateRowCount(schema: String, table: String) -> String {
        let object = MSSQLStringLiteral.quoted(bracketed(schema: schema, table: table))
        return """
            SELECT SUM(p.rows)
            FROM sys.partitions p
            WHERE p.object_id = OBJECT_ID(\(object)) AND p.index_id IN (0, 1)
            """
    }

    private static func catalogObject(schema: String, table: String) -> (catalog: String, object: String) {
        if namesTemporaryTable(table) {
            return ("tempdb.", temporaryObjectID(table))
        }
        return ("", "OBJECT_ID(\(MSSQLStringLiteral.quoted(bracketed(schema: schema, table: table))))")
    }

    // One statement for a table's keys and a schema's, so the two reads cannot drift apart.
    public static func foreignKeys(schema: String, table: String?) -> String {
        let s = MSSQLStringLiteral.quoted(schema)
        let tableFilter = table.map { " AND tp.name = \(MSSQLStringLiteral.quoted($0))" } ?? ""
        return """
            SELECT
                fk.name AS constraint_name,
                cp.name AS column_name,
                tr.name AS ref_table,
                cr.name AS ref_column,
                sr.name AS ref_schema,
                fk.delete_referential_action_desc AS on_delete,
                fk.update_referential_action_desc AS on_update,
                tp.name AS table_name
            FROM sys.foreign_keys fk
            JOIN sys.foreign_key_columns fkc ON fk.object_id = fkc.constraint_object_id
            JOIN sys.tables tp ON fkc.parent_object_id = tp.object_id
            JOIN sys.schemas s ON tp.schema_id = s.schema_id
            JOIN sys.columns cp
                ON fkc.parent_object_id = cp.object_id AND fkc.parent_column_id = cp.column_id
            JOIN sys.tables tr ON fkc.referenced_object_id = tr.object_id
            JOIN sys.schemas sr ON tr.schema_id = sr.schema_id
            JOIN sys.columns cr
                ON fkc.referenced_object_id = cr.object_id AND fkc.referenced_column_id = cr.column_id
            WHERE s.name = \(s)\(tableFilter)
            ORDER BY tp.name, fk.name, fkc.constraint_column_id
            """
    }
}

public struct MSSQLTableRow: Sendable, Equatable {
    public let name: String
    public let isView: Bool
    public let schema: String?
    public let comment: String?

    public init(name: String, isView: Bool, schema: String? = nil, comment: String? = nil) {
        self.name = name
        self.isView = isView
        self.schema = schema
        self.comment = comment
    }
}

public struct MSSQLColumnRow: Sendable, Equatable {
    public let name: String
    public let dataType: String
    public let characterMaxLength: Int?
    public let numericPrecision: Int?
    public let numericScale: Int?
    public let isNullable: Bool
    public let defaultValue: String?
    public let isIdentity: Bool
    public let isPrimaryKey: Bool
    public let isComputed: Bool
    public let isServerGenerated: Bool
    public let collation: String?
    public let computedDefinition: String?
    public let isPersisted: Bool
    public let identitySeed: String?
    public let identityIncrement: String?
    public let comment: String?
    public let hasUnreadDefault: Bool

    public init(
        name: String,
        dataType: String,
        characterMaxLength: Int?,
        numericPrecision: Int?,
        numericScale: Int?,
        isNullable: Bool,
        defaultValue: String?,
        isIdentity: Bool,
        isPrimaryKey: Bool,
        isComputed: Bool = false,
        isServerGenerated: Bool = false,
        collation: String? = nil,
        computedDefinition: String? = nil,
        isPersisted: Bool = false,
        identitySeed: String? = nil,
        identityIncrement: String? = nil,
        comment: String? = nil,
        hasUnreadDefault: Bool = false
    ) {
        self.name = name
        self.dataType = dataType
        self.characterMaxLength = characterMaxLength
        self.numericPrecision = numericPrecision
        self.numericScale = numericScale
        self.isNullable = isNullable
        self.defaultValue = defaultValue
        self.isIdentity = isIdentity
        self.isPrimaryKey = isPrimaryKey
        self.isComputed = isComputed
        self.isServerGenerated = isServerGenerated
        self.collation = collation
        self.computedDefinition = computedDefinition
        self.isPersisted = isPersisted
        self.identitySeed = identitySeed
        self.identityIncrement = identityIncrement
        self.comment = comment
        self.hasUnreadDefault = hasUnreadDefault
    }

    /// Whether the server refuses any value written to the column, which is what the host treats as generated.
    public var isGenerated: Bool {
        isComputed || isServerGenerated
    }

    public var displayType: String {
        let base = dataType.lowercased()
        let fixedSize: Set<String> = [
            "int", "bigint", "smallint", "tinyint", "bit",
            "money", "smallmoney", "float", "real",
            "datetime", "datetime2", "smalldatetime", "date", "time",
            "uniqueidentifier", "text", "ntext", "image", "xml",
            "timestamp", "rowversion"
        ]
        if fixedSize.contains(base) {
            return base
        }
        if let len = characterMaxLength {
            return len < 0 ? "\(base)(max)" : "\(base)(\(len))"
        }
        if let p = numericPrecision, let s = numericScale {
            return "\(base)(\(p),\(s))"
        }
        return base
    }
}

public struct MSSQLIndex: Sendable, Equatable {
    public let name: String
    public let isUnique: Bool
    public let isPrimary: Bool
    public let kind: String
    public let filter: String?
    public var options: [String] = []
    public var isDisabled = false
    public var keyColumns: [String] = []
    public var includedColumns: [String] = []
    public var descendingColumns: [String] = []
}

public struct MSSQLIndexRow: Sendable, Equatable {
    public let name: String
    public let isUnique: Bool
    public let isPrimary: Bool
    public let columnName: String

    public init(name: String, isUnique: Bool, isPrimary: Bool, columnName: String) {
        self.name = name
        self.isUnique = isUnique
        self.isPrimary = isPrimary
        self.columnName = columnName
    }
}

public struct MSSQLKeyConstraintRow: Sendable, Equatable {
    public let name: String
    public let isPrimaryKey: Bool
    public let indexKind: String?
    public let columnName: String
    public let isDescending: Bool

    public init(name: String, isPrimaryKey: Bool, indexKind: String?, columnName: String, isDescending: Bool = false) {
        self.name = name
        self.isPrimaryKey = isPrimaryKey
        self.indexKind = indexKind
        self.columnName = columnName
        self.isDescending = isDescending
    }
}

public struct MSSQLCheckConstraintRow: Sendable, Equatable {
    public let name: String
    public let definition: String?
    public let isDisabled: Bool
    public let isNotTrusted: Bool

    public init(name: String, definition: String?, isDisabled: Bool = false, isNotTrusted: Bool = false) {
        self.name = name
        self.definition = definition
        self.isDisabled = isDisabled
        self.isNotTrusted = isNotTrusted
    }
}

public struct MSSQLForeignKeyRow: Sendable, Equatable {
    public let constraintName: String
    public let columnName: String
    public let referencedTable: String
    public let referencedColumn: String
    public let referencedSchema: String?
    public let onDelete: String
    public let onUpdate: String
    public let table: String?

    public init(
        constraintName: String,
        columnName: String,
        referencedTable: String,
        referencedColumn: String,
        referencedSchema: String? = nil,
        onDelete: String = "NO ACTION",
        onUpdate: String = "NO ACTION",
        table: String? = nil
    ) {
        self.constraintName = constraintName
        self.columnName = columnName
        self.referencedTable = referencedTable
        self.referencedColumn = referencedColumn
        self.referencedSchema = referencedSchema
        self.onDelete = onDelete
        self.onUpdate = onUpdate
        self.table = table
    }
}

public extension MSSQLSchemaQueries {
    static func parseTableRow(_ row: [String?]) -> MSSQLTableRow? {
        guard let name = row[safe: 0] ?? nil else { return nil }
        let typeRaw = (row[safe: 1] ?? nil) ?? "BASE TABLE"
        let comment = (row[safe: 3] ?? nil).flatMap { $0.isEmpty ? nil : $0 }
        return MSSQLTableRow(name: name, isView: typeRaw == "VIEW", schema: row[safe: 2] ?? nil, comment: comment)
    }

    static func parseColumnRow(_ row: [String?]) -> MSSQLColumnRow? {
        guard let name = row[safe: 0] ?? nil else { return nil }
        return MSSQLColumnRow(
            name: name,
            dataType: (row[safe: 1] ?? nil) ?? "nvarchar",
            characterMaxLength: (row[safe: 2] ?? nil).flatMap { Int($0) },
            numericPrecision: (row[safe: 3] ?? nil).flatMap { Int($0) },
            numericScale: (row[safe: 4] ?? nil).flatMap { Int($0) },
            isNullable: (row[safe: 5] ?? nil) == "YES",
            defaultValue: row[safe: 6] ?? nil,
            isIdentity: (row[safe: 7] ?? nil) == "1",
            isPrimaryKey: (row[safe: 8] ?? nil) == "1",
            isComputed: (row[safe: 9] ?? nil) == "1",
            isServerGenerated: (row[safe: 10] ?? nil) == "1",
            collation: (row[safe: 11] ?? nil).flatMap { $0.isEmpty ? nil : $0 },
            computedDefinition: row[safe: 12] ?? nil,
            isPersisted: (row[safe: 13] ?? nil) == "1",
            identitySeed: row[safe: 14] ?? nil,
            identityIncrement: row[safe: 15] ?? nil,
            comment: (row[safe: 16] ?? nil).flatMap { $0.isEmpty ? nil : $0 },
            hasUnreadDefault: (row[safe: 6] ?? nil) == nil && (row[safe: 17] ?? nil) == "1"
        )
    }

    static func parseKeyConstraintRow(_ row: [String?]) -> MSSQLKeyConstraintRow? {
        guard let name = row[safe: 0] ?? nil, let column = row[safe: 3] ?? nil else { return nil }
        return MSSQLKeyConstraintRow(
            name: name,
            isPrimaryKey: (row[safe: 1] ?? nil)?.trimmingCharacters(in: .whitespaces) == "PK",
            indexKind: row[safe: 2] ?? nil,
            columnName: column,
            isDescending: (row[safe: 4] ?? nil) == "1"
        )
    }

    static func parseCheckConstraintRow(_ row: [String?]) -> MSSQLCheckConstraintRow? {
        guard let name = row[safe: 0] ?? nil else { return nil }
        return MSSQLCheckConstraintRow(
            name: name,
            definition: row[safe: 1] ?? nil,
            isDisabled: (row[safe: 2] ?? nil) == "1",
            isNotTrusted: (row[safe: 3] ?? nil) == "1"
        )
    }

    static func parseIndexRow(_ row: [String?]) -> MSSQLIndexRow? {
        guard let name = row[safe: 0] ?? nil,
              let column = row[safe: 3] ?? nil
        else { return nil }
        return MSSQLIndexRow(
            name: name,
            isUnique: (row[safe: 1] ?? nil) == "1",
            isPrimary: (row[safe: 2] ?? nil) == "1",
            columnName: column
        )
    }

    static func parseForeignKeyRow(_ row: [String?]) -> MSSQLForeignKeyRow? {
        guard let name = row[safe: 0] ?? nil,
              let column = row[safe: 1] ?? nil,
              let refTable = row[safe: 2] ?? nil,
              let refColumn = row[safe: 3] ?? nil
        else { return nil }
        return MSSQLForeignKeyRow(
            constraintName: name,
            columnName: column,
            referencedTable: refTable,
            referencedColumn: refColumn,
            referencedSchema: row[safe: 4] ?? nil,
            onDelete: referentialAction(row[safe: 5] ?? nil),
            onUpdate: referentialAction(row[safe: 6] ?? nil),
            table: row[safe: 7] ?? nil
        )
    }

    // sys.foreign_keys spells the actions `NO_ACTION`, `SET_NULL` and `SET_DEFAULT`.
    static func referentialAction(_ description: String?) -> String {
        guard let description, !description.isEmpty else { return "NO ACTION" }
        return description.replacingOccurrences(of: "_", with: " ")
    }
}

private extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}
