import Foundation

// Puts the names in a definition the server stored in the container the dump's own statements name.
nonisolated internal enum SQLExportDefinitionScope {
    // A name stored with the source's database in front makes the dump's CREATE replace the source's own object, whatever
    // database the restore runs in. `inBody` covers the names a table's clauses hold too, such as a foreign key's parent;
    // the rest of any other definition is its author's text.
    internal static func droppingDatabase(
        from definition: String,
        lexis: SQLExportDefinitionLexer.Lexis,
        inBody: Bool
    ) -> String {
        var lexer = SQLExportDefinitionLexer(definition, lexis: lexis)
        guard let header = storedHeader(in: &lexer) else { return definition }
        let headerParts = lexer.parts(of: header)
        guard headerParts.count > 2 else { return definition }
        let database = headerParts.dropLast(2)
        var edits = [(range: header.range, text: lexer.name(headerParts.suffix(2)))]
        while inBody, let token = lexer.next() {
            guard case .name(let name) = token else { continue }
            let parts = lexer.parts(of: name)
            guard parts.count >= headerParts.count, parts.starts(with: database) else { continue }
            edits.append((name.range, lexer.name(parts.dropFirst(database.count))))
        }
        return lexer.applying(edits)
    }

    // DuckDB stores its default schema's definitions with no schema, so they land in whichever one the restore runs in.
    // An index takes no schema of its own and follows the table after its ON.
    internal static func qualifying(_ definition: String, with container: String, inBody: Bool) -> String {
        var lexer = SQLExportDefinitionLexer(definition, lexis: .standard)
        guard let (kind, header) = createdName(in: &lexer) else { return definition }
        var bareNames: [SQLExportDefinitionLexer.Name] = []
        if kind.isWord("INDEX") {
            if let table = name(after: "ON", in: &lexer) { bareNames.append(table) }
        } else {
            bareNames.append(header)
            while inBody, let parent = name(after: "REFERENCES", in: &lexer) {
                bareNames.append(parent)
            }
        }
        return lexer.applying(bareNames.filter { $0.elements.count == 1 }.map { name in
            (range: name.range.lowerBound ..< name.range.lowerBound, text: Array("\(container).".utf8))
        })
    }

    // The first dotted or quoted name of the CREATE, past whatever modifiers the engine puts before it.
    private static func storedHeader(in lexer: inout SQLExportDefinitionLexer) -> SQLExportDefinitionLexer.Name? {
        guard case .name(let create)? = lexer.next(), create.isWord("CREATE") else { return nil }
        while case .name(let name)? = lexer.next(), !name.isWord("AS") {
            if name.elements.count > 1 || name.isQuoted { return name }
        }
        return nil
    }

    private static func createdName(
        in lexer: inout SQLExportDefinitionLexer
    ) -> (kind: SQLExportDefinitionLexer.Name, name: SQLExportDefinitionLexer.Name)? {
        let modifiers = ["OR", "REPLACE", "TEMP", "TEMPORARY", "UNIQUE"]
        let condition = ["IF", "NOT", "EXISTS"]
        guard case .name(let create)? = lexer.next(), create.isWord("CREATE") else { return nil }
        var kind: SQLExportDefinitionLexer.Name?
        while case .name(let name)? = lexer.next() {
            guard let kind else {
                if !modifiers.contains(where: name.isWord) { kind = name }
                continue
            }
            if !condition.contains(where: name.isWord) { return (kind, name) }
        }
        return nil
    }

    private static func name(
        after keyword: String,
        in lexer: inout SQLExportDefinitionLexer
    ) -> SQLExportDefinitionLexer.Name? {
        while let token = lexer.next() {
            guard case .name(let name) = token, name.isWord(keyword) else { continue }
            if case .name(let target)? = lexer.next() { return target }
        }
        return nil
    }
}

