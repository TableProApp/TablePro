import Foundation

/// Names read from the server, each kept once by its bytes.
///
/// Redis tells keys and field names apart by their bytes, and Swift's String equates the NFC and NFD spellings of a
/// name, so a Set<String> would merge two keys the server keeps apart.
nonisolated public struct RedisNameSet: Sendable {
    private var members: Set<Data> = []

    public init() {}

    public var count: Int { members.count }

    /// Whether the name was new to the set.
    @discardableResult
    public mutating func insert(_ name: String) -> Bool {
        members.insert(Data(name.utf8)).inserted
    }
}
