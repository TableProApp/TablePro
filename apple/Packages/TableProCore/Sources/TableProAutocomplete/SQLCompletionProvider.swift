import Foundation
import os
import TableProSQLGrammar
import TableProSQLQuoting

// Sendable so a request runs off the caller's actor: an editor asks on the main thread, and analysis, the catalog
// reads and ranking would otherwise all run there, re-entering it after every catalog read.
public final class SQLCompletionProvider: Sendable {
    private struct State {
        var functionItems: [SQLCompletionItem]?
        var favoriteKeywords: [String: (name: String, query: String)] = [:]
    }

    private let contextAnalyzer = SQLContextAnalyzer()
    private let catalog: (any SQLCompletionCatalog)?
    public let grammar: SQLLexicalGrammar
    private let vocabulary: SQLCompletionVocabulary
    private let state = OSAllocatedUnfairLock(initialState: State())

    private var favoriteKeywords: [String: (name: String, query: String)] {
        state.withLock { $0.favoriteKeywords }
    }

    private let defaultMaxSuggestions = 20

    // What a quoted name can hold: a keyword or a call typed between the quotes would be read as a name.
    static let nameKinds: Set<SQLCompletionKind> = [.table, .view, .column, .schema, .alias]

    private func maxSuggestions(for clauseType: SQLClauseType) -> Int {
        switch clauseType {
        case .from, .join, .into, .dropObject, .createIndex,
             .select, .where_, .and, .on, .having, .groupBy, .orderBy,
             .set, .insertColumns, .returning, .using:
            return 40
        default:
            return defaultMaxSuggestions
        }
    }

    public init(catalog: (any SQLCompletionCatalog)?, grammar: SQLLexicalGrammar, vocabulary: SQLCompletionVocabulary) {
        self.catalog = catalog
        self.grammar = grammar
        self.vocabulary = vocabulary
    }

    public func updateFavoriteKeywords(_ keywords: [String: (name: String, query: String)]) {
        state.withLock { $0.favoriteKeywords = keywords }
    }

    // `forcedTableReferences` stands in for the FROM clause when the caller already knows the table, as a
    // single-table filter expression does.
    public func getCompletions(
        text: String,
        cursorPosition: Int,
        forcedTableReferences: [TableReference]? = nil
    ) async -> (items: [SQLCompletionItem], context: SQLContext) {
        let session = await completionSession(
            text: text,
            cursorPosition: cursorPosition,
            forcedTableReferences: forcedTableReferences
        )
        return (session.items, session.context)
    }

    // Off the caller's actor from start to end, so a catalog read returns to this request, not to the caller.
    // A request a newer one replaced stops between the steps that cost.
    @concurrent
    public func completionSession(
        text: String,
        cursorPosition: Int,
        forcedTableReferences: [TableReference]? = nil,
        suppressesEmptyPrefix: Bool = false
    ) async -> SQLCompletionSession {
        var context = contextAnalyzer.analyze(query: text, cursorPosition: cursorPosition, grammar: grammar)
        if let forcedTableReferences {
            context = context.replacingTableReferences(forcedTableReferences)
        }

        // A suppressed request never reads the catalog: at a statement start that is every table.
        if context.isInsideString || context.isInsideComment || context.isInsideUserVariable || Task.isCancelled
            || suppressesEmptyPrefix && SQLCompletionTriggerPolicy.suppressesEmptyPrefix(context, isManualTrigger: false) {
            return SQLCompletionSession(items: [], candidates: [], context: context, candidatesTruncated: false)
        }

        let limit = maxSuggestions(for: context.clauseType)
        let candidates = await getCandidates(for: context)
        guard !Task.isCancelled else {
            return SQLCompletionSession(items: [], candidates: [], context: context, candidatesTruncated: false)
        }
        return await Self.rankedSession(
            candidates,
            context: context,
            limit: limit,
            pool: sessionPool(for: limit)
        )
    }

    // A candidate cut at the opening prefix can never lead for a longer one, and PostgreSQL declares more `T`
    // functions than the popup shows rows, every one outranking `TRUE` for the letter `t`.
    public func filterRankAndLimit(
        _ items: [SQLCompletionItem],
        prefix: String,
        context: SQLContext
    ) -> [SQLCompletionItem] {
        Array(filterAndRank(items, prefix: prefix, context: context).prefix(maxSuggestions(for: context.clauseType)))
    }

    // Ranking is linear in the pool: measured 36us for 40 candidates, 340us for 400 and 4ms for 5,000.
    private func sessionPool(for limit: Int) -> Int { limit * 10 }

