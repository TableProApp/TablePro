import Foundation

public struct RedisQueryBuilder: Sendable {
    public init() {}

    // MARK: - Base Query

    /// Build a key-browse command for a namespace. KEYBROWSE iterates the SCAN cursor
    /// to completion (bounded) and honors LIMIT/OFFSET, so paging returns every key.
    public func buildBaseQuery(
        namespace: String,
        database: Int? = nil,
        sortColumns: [(columnIndex: Int, ascending: Bool)] = [],
        columns: [String] = [],
        limit: Int = 200,
        offset: Int = 0
    ) -> String {
        let pattern = namespace.isEmpty ? nil : "\(namespace)*"
        return buildKeyBrowseQuery(pattern: pattern, typeScope: nil, database: database, limit: limit, offset: offset)
    }

    /// Build a key-browse command from filter tuples.
    /// A ("Key", "MATCH", glob) tuple is a raw glob typed by the user and passed verbatim.
    /// A ("Type", "=", type) tuple selects a server-side SCAN TYPE scope.
    /// Legacy Key operators (CONTAINS, STARTS WITH, ...) still resolve to an escaped glob.
    public func buildFilteredQuery(
        namespace: String,
        database: Int? = nil,
        filters: [(column: String, op: String, value: String)],
        logicMode: String = "and",
        limit: Int = 200,
        offset: Int = 0
    ) -> String {
        let scope = browseScope(filters: filters, namespace: namespace)

        guard scope.pattern != nil || scope.typeScope != nil else {
            return buildBaseQuery(namespace: namespace, database: database, limit: limit, offset: offset)
        }

        return buildKeyBrowseQuery(
            pattern: scope.pattern, typeScope: scope.typeScope, database: database, limit: limit, offset: offset
        )
    }

    /// The SCAN `MATCH` glob and `TYPE` scope a filtered browse lists keys by, both nil when the
    /// filters narrow nothing. The exact row count reads the same pair, so it counts the keys the
    /// grid would list rather than a reading of the filters of its own.
    public func browseScope(
        filters: [(column: String, op: String, value: String)],
        namespace: String = ""
    ) -> (pattern: String?, typeScope: String?) {
        (extractBrowsePattern(from: filters, namespace: namespace), extractTypeScope(from: filters))
    }

    /// Whether a browse can narrow by all of these. `browseScope` leaves out what `SCAN` has no form for, a regex or a
    /// condition on the value, and every key would come back as if it matched.
    public func honors(_ filters: [(column: String, op: String, value: String)], logicMode: String) -> Bool {
        guard filters.count < 2 || logicMode.lowercased() == "and" else { return false }
        let keys = filters.filter { $0.column == "Key" }
        let types = filters.filter { $0.column == "Type" }
        guard keys.count + types.count == filters.count, keys.count < 2, types.count < 2 else { return false }
        let scope = browseScope(filters: filters)
        return (keys.isEmpty || scope.pattern != nil) && (types.isEmpty || scope.typeScope != nil)
    }

    /// Streamed, so the whole database is read and `LIMIT` is never consulted.
    public func buildExportQuery(database: Int?) -> String {
        guard let database else { return "KEYBROWSE" }
        return "KEYBROWSE DB \(database)"
    }

    public func buildKeyBrowseQuery(
        pattern: String?,
        typeScope: String?,
        database: Int? = nil,
        limit: Int,
        offset: Int
    ) -> String {
        var command = "KEYBROWSE"
        if let database {
            command += " DB \(database)"
        }
        if let pattern, !pattern.isEmpty {
            command += " MATCH \"\(quoteForCommand(pattern))\""
        }
        if let typeScope, !typeScope.isEmpty {
            command += " TYPE \(RedisArgumentCodec.quote(typeScope))"
        }
        command += " LIMIT \(limit) OFFSET \(offset)"
        return command
    }

    /// Build a count command for a namespace.
    /// When a namespace filter is active, DBSIZE would overcount because it
    /// returns the total key count for the entire database. We use a SCAN-based
    /// approach instead; note the returned count is approximate since SCAN may
    /// return duplicates across iterations and new keys may appear mid-scan.
    public func buildCountQuery(namespace: String) -> String {
        if namespace.isEmpty {
            return "DBSIZE"
        }
        return "SCAN 0 MATCH \"\(quoteForCommand(escapeGlobChars(namespace)))*\" COUNT 10000"
    }

    // MARK: - Private Helpers

    /// Resolve the SCAN MATCH glob from key-column filters.
    /// A MATCH op carries a raw glob the user typed; legacy operators build an escaped glob.
    private func extractBrowsePattern(
        from filters: [(column: String, op: String, value: String)],
        namespace: String
    ) -> String? {
        let keyFilters = filters.filter { $0.column == "Key" }
        guard keyFilters.count == 1, let filter = keyFilters.first else { return nil }

        let prefix = namespace.isEmpty ? "" : namespace

        if filter.op == "MATCH" {
            return prefix.isEmpty ? filter.value : "\(prefix)\(filter.value)"
        }
        return extractKeyPattern(from: filters, namespace: namespace)
    }

    private func extractTypeScope(
        from filters: [(column: String, op: String, value: String)]
    ) -> String? {
        let typeFilters = filters.filter { $0.column == "Type" && $0.op == "=" }
        guard typeFilters.count == 1, let filter = typeFilters.first, !filter.value.isEmpty else { return nil }
        return filter.value.lowercased()
    }

    private func quoteForCommand(_ str: String) -> String {
        var result = String.UnicodeScalarView()
        for scalar in str.unicodeScalars {
            switch scalar {
            case "\\", "\"": result.append("\\")
            default: break
            }
            result.append(scalar)
        }
        return String(result)
    }

    /// Try to extract a SCAN-compatible glob pattern from key-column filters
    private func extractKeyPattern(
        from filters: [(column: String, op: String, value: String)],
        namespace: String
    ) -> String? {
        let keyFilters = filters.filter { $0.column == "Key" }
        guard keyFilters.count == 1, let filter = keyFilters.first else { return nil }

        let prefix = namespace.isEmpty ? "" : namespace
        let value = escapeGlobChars(filter.value)

        switch filter.op {
        case "CONTAINS":
            return "\(prefix)*\(value)*"
        case "STARTS WITH":
            return "\(prefix)\(value)*"
        case "ENDS WITH":
            return "\(prefix)*\(value)"
        case "=":
            return "\(prefix)\(value)"
        default:
            return nil
        }
    }

    /// Escape Redis glob special characters in user input.
    /// Redis SCAN MATCH uses glob-style patterns where *, ?, and [ are special.
    private func escapeGlobChars(_ str: String) -> String {
        var result = String.UnicodeScalarView()
        for scalar in str.unicodeScalars {
            switch scalar {
            case "*", "?", "[", "]", "\\": result.append("\\")
            default: break
            }
            result.append(scalar)
        }
        return String(result)
    }
}
