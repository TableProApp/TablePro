import Foundation
@testable import TablePro
import Testing

struct CatalogVisibilityReaderTests {
    private struct Refused: Error {}

    private actor Server {
        private(set) var sent: [String] = []
        private let replies: [(part: String, rows: [[String?]])]

        init(_ replies: [(part: String, rows: [[String?]])]) {
            self.replies = replies
        }

        func rows(_ sql: String) throws -> [[String?]] {
            sent.append(sql)
            guard let reply = replies.first(where: { sql.contains($0.part) }) else { throw Refused() }
            return reply.rows
        }
    }

    private func read(
        _ type: DatabaseType,
        _ replies: [(part: String, rows: [[String?]])],
        schema: String? = nil,
        tables: [String] = ["child", "parent"]
    ) async throws -> CatalogVisibility {
        let server = Server(replies)
        return try await CatalogVisibilityReader(
            databaseType: type, database: "shop", schema: schema,
            literal: { "'\($0)'" }, quote: { "`\($0)`" }, run: { try await server.rows($0) }
        ).read(tables: tables)
    }

    private func mysql(_ grants: [String], namesSetting: String = "0") async throws -> CatalogVisibility {
        try await read(.mysql, [("SHOW GRANTS", grants.map { [$0] }), ("lower_case_table_names", [[namesSetting]])])
    }

    private func partly(_ names: String...) -> CatalogVisibility.PartlyShown {
        .tables(Set(names.map { CatalogName($0) }))
    }

    @Test("An engine without logins of its own shows everything, and isn't asked", arguments: [
        DatabaseType.sqlite, .duckdb, .libsql, .turso, .cloudflareD1, .pglite,
    ])
    func embeddedEnginesAreWhole(type: DatabaseType) async throws {
        #expect(try await read(type, []) == .whole)
    }

    @Test("An engine with no such question is unknown, not whole", arguments: [
        DatabaseType.snowflake, .redshift, .dameng, .starrocks, .databend,
    ])
    func enginesWithoutAQuestion(type: DatabaseType) async throws {
        #expect(try await read(type, []) == .unknown)
    }

    @Test("A question the server refuses counts as a login that sees only part", arguments: [
        DatabaseType.mysql, .mariadb, .postgresql, .cockroachdb, .mssql, .oracle,
    ])
    func refusedQuestion(type: DatabaseType) async throws {
        #expect(try await read(type, []) == .unanswered)
    }

    @Test("A cancelled read stays cancelled")
    func cancelled() async {
        let reader = CatalogVisibilityReader(
            databaseType: .mysql, database: "shop", schema: nil,
            literal: { $0 }, quote: { $0 }, run: { _ in throw CancellationError() }
        )
        await #expect(throws: CancellationError.self) { try await reader.read(tables: []) }
    }

    // MARK: - MySQL

    @Test("MySQL: SELECT on the database shows every table, and no routine or trigger")
    func mysqlDatabaseGrant() async throws {
        let seen = try await mysql(["GRANT USAGE ON *.* TO `ro`@`%`", "GRANT SELECT ON `shop`.* TO `ro`@`%`"])

        #expect(seen.tables == .whole)
        #expect(seen.routines == .partial)
        #expect(seen.triggers == .partial)
        #expect(seen.partlyShown == partly())
    }

    @Test("MySQL: a grant on one table leaves the other tables out, and a grant on columns shows part of one")
    func mysqlTableAndColumnGrants() async throws {
        let seen = try await mysql([
            "GRANT SELECT ON `shop`.`child` TO `two`@`%`",
            "GRANT SELECT (`id`, `code`), UPDATE (`id`) ON `shop`.`parent` TO `two`@`%`",
        ])

        #expect(seen.tables == .partial)
        #expect(seen.partlyShown == partly("parent"))
    }

