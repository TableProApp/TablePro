import Foundation
import os
import TableProMCP
import TableProPluginKit
import TableProSQLGrammar

public struct ExportDataTool: MCPToolImplementation {
    public static let name = "export_data"
    public static let title: String? = String(localized: "Export Data")
    public static let description = String(
        localized: """
        Export the result of a query, or whole tables, as CSV, JSON, or SQL INSERT statements. \
        With output_path the file is written inside the user's Downloads folder and never overwrites an \
        existing file; without it the text comes back inline. SQL output uses the connection's own \
        quoting and literal rules, so exporting a query needs 'sql_table' to name the target table.
        """
    )
    public static let requiredScopes: Set<MCPScope> = [.toolsRead]
    public static let annotations = MCPToolAnnotations(
        title: String(localized: "Export Data"),
        readOnlyHint: false,
        destructiveHint: false,
        idempotentHint: false,
        openWorldHint: true
    )

    public static let inputSchema = MCPToolSchema.object(
        properties: [
            "connection_id": MCPToolSchema.connectionId,
            "format": MCPToolSchema.string(
                String(localized: "Output format"),
                enumValues: MCPExportFormat.allCases.map(\.rawValue)
            ),
            "query": MCPToolSchema.string(String(localized: "A SELECT to export. Use instead of 'tables'.")),
            "tables": MCPToolSchema.array(
                String(localized: "Tables to export. Use instead of 'query'."),
                of: MCPToolSchema.stringItem
            ),
            "sql_table": MCPToolSchema.string(
                String(localized: "Target table for SQL output when exporting a query")
            ),
            "output_path": MCPToolSchema.string(
                String(localized: "File name or path inside Downloads. Omit to get the text inline.")
            ),
            "max_rows": MCPToolSchema.integer(
                String(localized: "Maximum rows per export. Defaults to the server's configured row limit."),
                minimum: 1
            ),
            "database": MCPToolSchema.database,
            "schema": MCPToolSchema.schema
        ],
        required: ["connection_id", "format"]
    )

    public static let outputSchema: JsonValue? = MCPToolSchema.object(
        properties: [
            "format": MCPToolSchema.string(String(localized: "Format that was produced")),
            "rows_exported": MCPToolSchema.integer(String(localized: "Total rows written")),
            "is_truncated": MCPToolSchema.boolean(
                String(localized: "Whether the row limit or the answer's size limit left rows out of any export")
            ),
            "notes": MCPToolSchema.array(
                String(localized: "Why rows were left out, when the size limit left them out"),
                of: MCPToolSchema.stringItem
            ),
            "warnings": MCPToolSchema.array(
                String(localized: "Per export, how many values hold text the server sent in a form that could not be read"),
                of: MCPToolSchema.stringItem
            ),
            "path": MCPToolSchema.string(String(localized: "File that was written, when output_path was given")),
            "exports": MCPToolSchema.array(
                String(localized: "One entry per query or table"),
                of: MCPToolSchema.object(
                    properties: [
                        "label": MCPToolSchema.string(String(localized: "Table name, or 'query'")),
                        "row_count": MCPToolSchema.integer(String(localized: "Rows in this export")),
                        "is_truncated": MCPToolSchema.boolean(
                            String(localized: "Whether the row limit or the answer's size limit left rows out")
                        ),
                        "data": MCPToolSchema.string(
                            String(localized: "Exported text. Omitted when the export was written to a file.")
                        )
                    ],
                    required: ["label", "row_count", "is_truncated"]
                )
            )
        ],
        required: ["format", "rows_exported", "is_truncated", "exports"]
    )

    private static let logger = Logger(subsystem: "com.TablePro", category: "MCP.Tools")
    static let tableNamePattern = "^[A-Za-z0-9_]+(\\.[A-Za-z0-9_]+)*$"

    public init() {}