    private func functionItems() -> [SQLCompletionItem] {
        if let cached = state.withLock({ $0.functionItems }) { return cached }
        // The generic list writes SYSDATE() and CURRENT_DATE() too, which the engine may reject.
        var items = SQLKeywords.functionItems().map { item in
            guard vocabulary.bareFunctions.contains(item.label.uppercased()) else { return item }
            return SQLCompletionItem.function(item.label, signature: item.label, documentation: item.documentation)
        }
        if !vocabulary.functions.isEmpty {
            let folding: SQLCompletionCaseFolding =
                vocabulary.functionNamesAreCaseInsensitive ? .caseInsensitive : .fixed
            var seen = Set(items.map { $0.label.uppercased() })
            for name in vocabulary.functions.sorted() where seen.insert(name.uppercased()).inserted {
                let signature = vocabulary.bareFunctions.contains(name.uppercased()) ? name : "\(name)(…)"
                items.append(SQLCompletionItem.function(name, signature: signature, caseFolding: folding))
            }
        }
        let built = items
        state.withLock { $0.functionItems = built }
        return built
    }

    // MARK: - Candidate Generation

    // In emission order. The catalog's table list stays a segment of its own, so the caller never copies it.
    private func getCandidates( // swiftlint:disable:this function_body_length
        for context: SQLContext
    ) async -> [CandidateSegment] {
        var segments: [CandidateSegment] = []
        var items: [SQLCompletionItem] = []

        // A dot prefix is a table or alias first, then a schema (its tables) or a database (its schemas, or its
        // tables on an engine with none). The namespace fallback also covers an alias that resolves to a schema
        // name parsed out of the FROM clause. In a table slot it can only qualify the table being named, so a table
        // that shares the name is never read for columns.
        if let dotPrefix = context.dotPrefix {
            guard let catalog else { return [] }
            if !context.expectsObjectName {
                if let derived = context.tableReferences.first(where: {
                    $0.isDerived && $0.identifier.caseInsensitiveCompare(dotPrefix) == .orderedSame
                }) {
                    let columns = await derivedColumns(of: derived)
                    if !columns.isEmpty {
                        return [.items(columns.map { SQLCompletionItem.column($0, dataType: nil, tableName: derived.identifier) })]
                    }
                }
                if let tableName = await catalog.resolveAlias(dotPrefix, in: context.tableReferences) {
                    // The reference the alias names, as the catalog resolved it, so `FROM archive.order a JOIN
                    // live.order b` reads `b.` from live; then the table no alias renames, then any of that name.
                    let named = { (reference: TableReference) in
                        reference.tableName.caseInsensitiveCompare(tableName) == .orderedSame
                    }
                    let reference = context.tableReferences.first {
                        $0.alias?.caseInsensitiveCompare(dotPrefix) == .orderedSame
                    } ?? context.tableReferences.first {
                        named($0) && $0.alias == nil
                    } ?? context.tableReferences.first(where: named)
                    // The reference's own spelling, since `archive."Orders"` and `live.orders` differ on PostgreSQL.
                    items = await catalog.columnCompletionItems(
                        for: reference?.tableName ?? tableName, schema: reference?.schema
                    )
                }
            }
            if items.isEmpty {
                if await catalog.isKnownSchema(dotPrefix) {
                    items = await catalog.tableCompletionItems(inSchema: dotPrefix, isQuoted: context.isDotPrefixQuoted)
                } else if await catalog.isKnownDatabase(dotPrefix) {
                    items = await catalog.schemaCompletionItems()
                    if items.isEmpty {
                        items = await catalog.tableCompletionItems(inSchema: dotPrefix, isQuoted: context.isDotPrefixQuoted)
                    }
                }
            }
            return [.items(items)]
        }

        switch context.clauseType {
        case .from, .join:
            segments = [await tableSegment()]
            items = await catalog?.namespaceCompletionItems() ?? []
            items += filterKeywords([
                "INNER JOIN", "LEFT JOIN", "RIGHT JOIN", "FULL JOIN",
                "LEFT OUTER JOIN", "RIGHT OUTER JOIN", "FULL OUTER JOIN",
                "CROSS JOIN", "NATURAL JOIN", "JOIN",
                "ON", "USING", "WHERE", "ORDER BY", "GROUP BY", "HAVING", "LIMIT",
                "UNION", "INTERSECT", "EXCEPT"
            ])

        case .into:
            segments = [await tableSegment()]
            items = filterKeywords([
                "VALUES", "SELECT", "SET",
                "INNER JOIN", "LEFT JOIN", "RIGHT JOIN", "FULL JOIN",
                "LEFT OUTER JOIN", "RIGHT OUTER JOIN", "FULL OUTER JOIN",
                "CROSS JOIN", "NATURAL JOIN", "JOIN",
                "ON", "USING", "WHERE", "ORDER BY", "GROUP BY", "HAVING", "LIMIT",
                "UNION", "INTERSECT", "EXCEPT"
            ])

        case .select:
            if let funcName = context.currentFunction {
                let upperFunc = funcName.uppercased()
                if upperFunc == "COUNT" {
                    var starItem = SQLCompletionItem(
                        label: "*",
                        kind: .keyword,
                        insertText: "*",
                        detail: String(localized: "All columns"),
                        documentation: String(localized: "Count all rows")
                    )
                    starItem.sortPriority = 10
                    items.append(starItem)
                    var distinctItem = SQLCompletionItem.keyword("DISTINCT")
                    distinctItem.sortPriority = 20
                    items.append(distinctItem)
                }
                items += await columnItems(for: context.tableReferences)
                items += functionItems()
                items += filterKeywords(["NULL", "TRUE", "FALSE"])
                if funcName.uppercased() != "COUNT" {
                    items += filterKeywords(["DISTINCT"])
                }
            } else {
                items.append(SQLCompletionItem(
                    label: "*",
                    kind: .keyword,
                    insertText: "*",
                    detail: "All columns",
                    sortPriority: 50
                ))
                for ref in context.tableReferences {
                    let qualifier = ref.alias ?? ref.tableName
                    items.append(SQLCompletionItem(
                        label: "\(qualifier).*",
                        kind: .keyword,
                        insertText: "\(qualifier).*",
                        detail: "All columns from \(ref.tableName)",
                        sortPriority: 60,
                        identifier: SQLCompletionIdentifier([Self.qualifierPart(for: ref), .statement("*", quoted: false)])
                    ))
                }
                items += await columnItems(for: context.tableReferences)
                items += functionItems()
                items += filterKeywords([
                    "DISTINCT", "ALL", "AS", "FROM", "CASE", "WHEN",
                    "INTO", "UNION", "INTERSECT", "EXCEPT"
                ])
            }

        case .on:
            items += await joinConditionItems(for: context.joinScope)
            items += await allowedValueItems(for: context)
            items += await qualifiedColumnItems(for: context.tableReferences)
            items += SQLKeywords.operatorItems()
            items += dialectOperatorItems()
            items += filterKeywords([
                "AND", "OR", "NOT", "IS", "NULL", "TRUE", "FALSE"
            ])
            // Once the join condition is written, the next keyword would otherwise only fuzzy-match columns.
            items += filterKeywords([
                "INNER JOIN", "LEFT JOIN", "RIGHT JOIN", "FULL JOIN",
                "LEFT OUTER JOIN", "RIGHT OUTER JOIN", "FULL OUTER JOIN",
                "CROSS JOIN", "NATURAL JOIN", "JOIN",
                "WHERE", "ORDER BY", "GROUP BY", "HAVING", "LIMIT",
                "UNION", "INTERSECT", "EXCEPT"
            ])

        case .where_, .and, .having:
            items += await allowedValueItems(for: context)
            items += await columnItems(for: context.tableReferences)
            items += SQLKeywords.operatorItems()
            items += dialectOperatorItems()
            items += filterKeywords([
                "AND", "OR", "NOT", "IN", "LIKE", "ILIKE", "BETWEEN", "IS",
                "NULL", "NOT NULL", "TRUE", "FALSE", "EXISTS", "NOT EXISTS",
                "ANY", "ALL", "SOME", "REGEXP", "RLIKE", "SIMILAR TO",
                "IS NULL", "IS NOT NULL"
            ])
            items += functionItems()
            items += filterKeywords([
                "ORDER BY", "GROUP BY", "HAVING", "LIMIT",
                "UNION", "INTERSECT", "EXCEPT"
            ])

        case .groupBy:
            items += await columnItems(for: context.tableReferences)
            items += filterKeywords([
                "HAVING", "ORDER BY", "LIMIT",
                "UNION", "INTERSECT", "EXCEPT"
            ])

        case .orderBy:
            let columns = await columnItems(for: context.tableReferences)
            // Only a closed quote stays outside the replaced text; an open one is replaced with the token.
            items += outputAliasItems(context.outputAliases, besides: columns, insideQuotes: context.quotedName?.close != nil)
            items += columns
            items += filterKeywords([
                "ASC", "DESC", "NULLS FIRST", "NULLS LAST",
                "LIMIT", "OFFSET",
                "UNION", "INTERSECT", "EXCEPT"
            ])

        case .set:
            if let target = context.targetTable ?? context.tableReferences.first {
                items = await catalog?.columnCompletionItems(for: target.tableName, schema: target.schema) ?? []
            }
            items += filterKeywords(["WHERE", "RETURNING"])

        case .insertColumns:
            if let target = context.targetTable ?? context.tableReferences.first {
                items = await catalog?.columnCompletionItems(for: target.tableName, schema: target.schema) ?? []
            }

        case .values:
            items = functionItems()
            items += filterKeywords([
                "NULL", "DEFAULT", "TRUE", "FALSE",
                "ON CONFLICT", "ON DUPLICATE KEY UPDATE", "RETURNING"
            ])

        case .functionArg:
            let isCountFunction = context.currentFunction?.uppercased() == "COUNT"
            if isCountFunction {
                var starItem = SQLCompletionItem(
                    label: "*",
                    kind: .keyword,
                    insertText: "*",
                    detail: String(localized: "All columns"),
                    documentation: String(localized: "Count all rows")
                )
                starItem.sortPriority = 10
                items.append(starItem)
                var distinctItem = SQLCompletionItem.keyword("DISTINCT")
                distinctItem.sortPriority = 20
                items.append(distinctItem)
            }
            items += await columnItems(for: context.tableReferences)
            items += functionItems()
            if isCountFunction {
                items += filterKeywords(["NULL", "TRUE", "FALSE"])
            } else {
                items += filterKeywords(["NULL", "TRUE", "FALSE", "DISTINCT"])
            }

        case .caseExpression:
            items += await columnItems(for: context.tableReferences)
            items += filterKeywords(["WHEN", "THEN", "ELSE", "END", "AND", "OR", "IS", "NULL", "TRUE", "FALSE"])
            items += SQLKeywords.operatorItems()
            items += dialectOperatorItems()
            items += functionItems()

        case .inList:
            items += await columnItems(for: context.tableReferences)
            items += filterKeywords(["SELECT", "NULL", "TRUE", "FALSE"])
            items += functionItems()

        case .limit:
            items += filterKeywords(["OFFSET", "FETCH", "NEXT", "ROWS", "ONLY"])

        case .alterTable:
            items = filterKeywords([
                "ADD", "DROP", "MODIFY", "CHANGE", "RENAME",
                "COLUMN", "INDEX", "PRIMARY", "FOREIGN", "KEY",
                "CONSTRAINT", "ENGINE", "CHARSET", "COLLATE", "AUTO_INCREMENT",
                "COMMENT", "DEFAULT", "CHARACTER SET",
                "PRIMARY KEY", "FOREIGN KEY", "UNIQUE", "CHECK",
            ])

        case .alterTableColumn:
            if let firstTable = context.tableReferences.first {
                items = await catalog?.columnCompletionItems(for: firstTable.tableName, schema: firstTable.schema) ?? []
            }

        case .createTable:
            if context.nestingLevel >= 1 {
                // Boosted so the foreign key keywords fit inside the 20-item limit.
                items = boostedKeywords([
                    "REFERENCES", "ON DELETE", "ON UPDATE",
                    "CASCADE", "RESTRICT", "SET NULL", "NO ACTION",
                ], priority: 300)
                items += filterKeywords([
                    "PRIMARY", "KEY", "FOREIGN", "UNIQUE",
                    "NOT", "NULL", "DEFAULT",
                    "AUTO_INCREMENT", "SERIAL",
                    "CHECK", "CONSTRAINT", "INDEX",
                ])
                items += dataTypeKeywords()
            } else {
                items = filterKeywords(["IF NOT EXISTS"])
                if let options = vocabulary.tableOptions {
                    items += filterKeywords(options)
                } else {
                    items += filterKeywords([
                        "ENGINE", "CHARSET", "COLLATE", "COMMENT", "TABLESPACE"
                    ])
                }
            }

        case .columnDef:
            items = dataTypeKeywords()
            items += filterKeywords([
                "NOT", "NULL", "DEFAULT", "AUTO_INCREMENT", "SERIAL",
                "PRIMARY", "KEY", "UNIQUE", "REFERENCES", "CHECK",
                "UNSIGNED", "SIGNED", "FIRST", "AFTER", "COMMENT",
                "COLLATE", "CHARACTER SET", "ON UPDATE", "ON DELETE",
                "CASCADE", "RESTRICT", "SET NULL", "NO ACTION"
            ])

        case .returning:
            items += await columnItems(for: context.tableReferences)
            items += filterKeywords(["*"])

        case .union:
            items = filterKeywords(["SELECT", "ALL"])

        case .using:
            items += await columnItems(for: context.tableReferences)

        case .window:
            items += await columnItems(for: context.tableReferences)
            items += filterKeywords([
                "PARTITION BY", "ORDER BY", "ASC", "DESC",
                "ROWS", "RANGE", "GROUPS", "BETWEEN", "UNBOUNDED",
                "PRECEDING", "FOLLOWING", "CURRENT ROW"
            ])

        case .dropObject:
            segments = [await tableSegment()]
            items = filterKeywords(["IF EXISTS", "CASCADE", "RESTRICT"])

        case .createIndex:
            if context.tableReferences.isEmpty {
                segments = [await tableSegment()]
                items = filterKeywords(["ON"])
            } else {
                items = await columnItems(for: context.tableReferences)
                items += filterKeywords(["USING", "BTREE", "HASH", "GIN", "GIST"])
            }

        case .createView:
            segments = [.items(filterKeywords(["SELECT", "AS"])), await tableSegment()]

        case .castTarget:
            items = castTargetCompletionItems()

        case .unknown:
            segments = [.items(statementStartCompletionItems()), await tableSegment()]
        }

        items += favoriteCompletions(matching: context.prefix)

        return segments + [.items(items)]
    }

