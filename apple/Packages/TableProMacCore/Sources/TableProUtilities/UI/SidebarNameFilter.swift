import Foundation
import os

public enum SidebarNameMatchTier: Int, Comparable, Sendable {
    case exact
    case prefix
    case substring
    // The name missed and the object's comment holds the text.
    case comment

    public static func < (lhs: SidebarNameMatchTier, rhs: SidebarNameMatchTier) -> Bool {
        lhs.rawValue < rhs.rawValue
    }
}

// Trimmed and folded once for a whole pass over the names, not once per name.
public struct SidebarNameQuery: Equatable, Sendable {
    public let text: String
    // The query folded to lower-case ASCII bytes, when it is ASCII and the locale folds ASCII letters the way bytes do.
    private let asciiNeedle: [UInt8]?
    // The query as scalars, ASCII folded, when it is Han and ASCII only. Nil for both sends every name to the locale.
    private let hanNeedle: [UInt32]?

    public init(_ query: String) {
        let text = query.trimmingCharacters(in: .whitespaces)
        self.text = text
        let foldsLikeBytes = AsciiFolding.matchesLocale()
        if foldsLikeBytes, text.utf8.allSatisfy({ $0 < 0x80 }) {
            asciiNeedle = text.utf8.map(AsciiFolding.fold)
            hanNeedle = nil
        } else if foldsLikeBytes, text.unicodeScalars.allSatisfy({ $0.value < 0x80 || AsciiFolding.isHan($0.value) }) {
            asciiNeedle = nil
            hanNeedle = text.unicodeScalars.map { AsciiFolding.fold($0.value) }
        } else {
            asciiNeedle = nil
            hanNeedle = nil
        }
    }

    public var isEmpty: Bool {
        text.isEmpty
    }

    public func tier(of candidate: String) -> SidebarNameMatchTier? {
        guard !text.isEmpty else { return .exact }
        if let asciiNeedle, let answer = AsciiFolding.tier(of: candidate, needle: asciiNeedle) {
            return answer.tier
        }
        if let hanNeedle, let answer = AsciiFolding.tier(of: candidate, hanNeedle: hanNeedle) {
            return answer.tier
        }
        let candidateString = candidate as NSString
        let range = candidateString.localizedStandardRange(of: text)
        guard range.location != NSNotFound else { return nil }
        guard range.location == 0 else { return .substring }
        return range.length == candidateString.length ? .exact : .prefix
    }
}

// `localizedStandardRange` costs about ten times a byte search, so text it would search no differently is searched as
// scalars here: ASCII folds case, a Han character matches only itself, and kana, Hangul and CJK punctuation stand in
// as a value no query holds. Any other text takes the locale-aware search.
enum AsciiFolding {
    struct Answer {
        let tier: SidebarNameMatchTier?
    }

    private static let inert: UInt32 = 0x11_0000

    static func fold(_ byte: UInt8) -> UInt8 {
        (byte &- 0x41) < 26 ? byte | 0x20 : byte
    }

    static func fold(_ value: UInt32) -> UInt32 {
        (value &- 0x41) < 26 ? value | 0x20 : value
    }

    static func isHan(_ value: UInt32) -> Bool {
        (0x4E00...0x9FFF).contains(value) || (0x3400...0x4DBF).contains(value)
    }

    // Nil when the text holds a character the locale may fold or skip, so the caller asks the locale.
    static func tier(of candidate: String, needle: [UInt8]) -> Answer? {
        let ascii: Answer?? = candidate.utf8.withContiguousStorageIfAvailable { bytes -> Answer? in
            for byte in bytes where byte >= 0x80 { return nil }
            return search(bytes, needle: needle, fold: fold)
        }
        if case .some(.some(let answer)) = ascii { return answer }
        return scalarTier(of: candidate, needle: needle.map(UInt32.init), keepsHan: false)
    }

    static func tier(of candidate: String, hanNeedle: [UInt32]) -> Answer? {
        scalarTier(of: candidate, needle: hanNeedle, keepsHan: true)
    }

    private static func scalarTier(of candidate: String, needle: [UInt32], keepsHan: Bool) -> Answer? {
        withUnsafeTemporaryAllocation(of: UInt32.self, capacity: candidate.utf8.count) { buffer -> Answer? in
            var count = 0
            for scalar in candidate.unicodeScalars {
                let value = scalar.value
                if value < 0x80 {
                    buffer[count] = fold(value)
                } else if keepsHan, isHan(value) {
                    buffer[count] = value
                } else if isInert(value, beside: keepsHan) {
                    buffer[count] = inert
                } else {
                    return nil
                }
                count += 1
            }
            return search(UnsafeBufferPointer(rebasing: buffer[0..<count]), needle: needle) { $0 }
        }
    }