    public func perform(
        arguments: JsonValue,
        context: MCPRequestContext,
        services: MCPToolServices
    ) async throws -> MCPToolCallResult {
        try MCPArgumentDecoder.rejectUnknownKeys(
            arguments,
            allowed: MCPScopeArguments.keys.union([
                "format", "query", "tables", "sql_table", "output_path", "max_rows"
            ])
        )
        let connectionId = try MCPArgumentDecoder.requireUuid(arguments, key: "connection_id")
        let rawFormat = try MCPArgumentDecoder.requireEnum(
            arguments,
            key: "format",
            allowed: MCPExportFormat.allCases.map(\.rawValue)
        )
        guard let format = MCPExportFormat(rawValue: rawFormat) else {
            throw MCPToolExecutionError.invalidArgument(String(localized: "Unsupported export format."))
        }

        let query = try MCPArgumentDecoder.optionalString(arguments, key: "query")
        let tables = try MCPArgumentDecoder.optionalStringArray(arguments, key: "tables")
        let sqlTable = try MCPArgumentDecoder.optionalString(arguments, key: "sql_table")
        let outputPath = try MCPArgumentDecoder.optionalString(arguments, key: "output_path")

        guard query != nil || tables != nil else {
            throw MCPToolExecutionError.invalidArgument(
                String(localized: "Pass either 'query' or 'tables'.")
            )
        }
        guard query == nil || tables == nil else {
            throw MCPToolExecutionError.invalidArgument(
                String(localized: "Pass 'query' or 'tables', not both.")
            )
        }

        let settings = await services.settingsProvider()
        let maxRows = try MCPLimitResolver.resolveMaxRows(arguments, settings: settings)
        let timeoutSeconds = try MCPLimitResolver.resolveTimeoutSeconds(arguments, settings: settings)
        let meta = try await ToolConnectionMetadata.resolve(connectionId: connectionId)

        var sqlDialect: MCPSqlExportDialect?
        if format == .sql {
            let session = await SQLLexicalResolver.sessionState(for: connectionId)
            guard let dialect = MCPSqlExportDialect.resolve(for: meta.databaseType, session: session) else {
                throw MCPToolExecutionError.unsupported(
                    String(localized: "This engine has no SQL dialect, so it cannot produce SQL output.")
                )
            }
            sqlDialect = dialect
            if query != nil, sqlTable == nil {
                throw MCPToolExecutionError.invalidArgument(
                    String(localized: "Pass 'sql_table' to name the table the INSERT statements target.")
                )
            }
        }
        if let sqlTable {
            try Self.validateTableName(sqlTable)
        }

        let destination = try outputPath.map {
            try MCPExportDestination.resolveDownloadsURL(for: $0, format: format)
        }

        let built = try await Self.buildStatements(
            query: query,
            tables: tables,
            sqlTable: sqlTable,
            maxRows: maxRows,
            meta: meta
        )
        // Refused here, before the scope below connects.
        _ = try Self.classify(built, meta: meta, context: context)

        let scope = try await MCPScopeArguments.resolveForStatements(
            arguments,
            connectionId: connectionId,
            services: services
        )
        let statements = try await Self.settledByDriver(
            built, format: format, maxRows: maxRows, scope: scope, meta: meta, services: services
        )
        let classifications = try Self.classify(statements, meta: meta, context: context)
        sqlDialect?.typedLiteral = try await services.connectionBridge.literalWriter(for: connectionId)

        var exports: [JsonValue] = []
        var documents: [String] = []
        var totalRows = 0
        var anyTruncated = false
        // Every table of the call shares one answer, so each gets what the ones before it left.
        var budget = ExternalAnswerBudget.export
        let unreadableText = UnreadableTextTally(databaseType: meta.databaseType)

        let operationLabel = String(localized: "an export")
        let (planned, consent) = try await Self.plan(
            statements, classifications: classifications, scope: scope, maxRows: maxRows, meta: meta,
            operationLabel: operationLabel, context: context, services: services
        )

        for ((statement, classification), plannedStatement) in zip(zip(statements, classifications), planned) {
            let operation = try await MCPStatementGate.approve(
                [plannedStatement],
                kind: OperationKind.from(classification.tier),
                scope: scope,
                meta: meta,
                allowsDestructive: false,
                operationLabel: operationLabel,
                consent: consent,
                context: context,
                services: services
            )

            let read = try await ToolQueryExecutor.executeResultAndLog(
                services: services,
                operation: operation,
                maxRows: maxRows + 1,
                timeoutSeconds: timeoutSeconds,
                context: context,
                secrets: meta.redactionSecrets,
                masking: statement.masking,
                budget: budget
            )
            let result = read.result
            budget = read.budget

            let rowCount = min(result.rows.count, maxRows)
            let isTruncated = result.rows.count > maxRows || result.isTruncated
            let document = Self.document(
                for: result,
                format: format,
                label: statement.label,
                rowLimit: maxRows,
                databaseType: meta.databaseType,
                dialect: sqlDialect
            )

            unreadableText.record(result.rows.prefix(maxRows), table: statement.label)
            totalRows += rowCount
            anyTruncated = anyTruncated || isTruncated
            documents.append(document)

            var entry: [String: JsonValue] = [
                "label": .string(statement.label),
                "row_count": .int(rowCount),
                "is_truncated": .bool(isTruncated)
            ]
            if destination == nil {
                entry["data"] = .string(document)
            }
            exports.append(.object(entry))
        }

        var payload: [String: JsonValue] = [
            "format": .string(format.rawValue),
            "rows_exported": .int(totalRows),
            "is_truncated": .bool(anyTruncated),
            "exports": .array(exports)
        ]
        payload["notes"] = Self.lines(budget.notes)
        payload["warnings"] = Self.lines(unreadableText.warnings())

        guard let destination else {
            return .structured(.object(payload))
        }

        try MCPExportDestination.write(documents.joined(separator: "\n\n"), to: destination)
        payload["path"] = .string(destination.path)
        Self.logger.debug("export_data wrote \(destination.lastPathComponent, privacy: .private(mask: .hash))")

        return .structured(
            .object(payload),
            attaching: [
                .resourceLink(
                    uri: destination.absoluteString,
                    name: destination.lastPathComponent,
                    description: String(
                        format: String(localized: "%d exported row(s)"),
                        totalRows
                    ),
                    mimeType: format.mimeType
                )
            ]
        )
    }

