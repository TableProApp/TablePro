import Foundation

// Swift's String equality takes two spellings of é as one, and a volume that keeps them apart can hold two files under
// them, so a stored path compares by its bytes, as the core compares it.
public enum StoredFilePath {
    public static func sameText(_ lhs: String?, _ rhs: String?) -> Bool {
        guard let lhs, let rhs else { return lhs == nil && rhs == nil }
        return lhs.utf8.elementsEqual(rhs.utf8)
    }

    // The values of a connection's fields, where a file and the access given to it are kept.
    public static func sameText(_ lhs: [String: String], _ rhs: [String: String]) -> Bool {
        lhs.count == rhs.count && lhs.allSatisfy { key, value in sameText(value, rhs[key]) }
    }

    // The files a connection names in its tunnel and TLS settings, in one order on both sides.
    public static func sameText(_ lhs: [String?], _ rhs: [String?]) -> Bool {
        lhs.count == rhs.count && zip(lhs, rhs).allSatisfy { sameText($0, $1) }
    }

    // Two paths name one file when their bytes match once the system's /private alias is taken off. A relative path is
    // no file at all.
    public static func namesSameFile(_ path: String, _ other: String) -> Bool {
        guard let path = withoutPrivateAlias(path), let other = withoutPrivateAlias(other) else { return false }
        return path.elementsEqual(other)
    }

    private static func withoutPrivateAlias(_ path: String) -> Substring.UTF8View? {
        let bytes = path.utf8
        guard bytes.first == UInt8(ascii: "/") else { return nil }
        for aliased in ["/private/var", "/private/tmp"] {
            let rest = bytes.dropFirst(aliased.utf8.count)
            if bytes.starts(with: aliased.utf8), rest.isEmpty || rest.first == UInt8(ascii: "/") {
                return bytes.dropFirst("/private".utf8.count)
            }
        }
        return bytes[...]
    }
}