    // A catalog with an index ranks its table list without an item per table; any other hands the items over.
    private func tableSegment() async -> CandidateSegment {
        guard let catalog else { return .items([]) }
        if let index = await catalog.tableNameIndex() { return .tables(index) }
        return .items(await catalog.tableCompletionItems())
    }

    private func favoriteCompletions(matching prefix: String) -> [SQLCompletionItem] {
        guard !prefix.isEmpty, !favoriteKeywords.isEmpty else { return [] }
        let lowerPrefix = prefix.lowercased()
        return favoriteKeywords
            .filter { $0.key.lowercased().hasPrefix(lowerPrefix) }
            .sorted { $0.key.localizedCaseInsensitiveCompare($1.key) == .orderedAscending }
            .map { SQLCompletionItem.favorite(keyword: $0.key, name: $0.value.name, query: $0.value.query) }
    }

    private func allowedValueItems(for context: SQLContext) async -> [SQLCompletionItem] {
        guard let column = context.comparisonColumn, let catalog else { return [] }

        let values = await catalog.allowedValues(forColumn: column, in: context.tableReferences)
        return values.map { value in
            var item = SQLCompletionItem(
                label: "'\(value)'",
                kind: .keyword,
                insertText: SQLQuoting.stringLiteral(value, escapes: grammar.stringEscapes),
                detail: column,
                filterText: value.lowercased()
            )
            item.sortPriority = 10
            return item
        }
    }

