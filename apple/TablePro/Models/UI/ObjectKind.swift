import Foundation

// One symbol per database object kind, so the sidebar, Open Quickly, completion and the trees draw an object the same way.
enum ObjectKind: CaseIterable, Sendable {
    case table
    case view
    case materializedView
    case foreignTable
    case sequence
    case systemTable
    case procedure
    case function
    case trigger
    case type
    case database
    case schema
    case column
    case savedQuery
    case queryHistory

    init(_ type: TableInfo.TableType) {
        switch type {
        case .table, .partitionedTable: self = .table
        case .view: self = .view
        case .materializedView: self = .materializedView
        case .foreignTable, .externalTable: self = .foreignTable
        case .systemTable: self = .systemTable
        case .sequence: self = .sequence
        }
    }

    // Names every macOS the app runs on knows (SF Symbols 4).
    var symbolName: String {
        switch self {
        case .table: return "tablecells"
        case .view: return "eye"
        case .materializedView: return "square.stack.3d.up"
        case .foreignTable: return "link"
        case .sequence: return "number"
        case .systemTable: return "gearshape"
        case .procedure: return "curlybraces.square"
        case .function: return "function"
        case .trigger: return "bolt"
        case .type: return "cube"
        case .database: return "cylinder"
        case .schema: return "folder"
        case .column: return "rectangle.split.3x1"
        case .savedQuery: return "star"
        case .queryHistory: return "clock.arrow.circlepath"
        }
    }

    var displayName: String {
        switch self {
        case .table: return String(localized: "Table")
        case .view: return String(localized: "View")
        case .materializedView: return String(localized: "Materialized View")
        case .foreignTable: return String(localized: "Foreign Table")
        case .sequence: return String(localized: "Sequence")
        case .systemTable: return String(localized: "System Table")
        case .procedure: return String(localized: "Procedure")
        case .function: return String(localized: "Function")
        case .trigger: return String(localized: "Trigger")
        case .type: return String(localized: "Type")
        case .database: return String(localized: "Database")
        case .schema: return String(localized: "Schema")
        case .column: return String(localized: "Column")
        case .savedQuery: return String(localized: "Saved Query")
        case .queryHistory: return String(localized: "History")
        }
    }
}
