import TableProPluginKit
import Testing
@testable import TablePro

struct MySQLServerValuesTests {
    private func server(_ product: String) -> PluginServerIdentity {
        PluginServerIdentity(product: product, version: nil, report: nil)
    }

    @Test("Only a FLOAT the server cuts is expected, on a server the driver reads in full", arguments: [
        (["int", "FLOAT"], DatabaseType.mysql, "MySQL", true),
        (["float unsigned"], .mysql, "MariaDB", true),
        (["int", "double"], .mysql, "MySQL", false),
        (["float(7,2)"], .mysql, "MySQL", false),
        (["float"], .mysql, "StarRocks", false),
        (["float"], .postgresql, "PostgreSQL", false)
    ] as [([String], DatabaseType, String, Bool)])
    func expectsFloats(typeNames: [String], databaseType: DatabaseType, product: String, expected: Bool) {
        #expect(MySQLServerValues.expectsFloats(
            typeNames: typeNames, databaseType: databaseType, server: server(product)
        ) == expected)
    }

    @Test("Only the columns of a FLOAT read in full are matched by its double")
    func wholeFloatColumns() {
        let typeNames = ["a": "FLOAT", "b": "float(7,2)", "c": "DOUBLE"]
        #expect(MySQLServerValues.wholeFloatColumns(typeNames: typeNames, databaseType: .mysql, server: nil) == ["a"])
        #expect(MySQLServerValues.wholeFloatColumns(typeNames: typeNames, databaseType: .sqlite, server: nil).isEmpty)
    }

    @Test("The server answers before the connection's type does")
    func theServerAnswers() {
        #expect(MySQLServerValues.comparesJSONByValue(.mysql, server: nil))
        #expect(!MySQLServerValues.comparesJSONByValue(.mysql, server: server("MariaDB")))
        #expect(MySQLServerValues.comparesJSONByValue(.mariadb, server: server("MySQL")))
        #expect(!MySQLServerValues.comparesJSONByValue(.starrocks, server: nil))
        #expect(MySQLServerValues.sendsWholeFloats(.mariadb, server: server("MariaDB")))
        #expect(!MySQLServerValues.sendsWholeFloats(.oceanbase, server: nil))
    }
}
