//
//  PluginSchemaOperation.swift
//  TableProPluginKit
//

import Foundation

public enum PluginSchemaOperation: Sendable {
    case addColumn(PluginColumnDefinition)
    case addIndex(PluginIndexDefinition)
    case renameCheckConstraint(from: String, to: String)
    // Without it the app saves an index edit as a drop followed by an add.
    case modifyIndex(old: PluginIndexDefinition, new: PluginIndexDefinition)
    case dropIndex(PluginIndexDefinition)
    // On a document store a rename runs on every document that holds the field.
    case modifyColumn(old: PluginColumnDefinition, new: PluginColumnDefinition)
    case dropColumn(PluginColumnDefinition)
    // Any change of a table's column order, asked before the Structure tab offers the drag.
    case reorderColumns
    case addForeignKey(PluginForeignKeyDefinition)
    // The whole table: a driver that refuses here has named what its columns and indexes alone don't show.
    case createTable(PluginCreateTableDefinition)
}
