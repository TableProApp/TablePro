//
//  GenerationKind+Values.swift
//  TablePro
//

import TableProPluginKit

// An ephemeral column can be written and never read, so a query that names it is refused.
extension PluginColumnInfo {
    var isReadable: Bool { generationKind != .ephemeral }
}

extension ColumnInfo {
    var isReadable: Bool { generationKind != .ephemeral }
}

extension EditableColumnDefinition {
    var isReadable: Bool { generationKind != .ephemeral }

    /// The server works the value out and refuses a written one, which it does not for an ephemeral column.
    var isComputed: Bool { isReadable && (generationKind != nil || generationExpression?.isEmpty == false) }

    /// A kind alone: the server computes the column, and the login could not read how.
    var hasUnreadExpression: Bool { isComputed && generationExpression?.isEmpty != false }

    /// Whether the table keeps a value for each row.
    var isStored: Bool { generationKind == nil || generationKind == .stored }
}
