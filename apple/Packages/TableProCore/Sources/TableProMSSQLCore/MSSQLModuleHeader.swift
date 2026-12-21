import Foundation
import TableProSQLGrammar
import TableProSQLQuoting

/// The object name a stored module's `CREATE` header declares.
///
/// SQL Server keeps the batch that created a view, routine or trigger as it was sent, and `sp_rename` renames the
/// object without touching that text. Measured on Azure SQL Edge 15.0: after `sp_rename 'dbo.v_old', 'v_new'` the
/// definition still reads `CREATE VIEW dbo.v_old AS ...`, so the text read back creates the old name. SSMS rewrites
/// the name in the header when it scripts the object, and so does this. The header is found with the shared lexer,
/// because the stored batch keeps its leading comments, and a comment can read `CREATE VIEW` too.
public struct MSSQLModuleHeader: Sendable, Equatable {
    /// Where the whole name sits in the definition, in UTF-16 units, from its first part to its last.
    public var nameRange: NSRange {
        guard let first = partRanges.first, let last = partRanges.last else { return NSRange(location: 0, length: 0) }
        return NSRange(location: first.location, length: NSMaxRange(last) - first.location)
    }

    /// The name's parts without their quotes, the schema first when the header names one.
    public let nameParts: [String]

    /// Where each part sits, quotes included, so a rename replaces the parts and keeps what lies
    /// between them.
    public let partRanges: [NSRange]

    /// The header of `definition`, which must open with `CREATE [OR ALTER] <objectKeyword>` or
    /// `ALTER <objectKeyword>`, or nil when it does not or names its object with more than two parts.
    public static func parse(_ definition: String, objectKeyword: String) -> MSSQLModuleHeader? {
        var cursor = Cursor(text: definition as NSString)
        return parse(&cursor, objectKeywords: [objectKeyword])
    }

    private static func parse(_ cursor: inout Cursor, objectKeywords: [String]) -> MSSQLModuleHeader? {
        cursor.skipTrivia()
        if cursor.keyword("CREATE") {
            cursor.skipTrivia()
            if cursor.keyword("OR") {
                cursor.skipTrivia()
                guard cursor.keyword("ALTER") else { return nil }
                cursor.skipTrivia()
            }
        } else if cursor.keyword("ALTER") {
            cursor.skipTrivia()
        } else {
            return nil
        }
        guard objectKeywords.contains(where: { cursor.keyword($0) }) else { return nil }
        cursor.skipTrivia()
        return name(at: &cursor)
    }

    private static func name(at cursor: inout Cursor) -> MSSQLModuleHeader? {
        var parts: [String] = []
        var ranges: [NSRange] = []
        while true {
            let start = cursor.index
            guard let part = cursor.identifier() else { return nil }
            parts.append(part)
            ranges.append(NSRange(location: start, length: cursor.index - start))
            cursor.skipTrivia()
            guard cursor.consumePeriod() else { break }
            cursor.skipTrivia()
        }
        guard (1...2).contains(parts.count) else { return nil }
        return MSSQLModuleHeader(nameParts: parts, partRanges: ranges)
    }

    // Only a stale part of the name is replaced, so a comment between the parts stays.
    public static func namingObject(
        in definition: String,
        objectKeyword: String,
        schema: String,
        name: String
    ) -> String {
        guard let header = parse(definition, objectKeyword: objectKeyword),
              !(header.nameParts.count == 1 && sameSpelling(header.nameParts[0], name))
        else {
            return definition
        }
        return applying(header.replacements(schema: schema, name: name), to: definition)
    }

    private static let moduleKeywords = ["VIEW", "PROCEDURE", "PROC", "FUNCTION", "TRIGGER"]

    // SQL Server resolves a bare name in a header, and a trigger's bare `ON` target, in the running user's schema.
    public static func qualifyingNames(
        in definition: String,
        schema: String,
        name: String,
        triggerTable: String? = nil
    ) -> String {
        var cursor = Cursor(text: definition as NSString)
        guard let header = parse(&cursor, objectKeywords: moduleKeywords) else { return definition }
        var replacements = header.replacements(schema: schema, name: name)
        if let triggerTable, let target = triggerTarget(at: &cursor) {
            replacements += target.replacements(schema: schema, name: triggerTable)
        }
        return applying(replacements, to: definition)
    }

