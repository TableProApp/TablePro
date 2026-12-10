//
//  ContextItem+Display.swift
//  TablePro
//

import Foundation

extension ContextItem {
    var displayLabel: String {
        switch self {
        case .schema:
            return String(localized: "Schema")
        case .table(_, let name):
            return name
        case .currentQuery:
            return String(localized: "Current Query")
        case .queryResult:
            return String(localized: "Query Results")
        case .savedQuery(_, let name):
            return name.isEmpty ? String(localized: "Saved Query") : name
        case .file(let url):
            return url.lastPathComponent
        case .queryContext(let attachment):
            return attachment.chipLabel
        case .walkthroughStep(let step):
            return String(format: String(localized: "Step %1$d: %2$@"), step.number, step.title)
        }
    }

    var helpText: String? {
        switch self {
        case .queryContext(let attachment): attachment.helpText
        case .walkthroughStep(let step): step.reason.isEmpty ? nil : step.reason
        default: nil
        }
    }

    // What kind of item it is, to tell two items with one name apart.
    var kindName: String {
        switch self {
        case .schema: String(localized: "Schema")
        case .table: String(localized: "Table")
        case .currentQuery: String(localized: "Current Query")
        case .queryResult: String(localized: "Query Results")
        case .savedQuery: String(localized: "Saved Query")
        case .file: String(localized: "File")
        case .queryContext: String(localized: "Table structure")
        case .walkthroughStep: String(localized: "Step")
        }
    }

    var symbolName: String {
        switch self {
        case .schema:
            return "tablecells"
        case .table:
            return "tablecells.badge.ellipsis"
        case .currentQuery:
            return "doc.text"
        case .queryResult:
            return "list.bullet.rectangle"
        case .savedQuery:
            return "star"
        case .file:
            return "doc"
        case .queryContext:
            return "tablecells"
        case .walkthroughStep:
            return "list.number"
        }
    }

    var stableKey: String {
        switch self {
        case .schema(let connectionId):
            return "schema:\(connectionId.uuidString)"
        case .table(let connectionId, let name):
            return "table:\(connectionId.uuidString):\(name)"
        case .currentQuery:
            return "currentQuery"
        case .queryResult:
            return "queryResult"
        case .savedQuery(let id, _):
            return "savedQuery:\(id.uuidString)"
        case .file(let url):
            return "file:\(url.absoluteString)"
        case .queryContext(let attachment):
            return "queryContext:\(attachment.id.uuidString)"
        case .walkthroughStep(let step):
            return "walkthroughStep:\(step.walkthroughId.uuidString):\(step.number)"
        }
    }
}
