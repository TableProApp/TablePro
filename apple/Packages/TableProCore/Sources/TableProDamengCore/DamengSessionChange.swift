import Foundation
import TableProSQLGrammar

// What a statement may have changed in its session. Measured on DM8: a block, a procedure run with or without CALL, a
// function a query or an UPDATE calls, a trigger and a view over a function can each run SET SCHEMA. The text cannot
// show the last three, nor a bare call beside a table that could hold its name as a column: `reach` asks the catalog.
public struct DamengSessionChange: OptionSet, Sendable {
    public let rawValue: Int

    public init(rawValue: Int) {
        self.rawValue = rawValue
    }

    public static let schema = DamengSessionChange(rawValue: 1 << 0)
    public static let textEscaping = DamengSessionChange(rawValue: 1 << 1)
    private static let anything: DamengSessionChange = [.schema, .textEscaping]

    private static let dataKeywords: Set<String> = [
        "COMMENT", "COMMIT", "DELETE", "DESC", "DESCRIBE", "EXPLAIN", "GRANT", "LOCK", "MERGE", "REVOKE", "ROLLBACK",
        "SAVEPOINT", "SELECT", "SHOW", "TRUNCATE", "UPDATE", "VALUES", "WITH"
    ]
    private static let definitionKeywords: Set<String> = ["ALTER", "CREATE", "DROP", "SET"]
    // An UPDATE, DELETE or MERGE has its target in scope, so the text alone never tells its names from columns.
    private static let bareNameKeywords = definitionKeywords.union(["INSERT", "SELECT", "VALUES", "WITH"])

    private static let schemaWords = "\\b(CURRENT_SCHEMA|SCHEMA|SESSION|USER)\\b"
    private static let queryWords = "\\b(SELECT|VALUES|WITH)\\b"
    private static let inlineCodeWords = "\\b(FUNCTION|PROCEDURE)\\b"

    // Reports too much rather than too little: a needless read costs two round trips, and a missed change runs the next
    // statement in the wrong schema.
    public static func possible(
        after script: String,
        backslashEscapes: Bool?,
        typeNames: Set<String>
    ) -> DamengSessionChange {
        DamengScriptSplitter.statements(in: script, backslashEscapes: backslashEscapes == true)
            .reduce(into: []) { found, statement in
                guard found != anything else { return }
                found.formUnion(change(after: statement, backslashEscapes: backslashEscapes, typeNames: typeNames))
            }
    }

    private static func change(
        after statement: String,
        backslashEscapes: Bool?,
        typeNames: Set<String>
    ) -> DamengSessionChange {
        guard let keyword = DamengStatementClassifier.firstKeyword(statement) else { return anything }
        let isDefinition = definitionKeywords.contains(keyword)
        guard isDefinition || keyword == "INSERT" || dataKeywords.contains(keyword) else { return anything }

        let text = statement as NSString
        let readings = DamengStatementClassifier.lexicalReadings(backslashEscapes: backslashEscapes)
        var found: DamengSessionChange = []
        for grammar in readings.distinct(for: statement) {
            let code = SQLCodeProjection.code(of: statement, grammar: grammar) as NSString
            // Ahead of the query a parenthesis follows a name that is no call, as in `INSERT INTO t (a)`.
            let query = dataKeywords.contains(keyword) ? 0 : position(of: queryWords, in: code)
            if let query {
                let source = text.substring(from: query)
                if position(of: inlineCodeWords, in: code, from: query) != nil
                    || callsUnlistedFunction(source, grammar: grammar, typeNames: typeNames) {
                    return anything
                }
                if bareNameKeywords.contains(keyword),
                   DamengBareNameCalls.mayCall(isDefinition ? source : rowsAsQuery(source), grammar: grammar) {
                    return anything
                }
            }
            if isDefinition, position(of: schemaWords, in: code) != nil {
                found.insert(.schema)
            }
        }
        if text.range(of: "BACKSLASH_ESCAPE", options: [.caseInsensitive, .literal]).location != NSNotFound {
            found.insert(.textEscaping)
        }
        return found
    }

