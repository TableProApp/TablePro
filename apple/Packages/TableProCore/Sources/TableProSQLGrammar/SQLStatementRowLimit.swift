import Foundation

/// The row-limiting clauses of one statement, read only where the engine reads code: outside strings, comments and
/// dollar quotes, and at paren depth zero, so a CTE's or a subquery's LIMIT never counts for the whole statement.
public enum SQLStatementRowLimit {
    /// Whether the statement already bounds its own rows with `LIMIT` or `FETCH`. `countsTop` also takes `TOP`, for
    /// an engine that limits with `SELECT TOP n`; elsewhere `top` is an ordinary column name.
    public static func hasExplicitRowLimit(_ sql: String, countsTop: Bool, grammar: SQLLexicalGrammar) -> Bool {
        var found = false
        forEachTopLevelIdentifier(in: sql, grammar: grammar) { buffer, start, end in
            guard isLimitingKeyword(in: buffer, start: start, end: end, countsTop: countsTop, grammar: grammar) else {
                return false
            }
            found = true
            return true
        }
        return found
    }

    /// The UTF-16 offset of the first top-level row-limiting clause, so a caller splicing a clause
    /// onto the end of a statement can put it before that clause rather than after it.
    ///
    /// `TOP` is deliberately absent: it sits between SELECT and the column list, so it is not a
    /// trailing clause and splitting there would cut the statement in half.
    public static func firstRowLimitClauseOffset(_ sql: String, grammar: SQLLexicalGrammar) -> Int? {
        var offset: Int?
        forEachTopLevelIdentifier(in: sql, grammar: grammar) { buffer, start, end in
            guard startsRowLimitClause(in: buffer, start: start, end: end, grammar: grammar) else { return false }
            offset = start
            return true
        }
        return offset
    }

    // The statement's own sort as a UTF-16 range: its last top-level ORDER BY up to the clause after it, or, with
    // none, an empty range before its row limit or lock, or at its end. Inside the sort list a word starts the next
    // clause only after a whole sort term, as MySQL sorts `ORDER BY offset DESC` by a column of that name.
    public static func sortClauseRange(_ sql: String, grammar: SQLLexicalGrammar) -> NSRange {
        let buffer = sql as NSString
        let length = buffer.length
        var sortStart: Int?
        var sortEnd: Int?
        var rowLimit: Int?
        var termComplete = false
        var parenDepth = 0
        var i = 0
        while i < length {
            if let span = SQLNonCodeSpan.span(at: i, in: buffer, grammar: grammar) {
                if parenDepth == 0, !span.kind.isComment { termComplete = true }
                i = max(span.end, i + 1)
                continue
            }
            let ch = buffer.character(at: i)
            if ch == openParen {
                parenDepth += 1
            } else if ch == closeParen {
                parenDepth -= 1
                if parenDepth == 0 { termComplete = true }
            } else if parenDepth == 0, !isSpace(ch) {
                if SqlDollarQuote.isIdentifierStart(ch),
                   i == 0 || !SqlDollarQuote.isIdentifierContinuation(buffer.character(at: i - 1)) {
                    var end = i + 1
                    while end < length, SqlDollarQuote.isIdentifierPart(buffer.character(at: end)) { end += 1 }
                    if let sortBody = orderByEnd(in: buffer, start: i, end: end, grammar: grammar) {
                        sortStart = i
                        sortEnd = nil
                        termComplete = false
                        i = sortBody
                        continue
                    }
                    // A sort or limit before a set operator is its branch's, as ClickHouse allows without parentheses.
                    if termComplete, setOperators.contains(where: { matchesKeyword($0, in: buffer, start: i, end: end) }) {
                        sortStart = nil
                        sortEnd = nil
                        rowLimit = nil
                        termComplete = false
                        i = end
                        continue
                    }
                    let startsClause = startsRowLimitClause(in: buffer, start: i, end: end, grammar: grammar)
                        || startsLockingClause(in: buffer, start: i, end: end, grammar: grammar)
                    if sortStart != nil {
                        if sortEnd == nil, startsClause || (termComplete && followsSort(in: buffer, start: i, end: end)) {
                            sortEnd = i
                        }
                    } else if rowLimit == nil, startsClause {
                        rowLimit = i
                    }
                    termComplete = !takesOperand(in: buffer, start: i, end: end)
                    i = end
                    continue
                }
                termComplete = SqlDollarQuote.isIdentifierPart(ch)
            }
            i += 1
        }
        if let sortStart {
            return NSRange(location: sortStart, length: (sortEnd ?? length) - sortStart)
        }
        return NSRange(location: rowLimit ?? length, length: 0)
    }

