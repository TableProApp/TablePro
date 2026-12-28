import Foundation
import TableProFFI
import TableProPluginKit
import TableProSQLQuoting

nonisolated extension OracleEngineDriver {
    typealias SortColumn = (columnIndex: Int, ascending: Bool)

    // MARK: - Names and values

    func quoteIdentifier(_ name: String) -> String {
        engine?.quoted(name: name) ?? "\"\(name.replacingOccurrences(of: "\"", with: "\"\"", options: .literal))\""
    }

    func literal(for value: PluginCellValue, valueType: String) -> String? {
        guard case .text(let text) = value, OracleScalarType.isReadByNLSSettings(valueType) else { return nil }
        return try? engine?.literal(value: EngineParameter(value: .text(text: text), kind: nil, typeName: valueType))
    }

    // MARK: - Browsing

    func buildBrowseQuery(
        table: String,
        sortColumns: [SortColumn],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        buildBrowseQuery(
            table: table, schema: nil, sortColumns: sortColumns, columns: columns, limit: limit, offset: offset
        )
    }

    func buildBrowseQuery(
        table: String,
        schema: String?,
        sortColumns: [SortColumn],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        browseSQL(
            table: table, schema: schema, rules: [], anyRule: false,
            sortColumns: sortColumns, columns: columns, limit: limit, offset: offset
        )
    }

    func buildFilteredQuery(
        table: String,
        filters: [(column: String, op: String, value: String)],
        logicMode: String,
        sortColumns: [SortColumn],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        buildFilteredQuery(
            table: table, schema: nil, filters: filters, logicMode: logicMode,
            sortColumns: sortColumns, columns: columns, limit: limit, offset: offset
        )
    }

    func buildFilteredQuery(
        table: String,
        schema: String?,
        filters: [(column: String, op: String, value: String)],
        logicMode: String,
        sortColumns: [SortColumn],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        buildFilteredQuery(
            table: table, schema: schema, filters: filters, logicMode: logicMode,
            sortColumns: sortColumns, columns: columns, limit: limit, offset: offset, columnKinds: [:]
        )
    }

    func buildFilteredQuery(
        table: String,
        schema: String?,
        filters: [(column: String, op: String, value: String)],
        logicMode: String,
        sortColumns: [SortColumn],
        columns: [String],
        limit: Int,
        offset: Int,
        columnKinds: [String: PluginColumnKind]
    ) -> String? {
        buildFilteredQuery(
            table: table, schema: schema,
            queryFilters: filters.map { PluginQueryFilter(column: $0.column, op: $0.op, value: $0.value) },
            logicMode: logicMode, sortColumns: sortColumns, columns: columns,
            limit: limit, offset: offset, columnKinds: columnKinds
        )
    }

    func buildFilteredQuery(
        table: String,
        schema: String?,
        queryFilters: [PluginQueryFilter],
        logicMode: String,
        sortColumns: [SortColumn],
        columns: [String],
        limit: Int,
        offset: Int,
        columnKinds: [String: PluginColumnKind]
    ) -> String? {
        guard !queryFilters.contains(where: { OracleEngineFilters.needsTypeName($0, kinds: columnKinds) }) else { return nil }
        return browseSQL(
            table: table, schema: schema,
            rules: queryFilters.compactMap { OracleEngineFilters.rule(for: $0, kinds: columnKinds) },
            anyRule: OracleEngineFilters.matchesAnyRule(logicMode),
            sortColumns: sortColumns, columns: columns, limit: limit, offset: offset
        )
    }

    private func browseSQL(
        table: String,
        schema: String?,
        rules: [EngineFilterRule],
        anyRule: Bool,
        sortColumns: [SortColumn],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        let schema = schema?.isEmpty == false ? schema : nil
        return try? engine?.browseSql(browse: EngineBrowse(
            table: TableName(schema: schema, name: table),
            rules: rules,
            anyRule: anyRule,
            sort: sortColumns.filter { columns.indices.contains($0.columnIndex) }.map {
                EngineSort(column: columns[$0.columnIndex], descending: !$0.ascending)
            },
            columns: columns,
            limit: UInt64(max(limit, 0)),
            offset: UInt64(max(offset, 0))
        ))
    }

    func windowedStatement(_ statement: String, columns: [String], limit: Int, offset: Int) -> String? {
        engine?.windowStatement(
            statement: statement, columns: columns, limit: UInt64(max(limit, 0)), offset: UInt64(max(offset, 0))
        )
    }

    func allTablesMetadataSQL(schema: String?) -> String? {
        engine?.script(script: .tablesOf(schema: effectiveSchema(schema)))
    }

    // MARK: - Templates

    func createViewTemplate() -> String? {
        engine?.script(script: .newView)
    }

    func editViewFallbackTemplate(viewName: String) -> String? {
        engine?.script(script: .replaceView(view: TableName(schema: nil, name: viewName)))
    }

    func createTriggerTemplate(table: String, schema: String?) -> String? {
        engine?.script(script: .newTrigger(table: TableName(schema: nil, name: table)))
    }

    var triggerEditUsesReplace: Bool { true }
    var replacesDefinitionsInPlace: Bool { true }

    // MARK: - Explain

    func explainPlan(statement: String, variantId: String) async throws -> PluginQueryResult {
        guard let variant = OracleExplainVariant(rawValue: variantId) else {
            throw PluginDriverUnsupportedOperation.explainPlan
        }
        do {
            return try await plan(of: statement, variant)
        } catch let error as OracleEngineError where variant == .actual && error.failure.isMissingObjectOrGrant {
            // The statement's own missing table reads the same as a view the actual plan can't read, and only the
            // statement's fails the estimated plan too.
            guard (try? await plan(of: statement, .estimated)) != nil else { throw error }
            throw OracleEngineError(.queryFailed(OracleExplainVariant.missingGrantsMessage))
        }
    }

    private func plan(of statement: String, _ variant: OracleExplainVariant) async throws -> PluginQueryResult {
        let engine = try openEngine()
        return try await follow(statement: statement) {
            engine.explain(
                variantId: variant.rawValue, statement: statement, settings: OracleRunLimits().settings, listener: $0
            )
        }.result()
    }
}

