import Foundation
@testable import TableProAutocomplete
import TableProSQLGrammar
import Testing

struct StubCatalog: SQLCompletionCatalog {
    let tables: [String]
    let columns: [String: [String]]
    var values: [String] = []
    var databases: [String] = []
    var schemas: [String] = []
    var schemaTables: [String: [String]] = [:]
    var keys: [String: [SQLCompletionForeignKey]] = [:]
    // Like the apps' catalogs: two tables in scope qualify every column.
    var qualifiesInScope = false
    // Like the iOS catalog, which quotes a mixed-case name itself because nothing spells it later.
    var writesNames = false
    var views: Set<String> = []
    // Like the macOS catalog, which hands SQL completion its table list as a folded index.
    var indexesTables = false
    // Runs where the provider reads the table list, which is where the request runs.
    var onTableRead: (@Sendable () -> Void)?
    let keyReads = KeyReads()
    // Each table whose columns were asked for, as `schema.table`.
    let columnReads = KeyReads()

    final class KeyReads: @unchecked Sendable {
        private let lock = NSLock()
        private var tables: [String] = []

        func record(_ table: String) {
            lock.withLock { tables.append(table) }
        }

        var all: [String] {
            lock.withLock { tables }
        }
    }

    func foreignKeys(of tableName: String, schema: String?) -> [SQLCompletionForeignKey] {
        keyReads.record(tableName)
        return keys[tableName.lowercased()] ?? []
    }

    func writtenText(of identifier: SQLCompletionIdentifier) -> String? {
        guard writesNames else { return nil }
        return identifier.parts.map { part in
            switch part {
            case .catalog(let name): return name == name.lowercased() ? name : "\"\(name)\""
            case .statement(let text, let isQuoted): return isQuoted ? "\"\(text)\"" : text
            }
        }.joined(separator: ".")
    }

    func resolveAlias(_ aliasOrName: String, in references: [TableReference]) -> String? {
        let name = aliasOrName.lowercased()
        if let match = references.first(where: { $0.alias?.lowercased() == name }) {
            return match.tableName
        }
        if let match = references.first(where: { $0.tableName.lowercased() == name }) {
            return match.tableName
        }
        return tables.first { $0.lowercased() == name }
    }

    func columnCompletionItems(for tableName: String, schema: String?) -> [SQLCompletionItem] {
        columnReads.record("\(schema ?? "").\(tableName)")
        return (columns[tableName.lowercased()] ?? []).map { SQLCompletionItem.column($0, dataType: nil, tableName: tableName) }
    }

    func tableCompletionItems() -> [SQLCompletionItem] {
        onTableRead?()
        return tables.map { SQLCompletionItem.table($0, isView: views.contains($0)) }
    }

    func tableNameIndex() -> SQLCompletionNameIndex? {
        guard indexesTables else { return nil }
        onTableRead?()
        return SQLCompletionNameIndex(tables: tables.map { ($0, views.contains($0)) })
    }

    func tableCompletionItems(inSchema schema: String) -> [SQLCompletionItem] {
        (schemaTables[schema] ?? []).map { SQLCompletionItem.table($0) }
    }

    func schemaCompletionItems() -> [SQLCompletionItem] { schemas.map { SQLCompletionItem.schemaName($0) } }
    func namespaceCompletionItems() -> [SQLCompletionItem] { [] }
    func isKnownSchema(_ name: String) -> Bool { schemas.contains(name) }
    func isKnownDatabase(_ name: String) -> Bool { databases.contains(name) }
    func allowedValues(forColumn column: String, in references: [TableReference]) -> [String] { values }