    // Past `ORDER BY` or Oracle's `ORDER SIBLINGS BY`, nil for any other word.
    private static func orderByEnd(in buffer: NSString, start: Int, end: Int, grammar: SQLLexicalGrammar) -> Int? {
        guard matchesKeyword("ORDER", in: buffer, start: start, end: end) else { return nil }
        var (wordStart, wordEnd) = nextWordRange(in: buffer, from: end, grammar: grammar)
        if matchesKeyword("SIBLINGS", in: buffer, start: wordStart, end: wordEnd) {
            (wordStart, wordEnd) = nextWordRange(in: buffer, from: wordEnd, grammar: grammar)
        }
        return matchesKeyword("BY", in: buffer, start: wordStart, end: wordEnd) ? wordEnd : nil
    }

    // A lock or a clause that ends a statement, told by the words after it, so a column named `lock` or `option`
    // is never one: `FOR UPDATE`, `FOR SHARE`, `FOR NO KEY UPDATE`, `FOR KEY SHARE`, T-SQL's `FOR XML`, `FOR JSON` and
    // `FOR BROWSE` (not `FOR SYSTEM_TIME`, which belongs to the table), MySQL's `LOCK IN SHARE MODE`, and T-SQL's
    // `OPTION (...)` only where it ends the statement and opens with a query hint, so a CTE, a function or an alias
    // column list named `option` is never one. MySQL's `INTO OUTFILE` can come before FROM, so it counts only after a
    // sort.
    private static func startsLockingClause(in buffer: NSString, start: Int, end: Int, grammar: SQLLexicalGrammar) -> Bool {
        let (nextStart, nextEnd) = nextWordRange(in: buffer, from: end, grammar: grammar)
        func next(_ words: String...) -> Bool {
            words.contains { matchesKeyword($0, in: buffer, start: nextStart, end: nextEnd) }
        }
        if matchesKeyword("FOR", in: buffer, start: start, end: end) {
            return next("UPDATE", "SHARE", "NO", "KEY", "XML", "JSON", "BROWSE")
        }
        if matchesKeyword("LOCK", in: buffer, start: start, end: end) {
            guard next("IN") else { return false }
            let (shareStart, shareEnd) = nextWordRange(in: buffer, from: nextEnd, grammar: grammar)
            return matchesKeyword("SHARE", in: buffer, start: shareStart, end: shareEnd)
        }
        if matchesKeyword("OPTION", in: buffer, start: start, end: end) {
            let index = nextCodeIndex(in: buffer, from: end, grammar: grammar)
            guard index < buffer.length, buffer.character(at: index) == openParen,
                  let close = matchingParen(in: buffer, from: index, grammar: grammar) else { return false }
            let (hintStart, hintEnd) = nextWordRange(in: buffer, from: index + 1, grammar: grammar)
            let (secondStart, secondEnd) = nextWordRange(in: buffer, from: hintEnd, grammar: grammar)
            // Every `<word> PLAN` is a plan hint; a column list never holds two bare words in a row.
            guard queryHints.contains(where: { matchesKeyword($0, in: buffer, start: hintStart, end: hintEnd) })
                || matchesKeyword("PLAN", in: buffer, start: secondStart, end: secondEnd) else {
                return false
            }
            let rest = nextCodeIndex(in: buffer, from: close + 1, grammar: grammar)
            return rest >= buffer.length || buffer.character(at: rest) == semicolon
        }
        return false
    }

    private static func matchingParen(in buffer: NSString, from open: Int, grammar: SQLLexicalGrammar) -> Int? {
        var depth = 0
        var i = open
        while i < buffer.length {
            if let span = SQLNonCodeSpan.span(at: i, in: buffer, grammar: grammar) {
                i = max(span.end, i + 1)
                continue
            }
            let ch = buffer.character(at: i)
            if ch == openParen {
                depth += 1
            } else if ch == closeParen {
                depth -= 1
                if depth == 0 { return i }
            }
            i += 1
        }
        return nil
    }

