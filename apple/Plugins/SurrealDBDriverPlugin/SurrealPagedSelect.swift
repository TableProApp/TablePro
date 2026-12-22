import Foundation

// Text that runs USE statements, then one SELECT. Each run puts the SELECT inside one that takes its leading rows, so a
// limit, order or FETCH of its own holds as written. Any other statement could write, and a second run would repeat it.
struct SurrealPagedSelect {
    private let prefix: String
    private let select: String

    init?(_ text: String) {
        guard let statements = Self.statements(in: text), let last = statements.last, last.keyword == "SELECT",
              statements.dropLast().allSatisfy({ $0.keyword == "USE" }),
              !Self.changesUnderAnOuterSelect(last.text) else { return nil }
        prefix = statements.dropLast().map { $0.text + ";\n" }.joined()
        select = last.text
    }

    // The line break ends a line comment the SELECT may close with.
    func page(limit: Int) -> String {
        prefix + "SELECT * FROM (" + select + "\n) LIMIT \(max(1, limit));"
    }

    // An outer SELECT fetches the records a `SELECT VALUE` returns ids of, reads the one value `ONLY` returns as a
    // target, and selects from a plan an EXPLAIN returns. A comment could hide where VALUE stands, so a SELECT holding
    // one runs whole, and a word inside a string counts too: both only send more text down the whole path.
    private static func changesUnderAnOuterSelect(_ select: String) -> Bool {
        if ["--", "//", "#", "/*"].contains(where: { select.contains($0) }) { return true }
        let words = select.uppercased().split { !isWordScalar($0.unicodeScalars.first ?? " ") }
        return words.dropFirst().first == "VALUE" || words.contains("ONLY") || words.contains("EXPLAIN")
    }

    private struct Statement {
        let text: String
        let keyword: String
    }

    // The statements between top-level semicolons that hold more than space and comments, each with its first word.
    // Nil when a string, identifier, comment or bracket is left open.
    private static func statements(in text: String) -> [Statement]? {
        let scalars = Array(text.unicodeScalars)
        var statements: [Statement] = []
        var start = 0
        var keyword: String?
        var depth = 0
        var index = 0

        func close(at end: Int) {
            guard let keyword else { return }
            let body = String(String.UnicodeScalarView(scalars[start ..< end]))
            statements.append(Statement(text: body, keyword: keyword))
        }

        while index < scalars.count {
            let scalar = scalars[index]
            let next: Unicode.Scalar? = index + 1 < scalars.count ? scalars[index + 1] : nil
            switch scalar {
            case "-" where next == "-", "/" where next == "/", "#":
                while index < scalars.count, scalars[index] != "\n" { index += 1 }
                continue
            case "/" where next == "*":
                guard let end = closingComment(in: scalars, from: index + 2) else { return nil }
                index = end
                continue
            case "'", "\"", "`", "\u{27E8}":
                if keyword == nil { keyword = "" }
                let closer: Unicode.Scalar = scalar == "\u{27E8}" ? "\u{27E9}" : scalar
                guard let end = closingQuote(closer, in: scalars, from: index + 1) else { return nil }
                index = end
                continue
            case ";" where depth == 0:
                close(at: index)
                start = index + 1
                keyword = nil
                index += 1
                continue
            case "(", "[", "{":
                depth += 1
            case ")", "]", "}":
                depth -= 1
                guard depth >= 0 else { return nil }
            default:
                break
            }
            if keyword == nil, !scalar.properties.isWhitespace {
                var end = index
                while end < scalars.count, isWordScalar(scalars[end]) { end += 1 }
                keyword = String(String.UnicodeScalarView(scalars[index ..< end])).uppercased()
                index = max(end, index + 1)
                continue
            }
            index += 1
        }
        guard depth == 0 else { return nil }
        close(at: scalars.count)
        return statements
    }

    // The index just past the `*/` that closes a block comment opened before `from`.
    private static func closingComment(in scalars: [Unicode.Scalar], from: Int) -> Int? {
        var index = from
        while index + 1 < scalars.count {
            if scalars[index] == "*", scalars[index + 1] == "/" { return index + 2 }
            index += 1
        }
        return nil
    }

    // The index just past `closer`, where a backslash escapes the scalar after it.
    private static func closingQuote(_ closer: Unicode.Scalar, in scalars: [Unicode.Scalar], from: Int) -> Int? {
        var index = from
        while index < scalars.count {
            if scalars[index] == "\\" {
                index += 2
                continue
            }
            if scalars[index] == closer { return index + 1 }
            index += 1
        }
        return nil
    }

    private static func isWordScalar(_ scalar: Unicode.Scalar) -> Bool {
        scalar == "_" || CharacterSet.alphanumerics.contains(scalar)
    }
}
