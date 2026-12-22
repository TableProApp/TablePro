@testable import TableProOracleCore
import Testing

struct OracleSessionHoldTests {
    @Test("A session that ran plain queries alone may be redialed unnoticed")
    func plainReads() {
        var hold = OracleSessionHold()
        hold.statementRan("SELECT * FROM orders", reach: .none)
        hold.schemaRead("HR")

        #expect(hold.allowsUnnoticedRedial)
        #expect(!hold.holdsTemporaryRows)
    }

    @Test("Anything but a plain query may leave what a redial does not restore", arguments: [
        "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY'",
        "SET ROLE app_admin",
        "INSERT INTO gtt VALUES (1)",
        "BEGIN pkg.init; END;",
        "CALL pkg.init()",
        "COMMIT",
        "SELECT * FROM orders WHERE id = 1 FOR UPDATE",
        "select id from orders for\n  update of status nowait",
    ])
    func beyondReads(sql: String) {
        var hold = OracleSessionHold()
        hold.statementRan(sql, reach: .none)

        #expect(!hold.allowsUnnoticedRedial)
    }

    @Test("A query that calls code may set package state, and one whose code fills a temporary table holds rows")
    func queriesCallingCode() {
        var follows = OracleSessionHold()
        follows.statementRan("SELECT f(1) FROM DUAL", reach: OracleStatementReach(followsSchema: true))
        var fills = OracleSessionHold()
        fills.statementRan("SELECT f(1) FROM DUAL", reach: OracleStatementReach(fillsSessionRows: true))

        #expect(!follows.allowsUnnoticedRedial)
        #expect(!follows.holdsTemporaryRows)
        #expect(!fills.allowsUnnoticedRedial)
        #expect(fills.holdsTemporaryRows)
    }

    @Test("A schema that could not be read keeps the session from a redial until a read succeeds")
    func unknownSchema() {
        var hold = OracleSessionHold()
        hold.schemaRead(nil)
        #expect(!hold.allowsUnnoticedRedial)

        hold.schemaRead("HR")
        #expect(hold.allowsUnnoticedRedial)
    }

    @Test("Rows the startup commands wrote are no loss to the host, but the commands still keep the redial out")
    func startupCommands() {
        var hold = OracleSessionHold()
        hold.statementRan("INSERT INTO gtt VALUES (1)", reach: OracleStatementReach(fillsSessionRows: true))
        hold.startupCommandsFinished()

        #expect(!hold.holdsTemporaryRows)
        #expect(!hold.allowsUnnoticedRedial)
    }
}