    // `FETCH ... WITH TIES` or T-SQL's `TOP n WITH TIES`, which need the sort they tie on. A statement's leading WITH
    // starts its CTEs, so a CTE named `ties` is never one.
    public static func limitsWithTies(_ sql: String, grammar: SQLLexicalGrammar) -> Bool {
        let buffer = sql as NSString
        let length = buffer.length
        var parenDepth = 0
        var isFirstWord = true
        var i = 0
        while i < length {
            if let span = SQLNonCodeSpan.span(at: i, in: buffer, grammar: grammar) {
                if !span.kind.isComment { isFirstWord = false }
                i = max(span.end, i + 1)
                continue
            }
            let ch = buffer.character(at: i)
            if ch == openParen {
                parenDepth += 1
            } else if ch == closeParen {
                parenDepth -= 1
            } else if parenDepth == 0, SqlDollarQuote.isIdentifierStart(ch),
                      i == 0 || !SqlDollarQuote.isIdentifierContinuation(buffer.character(at: i - 1)) {
                var end = i + 1
                while end < length, SqlDollarQuote.isIdentifierPart(buffer.character(at: end)) { end += 1 }
                if !isFirstWord, matchesKeyword("WITH", in: buffer, start: i, end: end) {
                    let (tiesStart, tiesEnd) = nextWordRange(in: buffer, from: end, grammar: grammar)
                    if matchesKeyword("TIES", in: buffer, start: tiesStart, end: tiesEnd) { return true }
                }
                isFirstWord = false
                i = end
                continue
            }
            if !isSpace(ch) { isFirstWord = false }
            i += 1
        }
        return false
    }

    // A row limit, a lock, MySQL's INTO, T-SQL's OPTION or FOR, or ClickHouse's SETTINGS or FORMAT.
    private static func followsSort(in buffer: NSString, start: Int, end: Int) -> Bool {
        clausesAfterSort.contains { matchesKeyword($0, in: buffer, start: start, end: end) }
    }

    private static let setOperators = ["UNION", "INTERSECT", "EXCEPT", "MINUS"]
    private static let clausesAfterSort = ["LIMIT", "OFFSET", "FETCH", "FOR", "LOCK", "INTO", "OPTION", "SETTINGS", "FORMAT"]

    // A word after which a sort term is still unfinished, as `CASE WHEN a THEN limit END` sorts by a column.
    private static func takesOperand(in buffer: NSString, start: Int, end: Int) -> Bool {
        operandWords.contains { matchesKeyword($0, in: buffer, start: start, end: end) }
    }

    private static let operandWords = [
        "BY", "AND", "OR", "NOT", "IS", "IN", "LIKE", "ILIKE", "BETWEEN", "CASE", "WHEN", "THEN", "ELSE",
        "COLLATE", "USING", "ESCAPE", "DIV", "MOD", "XOR", "SIMILAR", "TO", "REGEXP", "RLIKE", "GLOB", "MATCH",
        "ANY", "ALL", "SOME", "EXISTS", "FROM", "AT", "ZONE", "BINARY", "INTERVAL", "OVERLAPS"
    ]

    // Whether a `--` comment runs to the end of `sql`, so a clause added after it needs a line of its own.
    public static func endsInLineComment(_ sql: String, grammar: SQLLexicalGrammar) -> Bool {
        let buffer = sql as NSString
        var endsInComment = false
        var i = 0
        while i < buffer.length {
            if let span = SQLNonCodeSpan.span(at: i, in: buffer, grammar: grammar) {
                endsInComment = span.kind == .lineComment && span.end >= buffer.length
                i = max(span.end, i + 1)
            } else {
                endsInComment = false
                i += 1
            }
        }
        return endsInComment
    }

    /// Whether a compound term after the first is a bare `VALUES` list, as in `SELECT 1 UNION ALL VALUES (2)`. SQLite
    /// rejects a LIMIT after such a term, so a caller appending one leaves the statement as it is.
    public static func hasCompoundValuesTerm(_ sql: String, grammar: SQLLexicalGrammar) -> Bool {
        var found = false
        var isFirstWord = true
        forEachTopLevelIdentifier(in: sql, grammar: grammar) { buffer, start, end in
            defer { isFirstWord = false }
            guard !isFirstWord, matchesKeyword("VALUES", in: buffer, start: start, end: end) else { return false }
            found = true
            return true
        }
        return found
    }

    /// The one statement of `query`, past its terminator and any comment after it, when a trailing `LIMIT` is valid
    /// on it: a SELECT, or a WITH list whose statement is a SELECT, with no compound term that is a bare VALUES list,
    /// which SQLite takes no LIMIT after. Nil for several statements: a limit appended to the last would bound the
    /// wrong one.
    public static func boundableRead(_ query: String, grammar: SQLLexicalGrammar) -> String? {
        let statements = SQLStatementScanner.allStatements(in: query, grammar: grammar)
        guard statements.count == 1, let statement = statements.first,
              let keyword = leadingKeyword(statement, grammar: grammar)
        else { return nil }
        switch keyword {
        case "SELECT":
            return hasCompoundValuesTerm(statement, grammar: grammar) ? nil : statement
        case "WITH":
            guard let reading = SQLCommonTableExpressions.read(statement, grammar: grammar) else { return nil }
            let main = (statement as NSString).substring(from: reading.mainStatement)
            guard leadingKeyword(main, grammar: grammar) == "SELECT",
                  !hasCompoundValuesTerm(main, grammar: grammar)
            else { return nil }
            return statement
        default:
            return nil
        }
    }

