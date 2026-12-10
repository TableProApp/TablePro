import Foundation

public enum FilterBarMode: String, CaseIterable, Hashable, Sendable {
    case conditions
    case raw
    case pattern
}

// A key-value store filters by its own key pattern only; an engine with a query language also takes a clause of its own.
public struct FilterBarModes: Equatable, Sendable {
    public let available: [FilterBarMode]

    public init(offersRawClause: Bool, usesKeyPattern: Bool) {
        if usesKeyPattern {
            available = [.pattern]
        } else if offersRawClause {
            available = [.conditions, .raw]
        } else {
            available = [.conditions]
        }
    }

    public var offersSwitch: Bool {
        available.count > 1
    }

    public func resolving(_ mode: FilterBarMode) -> FilterBarMode {
        available.contains(mode) ? mode : available[0]
    }
}
