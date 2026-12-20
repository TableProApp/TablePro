import Foundation

// DuckDB statements that load code, write files or reach a service whatever their first word, matched as DuckDB 2.0.1's
// grammar spells them. The core's outside_reach.rs reads them the same way, and both compare their lists with one file.
extension SQLStatementTiering {
    // `FORCE INSTALL`, `CREATE EXTENSION REPOSITORY ... PUBLIC KEY` and `CREATE | REGISTER | ATTACH TO | CONNECT TO
    // EXTERNAL RESOURCE`, wherever they stand.
    static let duckDBWordRuns: [[String]] = [["FORCE", "INSTALL"], ["EXTENSION", "REPOSITORY"], ["EXTERNAL", "RESOURCE"]]

    // `CONNECT 'path'` attaches a database file, creating it when it is missing.
    static let duckDBStatementKeywords: Set<String> = ["CONNECT"]

    // An allowlist: `log_query_path`, `profiling_output`, the extension and secret directories and the repository
    // settings each reach a file or a service, and every release adds settings.
    static let duckDBSettings: Set<String> = [
        "CALENDAR", "DEFAULT_COLLATION", "DEFAULT_NULL_ORDER", "DEFAULT_ORDER", "ENABLE_PROGRESS_BAR",
        "ENABLE_PROGRESS_BAR_PRINT", "ERRORS_AS_JSON", "EXPLAIN_OUTPUT", "EXTERNAL_THREADS", "IEEE_FLOATING_POINT_OPS",
        "IMMEDIATE_TRANSACTION_MODE", "INTEGER_DIVISION", "MAX_EXECUTION_TIME", "MAX_EXPRESSION_DEPTH", "MAX_MEMORY",
        "MEMORY_LIMIT", "NULL_ORDER", "ORDER_BY_NON_INTEGER_LITERAL", "ORDERED_AGGREGATE_THRESHOLD",
        "PERFECT_HT_THRESHOLD", "PIVOT_FILTER_THRESHOLD", "PIVOT_LIMIT", "PRESERVE_IDENTIFIER_CASE",
        "PRESERVE_INSERTION_ORDER", "PROGRESS_BAR_TIME", "SCALAR_SUBQUERY_ERROR_ON_MULTIPLE_ROWS", "SCHEMA",
        "SEARCH_PATH", "THREADS", "TIMEZONE", "WORKER_THREADS",
    ]

    private static let settingScopes: Set<String> = ["LOCAL", "SESSION", "GLOBAL"]
    private static let secretStorages: Set<String> = ["PERSISTENT", "TEMP", "TEMPORARY"]
    private static let temporaryStorages: Set<String> = ["TEMP", "TEMPORARY"]
    private static let explainModifiers: Set<String> = ["ANALYZE", "ANALYSE", "VERBOSE", "QUERY", "PLAN"]
    private static let equalsSign = UInt16(UnicodeScalar("=").value)

    static func duckDBStatementReachesOutside(_ code: StatementCode, grammar: SQLLexicalGrammar) -> Bool {
        let tokens = code.tokens
        if tokens.indices.contains(where: { index in duckDBWordRuns.contains { code.spells($0, at: index) } }) {
            return true
        }
        let start = explainedStart(tokens)
        guard tokens.indices.contains(start), let verb = tokens[start].word else { return false }
        if duckDBStatementKeywords.contains(verb) { return true }
        switch verb {
        case "SET", "RESET":
            return !setsOpenSetting(code, after: start, grammar: grammar)
        case "PRAGMA":
            return assignsClosedPragma(code, at: start, grammar: grammar)
        case "CREATE":
            return createsStoredSecret(tokens, at: start)
        case "DROP":
            return dropsStoredSecret(tokens, at: start)
        case "UPDATE":
            // `UPDATE EXTENSIONS [(name, ...)]` downloads; `UPDATE extensions SET ...` is a table's.
            guard tokens.indices.contains(start + 1), tokens[start + 1].word == "EXTENSIONS" else { return false }
            return !tokens.indices.contains(start + 2) || tokens[start + 2].kind == .open
                || tokens[start + 2].kind == .terminator
        default:
            return false
        }
    }

    // DuckDB copies what a COPY in a CTE's body names, measured on 2.0.0. `USING KEY (...)`, `CREATE TABLE ... AS` and
    // `CREATE TYPE ... AS ENUM (...)` put the list where its reader does not look, and a body follows
    // `AS [NOT] [MATERIALIZED]` and nothing else.
    static func copiesInCommonTableExpression(_ tokens: [TSQLTokens.Token]) -> Bool {
        tokens.indices.dropFirst(2).contains { index in
            tokens[index].word == "COPY" && tokens[index - 1].kind == .open
                && (tokens[index - 2].word == "AS" || tokens[index - 2].word == "MATERIALIZED")
        }
    }