    /// The text to send for a read a client trims to `rowCap`, for a server that answers with the whole result. It
    /// reads one row past the cap, which tells a trimmed result from a complete one. A statement with a limit of its
    /// own goes as written, and nil means the statement cannot be bounded this way.
    public static func boundedRead(_ query: String, rowCap: Int, grammar: SQLLexicalGrammar) -> String? {
        guard rowCap > 0, let statement = boundableRead(query, grammar: grammar) else { return nil }
        guard !hasExplicitRowLimit(statement, countsTop: false, grammar: grammar) else { return query }
        return appendingLimit(rowCap + 1, to: statement)
    }

    /// The statement with `LIMIT limit` after it, for a caller that has checked it states no limit of its own.
    public static func appendingLimit(_ limit: Int, to sql: String) -> String {
        "\(clauseHost(sql))\nLIMIT \(limit)"
    }

    /// The statement with the ANSI `FETCH FIRST limit ROWS ONLY` after it.
    public static func appendingFetchFirst(_ limit: Int, to sql: String) -> String {
        "\(clauseHost(sql))\nFETCH FIRST \(limit) ROWS ONLY"
    }

    /// The statement's first word, uppercased, past the blanks and comments `grammar` reads and a leading `(`, so a
    /// caller can tell a `SELECT` or `WITH` from a `VALUES` that refuses an appended LIMIT. Nil when no word starts it.
    public static func leadingKeyword(_ sql: String, grammar: SQLLexicalGrammar) -> String? {
        let keyword = SQLLeadingComments.leadingCodeKeyword(SQLLeadingComments.stripping(sql, grammar: grammar))
        return keyword.isEmpty ? nil : keyword
    }

    // The clause goes on a line of its own, so a trailing `--` comment cannot swallow it. A trailing `;` goes first,
    // or the clause would start a statement of its own.
    private static func clauseHost(_ sql: String) -> String {
        var statement = StatementBlank.trimming(sql)
        while statement.hasSuffix(";") {
            statement = StatementBlank.trimming(String(statement.dropLast()))
        }
        return statement
    }

    /// `OFFSET` is non-reserved in MySQL and MariaDB, so `SELECT offset, name FROM events` reaches
    /// here as a column name. What separates the clause from the identifier is what follows it: a
    /// row count, a placeholder, or `FIRST`/`NEXT` for the ANSI `FETCH` form.
    private static func startsRowLimitClause(
        in buffer: NSString,
        start: Int,
        end: Int,
        grammar: SQLLexicalGrammar
    ) -> Bool {
        if matchesKeyword("FETCH", in: buffer, start: start, end: end) {
            let (wordStart, wordEnd) = nextWordRange(in: buffer, from: end, grammar: grammar)
            return matchesKeyword("FIRST", in: buffer, start: wordStart, end: wordEnd)
                || matchesKeyword("NEXT", in: buffer, start: wordStart, end: wordEnd)
        }
        guard matchesKeyword("LIMIT", in: buffer, start: start, end: end)
            || matchesKeyword("OFFSET", in: buffer, start: start, end: end)
        else {
            return false
        }
        let index = nextCodeIndex(in: buffer, from: end, grammar: grammar)
        guard index < buffer.length else { return false }
        let next = buffer.character(at: index)
        if next >= zero, next <= nine { return true }
        if next == question || next == colon || next == dollar || next == at { return true }
        let (wordStart, wordEnd) = nextWordRange(in: buffer, from: end, grammar: grammar)
        return matchesKeyword("ALL", in: buffer, start: wordStart, end: wordEnd)
    }

    private static func nextWordRange(in buffer: NSString, from index: Int, grammar: SQLLexicalGrammar) -> (Int, Int) {
        let start = nextCodeIndex(in: buffer, from: index, grammar: grammar)
        var end = start
        while end < buffer.length, SqlDollarQuote.isIdentifierPart(buffer.character(at: end)) { end += 1 }
        return (start, end)
    }

