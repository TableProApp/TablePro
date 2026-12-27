import Foundation
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import Testing

struct OracleTransferEngineTests {
    private static let dialect = OracleMobileWriteDialect(
        databaseTypeId: DatabaseType.oracle.rawValue,
        driver: OracleEngineDriver(config: DriverConnectionConfig(host: "", port: 1_521, username: "", password: "", database: ""))
    )

    @Test("Rows insert one per statement with each value's column type, for the driver to bind it")
    func importStatementsCarryTypes() async throws {
        let columns = [ColumnInfo(name: "A", typeName: "NUMBER(10,2)", ordinalPosition: 0)]
        let statements = try await Self.dialect.importStatements(table: "T", schema: "APP", columns: columns)
        let insert = try #require(statements.insertStatement(columns: ["A"], values: [.text("1.5")]))

        #expect(insert.sql == "INSERT INTO \"APP\".\"T\" (\"A\") VALUES (?)")
        #expect(insert.parameterTypeNames == ["NUMBER(10,2)"])
        #expect(statements.maxRowsPerInsert == 1)
    }
}
