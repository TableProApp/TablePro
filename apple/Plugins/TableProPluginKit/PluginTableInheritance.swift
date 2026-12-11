import Foundation

// A table's place in table inheritance (PostgreSQL INHERITS). Partitions are not part of it.
public struct PluginTableInheritance: Sendable, Equatable {
    // The parents its CREATE names, so a script creates them first.
    public let parents: [ForeignKeyTopologicalSort.Table]
    // Every table below it, at any depth and in any schema, whose rows a plain read of it returns too.
    public let descendants: [ForeignKeyTopologicalSort.Table]

    public init(parents: [ForeignKeyTopologicalSort.Table] = [], descendants: [ForeignKeyTopologicalSort.Table] = []) {
        self.parents = parents
        self.descendants = descendants
    }
}

// What a read selects from, and the condition it adds, to leave rows out of a plain read of a table.
public struct PluginRowSource: Sendable, Equatable {
    public let from: String
    public let condition: String?

    public init(from: String, condition: String? = nil) {
        self.from = from
        self.condition = condition
    }
}
