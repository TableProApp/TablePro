import Foundation
@testable import TableProMobile
import TableProMySQLCore
import TableProPluginKit
import Testing

struct MySQLSelfReferenceTests {
    private static let checks = "SELECT @@foreign_key_checks"
    private static let staffKeys = MySQLObjectQueries.foreignKeyColumns(schema: "shop", table: "staff")
    private static let staffActions = MySQLObjectQueries.referentialActions(schema: "shop", table: "staff")
    private static let staffColumns = MySQLObjectQueries.columnCatalog(
        schema: "shop", table: "staff", projectsGenerationExpression: true
    )
    private static let pointedAt = MySQLObjectQueries.columnsPointedAt(schema: "shop", table: "staff")

    private func reads(
        onDelete: PluginCellValue = "NO ACTION", nullable: PluginCellValue = "YES", pointedAt: PluginCellValue = "id",
        checks: PluginCellValue = "1"
    ) -> RecordedCatalogReads {
        RecordedCatalogReads([
            Self.checks: [[checks]],
            Self.staffKeys: [
                ["staff", "fk_boss", "boss_id", "shop", "staff", "id"],
                ["staff", "fk_team", "team_id", "hr", "teams", "id"],
            ],
            Self.staffActions: [
                ["staff", "fk_boss", onDelete, "NO ACTION"],
                ["staff", "fk_team", "NO ACTION", "NO ACTION"],
            ],
            Self.staffColumns: [
                ["staff", "id", "int", nil, "NO", "PRI", nil, "", "", nil],
                ["staff", "boss_id", "int", nil, nullable, "MUL", nil, "", "", nil],
                ["staff", "team_id", "int", nil, "YES", "MUL", nil, "", "", nil],
            ],
            Self.pointedAt: [[pointedAt]],
        ])
    }

    private func selfReference(_ reads: RecordedCatalogReads) async throws -> SelfReferencingTable? {
        try await MySQLExportCatalog(
            banner: "8.0.36",
            flavor: .mysql,
            activeDatabase: "shop",
            quote: { "`\($0)`" },
            run: { try reads.result($0) },
            schemaNamesAreCaseSensitive: { false },
            settlesBlindness: { _ in false }
        ).selfReference(of: "staff", database: "shop")
    }

    @Test("The key into the table itself is cleared, and every key of the table is counted")
    func readsTheTablesKeys() async throws {
        let found = try #require(try await selfReference(reads()))

        #expect(found.clearableColumns == ["boss_id"])
        #expect(found.keyChecks.map(\.constraint) == ["fk_boss", "fk_team"])
        #expect(found.keyChecks.map(\.sql) == [
            "SELECT COUNT(*) FROM `shop`.`staff` c WHERE c.`boss_id` IS NOT NULL"
                + " AND NOT EXISTS (SELECT 1 FROM `shop`.`staff` p WHERE p.`id` = c.`boss_id`)",
            "SELECT COUNT(*) FROM `shop`.`staff` c WHERE c.`team_id` IS NOT NULL"
                + " AND NOT EXISTS (SELECT 1 FROM `hr`.`teams` p WHERE p.`id` = c.`team_id`)",
        ])
    }

    @Test("A key that takes no NULL, one another key points at and one the server clears itself are left alone")
    func keysThatAreNotCleared() async throws {
        let catalogs = [reads(nullable: "NO"), reads(pointedAt: "BOSS_ID"), reads(onDelete: "SET NULL")]
        for catalog in catalogs {
            let found = try #require(try await selfReference(catalog))
            #expect(found.clearableColumns.isEmpty)
            #expect(found.keyChecks.count == 2)
        }
    }

    @Test("A session that checks no keys, and a table with none into itself, need nothing")
    func nothingToDo() async throws {
        #expect(try await selfReference(reads(checks: "0")) == nil)
        #expect(try await selfReference(RecordedCatalogReads()) == nil)
        let elsewhere = RecordedCatalogReads([
            Self.staffKeys: [["staff", "fk_old", "old_id", "archive", "staff", "id"]],
            Self.staffActions: [["staff", "fk_old", "NO ACTION", "NO ACTION"]],
        ])
        #expect(try await selfReference(elsewhere) == nil)
    }
}
