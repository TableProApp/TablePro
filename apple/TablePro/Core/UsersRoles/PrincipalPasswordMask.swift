import Foundation
import TableProPluginKit

struct PrincipalPasswordMask {
    // A server cuts the SQL it quotes (MySQL to 80 characters), so a part this long is masked too.
    private static let shortestPart = 6

    private let spellings: [[Unicode.Scalar]]

    init(changes: [PrincipalChange], statements: [SchemaStatement], masked: [SchemaStatement]) {
        let typed = changes.compactMap(\.typedPassword).map { Array($0.unicodeScalars) }
        // As the driver escaped it, which is how the server quotes it.
        let written = zip(statements, masked).map { Self.difference(of: $0.sql, from: $1.sql) }
        spellings = (typed + written).filter { !$0.isEmpty }
    }

    // `account` is whose statement failed, set only when that statement carries a password.
    func reason(of error: any Error, refusing account: PluginPrincipalRef?) -> String {
        guard let account else { return apply(to: error.localizedDescription) }
        let redact: (String) -> String = { apply(to: Self.cutAtCredentials(in: redactingQuotes(in: $0, except: account))) }
        guard let error = error as? any PluginDriverError else { return redact(error.localizedDescription) }
        return RedactedServerError(
            pluginErrorMessage: redact(error.pluginErrorMessage),
            pluginErrorCode: error.pluginErrorCode,
            pluginSqlState: error.pluginSqlState,
            pluginErrorDetail: error.pluginErrorDetail.map(redact)
        ).localizedDescription
    }

    func apply(to message: String) -> String {
        guard !spellings.isEmpty else { return message }
        let text = Array(message.unicodeScalars)
        let placeholder = Array(PrincipalStatementGenerator.passwordPlaceholder.unicodeScalars)
        var result = String.UnicodeScalarView()
        var index = 0
        while index < text.count {
            // Put there by the quote pass, and `password` is a run of letters many passwords hold.
            if text[index...].starts(with: placeholder) {
                result.append(contentsOf: placeholder)
                index += placeholder.count
                continue
            }
            let length = spellings.map { Self.maskedLength(of: $0, in: text, at: index) }.max() ?? 0
            if length > 0 {
                result.append(contentsOf: placeholder)
                index += length
            } else {
                result.append(text[index])
                index += 1
            }
        }
        return String(result)
    }

    private static func maskedLength(of password: [Unicode.Scalar], in text: [Unicode.Scalar], at index: Int) -> Int {
        guard password.count >= shortestPart else {
            // "a" typed as a password is also a letter of every other word.
            let end = index + password.count
            let standsAlone = text[index...].starts(with: password)
                && (index == 0 || !isWordScalar(text[index - 1]))
                && (end == text.count || !isWordScalar(text[end]))
            return standsAlone ? password.count : 0
        }
        let longest = password.indices.map { start in
            zip(password[start...], text[index...]).prefix { $0.0 == $0.1 }.count
        }.max() ?? 0
        return longest >= shortestPart ? longest : 0
    }

    private static func isWordScalar(_ scalar: Unicode.Scalar) -> Bool {
        scalar.properties.isAlphabetic || scalar.properties.numericType != nil
    }

    private static func difference(of statement: String, from masked: String) -> [Unicode.Scalar] {
        let statement = Array(statement.unicodeScalars)
        let masked = Array(masked.unicodeScalars)
        let prefix = zip(statement, masked).prefix { $0.0 == $0.1 }.count
        let suffix = zip(statement[prefix...].reversed(), masked[prefix...].reversed()).prefix { $0.0 == $0.1 }.count
        return Array(statement[prefix..<(statement.count - suffix)])
    }
}

// MARK: - Quotes

private extension PrincipalPasswordMask {
    // As the drivers write them. A reason in words spells them otherwise: "Your password does not satisfy the policy".
    static let credentialKeywords = ["PASSWORD", "IDENTIFIED"].map { Array($0.unicodeScalars) }

    // SQL the quotes did not cover, an unterminated literal among it, goes from the keyword before the password on.
    static func cutAtCredentials(in message: String) -> String {
        let text = Array(message.unicodeScalars)
        let start = text.indices.first { index in
            (index == 0 || !isWordScalar(text[index - 1])) && credentialKeywords.contains { keyword in
                text[index...].starts(with: keyword)
                    && text[safe: index + keyword.count].map(isWordScalar) != true
            }
        }
        guard let start else { return message }
        let kept = String(String.UnicodeScalarView(text[..<start])).trimmingCharacters(in: .whitespaces)
        let placeholder = PrincipalStatementGenerator.passwordPlaceholder
        return kept.isEmpty ? placeholder : kept + " " + placeholder
    }

    static let plainQuotes: Set<Unicode.Scalar> = ["'", "\"", "`"]
    // Dameng quotes in brackets, and a server set to another language in that language's marks.
    static let pairedQuotes: [Unicode.Scalar: Unicode.Scalar] = [
        "[": "]", "“": "”", "‘": "’", "„": "“", "«": "»", "»": "«", "「": "」"
    ]