    // Case-insensitive like any keyword: PostgreSQL declares `IS DISTINCT FROM` and `BETWEEN SYMMETRIC` here too.
    private func dialectOperatorItems() -> [SQLCompletionItem] {
        vocabulary.operators.map { operatorDescriptor in
            SQLCompletionItem(
                label: operatorDescriptor.symbol,
                kind: .operator,
                insertText: operatorDescriptor.symbol,
                detail: operatorDescriptor.appliesToTypes.isEmpty
                    ? nil
                    : operatorDescriptor.appliesToTypes.joined(separator: ", "),
                documentation: operatorDescriptor.summary,
                caseFolding: .caseInsensitive
            )
        }
    }

    // Lower case and fixed after `::`, the cast convention, unlike the spelling CREATE TABLE offers.
    private func castTargetCompletionItems() -> [SQLCompletionItem] {
        guard !vocabulary.dataTypes.isEmpty else { return [] }
        return vocabulary.dataTypes.sorted().map { typeName in
            let lowercased = typeName.lowercased()
            var item = SQLCompletionItem(label: lowercased, kind: .keyword, insertText: lowercased)
            item.sortPriority = 300
            return item
        }
    }

    // Boosted so data types sort before the generic constraint keywords in CREATE TABLE.
    private func dataTypeKeywords() -> [SQLCompletionItem] {
        if !vocabulary.dataTypes.isEmpty {
            return vocabulary.dataTypes.sorted().map { typeName in
                var item = SQLCompletionItem(
                    label: typeName,
                    kind: .keyword,
                    insertText: typeName,
                    caseFolding: .caseInsensitive
                )
                item.sortPriority = 380
                return item
            }
        }

        let commonTypes: [String] = [
            "INT", "INTEGER", "BIGINT", "SMALLINT", "TINYINT",
            "DECIMAL", "NUMERIC", "FLOAT", "DOUBLE", "REAL",
            "VARCHAR", "CHAR", "TEXT",
            "DATE", "TIME", "DATETIME", "TIMESTAMP",
            "BOOLEAN", "BOOL",
            "BLOB", "JSON", "UUID"
        ]
        return commonTypes.map { typeName in
            var item = SQLCompletionItem.keyword(typeName)
            item.sortPriority = 380
            return item
        }
    }

