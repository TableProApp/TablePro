import Foundation
import TableProPluginKit

// What the server behind a MySQL-family connection does with a value. The server answers, not the connection's type:
// a connection of type MySQL can reach a MariaDB server.
enum MySQLServerValues {
    // The products whose driver reads a table's FLOAT columns in full: `MySQLServerFlavor.sendsWholeFloats`.
    static func sendsWholeFloats(_ databaseType: DatabaseType, server: PluginServerIdentity?) -> Bool {
        isServer(databaseType, server: server, among: ["MySQL", "MariaDB", "TiDB"])
    }

    // MariaDB stores JSON as text, compares it as text and has no `CAST(... AS JSON)`.
    static func comparesJSONByValue(_ databaseType: DatabaseType, server: PluginServerIdentity?) -> Bool {
        isServer(databaseType, server: server, among: ["MySQL", "TiDB"])
    }

    // `FLOAT(7,2)` prints both of its decimals, so its text is already whole.
    static func isFloatWithoutDecimals(_ typeName: String) -> Bool {
        let name = typeName.trimmingCharacters(in: .whitespaces).lowercased()
        return name.split(separator: " ").first == "float"
    }

    // MySQL compares a FLOAT and a literal as doubles, so `3.1415927` finds no row and `3.1415927410125732` does.
    static func comparedFloat(_ text: String) -> String? {
        Float(text).flatMap { $0.isFinite ? Double($0).description : nil }
    }

    // Whether to send a read with no parameters rather than nil ones, which tells the driver to expect a FLOAT and saves
    // it reading the rows twice to find one.
    static func expectsFloats(typeNames: [String], databaseType: DatabaseType, server: PluginServerIdentity?) -> Bool {
        sendsWholeFloats(databaseType, server: server) && typeNames.contains(where: isFloatWithoutDecimals)
    }

    // The columns of a row a table tab read that hold a FLOAT in full, by the type each was read as.
    static func wholeFloatColumns(
        typeNames: [String: String],
        databaseType: DatabaseType,
        server: PluginServerIdentity?
    ) -> Set<String> {
        guard sendsWholeFloats(databaseType, server: server) else { return [] }
        return Set(typeNames.filter { isFloatWithoutDecimals($0.value) }.keys)
    }

    // Reads rows as a table tab does, so a FLOAT compares equal to the value the tab showed.
    static func execute(query: String, typeNames: [String], on driver: DatabaseDriver) async throws -> QueryResult {
        guard expectsFloats(
            typeNames: typeNames, databaseType: driver.connection.type, server: driver.serverIdentity
        ) else { return try await driver.execute(query: query) }
        return try await driver.executeUserQuery(
            query: query, rowCap: nil, parameters: [], context: PluginStatementContext()
        )
    }

    private static func isServer(
        _ databaseType: DatabaseType,
        server: PluginServerIdentity?,
        among products: Set<String>
    ) -> Bool {
        SQLTypeFamily.of(databaseType) == .mysql && products.contains(server?.product ?? databaseType.rawValue)
    }
}
