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
        // Unicode scalars, not characters: a combining mark joins a delimiter into a character that no longer equals it.
        let scalars = Array(trimmed.unicodeScalars)
        guard !isLocalPath(scalars) else { return trimmed }
        // An authority starts the value or follows a `//`, so each URL of a list loses its userinfo.
        var named: [Unicode.Scalar] = []
        for (index, segment) in segments(of: scalars).enumerated() {
            if index > 0 {
                named += ["/", "/"]
            }
            named += withoutUserInfo(segment)
        }
        let end = named.firstIndex { $0 == "?" || $0 == "#" } ?? named.endIndex
        return text(named[..<end])
    }

    // A file engine's database: a path stays as typed, even with a `#` or `@` in its name, while MotherDuck's `md:` and a
    // URL name a server and carry a token in the query.
    public static func shownFile(_ value: String) -> String {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        let remote = trimmed.contains("://") || trimmed.lowercased().hasPrefix("md:")
        return remote ? shown(trimmed) : trimmed
    }

    // From the root, the home folder, a Windows drive or share. `//host` is a URL without its scheme.
    private static func isLocalPath(_ scalars: [Unicode.Scalar]) -> Bool {
        guard let first = scalars.first else { return false }
        if first == "/" { return scalars.count < 2 || scalars[1] != "/" }
        if first == "~" || first == "\\" { return true }
        return scalars.count >= 3 && isASCIILetter(scalars[0]) && scalars[1] == ":" && (scalars[2] == "\\" || scalars[2] == "/")
    }

    private static func segments(of scalars: [Unicode.Scalar]) -> [ArraySlice<Unicode.Scalar>] {
        var segments: [ArraySlice<Unicode.Scalar>] = []
        var start = scalars.startIndex
        var index = scalars.startIndex
        while index < scalars.endIndex {
            if scalars[index] == "/", index + 1 < scalars.endIndex, scalars[index + 1] == "/" {
                segments.append(scalars[start ..< index])
                index += 2
                start = index
            } else {
                index += 1
            }
        }
        segments.append(scalars[start...])
        return segments
    }

    // The userinfo ends at the last `@` before the path, as Foundation and libmongoc read it, so a password with a `\`
    // stays hidden. An `@` after a `?` or `#` sits in the query when the host before it is one a parser dials.
    private static func withoutUserInfo(_ segment: ArraySlice<Unicode.Scalar>) -> [Unicode.Scalar] {
        let region = segment.prefix { $0 != "/" }
        guard let lastAt = region.lastIndex(of: "@") else { return Array(segment) }
        let authority = region.prefix { $0 != "?" && $0 != "#" }
        let at: Int
        if let authorityAt = authority.lastIndex(of: "@") {
            at = authorityAt
        } else if isDialable(authority) {
            return Array(segment)
        } else {
            at = lastAt
        }
        let rest = Array(segment[(at + 1)...])
        // A WHATWG parser ends the host at a `\`, so the host it would dial stays in sight, its own userinfo dropped. One
        // with a port could as well be a user and a password, so it stays hidden.
        let dropped = segment[segment.startIndex ..< at]
        guard let slash = dropped.firstIndex(of: "\\") else { return rest }
        let before = dropped[..<slash]
        let host = before.lastIndex(of: "@").map { before[($0 + 1)...] } ?? before
        guard isDialable(host), !namesPort(host) else { return rest }
        let elided: [Unicode.Scalar] = slash + 1 < dropped.endIndex ? ["\u{2026}"] : []
        return Array(host) + ["\\"] + elided + ["@"] + rest
    }

    // A host, with a port of digits when it names one, as a URL parser takes an authority.
    private static func isDialable(_ authority: ArraySlice<Unicode.Scalar>) -> Bool {
        if authority.first == "[", let close = authority.firstIndex(of: "]") {
            let tail = authority[(close + 1)...]
            return tail.isEmpty || (tail.first == ":" && tail.dropFirst().allSatisfy(isASCIIDigit))
        }
        guard let colon = authority.lastIndex(of: ":") else { return !authority.isEmpty }
        return colon > authority.startIndex && authority[(colon + 1)...].allSatisfy(isASCIIDigit)
    }

    private static func namesPort(_ authority: ArraySlice<Unicode.Scalar>) -> Bool {
        let afterAddress = authority.first == "[" ? authority.drop { $0 != "]" } : authority
        return afterAddress.contains(":")
    }

    private static func isASCIIDigit(_ scalar: Unicode.Scalar) -> Bool {
        ("0" ... "9").contains(scalar)
    }

    private static func isASCIILetter(_ scalar: Unicode.Scalar) -> Bool {
        ("a" ... "z").contains(scalar) || ("A" ... "Z").contains(scalar)
    }

    private static func text(_ scalars: ArraySlice<Unicode.Scalar>) -> String {
        String(String.UnicodeScalarView(scalars))
    }
}
