//
//  StructureSection.swift
//  TablePro
//

import Foundation

// The kinds of definition a table's structure stages edits for. Read-only panes are StructurePane.
enum StructureSection: String, CaseIterable, Hashable {
    case columns
    case indexes
    case foreignKeys
    case checkConstraints

    var displayName: String {
        switch self {
        case .columns: String(localized: "Columns")
        case .indexes: String(localized: "Indexes")
        case .foreignKeys: String(localized: "Foreign Keys")
        case .checkConstraints: String(localized: "Check Constraints")
        }
    }
}

// The Structure view's second-level switcher: one item per kind of definition, each a full-height grid, then the
// read-only panes.
enum StructurePane: String, CaseIterable, Hashable {
    case columns
    case indexes
    case foreignKeys
    case checkConstraints
    case triggers
    case privileges
    case ddl
    case parts

    init(_ section: StructureSection) {
        switch section {
        case .columns: self = .columns
        case .indexes: self = .indexes
        case .foreignKeys: self = .foreignKeys
        case .checkConstraints: self = .checkConstraints
        }
    }

    // The definitions this item edits, nil for a read-only pane.
    var section: StructureSection? {
        switch self {
        case .columns: .columns
        case .indexes: .indexes
        case .foreignKeys: .foreignKeys
        case .checkConstraints: .checkConstraints
        case .triggers, .privileges, .ddl, .parts: nil
        }
    }

    var displayName: String {
        switch self {
        case .columns: String(localized: "Columns")
        case .indexes: String(localized: "Indexes")
        case .foreignKeys: String(localized: "Foreign Keys")
        case .checkConstraints: String(localized: "Checks")
        case .triggers: String(localized: "Triggers")
        case .privileges: String(localized: "Privileges")
        case .ddl: "DDL"
        case .parts: "Parts"
        }
    }
}