    func allColumnsInScope(for references: [TableReference]) -> [SQLCompletionItem] {
        references.flatMap { reference -> [SQLCompletionItem] in
            guard let derived = reference.derivedColumns else {
                let items = columnCompletionItems(for: reference.tableName, schema: reference.schema)
                guard qualifiesInScope, references.count > 1 else { return items }
                return items.map { column in
                    let parts: [SQLCompletionIdentifier.Part] = [
                        .statement(reference.identifier, quoted: reference.isIdentifierQuoted), .catalog(column.label),
                    ]
                    var item = SQLCompletionItem(
                        label: "\(reference.identifier).\(column.label)",
                        kind: .column,
                        insertText: writtenText(of: SQLCompletionIdentifier(parts)),
                        identifier: SQLCompletionIdentifier(parts)
                    )
                    item.isQualifiedReference = true
                    return item
                }
            }
            return derived.map { SQLCompletionItem.column($0, dataType: nil, tableName: reference.identifier) }
        }
    }

    func allColumnsFromCachedTables() -> [SQLCompletionItem] { [] }
}

struct SQLCompletionProviderCatalogTests {
    private let provider = SQLCompletionProvider(
        catalog: StubCatalog(
            tables: ["customers", "orders"],
            columns: ["orders": ["id", "total", "status"], "customers": ["id", "name"]]
        ),
        grammar: .engine("SQLite"),
        vocabulary: .generic
    )

    // `|` marks the cursor.
    private func labels(_ marked: String) async -> [String] {
        let marker = (marked as NSString).range(of: "|")
        let text = (marked as NSString).replacingCharacters(in: marker, with: "")
        return await provider.completionSession(text: text, cursorPosition: marker.location).items.map(\.label)
    }

    @Test("A table slot leads with the table the prefix names")
    func tableSlotLeadsWithTheTable() async {
        let session = await provider.completionSession(text: "SELECT * FROM or", cursorPosition: 16)
        #expect(session.items.first?.label == "orders")
    }

    @Test("An alias with a dot offers its table's columns")
    func aliasDotOffersColumns() async {
        let session = await provider.completionSession(text: "SELECT o. FROM orders o", cursorPosition: 9)
        #expect(Set(session.items.map(\.label)) == ["id", "total", "status"])
    }

    // MySQL reads `@u.2` as one user variable, so its dot qualifies nothing and no column replaces its end.
    @Test("Nothing completes inside a MySQL user variable")
    func userVariableCompletesNothing() async {
        let provider = SQLCompletionProvider(
            catalog: StubCatalog(tables: ["users"], columns: ["users": ["id", "name"]]),
            grammar: .engine("MySQL"),
            vocabulary: .generic
        )
        for marked in ["SELECT @u.2| FROM users u", "SELECT @u.| FROM users u", "SELECT @| FROM users u"] {
            let marker = (marked as NSString).range(of: "|")
            let text = (marked as NSString).replacingCharacters(in: marker, with: "")
            let session = await provider.completionSession(text: text, cursorPosition: marker.location)
            #expect(session.items.isEmpty, "\(marked)")
        }
        let column = await provider.completionSession(text: "SELECT u. FROM users u", cursorPosition: 9)
        #expect(Set(column.items.map(\.label)) == ["id", "name"])
        let system = await provider.completionSession(text: "SELECT @@session.", cursorPosition: 17)
        #expect(system.context.isInsideUserVariable == false)
    }

    // `FROM app.order a` names a table since MySQL and PostgreSQL read a keyword after a qualifier as a name.
    @Test("An alias reads its own table's schema when two tables share a name")
    func aliasReadsItsOwnSchema() async {
        let catalog = StubCatalog(tables: ["order"], columns: ["order": ["id"]])
        let provider = SQLCompletionProvider(catalog: catalog, grammar: .engine("PostgreSQL"), vocabulary: .generic)
        let text = "SELECT b. FROM archive.order a JOIN live.order b ON true"
        let session = await provider.completionSession(text: text, cursorPosition: 9)
        #expect(Set(session.items.map(\.label)) == ["id"])
        #expect(catalog.columnReads.all == ["live.order"])
    }