    // From the first quote to the last: SQL quoted inside quotes leaves no way to tell which two belong together.
    func redactingQuotes(in message: String, except account: PluginPrincipalRef) -> String {
        let text = Array(message.unicodeScalars)
        let quotes = quoteIndices(in: text, except: account)
        guard let first = quotes.first, let last = quotes.last else { return message }

        let closing = Self.closingQuote(for: text[first])
        let opens = closing != nil && Self.opensQuote(at: first, in: text) && !endsWithPasswordPart(text[..<first])
            && !liesInPasswordEnd(first, before: quotes, in: text)
        // The first quote closes one that was cut off on the left.
        let start = opens ? first : text[..<first].lastIndex(of: "\n").map { $0 + 1 } ?? 0
        let isClosed = (last > first || !opens) && closesQuote(at: last, in: text)
        let end = isClosed ? last + 1 : text.count

        var result = String.UnicodeScalarView(text[..<start])
        if opens { result.append(text[first]) }
        result.append(contentsOf: PrincipalStatementGenerator.passwordPlaceholder.unicodeScalars)
        if opens, let closing { result.append(closing) }
        result.append(contentsOf: text[end...])
        return String(result)
    }

    func quoteIndices(in text: [Unicode.Scalar], except account: PluginPrincipalRef) -> [Int] {
        let names = [account.name, account.host ?? ""]
            .filter { !$0.isEmpty && !isPartOfPassword($0) }
            .map { Array($0.unicodeScalars) }
        var indices: [Int] = []
        var index = 0
        while index < text.count {
            if let name = names.first(where: { Self.isQuoted($0, at: index, in: text) }) {
                index += name.count + 2
            } else {
                if Self.isQuote(at: index, in: text) { indices.append(index) }
                index += 1
            }
        }
        return indices
    }

    func closesQuote(at index: Int, in text: [Unicode.Scalar]) -> Bool {
        let quote = text[index]
        if Self.plainQuotes.contains(quote) {
            if let next = text[safe: index + 1], Self.isLatinWordScalar(next) { return false }
        } else if !Self.pairedQuotes.values.contains(quote) {
            return false
        }
        let rest = String(String.UnicodeScalarView(text[(index + 1)...].prefix { $0 != "\n" }))
        return !isPartOfPassword(rest.trimmingCharacters(in: .whitespaces))
            && !isPartOfPassword(rest.trimmingCharacters(in: .alphanumerics.inverted))
    }

    // The end of a password cut off on the left, as short as the cut left it and with a space typed at its end, makes the
    // quote after it a closing one.
    func endsWithPasswordPart(_ text: ArraySlice<Unicode.Scalar>) -> Bool {
        spellings.contains { spelling in
            spelling.indices.contains { start in
                let part = spelling[start...]
                return part.contains { !$0.properties.isWhitespace } && text.suffix(part.count).elementsEqual(part)
            }
        }
    }

    // A quote the password holds, in the part of it a cut on the left kept: `...A1b2"cd'` ends with the password's
    // `A1b2"cd`, so the `"` opens nothing.
    func liesInPasswordEnd(_ index: Int, before quotes: [Int], in text: [Unicode.Scalar]) -> Bool {
        quotes.contains { quote in
            quote > index && spellings.contains { spelling in
                spelling.indices.contains { start in
                    let part = spelling[start...]
                    let begin = quote - part.count
                    return begin >= 0 && begin <= index && text[begin..<quote].elementsEqual(part)
                }
            }
        }
    }

    func isPartOfPassword(_ text: String) -> Bool {
        !text.isEmpty && spellings.contains {
            String(String.UnicodeScalarView($0)).range(of: text, options: .literal) != nil
        }
    }

    static func closingQuote(for quote: Unicode.Scalar) -> Unicode.Scalar? {
        plainQuotes.contains(quote) ? quote : pairedQuotes[quote]
    }

    static func opensQuote(at index: Int, in text: [Unicode.Scalar]) -> Bool {
        guard plainQuotes.contains(text[index]), index > 0 else { return true }
        return text[index - 1].properties.isWhitespace || text[safe: index + 1].map(isWordScalar) == true
    }

    static func isQuote(at index: Int, in text: [Unicode.Scalar]) -> Bool {
        let scalar = text[index]
        guard plainQuotes.contains(scalar) || pairedQuotes[scalar] != nil || pairedQuotes.values.contains(scalar) else {
            return false
        }
        guard scalar == "'" || scalar == "’", index > 0, let next = text[safe: index + 1] else { return true }
        // A literal's prefix, as in N'…' or E'…', is a letter standing alone.
        if index == 1 || !isWordScalar(text[index - 2]) { return true }
        // The apostrophe of "can't".
        return !(isLatinWordScalar(text[index - 1]) && isLatinWordScalar(next))
    }

    static func isQuoted(_ name: [Unicode.Scalar], at index: Int, in text: [Unicode.Scalar]) -> Bool {
        let end = index + name.count + 1
        guard let closing = closingQuote(for: text[index]), text[safe: end] == closing else { return false }
        return text[(index + 1)..<end].elementsEqual(name) && text[safe: end + 1] != closing
    }

    static func isLatinWordScalar(_ scalar: Unicode.Scalar) -> Bool {
        scalar.isASCII && isWordScalar(scalar)
    }
}

private struct RedactedServerError: PluginDriverError {
    let pluginErrorMessage: String
    let pluginErrorCode: Int?
    let pluginSqlState: String?
    let pluginErrorDetail: String?
}