nonisolated enum OracleExplainVariant: String {
    case estimated
    case actual

    static var missingGrantsMessage: String {
        String(localized: """
            The actual plan reads V$SESSION, V$PARAMETER and V$SQL_PLAN_STATISTICS_ALL, and this account cannot. \
            Ask for SELECT on V_$SESSION, V_$PARAMETER and V_$SQL_PLAN_STATISTICS_ALL, or for SELECT_CATALOG_ROLE. \
            The estimated plan needs no grant.
            """)
    }
}

nonisolated extension OracleEngineFailure {
    var isMissingObjectOrGrant: Bool {
        guard case .queryFailed(let detail) = self else { return false }
        return detail.hasPrefix("ORA-00942") || detail.hasPrefix("ORA-01031")
    }
}

nonisolated enum OracleEngineFilters {
    static let rawColumn = "__RAW__"

    static func matchesAnyRule(_ logicMode: String) -> Bool {
        logicMode.lowercased() != "and"
    }

    // The core is not told a column's type, only its kind, so it matches a date as the session writes one and quotes one
    // stored in a region. With no page from here, the host writes it with the type in hand.
    static func needsTypeName(_ filter: PluginQueryFilter, kinds: [String: PluginColumnKind]) -> Bool {
        guard case .other? = kinds[filter.column] else { return false }
        if textOperators.contains(filter.op) { return true }
        return filter.value.split(separator: ",").contains {
            OracleTemporalText.namesRegion($0.trimmingCharacters(in: .whitespaces))
        }
    }

    private static let textOperators: Set<String> = ["CONTAINS", "NOT CONTAINS", "STARTS WITH", "ENDS WITH", "REGEX"]

    static func rule(for filter: PluginQueryFilter, kinds: [String: PluginColumnKind]) -> EngineFilterRule? {
        guard filter.column != rawColumn else {
            return filter.value.allSatisfy(\.isWhitespace) ? nil : .raw(sql: filter.value)
        }
        guard let op = operators[filter.op] else { return nil }
        let (value, secondValue) = op == .between ? bounds(of: filter) : (filter.value, filter.secondValue)
        return .column(
            column: filter.column,
            kind: kinds[filter.column]?.engineColumnKind,
            op: op,
            value: value,
            secondValue: secondValue,
            ignoresCase: !filter.isCaseSensitive
        )
    }

    // The host joins both bounds into `value`, and also gives the upper one on its own.
    private static func bounds(of filter: PluginQueryFilter) -> (String, String?) {
        guard let upper = filter.secondValue else {
            let bounds = filter.value.split(separator: ",", maxSplits: 1, omittingEmptySubsequences: false)
            guard bounds.count == 2 else { return (filter.value, nil) }
            return (String(bounds[0]), String(bounds[1]))
        }
        let joined = "," + upper
        return (filter.value.hasSuffix(joined) ? String(filter.value.dropLast(joined.count)) : filter.value, upper)
    }

    static let operators: [String: EngineFilterOp] = [
        "=": .equal,
        "!=": .notEqual,
        "<": .less,
        "<=": .lessOrEqual,
        ">": .greater,
        ">=": .greaterOrEqual,
        "IS NULL": .isNull,
        "IS NOT NULL": .isNotNull,
        "IS EMPTY": .isEmpty,
        "IS NOT EMPTY": .isNotEmpty,
        "CONTAINS": .contains,
        "NOT CONTAINS": .notContains,
        "STARTS WITH": .startsWith,
        "ENDS WITH": .endsWith,
        "IN": .in,
        "NOT IN": .notIn,
        "BETWEEN": .between,
        "REGEX": .regex,
    ]
}