    @Test("A table's own name reads the schema of the reference no alias renames")
    func nameReadsTheUnaliasedSchema() async {
        let catalog = StubCatalog(tables: ["orders"], columns: ["orders": ["id"]])
        let provider = SQLCompletionProvider(catalog: catalog, grammar: .engine("PostgreSQL"), vocabulary: .generic)
        let text = "SELECT orders. FROM archive.orders AS o JOIN live.orders ON true"
        let session = await provider.completionSession(text: text, cursorPosition: 14)
        #expect(Set(session.items.map(\.label)) == ["id"])
        #expect(catalog.columnReads.all == ["live.orders"])
    }

    @Test("A table's name and schema come from the same reference")
    func nameAndSchemaFromOneReference() async {
        let catalog = StubCatalog(tables: ["Orders", "orders"], columns: ["orders": ["id"]])
        let provider = SQLCompletionProvider(catalog: catalog, grammar: .engine("PostgreSQL"), vocabulary: .generic)
        let text = "SELECT orders. FROM archive.\"Orders\" AS o JOIN live.orders ON true"
        let session = await provider.completionSession(text: text, cursorPosition: 14)
        #expect(Set(session.items.map(\.label)) == ["id"])
        #expect(catalog.columnReads.all == ["live.orders"])
    }

    @Test("A database and a dot offer its schemas")
    func databaseDotOffersSchemas() async {
        let catalog = StubCatalog(
            tables: [], columns: [:], databases: ["shop"], schemas: ["sales", "audit"],
            schemaTables: ["shop": ["orders"]]
        )
        let provider = SQLCompletionProvider(catalog: catalog, grammar: .engine("SQLite"), vocabulary: .generic)
        let session = await provider.completionSession(text: "SELECT * FROM shop.", cursorPosition: 19)
        #expect(Set(session.items.map(\.label)) == ["sales", "audit"])
    }

    @Test("A database and a dot offer its tables on an engine with no schemas")
    func databaseDotOffersTablesWithoutSchemas() async {
        let catalog = StubCatalog(
            tables: [], columns: [:], databases: ["shop"], schemaTables: ["shop": ["orders", "customers"]]
        )
        let provider = SQLCompletionProvider(catalog: catalog, grammar: .engine("SQLite"), vocabulary: .generic)
        let session = await provider.completionSession(text: "SELECT * FROM shop.", cursorPosition: 19)
        #expect(Set(session.items.map(\.label)) == ["orders", "customers"])
    }

    // On Oracle the column read for a table that was never there ran first and queued the schema's table list
    // behind it on one connection.
    @Test("A qualifier in a table slot offers its schema's tables, even beside a table of that name")
    func tableSlotQualifierIsASchema() async {
        let catalog = StubCatalog(
            tables: ["audit"], columns: ["audit": ["id", "action"]], schemas: ["audit"],
            schemaTables: ["audit": ["events"]]
        )
        let provider = SQLCompletionProvider(catalog: catalog, grammar: .engine("PostgreSQL"), vocabulary: .generic)
        for text in ["SELECT * FROM audit.", "SELECT * FROM orders o JOIN audit.", "INSERT INTO audit."] {
            let session = await provider.completionSession(text: text, cursorPosition: (text as NSString).length)
            #expect(session.items.map(\.label) == ["events"], "\(text)")
        }
        let columns = await provider.completionSession(text: "SELECT audit. FROM audit", cursorPosition: 13)
        #expect(Set(columns.items.map(\.label)) == ["id", "action"])
    }

    @Test("A FROM inside an expression keeps an alias's columns", arguments: [
        "SELECT EXTRACT(YEAR FROM o.|) FROM orders o",
        "SELECT SUBSTRING(o.status FROM o.|) FROM orders o",
        "SELECT SUBSTR(o.status FROM o.|) FROM orders o",
        "SELECT * FROM orders o WHERE o.total IS DISTINCT FROM o.|",
        "SELECT * FROM orders o WHERE o.total IS NOT DISTINCT FROM o.|",
        "SELECT * FROM orders o, generate_series(1, o.|)"
    ])
    func expressionFromKeepsAliasColumns(_ marked: String) async {
        #expect(Set(await labels(marked)) == ["id", "total", "status"])
    }