    private func columnItems(for references: [TableReference]) async -> [SQLCompletionItem] {
        if references.isEmpty {
            return await catalog?.allColumnsFromCachedTables() ?? []
        }
        var resolved: [TableReference] = []
        for reference in references {
            guard reference.derivedProjection != nil else {
                resolved.append(reference)
                continue
            }
            resolved.append(reference.resolvingDerivedColumns(await derivedColumns(of: reference)))
        }
        return await catalog?.allColumnsInScope(for: resolved) ?? []
    }

    // A catalog that already qualifies a column once two tables are in scope keeps its own item, so the name is
    // offered once and with the catalog's spelling.
    private func qualifiedColumnItems(for references: [TableReference]) async -> [SQLCompletionItem] {
        var items = await columnItems(for: references)
        var indexByLabel: [String: Int] = [:]
        for (index, item) in items.enumerated() where item.kind == .column && indexByLabel[item.label] == nil {
            indexByLabel[item.label] = index
        }
        for ref in references {
            let cols = await catalog?.columnCompletionItems(for: ref.tableName, schema: ref.schema) ?? []
            for col in cols {
                let label = "\(ref.identifier).\(col.label)"
                if let index = indexByLabel[label] {
                    items[index].sortPriority = min(items[index].sortPriority, Self.qualifiedColumnPriority)
                    continue
                }
                let parts = [Self.qualifierPart(for: ref)] + (col.identifier?.parts ?? [.catalog(col.label)])
                var item = SQLCompletionItem(
                    label: label,
                    kind: .column,
                    insertText: catalog?.writtenText(of: SQLCompletionIdentifier(parts)) ?? "\(ref.identifier).\(col.insertText)",
                    detail: col.detail,
                    documentation: "Column from \(ref.tableName)",
                    sortPriority: Self.qualifiedColumnPriority,
                    identifier: col.identifier.map { SQLCompletionIdentifier([Self.qualifierPart(for: ref)] + $0.parts) }
                )
                item.isQualifiedReference = true
                indexByLabel[label] = items.count
                items.append(item)
            }
        }
        return items
    }

