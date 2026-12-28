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

    // A read sent with no parameters rather than nil parameters tells the driver to expect a FLOAT, which saves it
    // reading the rows twice to find one.
    static func readParameters(
        typeNames: some Sequence<String>,
        databaseType: DatabaseType,
        server: PluginServerIdentity?
    ) -> [Any?]? {
        sendsWholeFloats(databaseType, server: server) && typeNames.contains(where: isFloatWithoutDecimals) ? [] : nil
    }

    private static func isServer(
        _ databaseType: DatabaseType,
        server: PluginServerIdentity?,
        among products: Set<String>
    ) -> Bool {
        SQLTypeFamily.of(databaseType) == .mysql && products.contains(server?.product ?? databaseType.rawValue)
    }
}
