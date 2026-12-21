import Foundation
import TableProSQLGrammar

// DM8 calls a function with no arguments by its bare name. Beside a real table the name may be a column, which only
// the catalog can settle, so a name counts here when no table in scope could hold it.
enum DamengBareNameCalls {
    // Measured on DM8 V8: a function created under one of these is refused or never answers the bare word.
    private static let ownWords: Set<String> = [
        "BOTH", "CASE", "CAST", "CONNECT_BY_ISCYCLE", "CONNECT_BY_ISLEAF", "CONNECT_BY_ROOT", "CURDATE", "CURRENT",
        "CURRENT_DATE", "CURRENT_SCHID", "CURRENT_TIME", "CURRENT_TIMESTAMP", "CURRENT_USER", "CURTIME", "DBTIMEZONE",
        "DEFAULT", "END", "FALSE", "FETCH", "FIRST", "GETDATE", "INTERVAL", "KEEP", "LEADING", "LEVEL", "LOCALTIME",
        "LOCALTIMESTAMP", "NEWID", "NEXT", "NOCYCLE", "NOW", "NULL", "OVER", "PARTITION", "PERCENT", "PI", "RAND",
        "RETURNING", "ROW", "ROWID", "ROWNUM", "ROWS", "SELECT", "SESSID", "SESSIONTIMEZONE", "SESSION_USER", "SOME",
        "SYSDATE", "SYSTIMESTAMP", "SYS_GUID", "TRAILING", "TRUE", "UID", "USER", "USING", "WHEN", "WITHIN",
    ]
    // Grammar an expression holds. DM8 runs a function named after one, and unquoted that call is not seen.
    private static let grammarWords: Set<String> = [
        "AT", "DATE", "DAY", "ESCAPE", "FOLLOWING", "HOUR", "LAST", "LIMIT", "LOCAL", "MINUTE", "MONTH", "NULLS",
        "OFFSET", "ONLY", "PRECEDING", "RANGE", "SECOND", "SIBLINGS", "THEN", "TIES", "TIME", "TIMESTAMP", "UNBOUNDED",
        "YEAR", "ZONE",
    ]
    private static let dualColumns: Set<String> = ["DUMMY"]

    private static let doubleQuote = UInt16(UnicodeScalar("\"").value)
    private static let hash = UInt16(UnicodeScalar("#").value)

    static func mayCall(_ query: String, grammar: SQLLexicalGrammar) -> Bool {
        let names = names(in: query as NSString, grammar: grammar)
        let callable = names.unquoted.subtracting(ownWords).subtracting(grammarWords).union(names.quoted)
        guard !callable.isEmpty else { return false }

        let reading = SQLBareNameCalls.read(query, databaseTypeId: "Dameng", readings: .single(grammar))
        let anyName = names.unquoted.union(names.quoted)
        let catalog = SQLCallableCatalog(functions: callable, roots: anyName)
        let columns = reading.tablesToResolve(catalog).map { ($0, isDual($0) ? dualColumns : anyName) }
        return reading.callsFunction(catalog, columns: Dictionary(uniqueKeysWithValues: columns))
    }

    private static func isDual(_ table: SQLTableName) -> Bool {
        table.owner == nil && table.name.uppercased() == "DUAL"
    }

    // Spelled as `SQLBareNameCalls` reads them: unquoted in capitals, quoted as written.
    private static func names(
        in text: NSString,
        grammar: SQLLexicalGrammar
    ) -> (unquoted: Set<String>, quoted: Set<String>) {
        var unquoted: Set<String> = []
        var quoted: Set<String> = []
        var index = 0
        while index < text.length {
            if let span = SQLNonCodeSpan.span(at: index, in: text, grammar: grammar) {
                if span.kind == .quoted, text.character(at: span.start) == doubleQuote {
                    let inner = NSRange(location: span.start + 1, length: max(0, span.contentEnd - span.start - 1))
                    quoted.insert(
                        text.substring(with: inner).replacingOccurrences(of: "\"\"", with: "\"", options: .literal)
                    )
                }
                index = max(span.end, index + 1)
                continue
            }
            let start = index
            while index < text.length, continuesName(text.character(at: index)) { index += 1 }
            guard index > start else {
                index += 1
                continue
            }
            if !isDigit(text.character(at: start)) {
                let word = text.substring(with: NSRange(location: start, length: index - start)).uppercased()
                unquoted.insert(word)
                // Whether `#` continues a name depends on the reading, so both answers are kept.
                if word.contains("#") { unquoted.formUnion(word.split(separator: "#").map(String.init)) }
            }
        }
        return (unquoted, quoted)
    }

    private static func continuesName(_ unit: UInt16) -> Bool {
        unit == hash || SQLFunctionCallScanner.isIdentifierUnit(unit)
    }

    private static func isDigit(_ unit: UInt16) -> Bool {
        (0x30...0x39).contains(unit)
    }
}