    @Test("UPDATE offers tables")
    func updateOffersTables() async {
        let session = await provider.completionSession(text: "UPDATE or", cursorPosition: 9)
        #expect(session.items.contains { $0.label == "orders" && $0.kind == .table })
    }

    @Test("A cursor in a string offers nothing")
    func stringOffersNothing() async {
        let text = "SELECT * FROM orders WHERE note = 'or"
        let session = await provider.completionSession(text: text, cursorPosition: (text as NSString).length)
        #expect(session.items.isEmpty)
        #expect(session.context.isInsideString)
    }

    @Test(
        "A number offers no name it is only a part of",
        arguments: ["SELECT * FROM orders LIMIT 1", "SELECT * FROM orders WHERE id = 1", "SELECT 1"],
        [false, true]
    )
    func numberOffersNothing(text: String, indexesTables: Bool) async {
        let provider = SQLCompletionProvider(
            catalog: StubCatalog(tables: ["orders", "sales1"], columns: ["orders": ["id", "line1"]], indexesTables: indexesTables),
            grammar: .engine("MySQL"),
            vocabulary: .generic
        )
        let session = await provider.completionSession(text: text, cursorPosition: (text as NSString).length)
        #expect(session.items.isEmpty, "\(session.items.map(\.label))")
        #expect(provider.filterAndRank([.table("sales1")], prefix: "1", context: session.context).isEmpty)
    }

    @Test("A name that starts with the digits still completes, and a table slot matches digits anywhere")
    func digitsStillFindNames() async {
        let provider = SQLCompletionProvider(
            catalog: StubCatalog(tables: ["orders", "sales_2024"], columns: ["orders": ["2019", "total"]]),
            grammar: .engine("MySQL"),
            vocabulary: .generic
        )
        let column = "SELECT * FROM orders WHERE 20"
        let columns = await provider.completionSession(text: column, cursorPosition: (column as NSString).length)
        #expect(columns.items.map(\.label) == ["2019"])

        let table = "SELECT * FROM 2024"
        let tables = await provider.completionSession(text: table, cursorPosition: (table as NSString).length)
        #expect(tables.items.contains { $0.label == "sales_2024" })
    }

    @Test("A quoted name with a space ranks on the whole name")
    func quotedNameRanksOnTheWholeName() async {
        let provider = SQLCompletionProvider(
            catalog: StubCatalog(tables: ["Details", "Order Details", "orders"], columns: [:]),
            grammar: .engine("SQL Server"),
            vocabulary: .generic
        )
        let session = await provider.completionSession(text: "SELECT * FROM [Order Det]", cursorPosition: 24)
        #expect(session.items.first?.label == "Order Details")
        #expect(!session.items.contains { $0.label == "Details" })
    }

    // `[ord|]` offered ORDER BY and LEFT OUTER JOIN, which an accept wrote between the brackets.
    @Test("Inside a quoted name only names are offered")
    func quotedNameOffersOnlyNames() async {
        let provider = SQLCompletionProvider(
            catalog: StubCatalog(tables: ["orders"], columns: [:]),
            grammar: .engine("SQL Server"),
            vocabulary: .generic
        )
        let quoted = await provider.completionSession(text: "SELECT * FROM [ord]", cursorPosition: 18)
        #expect(quoted.items.contains { $0.label == "orders" })
        #expect(!quoted.items.contains { $0.kind == .keyword })

        let bare = await provider.completionSession(text: "SELECT * FROM ord", cursorPosition: 17)
        #expect(bare.items.contains { $0.kind == .keyword })
    }