    private static let qualifiedColumnPriority = 80

    private func joinConditionItems(for scope: SQLJoinScope?) async -> [SQLCompletionItem] {
        guard let scope, let catalog else { return [] }
        let joined = await joinSide(scope.joined, in: catalog)
        var earlier: [SQLJoinConditions.Side] = []
        for reference in scope.earlier {
            earlier.append(await joinSide(reference, in: catalog))
        }
        var seen = Set<String>()
        return SQLJoinConditions.conditions(joined: joined, earlier: earlier).compactMap { condition in
            let item = joinConditionItem(condition, joined: scope.joined, catalog: catalog)
            return seen.insert(item.label).inserted ? item : nil
        }
    }

    private func joinSide(_ reference: TableReference, in catalog: any SQLCompletionCatalog) async -> SQLJoinConditions.Side {
        SQLJoinConditions.Side(
            reference: reference,
            keys: await catalog.foreignKeys(of: reference.tableName, schema: reference.schema),
            columns: await catalog.columnCompletionItems(for: reference.tableName, schema: reference.schema).map(\.label)
        )
    }

    private func joinConditionItem(
        _ condition: SQLJoinConditions.Condition,
        joined: TableReference,
        catalog: any SQLCompletionCatalog
    ) -> SQLCompletionItem {
        let pairs = condition.columns.map { columns in
            SQLCompletionColumnPair(
                left: SQLCompletionIdentifier([Self.qualifierPart(for: condition.earlier), .catalog(columns.earlier)]),
                right: SQLCompletionIdentifier([Self.qualifierPart(for: joined), .catalog(columns.joined)])
            )
        }
        let written = { (name: SQLCompletionIdentifier) in catalog.writtenText(of: name) ?? name.plainText }
        return SQLCompletionItem(
            label: SQLCompletionColumnPair.condition(pairs.map { (left: $0.left.plainText, right: $0.right.plainText) }),
            kind: .joinCondition,
            insertText: SQLCompletionColumnPair.condition(pairs.map { (left: written($0.left), right: written($0.right)) }),
            detail: condition.constraintName.isEmpty ? nil : condition.constraintName,
            columnPairs: pairs
        )
    }

    // ORDER BY sorts by an output alias before a source column of the same name, so the alias leads.
    private func outputAliasItems(
        _ spellings: [String], besides columns: [SQLCompletionItem], insideQuotes: Bool
    ) -> [SQLCompletionItem] {
        let columnNames = Set(columns.map(\.label))
        let foldedColumnNames = Set(columns.map { $0.label.lowercased() })
        var seen = Set<String>()
        return spellings.compactMap { spelling in
            let name = SQLTokenStream.unquoted(spelling)
            // A quoted alias keeps its case, so `"Status"` is another name than a `status` column.
            let isQuoted = name != spelling
            let repeatsColumn = isQuoted ? columnNames.contains(name) : foldedColumnNames.contains(name.lowercased())
            guard !name.isEmpty, !repeatsColumn, seen.insert(spelling).inserted else { return nil }
            return SQLCompletionItem(
                label: name,
                kind: .column,
                insertText: insideQuotes ? name : identifierSpelling(of: spelling, name: name),
                sortPriority: 10
            )
        }
    }

    // `AS 'Total'` names the column on MySQL and SQLite, but ORDER BY 'Total' sorts by a constant.
    private func identifierSpelling(of spelling: String, name: String) -> String {
        guard spelling.unicodeScalars.first == "'" else { return spelling }
        let isBare = name.unicodeScalars.first.map { CharacterSet.letters.contains($0) || $0 == "_" } == true
            && name.unicodeScalars.allSatisfy { CharacterSet.alphanumerics.contains($0) || $0 == "_" }
        guard !isBare || SQLKeywords.isKeyword(name) else { return name }
        // The analyzer reads a backslash-escaped `"` as a string, which is where a backtick quotes a name instead.
        let quote: SQLIdentifierQuote = grammar.isSuperset(of: [.backslashEscapesInDoubleQuotes, .backtickQuotes])
            ? .backtick
            : .doubleQuote
        return SQLQuoting.identifier(name, quote: quote, backslashEscapes: grammar.backslashEscapes(in: quote))
    }

    // CTEs were bound to their own scope by the parser, so what is left to expand is a table the catalog knows.
    private func derivedColumns(of reference: TableReference) async -> [String] {
        guard let projection = reference.derivedProjection else { return reference.derivedColumns ?? [] }
        var expanded: [DerivedProjection.Table: [String]] = [:]
        for table in projection.tables where expanded[table] == nil {
            expanded[table] = await catalog?.columnCompletionItems(for: table.name, schema: table.schema).map(\.label) ?? []
        }
        // The catalog answers no columns for a table it does not know, which must not count as a zero-width `*`.
        return projection.columns { table in expanded[table].flatMap { $0.isEmpty ? nil : $0 } }
    }

