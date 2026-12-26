//
//  ConnectionURLParserJDBCTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

@MainActor
struct ConnectionURLParserJDBCTests {
    private func parse(_ urlString: String) throws -> ParsedConnectionURL {
        guard case .success(let parsed) = ConnectionURLParser.parse(urlString) else {
            throw ConnectionURLParseError.invalidURL
        }
        return parsed
    }

    @Test("jdbc:trino imports as Trino, with the port rule applied")
    func jdbcTrinoImports() throws {
        let parsed = try parse("jdbc:trino://trino.example.com:443/hive")
        #expect(parsed.type == .trino)
        #expect(parsed.host == "trino.example.com")
        #expect(parsed.port == 443)
        #expect(parsed.database == "hive")
        #expect(parsed.sslModeResolution == SSLModeResolution(mode: .verifyIdentity, origin: .impliedByPort))
    }

    @Test("presto and jdbc:presto import as Presto, with Presto JDBC's port 443 rule")
    func prestoImports() throws {
        let parsed = try parse("jdbc:presto://presto.example.com:443/hive")
        #expect(parsed.type == .presto)
        #expect(parsed.host == "presto.example.com")
        #expect(parsed.database == "hive")
        #expect(parsed.sslModeResolution == SSLModeResolution(mode: .verifyIdentity, origin: .impliedByPort))
        #expect(try parse("presto://analyst@presto.example.com:8080/hive").type == .presto)
    }

    @Test("A Trino or Presto path names the catalog, then the schema", arguments: [
        "jdbc:presto://presto.example.com:8080/hive/web?user=analyst",
        "jdbc:trino://trino.example.com:8080/hive/web?user=analyst",
        "presto+ssh://jump@bastion.example.com/analyst@presto.internal:8080/hive/web",
    ])
    func catalogAndSchemaPath(url: String) throws {
        let parsed = try parse(url)
        #expect(parsed.database == "hive")
        #expect(parsed.additionalFields["trinoSchema"] == "web")
    }

    @Test("An SSH URL's catalog and schema are percent-decoded once")
    func sshCatalogAndSchemaDecoded() throws {
        let parsed = try parse("presto+ssh://jump@bastion.example.com/analyst@presto.internal:8080/hive%20lake/sales%20ops")
        #expect(parsed.database == "hive lake")
        #expect(parsed.additionalFields["trinoSchema"] == "sales ops")
    }

    @Test("A catalog alone sets no schema, and another engine keeps its whole path")
    func catalogOnlyPath() throws {
        let presto = try parse("presto://presto.example.com:8080/hive")
        #expect(presto.database == "hive")
        #expect(presto.additionalFields["trinoSchema"] == nil)
        #expect(try parse("jdbc:postgresql://localhost/app/extra").database == "app/extra")
    }

    @Test("jdbc: in front of a registered scheme is dropped, whatever its case")
    func jdbcPrefixIsDropped() throws {
        #expect(try parse("jdbc:postgresql://localhost:5433/app").type == .postgresql)
        #expect(try parse("JDBC:MySQL://db.example.com:3307/shop").type == .mysql)
        #expect(try parse("jdbc:clickhouse://ch.example.com:8443/default").type == .clickhouse)
        #expect(try parse("jdbc:trino://trino.example.com:8443/hive?SSL=true").sslMode == .verifyIdentity)
    }

    @Test("A SQL Server URL keeps an instance name only without a port", arguments: [
        ("sqlserver://sa:pw@db\\SALES/app", "db\\SALES", nil),
        ("sqlserver://sa:pw@db%5CSALES/app", "db\\SALES", nil),
        ("jdbc:sqlserver://db\\SALES/app", "db\\SALES", nil),
        ("sqlserver://sa:pw@db\\SALES:1433/app", "db", nil),
        ("sqlserver://sa:pw@db\\SALES:1444/app", "db", 1_444),
        ("sqlserver+ssh://me@bastion/sa:pw@db%5CSALES:1433/app", "db", nil),
        ("sqlserver+ssh://me@bastion/sa:pw@db%5CSALES:1444/app", "db", 1_444)
    ] as [(String, String, Int?)])
    func sqlServerInstance(url: String, host: String, port: Int?) throws {
        let parsed = try parse(url)
        #expect(parsed.host == host)
        #expect(parsed.port == port)
        #expect(parsed.database == "app")
    }

    @Test("A SQL Server URL with semicolon properties is refused, not read as a host", arguments: [
        "jdbc:sqlserver://db\\SALES;databaseName=app",
        "jdbc:sqlserver://db;databaseName=app",
        "jdbc:sqlserver://db:1433;databaseName=app",
        "sqlserver+ssh://me@bastion/sa:pw@db;databaseName=app"
    ])
    func sqlServerProperties(url: String) {
        #expect(throws: ConnectionURLParseError.self) { try ConnectionURLParser.parse(url).get() }
    }

    @Test("jdbc:sqlserver and jdbc:oracle:thin keep their own parsing")
    func jdbcSpecialCasesStay() throws {
        #expect(try parse("jdbc:sqlserver://sql.example.com:1433/Sales").type == .mssql)
        let oracle = try parse("jdbc:oracle:thin://db.example.com:1521/ORCL")
        #expect(oracle.type == .oracle)
        #expect(oracle.oracleServiceName == "ORCL")
    }

    @Test("JDBC user and password parameters fill the credentials when the URL carries none")
    func jdbcCredentialParameters() throws {
        let parsed = try parse("jdbc:postgresql://db.example.com:5432/app?user=analyst&password=s%26cr%3Det")
        #expect(parsed.username == "analyst")
        #expect(parsed.password == "s&cr=et")
        let trino = try parse("jdbc:trino://trino.example.com:443/hive?user=etl&SSL=true")
        #expect(trino.username == "etl")
    }

    @Test("Credentials in the URL win over user and password parameters")
    func userInfoWinsOverCredentialParameters() throws {
        let parsed = try parse("postgresql://owner:pw@db.example.com/app?user=other&password=other")
        #expect(parsed.username == "owner")
        #expect(parsed.password == "pw")
    }

    @Test("MongoDB keeps user and password parameters as driver options")
    func mongoKeepsCredentialParametersAsOptions() throws {
        let parsed = try parse("mongodb://db.example.com/app?user=x")
        #expect(parsed.username.isEmpty)
        #expect(parsed.mongoQueryParams["user"] == "x")
    }

    @Test("An unknown JDBC subprotocol keeps its full name in the error")
    func unknownJDBCSubprotocolIsReported() {
        guard case .failure(let error) = ConnectionURLParser.parse("jdbc:h2://h.example.com/db") else {
            Issue.record("Expected jdbc:h2 to be rejected")
            return
        }
        #expect(error == .unsupportedScheme("jdbc:h2"))
    }
}