    @Test("A vocabulary's statement completions replace the generic statement keywords")
    func vocabularyStatementCompletions() {
        let custom = SQLCompletionProvider(
            catalog: nil,
            grammar: .ansi,
            vocabulary: SQLCompletionVocabulary(statementCompletions: [.init(label: "FIND", insertText: "FIND ")])
        )
        #expect(custom.statementStartCompletionItems().map(\.label) == ["FIND"])
        #expect(provider.statementStartCompletionItems().contains { $0.label == "SELECT" })
    }

    // MARK: - CTEs and derived tables

    @Test("A MATERIALIZED CTE offers its columns", arguments: ["MATERIALIZED", "NOT MATERIALIZED"])
    func materializedCteColumns(_ hint: String) async {
        let labels = await labels("WITH recent AS \(hint) (SELECT id, total FROM orders) SELECT r.| FROM recent r")
        #expect(Set(labels) == ["id", "total"])
    }

    @Test("A data-modifying CTE offers its RETURNING columns")
    func dataModifyingCteColumns() async {
        let labels = await labels("WITH moved AS (DELETE FROM queue WHERE done RETURNING id, payload) SELECT m.| FROM moved m")
        #expect(Set(labels) == ["id", "payload"])
    }

    @Test("RETURNING star offers the written table's columns from the catalog")
    func returningStarColumns() async {
        let dotted = await labels("WITH moved AS (DELETE FROM orders WHERE status = 'done' RETURNING *) SELECT m.| FROM moved m")
        #expect(Set(dotted) == ["id", "total", "status"])
        let listed = await labels("WITH moved AS (DELETE FROM orders RETURNING *) SELECT | FROM moved")
        #expect(Set(["id", "total", "status"]).isSubset(of: Set(listed)))
    }

    @Test("A column list renames a star's columns by position")
    func columnListOverStar() async {
        let labels = await labels("WITH moved (order_id) AS (DELETE FROM orders RETURNING *) SELECT m.| FROM moved m")
        #expect(Set(labels) == ["order_id", "total", "status"])
    }

    @Test("A star over another CTE reads that CTE")
    func starOverSiblingCte() async {
        let labels = await labels("WITH a AS (SELECT * FROM orders), b AS (SELECT * FROM a) SELECT b.| FROM b")
        #expect(Set(labels) == ["id", "total", "status"])
    }

    @Test("A CTE that reads its own name reads the table, not itself")
    func cteShadowingItsTable() async {
        let labels = await labels("WITH orders AS (SELECT * FROM orders WHERE total > 0) SELECT o.| FROM orders o")
        #expect(Set(labels) == ["id", "total", "status"])
    }

    @Test("A derived table over a star offers its table's columns")
    func derivedStarColumns() async {
        let labels = await labels("SELECT x.| FROM (SELECT * FROM orders) x")
        #expect(Set(labels) == ["id", "total", "status"])
    }

    @Test("A USING join lists its join column once, so a column list renames the right columns", arguments: [
        ("WITH c AS (SELECT * FROM a JOIN b USING (id)) SELECT c.| FROM c", ["id", "x", "y"]),
        ("WITH c (key, ax, by) AS (SELECT * FROM a JOIN b USING (id)) SELECT c.| FROM c", ["key", "ax", "by"]),
        ("WITH c (key, ax) AS (SELECT * FROM a, b) SELECT c.| FROM c", ["key", "ax", "y", "id"]),
        ("WITH c AS (SELECT * FROM a NATURAL JOIN b) SELECT c.| FROM c", ["id", "x", "y"]),
        ("WITH c (key, ax, by) AS (SELECT * FROM a NATURAL LEFT JOIN b) SELECT c.| FROM c", ["key", "ax", "by"]),
    ])
    func usingJoinStar(_ marked: String, _ columns: [String]) async {
        let provider = SQLCompletionProvider(
            catalog: StubCatalog(tables: ["a", "b"], columns: ["a": ["x", "id"], "b": ["y", "id"]]),
            grammar: .engine("PostgreSQL"),
            vocabulary: .generic
        )
        let marker = (marked as NSString).range(of: "|")
        let text = (marked as NSString).replacingCharacters(in: marker, with: "")
        let labels = await provider.completionSession(text: text, cursorPosition: marker.location).items.map(\.label)
        #expect(labels.count == columns.count)
        #expect(Set(labels) == Set(columns))
    }