    // Each one a single UTF-16 unit that `localizedStandardRange` neither folds to ASCII nor skips beside ASCII letters or
    // digits, measured on macOS 26 and 27 in en, zh, ja, ko, vi, fr, de and tr. Left out: every full-width form, U+3000
    // and the quotation marks U+301D-U+301F, which match their ASCII ones beside a digit, Suzhou numerals, and the
    // combining marks U+3099, U+309A and U+302A-U+302F, which it skips. A compatibility ideograph is one only for an
    // ASCII query, since it matches the Han character it stands for.
    private static func isInert(_ value: UInt32, beside han: Bool) -> Bool {
        switch value {
        case 0x4E00...0x9FFF, 0x3400...0x4DBF: return true
        case 0xF900...0xFAFF: return !han
        case 0x3040...0x3098, 0x309B...0x309F, 0x30A0...0x30FF, 0x3100...0x312F, 0xAC00...0xD7A3: return true
        case 0x3001...0x3006, 0x3008...0x301C, 0x3020, 0x3030...0x303F: return true
        default: return false
        }
    }

    private static func search<Element: Equatable>(
        _ haystack: UnsafeBufferPointer<Element>,
        needle: [Element],
        fold: (Element) -> Element
    ) -> Answer {
        let count = needle.count
        guard count <= haystack.count else { return Answer(tier: nil) }
        var start = 0
        search: while start <= haystack.count - count {
            for offset in 0..<count where fold(haystack[start + offset]) != needle[offset] {
                start += 1
                continue search
            }
            guard start == 0 else { return Answer(tier: .substring) }
            return Answer(tier: count == haystack.count ? .exact : .prefix)
        }
        return Answer(tier: nil)
    }

    private static let verdicts = OSAllocatedUnfairLock<[String: Bool]>(initialState: [:])

    // Turkish folds `I` to a dotless `ı`, so there the byte search would match names the locale-aware one does not.
    // Asked of the current locale, the one `localizedStandardRange` searches in, and kept per locale.
    static func matchesLocale(_ locale: Locale = .current) -> Bool {
        let identifier = locale.identifier
        if let known = verdicts.withLock({ $0[identifier] }) { return known }
        let matches = (UInt8(ascii: "A")...UInt8(ascii: "Z")).allSatisfy { upper in
            let lower = String(UnicodeScalar(upper | 0x20))
            return String(UnicodeScalar(upper)).folding(options: .caseInsensitive, locale: locale) == lower
                && lower.folding(options: .caseInsensitive, locale: locale) == lower
        }
        verdicts.withLock { $0[identifier] = matches }
        return matches
    }
}

// Read back exact, prefix, substring, comment: the stable sort by tier, without sorting.
public struct SidebarRankedMatches<Element> {
    private var exact: [Element] = []
    private var prefix: [Element] = []
    private var substring: [Element] = []
    private var comment: [Element] = []

    public init() {}

    public mutating func append(_ element: Element, tier: SidebarNameMatchTier) {
        switch tier {
        case .exact: exact.append(element)
        case .prefix: prefix.append(element)
        case .substring: substring.append(element)
        case .comment: comment.append(element)
        }
    }

    public var elements: [Element] {
        exact + prefix + substring + comment
    }
}

public enum SidebarNameFilter {
    public static func matches(query: String, candidate: String) -> Bool {
        tier(query: query, candidate: candidate) != nil
    }

    public static func tier(query: String, candidate: String) -> SidebarNameMatchTier? {
        SidebarNameQuery(query).tier(of: candidate)
    }

    public static func ranked<Element>(_ items: [Element], query: String, name: (Element) -> String) -> [Element] {
        ranked(items, query: SidebarNameQuery(query), name: name)
    }

    public static func ranked<Element>(
        _ items: [Element],
        query: SidebarNameQuery,
        name: (Element) -> String
    ) -> [Element] {
        guard !query.isEmpty else { return items }
        var matches = SidebarRankedMatches<Element>()
        for item in items {
            guard let tier = query.tier(of: name(item)) else { continue }
            matches.append(item, tier: tier)
        }
        return matches.elements
    }
}
