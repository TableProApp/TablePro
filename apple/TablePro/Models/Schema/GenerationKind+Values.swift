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
    var isComputed: Bool { generationExpression != nil && generationKind != .ephemeral }

    /// Whether the table keeps a value for each row.
    var isStored: Bool { generationKind == nil || generationKind == .stored }
}