// Reads a definition name by name, stepping over its blanks, comments and literals.
nonisolated internal struct SQLExportDefinitionLexer {
    internal enum Lexis {
        case standard
        case snowflake
        case googleSQL
    }

    // Words and quoted names joined by dots, each as it is spelled.
    internal struct Name {
        fileprivate(set) var elements: [ArraySlice<UInt8>]

        var range: Range<Int> { (elements.first?.startIndex ?? 0) ..< (elements.last?.endIndex ?? 0) }
        var isQuoted: Bool { elements[0].first == UInt8(ascii: "\"") || elements[0].first == UInt8(ascii: "`") }

        func isWord(_ word: String) -> Bool {
            elements.count == 1 && String(decoding: elements[0], as: UTF8.self).uppercased() == word
        }
    }

    internal enum Token {
        case name(Name)
        case other
    }

    private let lexis: Lexis
    private let bytes: [UInt8]
    private var index = 0

    internal init(_ text: String, lexis: Lexis) {
        self.lexis = lexis
        bytes = Array(text.utf8)
    }

    internal mutating func next() -> Token? {
        skipBlanks()
        guard index < bytes.count else { return nil }
        guard let first = elementEnd(from: index) else {
            index = literalEnd(from: index) ?? index + 1
            return .other
        }
        var name = Name(elements: [bytes[index ..< first]])
        index = first
        while byte(index) == UInt8(ascii: "."), let end = elementEnd(from: index + 1) {
            name.elements.append(bytes[index + 1 ..< end])
            index = end
        }
        return .name(name)
    }

    // GoogleSQL quotes a whole path at once, and a project's own name can hold dots.
    internal func parts(of name: Name) -> [ArraySlice<UInt8>] {
        guard lexis == .googleSQL else { return name.elements }
        return name.elements.flatMap { element in
            let isQuoted = element.first == UInt8(ascii: "`")
            return (isQuoted ? element.dropFirst().dropLast() : element).split(
                separator: UInt8(ascii: "."), omittingEmptySubsequences: false
            )
        }
    }

    internal func name(_ parts: ArraySlice<ArraySlice<UInt8>>) -> [UInt8] {
        let path = Array(parts.joined(separator: [UInt8(ascii: ".")]))
        guard lexis == .googleSQL else { return path }
        return [UInt8(ascii: "`")] + path + [UInt8(ascii: "`")]
    }

    internal func applying(_ edits: [(range: Range<Int>, text: [UInt8])]) -> String {
        var output: [UInt8] = []
        output.reserveCapacity(bytes.count)
        var copied = 0
        for edit in edits {
            output += bytes[copied ..< edit.range.lowerBound]
            output += edit.text
            copied = edit.range.upperBound
        }
        return String(decoding: output + bytes[copied...], as: UTF8.self)
    }

    private func byte(_ position: Int) -> UInt8? {
        position < bytes.count ? bytes[position] : nil
    }

    private func starts(_ text: StaticString, at position: Int) -> Bool {
        let expected = UnsafeBufferPointer(start: text.utf8Start, count: text.utf8CodeUnitCount)
        return bytes.count - position >= expected.count && bytes[position...].starts(with: expected)
    }

    private func end(of terminator: StaticString, from position: Int) -> Int {
        var position = position
        while position < bytes.count {
            if starts(terminator, at: position) { return position + terminator.utf8CodeUnitCount }
            position += 1
        }
        return bytes.count
    }

    private mutating func skipBlanks() {
        while let current = byte(index) {
            if current <= UInt8(ascii: " ") {
                index += 1
            } else if starts("--", at: index)
                || (lexis == .googleSQL && starts("#", at: index))
                || (lexis == .snowflake && starts("//", at: index)) {
                index = end(of: "\n", from: index)
            } else if starts("/*", at: index) {
                index = end(of: "*/", from: index + 2)
            } else {
                return
            }
        }
    }

    private func elementEnd(from position: Int) -> Int? {
        guard let first = byte(position) else { return nil }
        if first == (lexis == .googleSQL ? UInt8(ascii: "`") : UInt8(ascii: "\"")) {
            return quotedEnd(from: position, delimiter: first, escapesBackslash: lexis == .googleSQL)
        }
        guard first != UInt8(ascii: "$") else { return nil }
        var end = position
        while let current = byte(end), Self.isWordByte(current) { end += 1 }
        return end > position ? end : nil
    }

    private func literalEnd(from position: Int) -> Int? {
        if lexis == .snowflake, starts("$$", at: position) {
            return end(of: "$$", from: position + 2)
        }
        if lexis == .googleSQL {
            if starts("'''", at: position) { return tripleQuotedEnd(of: "'''", from: position + 3) }
            if starts("\"\"\"", at: position) { return tripleQuotedEnd(of: "\"\"\"", from: position + 3) }
        }
        let first = bytes[position]
        guard first == UInt8(ascii: "'") || (lexis == .googleSQL && first == UInt8(ascii: "\"")) else { return nil }
        return quotedEnd(from: position, delimiter: first, escapesBackslash: lexis != .standard)
    }

    private func quotedEnd(from position: Int, delimiter: UInt8, escapesBackslash: Bool) -> Int {
        var position = position + 1
        while let current = byte(position) {
            if escapesBackslash, current == UInt8(ascii: "\\") {
                position += 2
            } else if current != delimiter {
                position += 1
            } else if byte(position + 1) == delimiter {
                position += 2
            } else {
                return position + 1
            }
        }
        return bytes.count
    }

    private func tripleQuotedEnd(of delimiter: StaticString, from position: Int) -> Int {
        var position = position
        while position < bytes.count {
            if bytes[position] == UInt8(ascii: "\\") {
                position += 2
            } else if starts(delimiter, at: position) {
                return position + 3
            } else {
                position += 1
            }
        }
        return bytes.count
    }

    private static func isWordByte(_ byte: UInt8) -> Bool {
        switch byte {
        case UInt8(ascii: "a") ... UInt8(ascii: "z"), UInt8(ascii: "A") ... UInt8(ascii: "Z"),
             UInt8(ascii: "0") ... UInt8(ascii: "9"), UInt8(ascii: "_"), UInt8(ascii: "$"), 0x80...:
            return true
        default:
            return false
        }
    }
}