    // Nil for none, which leaves the key out of the payload.
    private static func lines(_ texts: [String]) -> JsonValue? {
        texts.isEmpty ? nil : .array(texts.map(JsonValue.string))
    }

    // Every statement planned before any runs, so one elicitation lists them all.
    private static func plan(
        _ statements: [ExportStatement],
        classifications: [QueryClassification],
        scope: DatabaseScope,
        maxRows: Int,
        meta: ToolConnectionMetadata,
        operationLabel: String,
        context: MCPRequestContext,
        services: MCPToolServices
    ) async throws -> (planned: [OperationStatement], consent: MCPCallConsent) {
        var planned: [OperationStatement] = []
        for statement in statements {
            do {
                planned.append(try await services.connectionBridge.plannedStatement(
                    scope: scope,
                    query: statement.sql,
                    maxRows: maxRows + 1
                ))
            } catch {
                throw ToolQueryExecutor.translate(error, secrets: meta.redactionSecrets)
            }
        }
        let generation = await services.connectionBridge.driverGeneration(of: scope.connectionId)
        let consent = try MCPStatementGate.consent(
            for: zip(planned, classifications).map { plannedStatement, classification in
                MCPStatementGate.pendingOperation(
                    [plannedStatement],
                    kind: OperationKind.from(classification.tier),
                    scope: scope,
                    driverGeneration: generation,
                    meta: meta,
                    allowsDestructive: false,
                    operationLabel: operationLabel,
                    context: context
                )
            },
            meta: meta,
            operationLabel: operationLabel,
            context: context
        )
        return (planned, consent)
    }

    private static func classify(
        _ statements: [ExportStatement],
        meta: ToolConnectionMetadata,
        context: MCPRequestContext
    ) throws -> [QueryClassification] {
        try statements.map { statement in
            try MCPStatementGate.classify(sql: statement.sql, meta: meta, allowsDestructive: false, context: context)
        }
    }

    private static func settledByDriver(
        _ statements: [ExportStatement],
        format: MCPExportFormat,
        maxRows: Int,
        scope: DatabaseScope,
        meta: ToolConnectionMetadata,
        services: MCPToolServices
    ) async throws -> [ExportStatement] {
        let named = try await namingColumns(
            statements, format: format, maxRows: maxRows, scope: scope, meta: meta, services: services
        )
        return try await boundByDriver(named, maxRows: maxRows, scope: scope, meta: meta, services: services)
    }

    // A whole table is labelled by its name, and only a connection can say whether `SELECT *` returns what the format
    // writes.
    private static func namingColumns(
        _ statements: [ExportStatement],
        format: MCPExportFormat,
        maxRows: Int,
        scope: DatabaseScope,
        meta: ToolConnectionMetadata,
        services: MCPToolServices
    ) async throws -> [ExportStatement] {
        var named = statements
        for index in named.indices where named[index].unlimitedSelect != nil {
            let table = named[index].label
            do {
                guard let columns = try await services.connectionBridge.exportedColumnNames(
                    in: table, scope: scope, forInserts: format == .sql
                ) else { continue }
                named[index] = try tableStatement(table, columns: columns, maxRows: maxRows, databaseType: meta.databaseType)
            } catch {
                throw ToolQueryExecutor.translate(error, secrets: meta.redactionSecrets)
            }
        }
        return named
    }