    @Test("SET inside a CTE offers the UPDATE table's columns")
    func setInsideCte() async {
        let labels = await labels("WITH u AS (UPDATE orders SET st| WHERE id = 1 RETURNING *) SELECT * FROM u")
        #expect(labels.first == "status")
    }

    @Test("SET offers the UPDATE table's columns, not a FROM table's")
    func setWithFromTable() async {
        let labels = await labels("UPDATE orders SET | FROM customers c WHERE c.id = orders.id")
        #expect(labels.contains("total"))
        #expect(!labels.contains("name"))
    }

    @Test("SET reads a table the UPDATE names by its FROM alias")
    func setThroughFromAlias() async {
        let labels = await labels("UPDATE o SET st| FROM orders o JOIN customers c ON c.id = o.id")
        #expect(labels.first == "status")
    }

    @Test("A star expands the real table, not a derived table of the same name")
    func starIgnoresSiblingDerivedName() async {
        let labels = await labels("SELECT d.| FROM (SELECT * FROM orders) d, (SELECT 1 AS fake) orders")
        #expect(Set(labels) == ["id", "total", "status"])
    }

    @Test("An INSERT column list offers the INSERT table's columns, not the SELECT's")
    func insertColumnsWithSelect() async {
        let labels = await labels("INSERT INTO orders (|) SELECT id, name FROM customers")
        #expect(labels.contains("total"))
        #expect(!labels.contains("name"))
    }

    // MARK: - ORDER BY

    @Test("ORDER BY offers a SELECT alias ahead of the table columns")
    func orderByAliasLeads() async {
        let empty = await labels("SELECT total * 2 AS line_total FROM orders ORDER BY |")
        #expect(empty.first == "line_total")
        #expect(empty.contains("total"))
        let typed = await labels("SELECT total * 2 AS line_total FROM orders ORDER BY li|")
        #expect(typed.first == "line_total")
    }

    @Test("ORDER BY inserts a quoted alias as written")
    func orderByQuotedAlias() async {
        let marked = "SELECT total AS \"Grand Total\" FROM orders ORDER BY Gr|"
        let marker = (marked as NSString).range(of: "|")
        let text = (marked as NSString).replacingCharacters(in: marker, with: "")
        let items = await provider.completionSession(text: text, cursorPosition: marker.location).items
        #expect(items.first?.label == "Grand Total")
        #expect(items.first?.insertText == "\"Grand Total\"")
    }

    @Test("Inside an opened quote ORDER BY inserts the alias's bare name")
    func orderByAliasInsideQuotes() async {
        let marked = "SELECT total AS \"Grand Total\" FROM orders ORDER BY \"Gr|\""
        let marker = (marked as NSString).range(of: "|")
        let text = (marked as NSString).replacingCharacters(in: marker, with: "")
        let items = await provider.completionSession(text: text, cursorPosition: marker.location).items
        #expect(items.first?.label == "Grand Total")
        #expect(items.first?.insertText == "Grand Total")
    }

    @Test("A string-literal alias is inserted as a quoted name", arguments: [
        ("SQLite", "\"Grand Total\""),
        ("MySQL", "`Grand Total`"),
    ])
    func orderByLiteralAlias(_ engine: String, _ insertText: String) async {
        let provider = SQLCompletionProvider(catalog: nil, grammar: .engine(engine), vocabulary: .generic)
        let text = "SELECT total AS 'Grand Total', 1 AS 'plain' FROM orders ORDER BY "
        let items = await provider.completionSession(text: text, cursorPosition: (text as NSString).length).items
        #expect(items.first { $0.label == "Grand Total" }?.insertText == insertText)
        #expect(items.first { $0.label == "plain" }?.insertText == "plain")
    }

