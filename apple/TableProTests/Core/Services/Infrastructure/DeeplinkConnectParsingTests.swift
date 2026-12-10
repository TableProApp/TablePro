import Foundation
@testable import TablePro
import Testing

@MainActor
struct DeeplinkConnectParsingTests {
    private nonisolated static let id = UUID(uuidString: "9F1F0C3E-2E3D-4B14-9C3A-1D2F4AD1F6F1")!
    private nonisolated static let base = "tablepro://connect/9F1F0C3E-2E3D-4B14-9C3A-1D2F4AD1F6F1"

    private struct TableTarget: Equatable {
        let connectionId: UUID
        let database: String?
        let schema: String?
        let table: String
        let isView: Bool
    }

    private func outcome(_ link: String) throws -> Result<LaunchIntent, DeeplinkError> {
        let url = try #require(URL(string: link))
        return DeeplinkParser.parse(url)
    }

    private func failure(_ link: String) throws -> DeeplinkError? {
        guard case .failure(let error) = try outcome(link) else { return nil }
        return error
    }

    private func table(_ link: String) throws -> TableTarget? {
        guard case .success(.openTable(let id, let database, let schema, let table, let isView, _)) = try outcome(link) else {
            return nil
        }
        return TableTarget(connectionId: id, database: database, schema: schema, table: table, isView: isView)
    }

    private func query(_ link: String) throws -> (UUID, String)? {
        guard case .success(.openQuery(let id, let sql)) = try outcome(link) else { return nil }
        return (id, sql)
    }

    @Test("A connect link with only an id opens the connection, in either case", arguments: [
        base,
        base.lowercased(),
        base + "/"
    ])
    func idAloneOpensTheConnection(link: String) throws {
        guard case .success(.openConnection(let id)) = try outcome(link) else {
            Issue.record("Expected .openConnection for \(link)")
            return
        }
        #expect(id == Self.id)
    }

    @Test("A table link names the table, its database and its schema where given")
    func tableLinks() throws {
        #expect(try table(Self.base + "/table/users")
            == TableTarget(connectionId: Self.id, database: nil, schema: nil, table: "users", isView: false))
        #expect(try table(Self.base + "/database/app/table/users")
            == TableTarget(connectionId: Self.id, database: "app", schema: nil, table: "users", isView: false))
        #expect(try table(Self.base + "/database/app/schema/public/table/users")
            == TableTarget(connectionId: Self.id, database: "app", schema: "public", table: "users", isView: false))
    }

    @Test("A percent-encoded name arrives decoded")
    func encodedNames() throws {
        #expect(try table(Self.base + "/database/my%20db/table/daily%20events")
            == TableTarget(connectionId: Self.id, database: "my db", schema: nil, table: "daily events", isView: false))
        #expect(try table(Self.base + "/table/%E6%97%A5%E8%A8%98")?.table == "日記")
    }

    // Changed on purpose with the core's grammar (core ADR 0122): the app decoded a name twice.
    @Test("A name is decoded once, so an encoded percent sign stays in it")
    func namesDecodeOnce() throws {
        #expect(try table(Self.base + "/table/a%2520b")?.table == "a%20b")
    }

    // Changed on purpose with the core's grammar (core ADR 0122): the app opened a table named `..`.
    @Test("A dot segment fails rather than resolve to another target", arguments: [
        "/table/..", "/./table/users", "/table/x/../../query?sql=SELECT%201"
    ])
    func dotSegmentsFail(path: String) throws {
        let link = Self.base + path
        let url = try #require(URL(string: link))
        #expect(try failure(link) == .malformedPath(url.path))
    }

    @Test("A query link carries its SQL decoded, a plus sign kept as typed")
    func queryLinks() throws {
        let decoded = try query(Self.base + "/query?sql=SELECT%201%2B2")
        #expect(decoded?.0 == Self.id)
        #expect(decoded?.1 == "SELECT 1+2")
        #expect(try query(Self.base + "/query?sql=SELECT%201+2")?.1 == "SELECT 1+2")
        #expect(try query(Self.base + "/query?other=1&sql=SELECT%20now()")?.1 == "SELECT now()")
    }

    @Test("A query link without SQL asks for it", arguments: ["/query", "/query?sql=", "/query?other=1"])
    func queryWithoutSQL(path: String) throws {
        #expect(try failure(Self.base + path) == .missingRequiredParam("sql"))
    }

    @Test("SQL past the limit fails with its length in UTF-16 units")
    func sqlLimit() throws {
        let limit = DeeplinkParser.sqlLengthLimit
        #expect(try query(Self.base + "/query?sql=" + String(repeating: "a", count: limit))?.1.count == limit)
        #expect(try failure(Self.base + "/query?sql=" + String(repeating: "a", count: limit + 1))
            == .sqlTooLong(limit + 1, limit: limit))
        let faces = String(repeating: "%F0%9F%98%80", count: limit / 2 + 1)
        #expect(try failure(Self.base + "/query?sql=" + faces) == .sqlTooLong(limit + 2, limit: limit))
    }

    @Test("An id that is not a UUID is named in the failure")
    func invalidId() throws {
        #expect(try failure("tablepro://connect/nope") == .invalidUUID("nope"))
        #expect(try failure("tablepro://connect/nope/table/users") == .invalidUUID("nope"))
        #expect(try failure("tablepro://connect/9F1F0C3E2E3D4B149C3A1D2F4AD1F6F1") == .invalidUUID("9F1F0C3E2E3D4B149C3A1D2F4AD1F6F1"))
    }

    @Test("A path the grammar does not have fails with the link's path", arguments: [
        "/table",
        "/table/users/extra",
        "/database/app",
        "/database/app/schema/public",
        "/database/app/schema/public/table",
        "/database/app/view/users",
        "/query/extra",
        "/bogus"
    ])
    func malformedPaths(path: String) throws {
        let link = Self.base + path
        let url = try #require(URL(string: link))
        #expect(try failure(link) == .malformedPath(url.path))
    }

    @Test("A connect link without an id fails with its path")
    func connectWithoutId() throws {
        #expect(try failure("tablepro://connect") == .malformedPath(""))
        #expect(try failure("tablepro://connect/") == .malformedPath("/"))
    }

    @Test("start-mcp starts the server; any other integration path fails")
    func integrations() throws {
        guard case .success(.startMCPServer) = try outcome("tablepro://integrations/start-mcp") else {
            Issue.record("Expected .startMCPServer")
            return
        }
        #expect(try failure("tablepro://integrations") == .malformedPath(""))
        #expect(try failure("tablepro://integrations/nope") == .malformedPath("/nope"))
    }

    @Test("A host no link opens is named in the failure")
    func unknownHost() throws {
        #expect(try failure("tablepro://nope/1") == .unknownHost("nope"))
    }
}