    // Nil for `ON DATABASE` and `ON ALL SERVER`: both words are reserved, so a table of that name is written quoted.
    private static func triggerTarget(at cursor: inout Cursor) -> MSSQLModuleHeader? {
        guard cursor.keyword("ON") else { return nil }
        cursor.skipTrivia()
        let start = cursor.index
        if cursor.keyword("DATABASE") || cursor.keyword("ALL") { return nil }
        cursor.index = start
        return name(at: &cursor)
    }

    private struct Replacement {
        let range: NSRange
        let text: String
    }

    private func replacements(schema: String, name: String) -> [Replacement] {
        let bracketedName = SQLQuoting.identifier(name, quote: .bracket)
        let bracketedSchema = SQLQuoting.identifier(schema, quote: .bracket)
        guard nameParts.count == 2 else {
            return partRanges.prefix(1).map { Replacement(range: $0, text: "\(bracketedSchema).\(bracketedName)") }
        }
        var stale: [Replacement] = []
        if !Self.sameSpelling(nameParts[0], schema) { stale.append(Replacement(range: partRanges[0], text: bracketedSchema)) }
        if !Self.sameSpelling(nameParts[1], name) { stale.append(Replacement(range: partRanges[1], text: bracketedName)) }
        return stale
    }

    // String's == takes a composed and a decomposed name for one, and a binary collation keeps them apart.
    private static func sameSpelling(_ lhs: String, _ rhs: String) -> Bool {
        lhs.utf16.elementsEqual(rhs.utf16)
    }

    private static func applying(_ replacements: [Replacement], to definition: String) -> String {
        replacements.sorted { $0.range.location > $1.range.location }.reduce(definition) { text, replacement in
            (text as NSString).replacingCharacters(in: replacement.range, with: replacement.text)
        }
    }
}

private struct Cursor {
    private static let period = UInt16(UnicodeScalar(".").value)
    private static let openBracket = UInt16(UnicodeScalar("[").value)
    private static let identifierSymbols: Set<UInt16> = Set("_@#$".utf16)

    let text: NSString
    let length: Int
    var index = 0

    init(text: NSString) {
        self.text = text
        self.length = text.length
    }

    mutating func skipTrivia() {
        while index < length {
            if SqlLexer.isWhitespace(text.character(at: index)) {
                index += 1
                continue
            }
            guard let span = SQLNonCodeSpan.span(at: index, in: text, grammar: SQLLexicalProfile.sqlServer),
                  span.kind.isComment
            else { return }
            index = max(span.end, index + 1)
        }
    }

    mutating func keyword(_ expected: String) -> Bool {
        let start = index
        guard let word = word(), word.caseInsensitiveCompare(expected) == .orderedSame else {
            index = start
            return false
        }
        return true
    }

    mutating func consumePeriod() -> Bool {
        guard index < length, text.character(at: index) == Self.period else { return false }
        index += 1
        return true
    }

    /// One part of a name: `[a]]b]`, `"a""b"` or a regular identifier.
    mutating func identifier() -> String? {
        guard index < length else { return nil }
        let opener = text.character(at: index)
        guard opener == Self.openBracket || opener == SqlLexer.doubleQuote else { return word() }
        guard let span = SQLNonCodeSpan.span(at: index, in: text, grammar: SQLLexicalProfile.sqlServer),
              span.kind == .quoted, span.isTerminated
        else { return nil }
        let body = text.substring(with: NSRange(location: span.start + 1, length: span.contentEnd - span.start - 1))
        index = span.end
        return opener == Self.openBracket
            ? body.replacingOccurrences(of: "]]", with: "]", options: .literal)
            : body.replacingOccurrences(of: "\"\"", with: "\"", options: .literal)
    }

    private mutating func word() -> String? {
        let start = index
        while index < length, isIdentifierUnit(text.character(at: index)) {
            index += 1
        }
        guard index > start else { return nil }
        return text.substring(with: NSRange(location: start, length: index - start))
    }

    private func isIdentifierUnit(_ unit: UInt16) -> Bool {
        SQLNonCodeSpan.isWordUnit(unit) || Self.identifierSymbols.contains(unit)
    }
}