    @Test("MySQL: a right that isn't on this database counts for nothing", arguments: [
        "GRANT SELECT ON `shop2`.* TO `u`@`%`",
        "GRANT SELECT ON `sh%`.* TO `u`@`%`",
        "GRANT EXECUTE ON PROCEDURE `shop`.`p` TO `u`@`%`",
        "GRANT `reader`@`%` TO `u`@`%`",
        "GRANT SELECT ON `shop TO `u`@`%`",
    ])
    func mysqlGrantElsewhere(grant: String) async throws {
        let seen = try await mysql([grant])
        #expect(seen.tables == .partial)
        #expect(seen.partlyShown == partly("child", "parent"))
    }

    @Test("MySQL: a right taken back from the database counts as none, and one from another database doesn't matter")
    func mysqlPartialRevoke() async throws {
        let all = "GRANT SELECT, EXECUTE, TRIGGER ON *.* TO `u`@`%`"

        #expect(try await mysql([all]) == .whole)
        #expect(try await mysql([all, "REVOKE SELECT ON `mysql`.* FROM `u`@`%`"]) == .whole)
        #expect(try await mysql([all, "REVOKE SELECT ON `shop`.* FROM `u`@`%`"]).tables == .partial)
        #expect(try await mysql([all, "REVOKE something new"]).tables == .partial)
    }

    @Test("MySQL: an escaped name matches, and case only where the server ignores it")
    func mysqlNames() {
        func reads(_ line: String, _ database: String, folds: Bool = false) -> Bool {
            let grants = MySQLGrants(lines: [line], database: database, foldsNames: folds)
            return grants.reads(in: grants.onDatabase)
        }

        #expect(reads("GRANT SELECT ON `my\\_shop`.* TO `u`@`%`", "my_shop"))
        #expect(reads("GRANT ALL PRIVILEGES ON `a``b`.* TO `u`@`%`", "a`b"))
        #expect(!reads("GRANT SELECT ON `shop`.* TO `u`@`%`", "Shop"))
        #expect(reads("GRANT SELECT ON `shop`.* TO `u`@`%`", "Shop", folds: true))
    }

    // MARK: - The others

    @Test("PostgreSQL: a table without any right is missing from the list, one with a right on a column is shown in part")
    func postgresql() async throws {
        let seen = try await read(.postgresql, [("pg_attribute", [["child", "1"], ["parent", "0"]])], schema: "shop")

        #expect(seen.tables == .partial)
        #expect(seen.routines == .whole)
        #expect(seen.partlyShown == partly("child"))
        #expect(try await read(.postgresql, [("pg_attribute", [])], schema: "shop") == .whole)
    }

    @Test("SQL Server: SELECT shows every table, and a table whose default or check isn't shown is one in part")
    func sqlServer() async throws {
        let reader = try await read(.mssql, [("HAS_PERMS_BY_NAME", [["0", "1"]]), ("sys.tables", [["child"]])], schema: "dbo")
        #expect(reader.tables == .whole)
        #expect(reader.routines == .partial)
        #expect(reader.partlyShown == partly("child"))

        let owner = try await read(.mssql, [("HAS_PERMS_BY_NAME", [["1", "1"]]), ("sys.tables", [])], schema: "dbo")
        #expect(owner == .whole)
    }

    @Test("Oracle: each kind has its own right, and a key to an unseen table shows its table in part")
    func oracle() async throws {
        let reader = try await read(
            .oracle, [("session_privs", [["0", "0", "1"]]), ("all_constraints", [["CHILD"]])], schema: "SHOP"
        )
        #expect(reader.tables == .partial)
        #expect(reader.triggers == .whole)
        #expect(reader.partlyShown == partly("CHILD"))
        #expect(try await read(.oracle, [("session_privs", [["1", "1", "1"]])], schema: "SHOP") == .whole)
    }

    @Test("ClickHouse: a table whose SHOW CREATE TABLE is refused is shown in part")
    func clickhouse() async throws {
        let seen = try await read(.clickhouse, [("`parent`", [["CREATE TABLE"]])])
        #expect(seen.partlyShown == partly("child"))
    }
}
