//
//  ClickHouseTableListTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

// The table list read `currentDatabase()` whatever database it was asked about, so a caller holding
// one connection and asking about each database in turn, which the export dialog does, was answered
// about the session's database every time and listed its tables under every name.
struct ClickHouseTableListTests {
    @Test("A named database is what the read filters on")
    func namedDatabaseIsFiltered() {
        let sql = ClickHousePluginDriver.tableListSQL(schema: "analytics", readsComments: true)
        #expect(sql.contains("WHERE database = 'analytics'"))
        #expect(!sql.contains("currentDatabase()"))
    }

    @Test("No database named means the one the session is on")
    func noDatabaseUsesTheSession() {
        #expect(ClickHousePluginDriver.tableListSQL(schema: nil, readsComments: true).contains("WHERE database = currentDatabase()"))
        #expect(ClickHousePluginDriver.tableListSQL(schema: "", readsComments: true).contains("WHERE database = currentDatabase()"))
    }

    @Test("A quote in a database name is escaped")
    func quotesAreEscaped() {
        #expect(ClickHousePluginDriver.tableListSQL(schema: "o'brien", readsComments: true).contains("WHERE database = 'o''brien'"))
    }

    // A ClickHouse literal takes backslash escapes as well as doubled quotes, and a database name
    // is free to hold either. Measured on 24.8.14.39 with quote-only escaping: a database created
    // as `trail\` answered `Code 62 SYNTAX_ERROR`, "Single quoted string is not closed".
    @Test("A backslash in a database name is escaped")
    func backslashesAreEscaped() {
        #expect(
            ClickHousePluginDriver.tableListSQL(schema: #"back\slash"#, readsComments: true)
                .contains(#"WHERE database = 'back\\slash'"#)
        )
        #expect(
            ClickHousePluginDriver.tableListSQL(schema: #"trail\"#, readsComments: true)
                .contains(#"WHERE database = 'trail\\'"#)
        )
    }

    // The same measurement: a database created as `q\' OR 1=1 -- ` closed the literal early under
    // quote-only escaping and the read returned every table on the server.
    @Test("A backslashed quote cannot close the literal early")
    func literalStaysClosed() {
        let sql = ClickHousePluginDriver.tableListSQL(schema: #"q\' OR 1=1 -- "#, readsComments: true)
        #expect(sql.contains(#"WHERE database = 'q\\'' OR 1=1 -- ' AND"#))
    }

    @Test("The read still hides internal tables and sorts by name")
    func readKeepsItsShape() {
        let sql = ClickHousePluginDriver.tableListSQL(schema: "analytics", readsComments: true)
        #expect(sql.contains("name NOT LIKE '.%'"))
        #expect(sql.contains("ORDER BY name"))
    }

    @Test("The read asks for each table's comment where system.tables has the column")
    func readAsksForComments() {
        let sql = ClickHousePluginDriver.tableListSQL(schema: "analytics", readsComments: true)
        #expect(sql.hasPrefix("SELECT name, engine, comment FROM system.tables\n"))
    }

    // Measured on 19.16.19.85: a read naming system.tables.comment fails with Code 47, Missing columns. 21.3 lacks it too.
    @Test("A server without system.tables.comment is not asked for it")
    func readSkipsCommentsWithoutTheColumn() {
        let sql = ClickHousePluginDriver.tableListSQL(schema: "analytics", readsComments: false)
        #expect(sql.hasPrefix("SELECT name, engine FROM system.tables\n"))
        #expect(!sql.contains("comment"))
    }

    @Test("Each listed table carries its comment, and an empty comment is none")
    func listingCarriesComments() async throws {
        let server = ClickHouseStubServer { _ in
            Self.tsv(["name", "engine", "comment"], [
                ["active_customers", "View", "Customers seen this year"],
                ["customers", "MergeTree", "客户表"],
                ["plain", "MergeTree", ""],
            ])
        }
        let driver = server.connectedDriver()
        driver.serverProfile = .testing()

        let tables = try await driver.fetchTables(schema: "analytics")

        #expect(server.requests.map(\.body) == [ClickHousePluginDriver.tableListSQL(schema: "analytics", readsComments: true)])
        #expect(tables.map(\.name) == ["active_customers", "customers", "plain"])
        #expect(tables.map(\.type) == ["VIEW", "TABLE", "TABLE"])
        #expect(tables.map(\.comment) == ["Customers seen this year", "客户表", nil])
    }

    @Test("A server without system.tables.comment still lists its tables, with no comments")
    func listingWithoutTheCommentColumn() async throws {
        let server = ClickHouseStubServer { _ in
            Self.tsv(["name", "engine"], [["customers", "MergeTree"], ["v", "View"]])
        }
        let driver = server.connectedDriver()
        driver.serverProfile = .testing(catalog: [])

        let tables = try await driver.fetchTables(schema: nil)

        #expect(server.requests.map(\.body) == [ClickHousePluginDriver.tableListSQL(schema: nil, readsComments: false)])
        #expect(tables.map(\.name) == ["customers", "v"])
        #expect(tables.allSatisfy { $0.comment == nil })
    }

    private static func tsv(_ columns: [String], _ rows: [[String]]) -> ClickHouseStubReply {
        let lines = [columns, columns.map { _ in "String" }] + rows
        return ClickHouseStubReply(statusCode: 200, body: lines.map { $0.joined(separator: "\t") }.joined(separator: "\n") + "\n")
    }
}