    // Past blanks and the comments `grammar` reads, so `FETCH /* page */ FIRST 10 ROWS ONLY` is still a clause.
    private static func nextCodeIndex(in buffer: NSString, from index: Int, grammar: SQLLexicalGrammar) -> Int {
        var index = index
        while index < buffer.length {
            if isSpace(buffer.character(at: index)) {
                index += 1
            } else if let span = SQLNonCodeSpan.span(at: index, in: buffer, grammar: grammar), span.kind.isComment {
                index = max(span.end, index + 1)
            } else {
                break
            }
        }
        return index
    }

    private static func isSpace(_ ch: UInt16) -> Bool {
        ch == 0x20 || ch == 0x09 || ch == 0x0A || ch == 0x0D
    }

    /// Walks `sql` and reports every identifier that sits outside a string, comment or dollar quote
    /// and at paren depth zero. The visitor returns true to stop the walk.
    private static func forEachTopLevelIdentifier(
        in sql: String,
        grammar: SQLLexicalGrammar,
        visit: (NSString, Int, Int) -> Bool
    ) {
        let buffer = sql as NSString
        let length = buffer.length
        guard length > 0 else { return }

        var parenDepth = 0
        var i = 0

        while i < length {
            let ch = buffer.character(at: i)

            if let span = SQLNonCodeSpan.span(at: i, in: buffer, grammar: grammar) {
                i = max(span.end, i + 1)
                continue
            }

            if ch == openParen {
                parenDepth += 1
                i += 1
                continue
            }

            if ch == closeParen {
                parenDepth -= 1
                i += 1
                continue
            }

            if SqlDollarQuote.isIdentifierStart(ch),
               i == 0 || !SqlDollarQuote.isIdentifierContinuation(buffer.character(at: i - 1)) {
                var end = i + 1
                while end < length, SqlDollarQuote.isIdentifierPart(buffer.character(at: end)) { end += 1 }
                if parenDepth == 0, visit(buffer, i, end) {
                    return
                }
                i = end
                continue
            }

            i += 1
        }
    }

    private static func isLimitingKeyword(
        in buffer: NSString,
        start: Int,
        end: Int,
        countsTop: Bool,
        grammar: SQLLexicalGrammar
    ) -> Bool {
        if matchesKeyword("LIMIT", in: buffer, start: start, end: end) {
            return true
        }
        // SQLite does not reserve FETCH, so `SELECT * FROM fetch` names a table; only FETCH FIRST or NEXT limits rows.
        if matchesKeyword("FETCH", in: buffer, start: start, end: end) {
            return startsRowLimitClause(in: buffer, start: start, end: end, grammar: grammar)
        }
        return countsTop && matchesKeyword("TOP", in: buffer, start: start, end: end)
    }

    private static func matchesKeyword(_ keyword: String, in buffer: NSString, start: Int, end: Int) -> Bool {
        let keywordBuffer = keyword as NSString
        guard end - start == keywordBuffer.length else { return false }
        for offset in 0..<keywordBuffer.length
        where uppercased(buffer.character(at: start + offset)) != keywordBuffer.character(at: offset) {
            return false
        }
        return true
    }

    private static func uppercased(_ ch: UInt16) -> UInt16 {
        (ch >= 0x61 && ch <= 0x7A) ? ch - 0x20 : ch
    }

    private static let zero = UInt16(UnicodeScalar("0").value)
    private static let nine = UInt16(UnicodeScalar("9").value)
    private static let question = UInt16(UnicodeScalar("?").value)
    private static let colon = UInt16(UnicodeScalar(":").value)
    private static let at = UInt16(UnicodeScalar("@").value)
    private static let dollar = UInt16(UnicodeScalar("$").value)
    private static let openParen = UInt16(UnicodeScalar("(").value)
    private static let closeParen = UInt16(UnicodeScalar(")").value)
    private static let semicolon = UInt16(UnicodeScalar(";").value)

    // The first word of each T-SQL query hint, from the OPTION clause reference.
    private static let queryHints = [
        "HASH", "ORDER", "CONCAT", "MERGE", "LOOP", "EXPAND", "FAST", "FORCE", "DISABLE", "DISABLE_OPTIMIZED_PLAN_FORCING",
        "IGNORE_NONCLUSTERED_COLUMNSTORE_INDEX", "MAX_GRANT_PERCENT", "MIN_GRANT_PERCENT", "MAXDOP", "MAXRECURSION",
        "NO_PERFORMANCE_SPOOL", "OPTIMIZE", "PARAMETERIZATION", "QUERYTRACEON", "RECOMPILE", "USE", "TABLE", "LABEL"
    ]
}