    // A reference is spelled as the statement wrote it, and stays quoted when it was, or it would fold to another name.
    public static func qualifierPart(for reference: TableReference) -> SQLCompletionIdentifier.Part {
        .statement(reference.identifier, quoted: reference.isIdentifierQuoted)
    }

    private func filterKeywords(_ keywords: [String]) -> [SQLCompletionItem] {
        keywords.map { SQLCompletionItem.keyword($0) }
    }

    private static let statementStartKeywords = [
        "SELECT", "INSERT", "UPDATE", "DELETE", "REPLACE", "MERGE", "UPSERT",
        "CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME",
        "SHOW", "DESCRIBE", "DESC", "EXPLAIN", "ANALYZE",
        "BEGIN", "COMMIT", "ROLLBACK", "SAVEPOINT", "START TRANSACTION",
        "WITH", "RECURSIVE",
        "USE", "SET", "GRANT", "REVOKE",
        "CALL", "EXECUTE", "PREPARE"
    ]

    public func statementStartCompletionItems() -> [SQLCompletionItem] {
        guard vocabulary.statementCompletions.isEmpty else {
            return vocabulary.statementCompletions.map { entry in
                SQLCompletionItem(
                    label: entry.label,
                    kind: .keyword,
                    insertText: entry.insertText
                )
            }
        }
        return filterKeywords(Self.statementStartKeywords)
    }

    private func boostedKeywords(_ keywords: [String], priority: Int) -> [SQLCompletionItem] {
        keywords.map { kw in
            var item = SQLCompletionItem.keyword(kw)
            item.sortPriority = priority
            return item
        }
    }

    // MARK: - Filtering

    public func filterAndRank(_ items: [SQLCompletionItem], prefix: String, context: SQLContext) -> [SQLCompletionItem] {
        let matches = Self.filterByPrefix(items, prefix: prefix, startsOnly: Self.isNumber(prefix, in: context))
        return Self.rankResults(matches, prefix: prefix, context: context)
    }

    public func filterByPrefix(_ items: [SQLCompletionItem], prefix: String) -> [SQLCompletionItem] {
        Self.filterByPrefix(items, prefix: prefix)
    }

    // Resolves `matchedRanges` and the fuzzy-only `fuzzyPenalty` once per candidate, so ranking never matches again.
    // Both are assigned rather than accumulated, so filtering a filtered list is idempotent.
    static func filterByPrefix(
        _ items: [SQLCompletionItem],
        prefix: String,
        startsOnly: Bool = false
    ) -> [SQLCompletionItem] {
        guard !prefix.isEmpty else {
            var reset = items
            for i in reset.indices {
                reset[i].matchedRanges = []
                reset[i].fuzzyPenalty = 0
            }
            return reset
        }

        let lowerPrefix = prefix.lowercased()
        let nsPrefix = lowerPrefix as NSString

        var kept: [SQLCompletionItem] = []
        kept.reserveCapacity(items.count)

        for var item in items {
            let nsFilterText = item.filterText as NSString

            if nsFilterText.range(of: lowerPrefix, options: .anchored).location != NSNotFound {
                item.matchedRanges = [0..<nsPrefix.length]
                item.fuzzyPenalty = 0
            } else if startsOnly {
                continue
            } else if let containsRange = optionalRange(of: lowerPrefix, in: nsFilterText) {
                item.matchedRanges = [containsRange]
                item.fuzzyPenalty = 0
            } else if let resolution = resolveFuzzyMatch(pattern: lowerPrefix, target: item.filterText) {
                item.matchedRanges = indicesToRanges(resolution.indices)
                item.fuzzyPenalty = resolution.penalty
            } else {
                continue
            }

            kept.append(item)
        }

        return kept
    }

    // `LIMIT 1` offered LOG10 and SHA1, and Return would have written one over the number. A name that starts with the
    // digits, as a `2019` column does, still completes, and a table slot takes no number.
    static func isNumber(_ prefix: String, in context: SQLContext) -> Bool {
        guard !prefix.isEmpty, prefix.utf8.allSatisfy({ (0x30...0x39).contains($0) }) else { return false }
        return context.quotedName == nil && context.dotPrefix == nil
            && !context.expectsObjectName && context.clauseType != .dropObject
    }

    private static func optionalRange(of substring: String, in target: NSString) -> Range<Int>? {
        let range = target.range(of: substring)
        guard range.location != NSNotFound else { return nil }
        return range.location..<(range.location + range.length)
    }

