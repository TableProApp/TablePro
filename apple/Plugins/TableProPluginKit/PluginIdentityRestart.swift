import Foundation

// For an engine whose identity does not move past a key a copy wrote itself, so its next key would collide with one.
public protocol PluginIdentityRestart: AnyObject, Sendable {
    // Run once the rows are in; moves each identity column of `columns` past the keys the table holds.
    func identityRestartStatements(table: String, schema: String?, columns: [PluginColumnDefinition]) -> [String]
}
