import Foundation

public extension PluginDatabaseDriver {
    func buildBrowseQuery(table: String, schema: String?, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int) -> String? {
        buildBrowseQuery(table: table, sortColumns: sortColumns, columns: columns, limit: limit, offset: offset)
    }

    func buildBrowseQuery(table: String, schema: String?, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int, browse: UUID) -> String? {
        buildBrowseQuery(table: table, schema: schema, sortColumns: sortColumns, columns: columns, limit: limit, offset: offset)
    }
}