    private static func resolveFuzzyMatch(pattern: String, target: String) -> (penalty: Int, indices: [Int])? {
        let nsPattern = pattern as NSString
        let nsTarget = target as NSString
        let patternLen = nsPattern.length
        let targetLen = nsTarget.length

        guard patternLen > 0, targetLen > 0 else { return nil }

        var patternIdx = 0
        var targetIdx = 0
        var gaps = 0
        var consecutiveMatches = 0
        var maxConsecutive = 0
        var lastMatchIdx = -1
        var matchedIndices: [Int] = []
        matchedIndices.reserveCapacity(min(patternLen, targetLen))

        while patternIdx < patternLen && targetIdx < targetLen {
            let pChar = nsPattern.character(at: patternIdx)
            let tChar = nsTarget.character(at: targetIdx)

            if pChar == tChar {
                matchedIndices.append(targetIdx)
                if lastMatchIdx == targetIdx - 1 {
                    consecutiveMatches += 1
                    maxConsecutive = max(maxConsecutive, consecutiveMatches)
                } else {
                    if lastMatchIdx >= 0 {
                        gaps += targetIdx - lastMatchIdx - 1
                    }
                    consecutiveMatches = 1
                }
                lastMatchIdx = targetIdx
                patternIdx += 1
            }
            targetIdx += 1
        }

        guard patternIdx == patternLen else { return nil }

        let basePenalty = 50
        let gapPenalty = gaps * 10
        let consecutiveBonus = maxConsecutive * 15
        let penalty = max(0, basePenalty + gapPenalty - consecutiveBonus)
        return (penalty, matchedIndices)
    }

    // Higher is worse; nil is no match.
    public func fuzzyMatchScore(pattern: String, target: String) -> Int? {
        Self.resolveFuzzyMatch(pattern: pattern, target: target)?.penalty
    }

    private static func indicesToRanges(_ indices: [Int]) -> [Range<Int>] {
        guard !indices.isEmpty else { return [] }
        var ranges: [Range<Int>] = []
        var start = indices[0]
        var end = indices[0]
        for i in 1..<indices.count {
            if indices[i] == end + 1 {
                end = indices[i]
            } else {
                ranges.append(start..<(end + 1))
                start = indices[i]
                end = indices[i]
            }
        }
        ranges.append(start..<(end + 1))
        return ranges
    }

    // MARK: - Ranking

    public func rankResults(_ items: [SQLCompletionItem], prefix: String, context: SQLContext) -> [SQLCompletionItem] {
        Self.rankResults(items, prefix: prefix, context: context)
    }

    // Scores once per candidate rather than in the comparator. Equal scores keep the order the generator emitted,
    // which carries meaning: the standard library's sort is not stable.
    private static func rankResults(_ items: [SQLCompletionItem], prefix: String, context: SQLContext) -> [SQLCompletionItem] {
        let lowerPrefix = prefix.lowercased()
        let scored = items.enumerated().map { position, item in
            (position: position, item: item, score: calculateScore(for: item, prefix: lowerPrefix, context: context))
        }

        return scored.sorted { lhs, rhs in
            lhs.score == rhs.score ? lhs.position < rhs.position : lhs.score < rhs.score
        }.map(\.item)
    }

    public func calculateScore(for item: SQLCompletionItem, prefix: String, context: SQLContext) -> Int {
        Self.calculateScore(for: item, prefix: prefix, context: context)
    }

    static func calculateScore(for item: SQLCompletionItem, prefix: String, context: SQLContext) -> Int {
        score(
            kind: item.kind,
            priority: item.sortPriority + item.fuzzyPenalty,
            startsWithPrefix: item.filterText.hasPrefix(prefix),
            equalsPrefix: item.filterText == prefix,
            labelLength: (item.label as NSString).length,
            prefixIsEmpty: prefix.isEmpty,
            context: context
        )
    }

    // Lower is better. Takes the parts of a candidate the score reads, so an indexed name scores without an item.
    static func score(
        kind: SQLCompletionKind,
        priority: Int,
        startsWithPrefix: Bool,
        equalsPrefix: Bool,
        labelLength: Int,
        prefixIsEmpty: Bool,
        context: SQLContext
    ) -> Int {
        var score = priority

        if startsWithPrefix {
            score -= 500
        }

        if equalsPrefix {
            score -= 1_000
        }

        // With nothing typed and tables in scope, tables lead in an operand slot (`... JOIN |`) and keywords lead at
        // a clause transition (`FROM users |`).
        if prefixIsEmpty && !context.tableReferences.isEmpty && !context.isAfterComma {
            if context.expectsObjectName {
                if kind == .table || kind == .view || kind == .schema {
                    score -= 300
                }
            } else if kind == .keyword {
                score -= 300
            }
        } else {
            switch context.clauseType {
            case .from, .join, .into, .dropObject, .createIndex:
                if kind == .table || kind == .view {
                    score -= 200
                }
            case .select, .where_, .and, .on, .having, .groupBy, .orderBy,
                 .returning, .using, .window:
                if kind == .column || kind == .joinCondition {
                    score -= 200
                }
            case .set, .insertColumns:
                if kind == .column {
                    score -= 300
                }
            default:
                break
            }
        }

        score += labelLength

        return score
    }
}