    // The statement an EXPLAIN runs, past its verb, `ANALYZE`, `VERBOSE` and one option list.
    static func explainedStart(_ tokens: [TSQLTokens.Token]) -> Int {
        var index = tokens.firstIndex { $0.kind != .open } ?? tokens.count
        let explains = tokens.indices.contains(index) && tokens[index].word == "EXPLAIN"
        while tokens.indices.contains(index) {
            let token = tokens[index]
            if token.word == "EXPLAIN" || (explains && token.word.map(explainModifiers.contains) == true) {
                index += 1
            } else if explains, token.kind == .open {
                let close = tokens[(index + 1)...].firstIndex { $0.kind == .close && $0.depth == token.depth }
                index = (close ?? tokens.count) + 1
            } else {
                break
            }
        }
        return index
    }

    // `SET [LOCAL | SESSION | GLOBAL] name`, `SET VARIABLE name` and `SET [scope] TIME ZONE`, and RESET alike.
    private static func setsOpenSetting(_ code: StatementCode, after verb: Int, grammar: SQLLexicalGrammar) -> Bool {
        var index = verb + 1
        if code.tokens.indices.contains(index), code.tokens[index].word.map(settingScopes.contains) == true {
            index += 1
        }
        guard code.tokens.indices.contains(index) else { return false }
        if code.tokens[index].word == "VARIABLE" { return true }
        if code.spells(["TIME", "ZONE"], at: index) { return true }
        return settingName(at: index, in: code, grammar: grammar).map(duckDBSettings.contains) == true
    }

    // `PRAGMA name = value` is `SET name = value`, but for SQLite's spelling of `table_info`.
    private static func assignsClosedPragma(_ code: StatementCode, at verb: Int, grammar: SQLLexicalGrammar) -> Bool {
        guard code.isSymbol(equalsSign, at: verb + 2) else { return false }
        guard let name = settingName(at: verb + 1, in: code, grammar: grammar) else { return true }
        return name != "TABLE_INFO" && !duckDBSettings.contains(name)
    }

    private static func settingName(at index: Int, in code: StatementCode, grammar: SQLLexicalGrammar) -> String? {
        let token = code.tokens[index]
        if let word = token.word { return word }
        guard token.kind == .quoted,
              let span = SQLNonCodeSpan.span(at: token.location, in: code.text, grammar: grammar),
              identifierQuotes.contains(code.text.character(at: span.start))
        else { return nil }
        let inner = NSRange(location: span.start + 1, length: max(0, span.contentEnd - span.start - 1))
        return SQLNameFold.folded(code.text.substring(with: inner))
    }

    // `CREATE [OR REPLACE] [PERSISTENT] SECRET [IF NOT EXISTS] [name] [IN storage] (...)` writes a file under
    // `~/.duckdb/stored_secrets` that every later session loads.
    private static func createsStoredSecret(_ tokens: [TSQLTokens.Token], at verb: Int) -> Bool {
        guard let secret = secretKeyword(in: tokens, after: verb, skipping: ["OR", "REPLACE"]) else { return false }
        if tokens[(verb + 1)..<secret].contains(where: { $0.word == "PERSISTENT" }) { return true }
        let depth = tokens[verb].depth
        for token in tokens[(secret + 1)...] {
            if token.depth == depth, token.kind == .open || token.kind == .terminator { return false }
            if token.depth == depth, token.word == "IN" { return true }
        }
        return false
    }

    // `DROP [PERSISTENT | TEMPORARY] SECRET name [FROM storage]` with no TEMPORARY may delete a stored one.
    private static func dropsStoredSecret(_ tokens: [TSQLTokens.Token], at verb: Int) -> Bool {
        guard let secret = secretKeyword(in: tokens, after: verb, skipping: []) else { return false }
        let temporary = tokens[(verb + 1)..<secret].contains { $0.word.map(temporaryStorages.contains) == true }
        return !temporary || tokens[(secret + 1)...].contains { $0.word == "FROM" }
    }

    private static func secretKeyword(in tokens: [TSQLTokens.Token], after verb: Int, skipping: Set<String>) -> Int? {
        var index = verb + 1
        while tokens.indices.contains(index), let word = tokens[index].word {
            if word == "SECRET" { return index }
            guard skipping.contains(word) || secretStorages.contains(word) else { return nil }
            index += 1
        }
        return nil
    }
}