    // What the script may run or keep beyond its text, by the catalog of the schema it starts on.
    public static func reach(
        of script: String,
        in catalog: SQLSessionCodeCatalog?,
        backslashEscapes: Bool?
    ) -> SQLCodeReach {
        let readings = DamengStatementClassifier.lexicalReadings(backslashEscapes: backslashEscapes)
        var found = SQLCodeReach.none
        // The catalog was read before the script, so what a statement in it created or dropped is not in it.
        var catalogChanged = false
        var change = SQLScriptCatalogChange()
        for statement in DamengScriptSplitter.statements(in: script, backslashEscapes: backslashEscapes == true) {
            for grammar in readings.distinct(for: statement) {
                guard let catalog else {
                    found = found.union(SQLSessionCodeCatalog.unreadReach(of: statement, grammar: grammar))
                    continue
                }
                found = found.union(
                    catalogChanged
                        ? catalog.reachAfterCatalogChange(of: statement, grammar: grammar, after: change)
                        : catalog.reach(of: statement, grammar: grammar)
                )
                if SQLSessionCodeCatalog.createsSessionTable(statement, grammar: grammar) {
                    change.createdSessionTable = true
                }
                if SQLSessionCodeCatalog.createsCode(statement, grammar: grammar) { change.createdCode = true }
            }
            let head = DamengStatementClassifier.firstKeyword(statement)
            guard SQLSessionCodeCatalog.mayChange(afterStatementHeadedBy: head) else { continue }
            catalogChanged = true
            // A block goes whole, so code it creates may run later in the same piece.
            if catalog != nil, DamengScriptSplitter.holdsBlock(statement, backslashEscapes: backslashEscapes == true) {
                found = found.union(SQLCodeReach(runsCode: true, writesSessionRows: false))
            }
        }
        return found
    }

    // Whether any statement in the script may run code, so its reach needs the catalog.
    public static func needsCatalog(for script: String, backslashEscapes: Bool?) -> Bool {
        let readings = DamengStatementClassifier.lexicalReadings(backslashEscapes: backslashEscapes)
        return DamengScriptSplitter.statements(in: script, backslashEscapes: backslashEscapes == true).contains { statement in
            readings.distinct(for: statement).contains { SQLSessionCodeCatalog.mayReachCode(statement, grammar: $0) }
        }
    }

    // Whether the schema's `SQLSessionCodeCatalog` has to be read again after the script.
    public static func mayChangeCatalog(after script: String, backslashEscapes: Bool?) -> Bool {
        DamengScriptSplitter.statements(in: script, backslashEscapes: backslashEscapes == true).contains { statement in
            SQLSessionCodeCatalog.mayChange(afterStatementHeadedBy: DamengStatementClassifier.firstKeyword(statement))
        }
    }

    // A row of VALUES sees no table, which is how a SELECT without FROM reads.
    private static func rowsAsQuery(_ source: String) -> String {
        let values = "VALUES"
        guard source.prefix(values.count).uppercased() == values else { return source }
        return "SELECT" + source.dropFirst(values.count)
    }

    private static func callsUnlistedFunction(
        _ query: String,
        grammar: SQLLexicalGrammar,
        typeNames: Set<String>
    ) -> Bool {
        SQLReadOnlyFunctionCalls.callsUnlistedFunction(
            query, databaseTypeId: "Dameng", readings: .single(grammar), typeNames: typeNames
        )
    }

    private static func position(of words: String, in code: NSString, from start: Int = 0) -> Int? {
        let range = code.range(
            of: words,
            options: [.regularExpression, .caseInsensitive],
            range: NSRange(location: start, length: code.length - start)
        )
        return range.location == NSNotFound ? nil : range.location
    }
}