    @Test("An opened quote with no close is replaced along with the name, so the alias keeps its quotes")
    func orderByAliasAfterOpenQuote() async {
        let text = "SELECT total AS \"Grand Total\" FROM orders ORDER BY \"Gr"
        let items = await provider.completionSession(text: text, cursorPosition: (text as NSString).length).items
        #expect(items.first?.label == "Grand Total")
        #expect(items.first?.insertText == "\"Grand Total\"")
    }

    @Test("A quoted alias differing only in case from a column is still offered")
    func orderByQuotedAliasCase() async {
        let marked = "SELECT total AS \"Status\" FROM orders ORDER BY St|"
        let marker = (marked as NSString).range(of: "|")
        let text = (marked as NSString).replacingCharacters(in: marker, with: "")
        let items = await provider.completionSession(text: text, cursorPosition: marker.location).items
        #expect(items.first?.insertText == "\"Status\"")
        #expect(items.contains { $0.label == "status" })
    }

    @Test("A string-literal alias that is a keyword is inserted quoted")
    func orderByKeywordLiteralAlias() async {
        let provider = SQLCompletionProvider(catalog: nil, grammar: .engine("SQLite"), vocabulary: .generic)
        let text = "SELECT 1 AS 'group' FROM orders ORDER BY gr"
        let items = await provider.completionSession(text: text, cursorPosition: (text as NSString).length).items
        #expect(items.first { $0.label == "group" }?.insertText == "\"group\"")
    }

    @Test("ORDER BY offers an alias that repeats a column name once")
    func orderByAliasMatchingColumn() async {
        let labels = await labels("SELECT status AS status, total FROM orders ORDER BY |")
        #expect(labels.filter { $0 == "status" }.count == 1)
    }

    @Test("ORDER BY inside an aggregate offers no output alias")
    func orderByInsideAggregate() async {
        let labels = await labels("SELECT string_agg(status, ',' ORDER BY |) AS statuses FROM orders")
        #expect(!labels.contains("statuses"))
        #expect(labels.contains("status"))
    }

    @Test("An allowed value with an apostrophe inserts as a valid literal")
    func allowedValueIsEscaped() async {
        let provider = SQLCompletionProvider(
            catalog: StubCatalog(tables: ["orders"], columns: ["orders": ["status"]], values: ["it's late"]),
            grammar: .engine("MySQL"),
            vocabulary: .generic
        )
        let text = "SELECT * FROM orders WHERE status = "
        let session = await provider.completionSession(text: text, cursorPosition: (text as NSString).length)

        let item = session.items.first { $0.label == "'it's late'" }
        #expect(item?.insertText == "'it''s late'")
    }

    @Test("A table-qualified column is marked as two names; a column whose name holds a dot is not")
    func qualifiedReferenceIsMarked() async {
        let provider = SQLCompletionProvider(
            catalog: StubCatalog(
                tables: ["orders", "customers"],
                columns: ["orders": ["order.total"], "customers": ["id"]]
            ),
            grammar: .engine("PostgreSQL"),
            vocabulary: .generic
        )
        let text = "SELECT * FROM orders o JOIN customers c ON "
        let session = await provider.completionSession(text: text, cursorPosition: (text as NSString).length)

        #expect(session.items.first { $0.label == "o.order.total" }?.isQualifiedReference == true)
        #expect(session.items.first { $0.label == "c.id" }?.isQualifiedReference == true)
        #expect(session.items.first { $0.label == "order.total" }?.isQualifiedReference == false)
    }

