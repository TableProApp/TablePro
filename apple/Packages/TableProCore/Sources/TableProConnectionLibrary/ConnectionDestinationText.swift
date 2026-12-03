//
//  ConnectionDestinationText.swift
//  TableProConnectionLibrary
//

import Foundation

// A destination as a consent prompt or a review names it: scheme, host, port and path. The userinfo, query and fragment
// stay off screen, since a URL carries a password or token there. A path on this device stays as typed. Only the words
// change: an approval still binds to the whole value.
public enum ConnectionDestinationText {
    public static func shown(_ value: String) -> String {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !isLocalPath(trimmed) else { return trimmed }
        // An authority starts the value or follows a `//`, so each URL of a list loses its userinfo.
        let named = trimmed.components(separatedBy: "//").map(withoutUserInfo).joined(separator: "//")
        return String(named.prefix { $0 != "?" && $0 != "#" })
    }

    // From the root, the home folder, a Windows drive or share. `//host` is a URL without its scheme.
    static func isLocalPath(_ text: String) -> Bool {
        if text.hasPrefix("/") { return !text.hasPrefix("//") }
        if text.hasPrefix("~") || text.hasPrefix("\\") { return true }
        let head = Array(text.prefix(3))
        return head.count == 3 && head[0].isASCII && head[0].isLetter && head[1] == ":" && (head[2] == "\\" || head[2] == "/")
    }

    // The authority ends at a `/`, or a `\` as WHATWG reads one, and its userinfo at the last `@` before the query.
    private static func withoutUserInfo(_ segment: String) -> String {
        let region = segment.prefix { $0 != "/" && $0 != "\\" }
        guard let lastAt = region.lastIndex(of: "@") else { return segment }
        let authority = region.prefix { $0 != "?" && $0 != "#" }
        let end: String.Index
        if let at = authority.lastIndex(of: "@") {
            end = at
        } else if isDialable(authority) {
            // The `@` is in the query, so the host before it is the one a parser dials, not a name after it.
            return segment
        } else {
            // A password with a bare `?` or `#` leaves no host before it, so nothing before the last `@` shows.
            end = lastAt
        }
        return String(segment[segment.index(after: end)...])
    }

    // A host, with a port of digits when it names one, as a URL parser takes an authority.
    private static func isDialable(_ authority: Substring) -> Bool {
        if authority.hasPrefix("["), let close = authority.firstIndex(of: "]") {
            let tail = authority[authority.index(after: close)...]
            return tail.isEmpty || (tail.hasPrefix(":") && tail.dropFirst().allSatisfy(\.isASCIIDigit))
        }
        guard let colon = authority.lastIndex(of: ":") else { return !authority.isEmpty }
        return !authority[..<colon].isEmpty && authority[authority.index(after: colon)...].allSatisfy(\.isASCIIDigit)
    }
}

private extension Character {
    var isASCIIDigit: Bool {
        isASCII && isNumber
    }
}
