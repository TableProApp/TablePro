import Foundation
import TableProConnectionLibrary
@testable import TableProMobile
import TableProModels
import TableProOracleCore
import Testing

struct QueryTemplateTests {
    @Test("SQL Server gets OFFSET/FETCH and the schema the app has selected")
    func mssql() {
        let sql = QueryTemplate.selectAll(table: "t", schema: "sales", type: .mssql)
        #expect(sql == "SELECT * FROM [sales].[t] ORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 100 ROWS ONLY")
    }

    @Test("Oracle 12c and later get FETCH FIRST instead of LIMIT")
    func oracle12c() {
        for major in [12, 19, 23] {
            let sql = QueryTemplate.selectAll(
                table: "EMP", schema: "HR", type: .oracle, oracleRelease: OracleServerRelease(major: major)
            )
            #expect(sql == "SELECT * FROM \"HR\".\"EMP\" FETCH FIRST 100 ROWS ONLY", "\(major)")
        }
    }

    // 11g has no row limiting clause, so the 12c text fails there with ORA-00933 when the user runs it.
    @Test("Oracle 11g gets the ROWNUM form it runs")
    func oracle11g() {
        let sql = QueryTemplate.selectAll(
            table: "EMP", schema: "HR", type: .oracle, oracleRelease: OracleServerRelease(major: 11, update: 2)
        )
        #expect(sql == "SELECT * FROM (SELECT * FROM \"HR\".\"EMP\") WHERE ROWNUM <= 100")
    }

    @Test("Oracle with no release reported gets the form every release runs")
    func oracleUnknownRelease() {
        let sql = QueryTemplate.selectAll(table: "EMP", schema: "HR", type: .oracle)
        #expect(sql == "SELECT * FROM (SELECT * FROM \"HR\".\"EMP\") WHERE ROWNUM <= 100")
    }

    @Test("A release given for another engine changes nothing")
    func releaseIsOracleOnly() {
        let sql = QueryTemplate.selectAll(
            table: "users", schema: "billing", type: .postgresql, oracleRelease: OracleServerRelease(major: 11)
        )
        #expect(sql == "SELECT * FROM \"billing\".\"users\" LIMIT 100 OFFSET 0")
    }

    @Test("MySQL keeps LIMIT")
    func mysql() {
        let sql = QueryTemplate.selectAll(table: "orders", schema: nil, type: .mysql)
        #expect(sql == "SELECT * FROM `orders` LIMIT 100 OFFSET 0")
    }

    @Test("PostgreSQL names the selected schema")
    func postgresql() {
        let sql = QueryTemplate.selectAll(table: "users", schema: "billing", type: .postgresql)
        #expect(sql == "SELECT * FROM \"billing\".\"users\" LIMIT 100 OFFSET 0")
    }

    @Test("Redis has no SQL template, since its query editor runs commands")
    func redis() {
        #expect(QueryTemplate.selectAll(table: "session:1", schema: nil, type: .redis) == nil)
    }

    @Test("Every iOS engine on the shared non-SQL list gets no SELECT template")
    func templateFollowsTheSharedNonSQLList() {
        for type in IOSDriverFactory().supportedTypes() {
            let hasTemplate = QueryTemplate.selectAll(table: "t", schema: nil, type: type) != nil
            #expect(
                hasTemplate == SQLDDLFallbackPolicy.allowsGeneratedDDL(databaseTypeId: type.rawValue),
                "\(type.rawValue)"
            )
        }
    }
}