    @Test("A function the engine writes bare inserts with no parentheses")
    func bareFunctionHasNoParentheses() async {
        let provider = SQLCompletionProvider(
            catalog: StubCatalog(tables: ["orders"], columns: [:]),
            grammar: .engine("Oracle"),
            vocabulary: .curated(forDatabaseTypeId: "Oracle")
        )
        let text = "SELECT SYS"
        let session = await provider.completionSession(text: text, cursorPosition: (text as NSString).length)

        #expect(session.items.first { $0.label == "SYSDATE" }?.insertText == "SYSDATE")
        #expect(session.items.first { $0.label == "SYS_GUID" }?.insertText == "SYS_GUID()")

        let sqlServer = SQLCompletionProvider(
            catalog: StubCatalog(tables: ["orders"], columns: [:]),
            grammar: .engine("SQL Server"),
            vocabulary: .curated(forDatabaseTypeId: "SQL Server")
        )
        let global = "SELECT @@ROW"
        let globals = await sqlServer.completionSession(text: global, cursorPosition: (global as NSString).length)
        #expect(globals.items.first { $0.label == "@@ROWCOUNT" }?.insertText == "@@ROWCOUNT")
    }

    // MARK: - Large catalogs

    @Test("A pool cut short of the matches says so, and one holding every match does not")
    func cutPoolIsMarked() async {
        let large = SQLCompletionProvider(
            catalog: StubCatalog(tables: (0..<500).map { String(format: "t%03d", $0) }, columns: [:]),
            grammar: .engine("MySQL"),
            vocabulary: .generic
        )

        let cut = await large.completionSession(text: "SELECT * FROM ", cursorPosition: 14)
        let whole = await provider.completionSession(text: "SELECT * FROM ", cursorPosition: 14)

        #expect(cut.candidates.count == 400)
        #expect(cut.candidatesTruncated)
        #expect(!whole.candidatesTruncated)
    }
}

@MainActor
struct SQLCompletionProviderIsolationTests {
    @available(macOS 15, iOS 18, *)
    @Test("Filtering and ranking run off the caller's actor")
    func rankingLeavesTheCallersActor() async {
        let provider = SQLCompletionProvider(
            catalog: StubCatalog(tables: ["customers", "orders"], columns: [:]),
            grammar: .engine("MySQL"),
            vocabulary: .generic
        )
        let executor = CountingTaskExecutor()

        let session = await withTaskExecutorPreference(executor) {
            await provider.completionSession(text: "SELECT * FROM or", cursorPosition: 16)
        }

        #expect(session.items.first?.label == "orders")
        #expect(executor.enqueuedJobs > 0)
    }

    // An editor asks on the main actor; analysis and the catalog reads must not run there, or each read re-enters
    // the main queue behind the keystroke's own layout and drawing.
    @Test("a request made on the main actor reads the catalog off the main thread")
    func catalogReadsLeaveTheMainThread() async {
        let reads = StubCatalog.KeyReads()
        var catalog = StubCatalog(tables: ["orders"], columns: [:])
        catalog.onTableRead = { reads.record(Thread.isMainThread ? "main" : "background") }
        let provider = SQLCompletionProvider(catalog: catalog, grammar: .ansi, vocabulary: .generic)

        let session = await provider.completionSession(text: "SELECT * FROM o", cursorPosition: 15)

        #expect(session.items.contains { $0.label == "orders" })
        #expect(reads.all == ["background"])
    }

    @Test("a cancelled request stops before it ranks")
    func cancelledRequestStops() async {
        let provider = SQLCompletionProvider(
            catalog: StubCatalog(tables: ["orders"], columns: [:]), grammar: .ansi, vocabulary: .generic
        )
        let request = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return await provider.completionSession(text: "SELECT * FROM o", cursorPosition: 15)
        }

        #expect(await request.value.items.isEmpty)
    }
}

// The caller's own actor never reaches it, so a job here is work that left the caller.
@available(macOS 15, iOS 18, *)
private final class CountingTaskExecutor: TaskExecutor, @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0

    var enqueuedJobs: Int { lock.withLock { count } }

    func enqueue(_ job: consuming ExecutorJob) {
        lock.withLock { count += 1 }
        let job = UnownedJob(job)
        DispatchQueue.global().async { job.runSynchronously(on: self.asUnownedTaskExecutor()) }
    }
}
