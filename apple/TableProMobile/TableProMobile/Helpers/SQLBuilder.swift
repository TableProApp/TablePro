import Foundation
import TableProDatabase
import TableProModels
import TableProMSSQLCore
import TableProPluginKit
import TableProQuery
import TableProSQLGrammar
import TableProSQLQuoting

nonisolated enum SQLBuilder {
    // `typeName` is the type of the column the value is written to or compared with.
    static func literal(
        _ value: String, typeName: String? = nil, for type: DatabaseType, driver: any DatabaseDriver
    ) -> String {
        if let typeName, let literal = driver.literal(for: value, typeName: typeName) { return literal }
        if type == .mssql { return MSSQLStringLiteral.quoted(value) }
        return "'\(driver.escapeStringLiteral(value))'"
    }

    static func speaksMySQLDialect(_ type: DatabaseType) -> Bool {
        SqlDialect.from(databaseTypeId: type.rawValue) == .mysql
    }

    static func quoteIdentifier(_ name: String, for type: DatabaseType) -> String {
        if speaksMySQLDialect(type) {
            return SQLQuoting.identifier(name, quote: .backtick)
        }
        switch type {
        case .mssql:
            return SQLQuoting.identifier(name, quote: .bracket)
        case .clickhouse:
            return clickHouseQuotedIdentifier(name)
        default:
            return SQLQuoting.identifier(name)
        }
    }

    // Nil for another engine and before a login.
    static func oracleRelease(of driver: (any DatabaseDriver)?) -> OracleServerRelease? {
        (driver as? any OracleReleaseReporting)?.oracleServerRelease
    }

    // Oracle's spelling is the connected server's, `oracleRelease(of:)`: before 12c it takes only ROWNUM.
    static func leadingRows(
        _ statement: String, limit: Int, type: DatabaseType, oracleRelease: OracleServerRelease? = nil
    ) -> String {
        guard type != .oracle else {
            return OracleRowLimit.leadingRows(of: statement, limit: limit, release: oracleRelease)
        }
        return "\(statement) \(paginationClause(orderBy: "", limit: limit, offset: 0, for: type))"
    }

    // Oracle has none: on 11g ROWNUM wraps the whole statement.
    private static func paginationClause(orderBy: String, limit: Int, offset: Int, for type: DatabaseType) -> String {
        switch type {
        case .mssql:
            let order = orderBy.isEmpty ? "ORDER BY (SELECT NULL)" : orderBy
            return "\(order) OFFSET \(offset) ROWS FETCH NEXT \(limit) ROWS ONLY"
        default:
            let trailing = "LIMIT \(limit) OFFSET \(offset)"
            return orderBy.isEmpty ? trailing : "\(orderBy) \(trailing)"
        }
    }

    // Every column of a table. `*` leaves out a MySQL INVISIBLE one, so only a table with one names its columns, and
    // any other keeps `*`, which a column dropped since `columns` was read cannot break.
    static func everyColumn(_ columns: [ColumnInfo], for type: DatabaseType) -> String {
        let shown = namesEveryColumn(columns) ? columns.map { quoteIdentifier($0.name, for: type) } : ["*"]
        let floats = FilterColumnKind.cutFloatNames(columns, databaseType: type)
        return (shown + wholeFloatItems(floats, for: type)).joined(separator: ", ")
    }

    static func namesEveryColumn(_ columns: [ColumnInfo]) -> Bool {
        columns.contains { $0.isInvisible } && !columns.contains { $0.isReadOnlyByStar }
    }

    // Selected last. The MySQL driver writes each value into the column it is named after and drops these from the
    // result. `0e0` has no declared decimals, so the sum prints every digit.
    static func wholeFloatItems(_ columns: [String], for type: DatabaseType) -> [String] {
        columns.map { name in
            "\(quoteIdentifier(name, for: type)) + 0e0 AS \(quoteIdentifier(MySQLFloatColumn.wideName(of: name), for: type))"
        }
    }

    // `columns` are the table's, which an 11g page after the first names to leave its row number out.
    private static func pageSelect(
        from quoted: String,
        where condition: String?,
        orderBy: String,
        columns: [ColumnInfo],
        limit: Int,
        offset: Int,
        type: DatabaseType,
        oracleRelease: OracleServerRelease?
    ) -> String {
        guard type != .oracle else {
            return OracleRowLimit.tablePage(
                from: quoted,
                where: condition,
                orderBy: orderBy.isEmpty ? nil : orderBy,
                columns: columns.map(\.name),
                limit: limit,
                offset: offset,
                release: oracleRelease
            )
        }
        var sql = "SELECT \(everyColumn(columns, for: type)) FROM \(quoted)"
        if let condition { sql += " WHERE \(condition)" }
        return "\(sql) \(paginationClause(orderBy: orderBy, limit: limit, offset: offset, for: type))"
    }

    static func buildCount(table: String, schema: String?, database: String? = nil, type: DatabaseType) -> String {
        let quoted = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        return "SELECT COUNT(*) FROM \(quoted)"
    }

    static func buildSelect(
        table: String, schema: String?, database: String? = nil, type: DatabaseType,
        columns: [ColumnInfo] = [],
        oracleRelease: OracleServerRelease? = nil,
        limit: Int, offset: Int
    ) -> String {
        let quoted = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        return pageSelect(
            from: quoted, where: nil, orderBy: "", columns: columns,
            limit: limit, offset: offset, type: type, oracleRelease: oracleRelease
        )
    }

    // Every pair of a composite key is matched: one column alone can return another tenant's row. A foreign key's
    // value finds its parent by the column's collation, so `abc` finds `ABC`, and is never held to the exact text.
    static func buildSingleRowLookup(
        table: String,
        schema: String?,
        database: String? = nil,
        key: [(column: String, value: String)],
        columns: [ColumnInfo],
        type: DatabaseType,
        driver: any DatabaseDriver
    ) -> String {
        let quotedTable = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        let predicate = key.isEmpty
            ? "1 = 0" : keyPredicate(key, columns: columns, type: type, driver: driver, exactText: false)
        return pageSelect(
            from: quotedTable, where: predicate, orderBy: "", columns: columns,
            limit: 1, offset: 0, type: type, oracleRelease: oracleRelease(of: driver)
        )
    }

    // The literal rule the table browser's filter uses, so a row the lookup finds is the row Open Table lists.
    // Text goes through the driver's escaper: on MySQL a backslash escapes the next quote, so a hand-doubled
    // `a\' OR 1=1 -- ` gets out. With `uniqueIn`, a key that matches either way SQLite stores it also has to
    // name a single row of that table, checked inside the statement so a row stored meanwhile cannot join it.
    static func keyPredicate(
        _ key: [(column: String, value: String)],
        columns: [ColumnInfo],
        type: DatabaseType,
        driver: any DatabaseDriver,
        uniqueIn quotedTable: String? = nil,
        exactText: Bool = true
    ) -> String {
        let predicate = key.map { pair in
            let column = quoteIdentifier(pair.column, for: type)
            let info = FilterColumnKind.column(named: pair.column, in: columns)
            if let info, let typed = driver.literal(for: pair.value, typeName: info.typeName) {
                return "\(column) = \(typed)"
            }
            switch FilterColumnKind.keyLiteral(pair.value, column: info, databaseType: type) {
            case .number(let value):
                return "\(column) = \(value)"
            case .text(let value):
                let literal = Self.literal(value, for: type, driver: driver)
                guard exactText, type == .mssql, MSSQLRowMatch.comparesText(typeName: info?.typeName) else {
                    return "\(column) = \(literal)"
                }
                return "\(column) = \(literal) AND \(MSSQLRowMatch.exactText(column, equals: literal))"
            case .numberOrText(let value):
                // CAST is the text the grid read, so a REAL another spelling of the same number parses to stays out.
                return "\(column) IN (\(value), '\(value)') AND CAST(\(column) AS TEXT) = '\(value)'"
            }
        }.joined(separator: " AND ")
        guard let quotedTable, keyMatchesEitherWay(key, columns: columns, type: type) else { return predicate }
        return "\(predicate) AND (SELECT COUNT(*) FROM \(quotedTable) WHERE \(predicate)) = 1"
    }

    // The one case where a key can name two rows: integer 5 and text '5' in a SQLite column with no type.
    static func keyMatchesEitherWay(_ key: [(column: String, value: String)], columns: [ColumnInfo], type: DatabaseType) -> Bool {
        key.contains { pair in
            let info = FilterColumnKind.column(named: pair.column, in: columns)
            guard case .numberOrText = FilterColumnKind.keyLiteral(pair.value, column: info, databaseType: type) else {
                return false
            }
            return true
        }
    }

    // The connected driver knows how its session reads a literal and how its server spells a value of a column's type.
    static func filterGenerator(
        dialect: SQLDialectDescriptor,
        type: DatabaseType,
        driver: (any DatabaseDriver)? = nil
    ) -> FilterSQLGenerator {
        FilterSQLGenerator(
            dialect: dialect,
            databaseType: type,
            quoteIdentifier: { quoteIdentifier($0, for: type) },
            session: driver?.settledLexicalFacts,
            typedLiteral: { driver?.literal(for: $0, typeName: $1) }
        )
    }

    static func buildKeyMatchCount(
        table: String,
        schema: String?,
        database: String? = nil,
        key: [(column: String, value: String)],
        columns: [ColumnInfo],
        type: DatabaseType,
        driver: any DatabaseDriver
    ) -> String {
        let quotedTable = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        return "SELECT COUNT(*) FROM \(quotedTable) WHERE \(keyPredicate(key, columns: columns, type: type, driver: driver))"
    }

    static func buildDelete(
        table: String,
        schema: String?,
        database: String? = nil,
        type: DatabaseType,
        driver: any DatabaseDriver,
        primaryKeys: [(column: String, value: String)],
        columns: [ColumnInfo]
    ) -> String {
        let quotedTable = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        let predicate = keyPredicate(primaryKeys, columns: columns, type: type, driver: driver, uniqueIn: quotedTable)
        return "DELETE FROM \(quotedTable) WHERE \(predicate)"
    }

    static func buildUpdate(
        table: String,
        schema: String?,
        database: String? = nil,
        type: DatabaseType,
        driver: any DatabaseDriver,
        changes: [(column: String, value: String?)],
        primaryKeys: [(column: String, value: String)],
        columns: [ColumnInfo]
    ) -> String {
        let quotedTable = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        let predicate = keyPredicate(primaryKeys, columns: columns, type: type, driver: driver, uniqueIn: quotedTable)
        var variantEdits: [MSSQLVariantEdit] = []
        let assignments = changes.map { col, val in
            let qcol = quoteIdentifier(col, for: type)
            guard let val else { return "\(qcol) = NULL" }
            let info = FilterColumnKind.column(named: col, in: columns)
            let literal = Self.literal(val, typeName: info?.typeName, for: type, driver: driver)
            guard type == .mssql, let info, MSSQLVariantValue.isVariant(typeName: info.typeName),
                  let edit = MSSQLVariantEdit(
                      text: val, value: literal, column: qcol, table: quotedTable, match: predicate,
                      position: variantEdits.count + 1
                  ) else { return "\(qcol) = \(literal)" }
            variantEdits.append(edit)
            return "\(qcol) = \(edit.variable)"
        }.joined(separator: ", ")
        let update = "UPDATE \(quotedTable) SET \(assignments) WHERE \(predicate)"
        guard !variantEdits.isEmpty else { return update }
        // A SET inside `sp_executesql` reverts when the call returns.
        return "EXEC sp_executesql \(MSSQLStringLiteral.quoted(MSSQLVariantEdit.batch(variantEdits, update: update)))"
    }

    // `firstWritableColumn` is the column Oracle names in a row of only defaults.
    static func buildInsert(
        table: String,
        schema: String?,
        database: String? = nil,
        type: DatabaseType,
        driver: any DatabaseDriver,
        columns: [String],
        columnTypes: [String: String] = [:],
        values: [String?],
        firstWritableColumn: String? = nil
    ) -> String? {
        let qualifiedTable = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        guard !columns.isEmpty else {
            return buildAllDefaultsInsert(qualifiedTable: qualifiedTable, for: type, firstWritableColumn: firstWritableColumn)
        }
        let cols = columns.map { quoteIdentifier($0, for: type) }.joined(separator: ", ")
        let vals = zip(columns, values).map { column, val in
            guard let val else { return "NULL" }
            return Self.literal(val, typeName: columnTypes[column], for: type, driver: driver)
        }.joined(separator: ", ")
        return "INSERT INTO \(qualifiedTable) (\(cols)) VALUES (\(vals))"
    }

    // The macOS spelling through the shared `AllDefaultsInsert`: Oracle names one column with `VALUES (DEFAULT)`.
    static func buildAllDefaultsInsert(
        qualifiedTable: String,
        for type: DatabaseType,
        firstWritableColumn: String? = nil
    ) -> String? {
        AllDefaultsInsert.sql(
            into: qualifiedTable,
            databaseTypeId: type.rawValue,
            firstWritableColumn: firstWritableColumn.map { quoteIdentifier($0, for: type) }
        )
    }

    // SQLite has no TRUNCATE statement; a DELETE with no WHERE is its truncate.
    static func truncateStatement(table: String, schema: String?, database: String? = nil, type: DatabaseType) -> String {
        let quoted = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        return type.isSQLiteFamily ? "DELETE FROM \(quoted)" : "TRUNCATE TABLE \(quoted)"
    }

    // Given a column to name, which every table with a column the server does not fill in has.
    static func supportsAllDefaultsInsert(_ type: DatabaseType) -> Bool {
        buildAllDefaultsInsert(qualifiedTable: "t", for: type, firstWritableColumn: "c") != nil
    }

    // SQL Server resolves `[schema].[table]` in the session's database, which a `USE` run in the Query tab moves, so
    // it names the database too. MySQL's database already sits in `schema`; other engines have no third part.
    static func qualifiedIdentifier(
        table: String, schema: String?, database: String? = nil, for type: DatabaseType
    ) -> String {
        let quotedTable = quoteIdentifier(table, for: type)
        let quotedSchema = schema.flatMap { $0.isEmpty ? nil : quoteIdentifier($0, for: type) }
        if type == .mssql, let database, !database.isEmpty {
            return "\(quoteIdentifier(database, for: type)).\(quotedSchema ?? "").\(quotedTable)"
        }
        guard let quotedSchema else { return quotedTable }
        return "\(quotedSchema).\(quotedTable)"
    }

    static func buildSelect(
        table: String, schema: String?, database: String? = nil, type: DatabaseType,
        columns: [ColumnInfo] = [],
        oracleRelease: OracleServerRelease? = nil,
        sortState: SortState,
        limit: Int, offset: Int
    ) -> String {
        let quoted = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        return pageSelect(
            from: quoted, where: nil, orderBy: buildOrderByClause(sortState, for: type), columns: columns,
            limit: limit, offset: offset, type: type, oracleRelease: oracleRelease
        )
    }

    static func buildFilteredSelect(
        table: String, schema: String?, database: String? = nil, type: DatabaseType,
        filters: [TableFilter], logicMode: FilterLogicMode,
        columns: [ColumnInfo] = [],
        driver: (any DatabaseDriver)? = nil,
        limit: Int, offset: Int
    ) -> String {
        buildFilteredSelect(
            table: table, schema: schema, database: database, type: type,
            filters: filters, logicMode: logicMode, columns: columns, driver: driver,
            sortState: SortState(), limit: limit, offset: offset
        )
    }

    static func buildFilteredSelect(
        table: String, schema: String?, database: String? = nil, type: DatabaseType,
        filters: [TableFilter], logicMode: FilterLogicMode,
        columns: [ColumnInfo] = [],
        driver: (any DatabaseDriver)? = nil,
        sortState: SortState,
        limit: Int, offset: Int
    ) -> String {
        let quoted = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        return pageSelect(
            from: quoted,
            where: filterConditions(filters: filters, logicMode: logicMode, columns: columns, type: type, driver: driver),
            orderBy: buildOrderByClause(sortState, for: type),
            columns: columns,
            limit: limit, offset: offset, type: type, oracleRelease: oracleRelease(of: driver)
        )
    }

    static func buildFilteredCount(
        table: String, schema: String?, database: String? = nil, type: DatabaseType,
        filters: [TableFilter], logicMode: FilterLogicMode,
        columns: [ColumnInfo] = [],
        driver: (any DatabaseDriver)? = nil
    ) -> String {
        let dialect = dialectDescriptor(for: type)
        let generator = filterGenerator(dialect: dialect, type: type, driver: driver)
        let whereClause = generator.generateWhereClause(from: filters, logicMode: logicMode, columns: columns)
        let quoted = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        if whereClause.isEmpty {
            return "SELECT COUNT(*) FROM \(quoted)"
        }
        return "SELECT COUNT(*) FROM \(quoted) \(whereClause)"
    }

    // MARK: - Export

    // The data browser's rows with its filter, search and sort, every page of them: the table export a filtered view
    // runs, as macOS exports `baseQueryForMore`.
    static func buildExportSelect(
        table: String,
        schema: String?,
        database: String? = nil,
        type: DatabaseType,
        filters: [TableFilter] = [],
        logicMode: FilterLogicMode = .and,
        columns: [ColumnInfo] = [],
        driver: (any DatabaseDriver)? = nil,
        searchText: String? = nil,
        searchColumns: [ColumnInfo] = [],
        sortState: SortState = SortState(),
        adding added: [String] = []
    ) -> String {
        let quoted = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        let condition = searchCondition(
            searchText: searchText ?? "", searchColumns: searchColumns,
            filters: filters, logicMode: logicMode, columns: columns, type: type, driver: driver
        )
        let orderBy = buildOrderByClause(sortState, for: type)
        var sql = "SELECT \(([everyColumn(columns, for: type)] + added).joined(separator: ", ")) FROM \(quoted)"
        if let condition { sql += " WHERE \(condition)" }
        if !orderBy.isEmpty { sql += " \(orderBy)" }
        return sql
    }

    // Rows picked in the browser, read again by their keys so the file holds whole values and bytes, not the page's
    // previews.
    static func buildRowsSelect(
        table: String,
        schema: String?,
        database: String? = nil,
        type: DatabaseType,
        keys: [[(column: String, value: String)]],
        columns: [ColumnInfo],
        driver: any DatabaseDriver,
        adding added: [String] = []
    ) -> String {
        let quoted = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        let predicates = keys.filter { !$0.isEmpty }.map { key in
            "(\(keyPredicate(key, columns: columns, type: type, driver: driver)))"
        }
        let condition = predicates.isEmpty ? "1 = 0" : predicates.joined(separator: " OR ")
        return "SELECT \(([everyColumn(columns, for: type)] + added).joined(separator: ", ")) FROM \(quoted) WHERE \(condition)"
    }

    // MARK: - Search

    static func buildSearchSelect(
        table: String, schema: String?, database: String? = nil, type: DatabaseType,
        searchText: String, searchColumns: [ColumnInfo],
        filters: [TableFilter] = [], logicMode: FilterLogicMode = .and,
        columns: [ColumnInfo] = [],
        driver: (any DatabaseDriver)? = nil,
        sortState: SortState = SortState(),
        limit: Int, offset: Int
    ) -> String {
        let quoted = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        let condition = searchCondition(
            searchText: searchText, searchColumns: searchColumns,
            filters: filters, logicMode: logicMode, columns: columns, type: type, driver: driver
        )
        return pageSelect(
            from: quoted, where: condition, orderBy: buildOrderByClause(sortState, for: type), columns: columns,
            limit: limit, offset: offset, type: type, oracleRelease: oracleRelease(of: driver)
        )
    }

    static func buildSearchCount(
        table: String, schema: String?, database: String? = nil, type: DatabaseType,
        searchText: String, searchColumns: [ColumnInfo],
        filters: [TableFilter] = [], logicMode: FilterLogicMode = .and,
        columns: [ColumnInfo] = [],
        driver: (any DatabaseDriver)? = nil
    ) -> String {
        let quoted = qualifiedIdentifier(table: table, schema: schema, database: database, for: type)
        let condition = searchCondition(
            searchText: searchText, searchColumns: searchColumns,
            filters: filters, logicMode: logicMode, columns: columns, type: type, driver: driver
        )
        var sql = "SELECT COUNT(*) FROM \(quoted)"
        if let condition { sql += " WHERE \(condition)" }
        return sql
    }

    private static func searchCondition(
        searchText: String, searchColumns: [ColumnInfo],
        filters: [TableFilter], logicMode: FilterLogicMode,
        columns: [ColumnInfo], type: DatabaseType, driver: (any DatabaseDriver)?
    ) -> String? {
        var whereParts: [String] = []

        let searchClause = buildSearchClause(searchText: searchText, columns: searchColumns, type: type, driver: driver)
        if !searchClause.isEmpty {
            whereParts.append(searchClause)
        }

        if let filterConditions = filterConditions(
            filters: filters, logicMode: logicMode, columns: columns, type: type, driver: driver
        ) {
            whereParts.append("(\(filterConditions))")
        }

        guard !whereParts.isEmpty else { return nil }
        return whereParts.joined(separator: " AND ")
    }

    private static func filterConditions(
        filters: [TableFilter], logicMode: FilterLogicMode, columns: [ColumnInfo], type: DatabaseType,
        driver: (any DatabaseDriver)?
    ) -> String? {
        let dialect = dialectDescriptor(for: type)
        let generator = filterGenerator(dialect: dialect, type: type, driver: driver)
        let clause = generator.generateWhereClause(from: filters, logicMode: logicMode, columns: columns)
        guard !clause.isEmpty else { return nil }
        let wherePrefix = "WHERE "
        return clause.hasPrefix(wherePrefix)
            ? String(clause.dropFirst(wherePrefix.count))
            : clause
    }

    private static func buildSearchClause(
        searchText: String, columns: [ColumnInfo], type: DatabaseType, driver: (any DatabaseDriver)?
    ) -> String {
        let trimmed = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "" }
        // No column to look in holds no match, where no condition would show every row.
        guard !columns.isEmpty else { return "(1 = 0)" }

        let dialect = dialectDescriptor(for: type)
        let generator = filterGenerator(dialect: dialect, type: type, driver: driver)
        let pattern = generator.likePatternBody(trimmed)
        // D1 refuses a LIKE pattern this long, so the text is found as a plain substring, folded as its LIKE folds.
        let substring = generator.exceedsLikePatternLimit(pattern, wildcards: 2) ? generator.stringLiteral(trimmed) : nil

        let conditions = columns.flatMap { col -> [String] in
            let quotedCol = quoteIdentifier(col.name, for: type)
            let castExpr = searchCastExpression(quotedCol, typeName: col.typeName, for: type)
            if let substring {
                return [SQLSubstringMatch.contains(castExpr, literal: substring, fold: dialect.caseFoldFunction)]
            }
            let likeOp = (type == .postgresql || type == .redshift) ? "ILIKE" : "LIKE"
            let prefix = type == .mssql ? "N" : ""
            let ignoresCase = type == .oracle && OracleTemporalText.ignoresCase(typeName: col.typeName)
            let operands = [castExpr, "\(prefix)'%\(pattern)%'"]
                .map { ignoresCase ? "\(dialect.caseFoldFunction)(\($0))" : $0 }
            let match = "\(operands[0]) \(likeOp) \(operands[1])\(generator.likeEscapeClause)"
            // The cast cuts a MySQL FLOAT to six digits, so its whole value is compared as well.
            guard FilterColumnKind.comparesAsMySQLFloat(col, databaseType: type),
                  let whole = MySQLFloatColumn.typedValue(trimmed, typeName: col.typeName) else { return [match] }
            return [match, "\(quotedCol) = \(whole)"]
        }

        return "(\(conditions.joined(separator: " OR ")))"
    }

    private static func searchCastExpression(_ quotedColumn: String, typeName: String, for type: DatabaseType) -> String {
        if speaksMySQLDialect(type) {
            return "CAST(\(quotedColumn) AS CHAR)"
        }
        switch type {
        case .postgresql, .redshift:
            return "CAST(\(quotedColumn) AS TEXT)"
        case .mssql:
            return "CAST(\(quotedColumn) AS NVARCHAR(MAX))"
        case .oracle:
            return OracleTemporalText.expression(quotedColumn, typeName: typeName) ?? "CAST(\(quotedColumn) AS VARCHAR2(4000))"
        case .clickhouse:
            return "toString(\(quotedColumn))"
        default:
            return "CAST(\(quotedColumn) AS TEXT)"
        }
    }

    private static func buildOrderByClause(_ sortState: SortState, for type: DatabaseType) -> String {
        guard sortState.isSorting else { return "" }
        let clauses = sortState.columns.map { col in
            "\(quoteIdentifier(col.name, for: type)) \(col.ascending ? "ASC" : "DESC")"
        }
        return "ORDER BY " + clauses.joined(separator: ", ")
    }

    // MongoDB has no SQL dialect; its plugin folds case in the filters it builds, as MongoDBPlugin declares.
    static func caseSensitivityStyle(for type: DatabaseType) -> SQLDialectDescriptor.CaseSensitivityStyle {
        guard type != .mongodb else { return .driverManaged }
        return dialectDescriptor(for: type).caseSensitivityStyle
    }

    // Mirrors each driver plugin's dialect on the Mac: iOS has no plugin bundle to ask. A type that falls to the
    // default arm gets `.unsupported` case sensitivity, plain `LIKE`, and fewer rows than the Mac;
    // `SQLDialectParityTests` catches a driver missing an arm.
    private static func dialectDescriptor(for type: DatabaseType) -> SQLDialectDescriptor {
        if speaksMySQLDialect(type) {
            return SQLDialectDescriptor(
                identifierQuote: "`",
                keywords: [],
                functions: [],
                dataTypes: [],
                likeEscapeStyle: .implicit,
                requiresBackslashEscaping: true,
                caseSensitivityStyle: .collationDefined
            )
        }
        // The ClickHouse and Cloudflare D1 plugins are compiled into this app, so their own dialects are read rather
        // than mirrored.
        if type == .clickhouse, let dialect = ClickHousePlugin.sqlDialect {
            return dialect
        }
        if type == .cloudflareD1, let dialect = CloudflareD1Plugin.sqlDialect {
            return dialect
        }
        switch type {
        case .postgresql:
            return SQLDialectDescriptor(
                identifierQuote: "\"",
                keywords: [],
                functions: [],
                dataTypes: [],
                likeEscapeStyle: .explicit,
                caseSensitivityStyle: .ilikeOperator,
                textCastTypeName: "TEXT"
            )
        case .redshift:
            return SQLDialectDescriptor(
                identifierQuote: "\"",
                keywords: [],
                functions: [],
                dataTypes: [],
                likeEscapeStyle: .explicit,
                caseSensitivityStyle: .caseFoldFunction,
                textCastTypeName: "TEXT"
            )
        case .mssql:
            return SQLDialectDescriptor(
                identifierQuote: "[",
                keywords: [],
                functions: [],
                dataTypes: [],
                likeEscapeStyle: .explicit,
                caseSensitivityStyle: .collationDefined
            )
        case .oracle:
            return SQLDialectDescriptor(
                identifierQuote: "\"",
                keywords: [],
                functions: [],
                dataTypes: [],
                likeEscapeStyle: .explicit,
                caseSensitivityStyle: .caseFoldFunction
            )
        case .sqlite:
            return SQLDialectDescriptor(
                identifierQuote: "\"",
                keywords: [],
                functions: [],
                dataTypes: [],
                likeEscapeStyle: .explicit,
                caseSensitivityStyle: .collationDefined
            )
        case .duckdb:
            return SQLDialectDescriptor(
                identifierQuote: "\"",
                keywords: [],
                functions: [],
                dataTypes: [],
                regexSyntax: .regexpMatches,
                booleanLiteralStyle: .truefalse,
                likeEscapeStyle: .explicit,
                paginationStyle: .limit,
                caseSensitivityStyle: .ilikeOperator,
                textCastTypeName: "VARCHAR"
            )
        default:
            return SQLDialectDescriptor(
                identifierQuote: "\"",
                keywords: [],
                functions: [],
                dataTypes: []
            )
        }
    }
}
