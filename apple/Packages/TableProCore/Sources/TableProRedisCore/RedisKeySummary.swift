import Foundation

nonisolated public enum RedisKeyKind: String, CaseIterable, Sendable {
    case string
    case hash
    case list
    case set
    case zset
    case stream

    public init?(typeName: String) {
        self.init(rawValue: typeName.lowercased())
    }
}

nonisolated public enum RedisKeySummary {
    public static let collectionPreviewLimit = 100
    static let streamPreviewLimit = 5

    public static func lengthCommand(for kind: RedisKeyKind, key: String) -> [String] {
        switch kind {
        case .string:
            return ["STRLEN", key]
        case .hash:
            return ["HLEN", key]
        case .list:
            return ["LLEN", key]
        case .set:
            return ["SCARD", key]
        case .zset:
            return ["ZCARD", key]
        case .stream:
            return ["XLEN", key]
        }
    }

    public static func previewCommand(for kind: RedisKeyKind, key: String, stringByteLimit: Int? = nil) -> [String] {
        switch kind {
        case .string:
            guard let stringByteLimit, stringByteLimit > 0 else { return ["GET", key] }
            return ["GETRANGE", key, "0", String(stringByteLimit - 1)]
        case .hash:
            return ["HSCAN", key, "0", "COUNT", String(collectionPreviewLimit)]
        case .list:
            return ["LRANGE", key, "0", String(collectionPreviewLimit - 1)]
        case .set:
            return ["SSCAN", key, "0", "COUNT", String(collectionPreviewLimit)]
        case .zset:
            return ["ZRANGE", key, "0", String(collectionPreviewLimit - 1), "WITHSCORES"]
        case .stream:
            return ["XREVRANGE", key, "+", "-", "COUNT", String(streamPreviewLimit)]
        }
    }

    public static func jsonObject(flatPairs: [String]) -> String? {
        encodeObject(pairs(from: flatPairs))
    }

    public static func jsonArray(elements: [String]) -> String? {
        encode(elements)
    }

    public static func jsonScorePairs(flatPairs: [String]) -> String? {
        encode(pairs(from: flatPairs).map { [$0.first, $0.second] })
    }

    public static func jsonStreamEntries(_ entries: [(id: String, flatFields: [String])]) -> String? {
        var encoded: [String] = []
        encoded.reserveCapacity(entries.count)
        for entry in entries {
            guard let id = encodeText(entry.id), let fields = encodeObject(pairs(from: entry.flatFields)) else {
                return nil
            }
            encoded.append("[\(id),\(fields)]")
        }
        return "[" + encoded.joined(separator: ",") + "]"
    }

    public static func pairs(from flat: [String]) -> [(first: String, second: String)] {
        var result: [(first: String, second: String)] = []
        result.reserveCapacity(flat.count / 2)
        var index = 0
        while index + 1 < flat.count {
            result.append((first: flat[index], second: flat[index + 1]))
            index += 2
        }
        return result
    }

    // A [String: String] equates the NFC and NFD spellings of a field name, which Redis keeps apart, so the object is
    // written member by member, one per field's bytes, the last value of a repeated field winning as a dictionary's
    // would.
    private static func encodeObject(_ members: [(first: String, second: String)]) -> String? {
        var fields: [(name: String, value: String)] = []
        fields.reserveCapacity(members.count)
        var positions: [Data: Int] = [:]
        for member in members {
            let bytes = Data(member.first.utf8)
            if let position = positions[bytes] {
                fields[position].value = member.second
            } else {
                positions[bytes] = fields.count
                fields.append((name: member.first, value: member.second))
            }
        }
        // Two spellings String equates keep the order Redis returned them in.
        let ordered = fields.indices.sorted { lhs, rhs in
            fields[lhs].name != fields[rhs].name ? fields[lhs].name < fields[rhs].name : lhs < rhs
        }.map { fields[$0] }
        var encoded: [String] = []
        encoded.reserveCapacity(ordered.count)
        for field in ordered {
            guard let name = encodeText(field.name), let value = encodeText(field.value) else { return nil }
            encoded.append(name + ":" + value)
        }
        return "{" + encoded.joined(separator: ",") + "}"
    }

    private static func encodeText(_ text: String) -> String? {
        guard let data = try? JSONSerialization.data(
            withJSONObject: text,
            options: [.fragmentsAllowed, .withoutEscapingSlashes]
        ) else {
            return nil
        }
        return RedisWireText.decode(data)
    }

    private static func encode(_ object: Any) -> String? {
        guard JSONSerialization.isValidJSONObject(object) else { return nil }
        guard let data = try? JSONSerialization.data(
            withJSONObject: object,
            options: [.sortedKeys, .withoutEscapingSlashes]
        ) else {
            return nil
        }
        return RedisWireText.decode(data)
    }
}
