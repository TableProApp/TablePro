import Foundation
import TableProModels

// What the engine calls the things its Objects list holds.
nonisolated enum DatabaseObjectNoun: Equatable, Sendable {
    case table
    case collection
    case key

    init(type: DatabaseType) {
        switch type {
        case .mongodb: self = .collection
        case .redis: self = .key
        default: self = .table
        }
    }

    var singular: String {
        switch self {
        case .table: String(localized: "Table")
        case .collection: String(localized: "Collection")
        case .key: String(localized: "Key")
        }
    }

    var plural: String {
        switch self {
        case .table: String(localized: "Tables")
        case .collection: String(localized: "Collections")
        case .key: String(localized: "Keys")
        }
    }

    var searchPrompt: String {
        switch self {
        case .table: String(localized: "Search tables")
        case .collection: String(localized: "Search collections")
        case .key: String(localized: "Search keys")
        }
    }

    var openHint: String {
        switch self {
        case .table: String(localized: "Opens table data")
        case .collection: String(localized: "Opens collection data")
        case .key: String(localized: "Opens key data")
        }
    }

    var emptyMessage: String {
        switch self {
        case .table: String(localized: "This table is empty.")
        case .collection: String(localized: "This collection is empty.")
        case .key: String(localized: "This key is empty.")
        }
    }

    var noneTitle: String {
        switch self {
        case .table: String(localized: "No Tables")
        case .collection: String(localized: "No Collections")
        case .key: String(localized: "No Keys")
        }
    }

    var noneInDatabase: String {
        switch self {
        case .table: String(localized: "This database has no tables.")
        case .collection: String(localized: "This database has no collections.")
        case .key: String(localized: "This database has no keys.")
        }
    }

    var noneSelectedTitle: String {
        switch self {
        case .table: String(localized: "No Table Selected")
        case .collection: String(localized: "No Collection Selected")
        case .key: String(localized: "No Key Selected")
        }
    }

    var noneSelectedMessage: String {
        switch self {
        case .table: String(localized: "Pick a table to browse its rows.")
        case .collection: String(localized: "Pick a collection to browse its documents.")
        case .key: String(localized: "Pick a key to see what it holds.")
        }
    }
}