    // The row limit's spelling can depend on the server release, which only the connected driver knows.
    private static func boundByDriver(
        _ statements: [ExportStatement],
        maxRows: Int,
        scope: DatabaseScope,
        meta: ToolConnectionMetadata,
        services: MCPToolServices
    ) async throws -> [ExportStatement] {
        var bounded = statements
        for index in bounded.indices {
            guard let select = bounded[index].unlimitedSelect else { continue }
            do {
                if let windowed = try await services.connectionBridge.leadingRowsStatement(
                    select, limit: maxRows + 1, scope: scope
                ) {
                    bounded[index].sql = windowed
                }
            } catch {
                throw ToolQueryExecutor.translate(error, secrets: meta.redactionSecrets)
            }
        }
        return bounded
    }

    struct ExportStatement {
        let label: String
        var sql: String
        var masking: ExternalRowMasking = .byOrigin
        var unlimitedSelect: String?
    }

    static func buildStatements(
        query: String?,
        tables: [String]?,
        sqlTable: String?,
        maxRows: Int,
        meta: ToolConnectionMetadata
    ) async throws -> [ExportStatement] {
        if let query {
            let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else {
                throw MCPToolExecutionError.invalidArgument(String(localized: "The query is empty."))
            }
            return [ExportStatement(label: sqlTable ?? "query", sql: trimmed)]
        }
        guard let tables, !tables.isEmpty else {
            throw MCPToolExecutionError.invalidArgument(String(localized: "Pass at least one table."))
        }
        return try tables.map { try tableStatement($0, maxRows: maxRows, databaseType: meta.databaseType) }
    }

    // `columns` names what to read where `*` would leave some out.
    static func tableStatement(
        _ table: String,
        columns: [String]? = nil,
        maxRows: Int,
        databaseType: DatabaseType
    ) throws -> ExportStatement {
        guard let dialect = try? resolveSQLDialect(for: databaseType) else {
            throw MCPToolExecutionError.unsupported(
                String(localized: "This engine has no SQL dialect, so tables cannot be selected generically.")
            )
        }
        try validateTableName(table)
        let quoter = quoteIdentifierFromDialect(dialect, databaseType: databaseType)
        let quoted = table
            .split(separator: ".", omittingEmptySubsequences: true)
            .map { quoter(String($0)) }
            .joined(separator: ".")
        let list = columns?.map(quoter).joined(separator: ", ") ?? "*"
        return ExportStatement(
            label: table,
            sql: limitedSelect(list, from: quoted, limit: maxRows + 1, style: dialect.autoLimitStyle),
            masking: .table(table),
            unlimitedSelect: "SELECT \(list) FROM \(quoted)"
        )
    }

    static func limitedSelect(
        _ columns: String = "*",
        from quotedTable: String,
        limit: Int,
        style: AutoLimitStyle
    ) -> String {
        switch style {
        case .top:
            return "SELECT TOP \(limit) \(columns) FROM \(quotedTable)"
        case .fetchFirst:
            return "SELECT \(columns) FROM \(quotedTable) FETCH FIRST \(limit) ROWS ONLY"
        case .limit:
            return "SELECT \(columns) FROM \(quotedTable) LIMIT \(limit)"
        case .none:
            return "SELECT \(columns) FROM \(quotedTable)"
        @unknown default:
            return "SELECT \(columns) FROM \(quotedTable)"
        }
    }

    static func document(
        for result: QueryResult,
        format: MCPExportFormat,
        label: String,
        rowLimit: Int,
        databaseType: DatabaseType,
        dialect: MCPSqlExportDialect?
    ) -> String {
        render(
            format: format,
            label: label,
            columns: result.columns,
            columnTypeNames: result.columnTypes.map(\.rawType),
            rows: MCPExportValue.rows(of: result, limit: rowLimit, family: SQLTypeFamily.of(databaseType)),
            dialect: dialect
        )
    }

    static func render(
        format: MCPExportFormat,
        label: String,
        columns: [String],
        columnTypeNames: [String?] = [],
        rows: [[MCPExportValue]],
        dialect: MCPSqlExportDialect?
    ) -> String {
        switch format {
        case .csv:
            return MCPCsvWriter.write(columns: columns, rows: rows)
        case .json:
            return MCPJsonExportWriter.write(columns: columns, rows: rows)
        case .sql:
            guard let dialect else { return "" }
            return MCPSqlExportWriter.write(
                table: label,
                columns: columns,
                columnTypeNames: columnTypeNames,
                rows: rows,
                dialect: dialect
            )
        }
    }

    static func validateTableName(_ table: String) throws {
        guard table.range(of: tableNamePattern, options: .regularExpression) != nil else {
            throw MCPToolExecutionError.invalidArgument(
                String(
                    format: String(
                        localized: "Table name “%@” may only contain letters, digits, underscore, and '.'."
                    ),
                    table
                )
            )
        }
    }
}
