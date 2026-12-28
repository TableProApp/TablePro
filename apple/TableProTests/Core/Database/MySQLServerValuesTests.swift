import TableProPluginKit
import Testing
@testable import TablePro

struct MySQLServerValuesTests {
    private func server(_ product: String) -> PluginServerIdentity {
        PluginServerIdentity(product: product, version: nil, report: nil)
    }

    @Test("A page with a FLOAT is sent with no parameters, any other with nil")
    func readParameters() {
        let float = MySQLServerValues.readParameters(typeNames: ["int", "FLOAT"], databaseType: .mysql, server: server("MySQL"))
        #expect(float?.isEmpty == true)
        for typeNames in [["int", "double"], ["float(7,2)"], []] {
            #expect(MySQLServerValues.readParameters(typeNames: typeNames, databaseType: .mysql, server: nil) == nil)
        }
        #expect(MySQLServerValues.readParameters(typeNames: ["float"], databaseType: .postgresql, server: nil) == nil)
        #expect(MySQLServerValues.readParameters(typeNames: ["float"], databaseType: .mysql, server: server("StarRocks")) == nil)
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
