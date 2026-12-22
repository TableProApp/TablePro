import Foundation
import TableProPluginKit
import Testing

struct PostgreSQLPrincipalRevokeTests {
    private static let grantee = PluginPrincipalRef(name: "Report\"er")

    private static func table(_ name: String = "Order Lines") -> PluginPrivilegeScope {
        .table(database: "shop", schema: "Sales", table: name)
    }

    private static func column(_ name: String, table: String = "Order Lines") -> PluginPrivilegeScope {
        .column(database: "shop", schema: "Sales", table: table, column: name)
    }

    private static func revoke(_ grants: [PluginGrantInfo], held: [PluginGrantInfo]?) -> [String]? {
        PostgreSQLCatalogExport.generateRevokeSQL(
            changeSet: PluginPrincipalChangeSet(principal: grantee, grantsToRemove: grants),
            held: held
        )
    }

    @Test("A table revoke grants back the column grant of the same privilege it takes along")
    func tableRevokeRegrantsColumns() {
        let held = [
            PluginGrantInfo(privilege: "SELECT", scope: Self.table()),
            PluginGrantInfo(privilege: "SELECT", scope: Self.column("Unit Price"))
        ]

        let statements = Self.revoke([PluginGrantInfo(privilege: "SELECT", scope: Self.table())], held: held)

        #expect(statements == [
            "REVOKE SELECT ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\"",
            "GRANT SELECT (\"Unit Price\") ON TABLE \"Sales\".\"Order Lines\" TO \"Report\"\"er\""
        ])
    }

    @Test("A grantable column grant comes back WITH GRANT OPTION, apart from one that is not")
    func grantableColumnKeepsItsOption() {
        let held = [
            PluginGrantInfo(privilege: "SELECT", scope: Self.column("Qty")),
            PluginGrantInfo(privilege: "UPDATE", scope: Self.column("Unit Price"), isGrantable: true)
        ]

        let statements = Self.revoke([
            PluginGrantInfo(privilege: "SELECT", scope: Self.table()),
            PluginGrantInfo(privilege: "UPDATE", scope: Self.table())
        ], held: held)

        #expect(statements == [
            "REVOKE SELECT, UPDATE ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\"",
            "GRANT SELECT (\"Qty\") ON TABLE \"Sales\".\"Order Lines\" TO \"Report\"\"er\"",
            "GRANT UPDATE (\"Unit Price\") ON TABLE \"Sales\".\"Order Lines\" TO \"Report\"\"er\" WITH GRANT OPTION"
        ])
    }

    @Test("A column grant of another privilege or on another table stays as it is")
    func otherPrivilegeOrTableIsLeftAlone() {
        let held = [
            PluginGrantInfo(privilege: "INSERT", scope: Self.column("Qty")),
            PluginGrantInfo(privilege: "SELECT", scope: Self.column("Qty", table: "Order Items"))
        ]

        let statements = Self.revoke([PluginGrantInfo(privilege: "SELECT", scope: Self.table())], held: held)

        #expect(statements == ["REVOKE SELECT ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\""])
    }

    @Test("A table spelled in the other Unicode normalization is another table")
    func normalizationSpellingsAreTwoTables() {
        let held = [PluginGrantInfo(privilege: "SELECT", scope: Self.column("Qty", table: "Cafe\u{301}"))]

        let statements = Self.revoke([PluginGrantInfo(privilege: "SELECT", scope: Self.table("Caf\u{E9}"))], held: held)

        #expect(statements == ["REVOKE SELECT ON TABLE \"Sales\".\"Caf\u{E9}\" FROM \"Report\"\"er\""])
    }

    @Test("Two spellings of a column the table revoke takes along come back as two grants")
    func normalizationSpellingsOfAColumnAreTwoGrants() {
        let held = [
            PluginGrantInfo(privilege: "SELECT", scope: Self.column("Caf\u{E9}")),
            PluginGrantInfo(privilege: "SELECT", scope: Self.column("Cafe\u{301}"))
        ]

        let statements = Self.revoke([PluginGrantInfo(privilege: "SELECT", scope: Self.table())], held: held)

        #expect(statements?.map { Array($0.utf8) } == [
            "REVOKE SELECT ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\"",
            "GRANT SELECT (\"Caf\u{E9}\") ON TABLE \"Sales\".\"Order Lines\" TO \"Report\"\"er\"",
            "GRANT SELECT (\"Cafe\u{301}\") ON TABLE \"Sales\".\"Order Lines\" TO \"Report\"\"er\""
        ].map { Array($0.utf8) })
    }

    @Test("The column grants read for a revoke say which ones a table revoke from this session takes along")
    func columnGrantsReadNamesTheRevokingRole() {
        let sql = PostgreSQLPrincipalQueries.columnGrants(role: "r")
        #expect(sql.contains("(s.acl).grantor = CASE"))
        #expect(sql.contains("pg_catalog.pg_has_role(current_user, s.relowner, 'USAGE') THEN s.relowner"))
    }

    @Test("A column grant the same change revokes is not granted back")
    func columnRevokedInTheSameChangeStaysRevoked() {
        let held = [
            PluginGrantInfo(privilege: "SELECT", scope: Self.column("Qty")),
            PluginGrantInfo(privilege: "SELECT", scope: Self.column("Unit Price"))
        ]

        let statements = Self.revoke([
            PluginGrantInfo(privilege: "SELECT", scope: Self.table()),
            PluginGrantInfo(privilege: "SELECT", scope: Self.column("Qty"))
        ], held: held)

        #expect(statements == [
            "REVOKE SELECT, SELECT (\"Qty\") ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\"",
            "GRANT SELECT (\"Unit Price\") ON TABLE \"Sales\".\"Order Lines\" TO \"Report\"\"er\""
        ])
    }

    @Test("A table revoke for a grantee whose grants were never read is refused")
    func tableRevokeWithoutHeldGrantsIsRefused() {
        #expect(Self.revoke([PluginGrantInfo(privilege: "SELECT", scope: Self.table())], held: nil) == nil)
    }

    @Test("A table revoke that names no schema is refused")
    func unqualifiedTableRevokeIsRefused() {
        let unqualified = PluginPrivilegeScope.table(database: "shop", schema: nil, table: "Order Lines")

        #expect(Self.revoke([PluginGrantInfo(privilege: "SELECT", scope: unqualified)], held: []) == nil)
    }

    @Test("A column revoke needs no held grants")
    func columnRevokeNeedsNoHeldGrants() {
        let statements = Self.revoke([PluginGrantInfo(privilege: "SELECT", scope: Self.column("Qty"))], held: nil)

        #expect(statements == ["REVOKE SELECT (\"Qty\") ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\""])
    }
}
