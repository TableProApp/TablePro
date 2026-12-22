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

    private static func plan(
        _ grants: [PluginGrantInfo],
        held: [PluginGrantInfo]?,
        kept: [PluginGrantInfo] = [],
        undecided: [PluginGrantInfo] = []
    ) -> PostgreSQLRevokePlan {
        PostgreSQLCatalogExport.revokePlan(
            changeSet: PluginPrincipalChangeSet(principal: grantee, grantsToRemove: grants),
            held: held.map {
                PostgreSQLRevokeBasis(taken: $0.map(Self.byOwner), kept: kept.map(Self.byOwner), undecided: undecided.map(Self.byOwner))
            }
        )
    }

    private static func byOwner(_ grant: PluginGrantInfo) -> PostgreSQLRevokeBasis.Held {
        PostgreSQLRevokeBasis.Held(grant: grant, grantor: "Owner")
    }

    private static func revoke(
        _ grants: [PluginGrantInfo],
        held: [PluginGrantInfo]?,
        undecided: [PluginGrantInfo] = []
    ) -> [String]? {
        plan(grants, held: held, undecided: undecided).statements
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
            "REVOKE SELECT ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\"",
            "REVOKE UPDATE ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\"",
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

    @Test("Every grant read weighs each role the session inherits a grant option from")
    func grantReadsWeighInheritedGrantors() {
        let reads = [
            (PostgreSQLPrincipalQueries.databaseGrants(role: "r"), "datdba", "o.datacl"),
            (PostgreSQLPrincipalQueries.schemaGrants(role: "r"), "nspowner", "o.nspacl"),
            (PostgreSQLPrincipalQueries.tableGrants(role: "r"), "relowner", "o.relacl"),
            (PostgreSQLPrincipalQueries.columnGrants(role: "r"), "relowner", "pg_catalog.array_cat(o.relacl, o.attacl)")
        ]
        for (sql, owner, options) in reads {
            #expect(sql.contains("WHEN s.session_is_super OR s.session_role = s.\(owner) THEN"))
            #expect(sql.contains("WHERE pg_catalog.pg_has_role(me.oid, c.role, 'USAGE')"))
            #expect(sql.contains("SELECT o.\(owner) AS role"))
            #expect(sql.contains("pg_catalog.aclexplode(\(options)) item"))
            #expect(sql.contains("ELSE 'undecided'"))
        }
    }

    @Test("A revoke of a grant another role made, or one of several roles could have, is refused")
    func revokeTheServerWouldNotRunIsRefused() {
        let schemaGrant = PluginGrantInfo(privilege: "USAGE", scope: .schema(database: "shop", schema: "Sales"))
        let tableGrant = PluginGrantInfo(privilege: "SELECT", scope: Self.table(), isGrantable: true)

        let kept = Self.plan([schemaGrant], held: [], kept: [schemaGrant])
        let undecided = Self.plan([PluginGrantInfo(privilege: "SELECT", scope: Self.table())], held: [], undecided: [tableGrant])

        #expect(kept.statements == nil)
        #expect(kept.refusal?.contains("\"Owner\"") == true)
        #expect(undecided.statements == nil)
        #expect(undecided.refusal != kept.refusal)
    }

    @Test("A privilege several roles granted names them all, since no one role's revoke takes it")
    func privilegeSeveralRolesGrantedNamesThemAll() {
        let grant = PluginGrantInfo(privilege: "SELECT", scope: Self.table())
        let basis = PostgreSQLRevokeBasis(
            taken: [PostgreSQLRevokeBasis.Held(grant: grant, grantor: "Ana")],
            kept: [PostgreSQLRevokeBasis.Held(grant: grant, grantor: "Ben")]
        )

        let plan = PostgreSQLCatalogExport.revokePlan(
            changeSet: PluginPrincipalChangeSet(principal: Self.grantee, grantsToRemove: [grant]),
            held: basis
        )

        #expect(plan.statements == nil)
        #expect(plan.refusal?.contains("\"Ana\", \"Ben\"") == true)
    }

    @Test("Many tables revoked at once go one statement each, in the order staged")
    func manyTablesKeepTheirOrder() {
        let grants = (0..<300).map { PluginGrantInfo(privilege: "SELECT", scope: Self.table("T\($0)")) }

        let statements = Self.revoke(grants, held: [])

        #expect(statements?.count == 300)
        #expect(statements?.first == "REVOKE SELECT ON TABLE \"Sales\".\"T0\" FROM \"Report\"\"er\"")
        #expect(statements?.last == "REVOKE SELECT ON TABLE \"Sales\".\"T299\" FROM \"Report\"\"er\"")
    }

    // Matched pair by pair, the plan compared each of these held grants with each removal.
    @Test("A revoke across thousands of held tables keeps each table's column grant", .timeLimit(.minutes(1)))
    func bulkRevokeOverAHeldBasis() {
        let tables = (0..<4000).map { "T\($0)" }
        let grants = tables.map { PluginGrantInfo(privilege: "SELECT", scope: Self.table($0)) }
        let held = grants + tables.map { PluginGrantInfo(privilege: "SELECT", scope: Self.column("Qty", table: $0)) }

        let statements = Self.revoke(grants, held: held)

        #expect(statements?.count == 8000)
        #expect(statements?.first == "REVOKE SELECT ON TABLE \"Sales\".\"T0\" FROM \"Report\"\"er\"")
        #expect(statements?.last == "GRANT SELECT (\"Qty\") ON TABLE \"Sales\".\"T3999\" TO \"Report\"\"er\"")
    }

    @Test("Database and schema privileges go one per statement")
    func databaseAndSchemaRevokesGoOnePrivilegeAtATime() {
        let statements = Self.revoke([
            PluginGrantInfo(privilege: "CONNECT", scope: .database("shop")),
            PluginGrantInfo(privilege: "CREATE", scope: .database("shop")),
            PluginGrantInfo(privilege: "USAGE", scope: .schema(database: "shop", schema: "Sales"))
        ], held: nil)

        #expect(statements == [
            "REVOKE CONNECT ON DATABASE \"shop\" FROM \"Report\"\"er\"",
            "REVOKE CREATE ON DATABASE \"shop\" FROM \"Report\"\"er\"",
            "REVOKE USAGE ON SCHEMA \"Sales\" FROM \"Report\"\"er\""
        ])
    }

    @Test("A table revoke whose column grant could go either way is refused, with the reason")
    func undecidedColumnGrantRefusesTheTableRevoke() {
        let undecided = [PluginGrantInfo(privilege: "SELECT", scope: Self.column("Qty"))]

        let plan = Self.plan([PluginGrantInfo(privilege: "SELECT", scope: Self.table())], held: [], undecided: undecided)

        #expect(plan.statements == nil)
        #expect(plan.refusal?.isEmpty == false)
    }

    @Test("An undecided grant of another privilege refuses nothing")
    func undecidedGrantOfAnotherPrivilegeIsFine() {
        let undecided = [
            PluginGrantInfo(privilege: "UPDATE", scope: Self.column("Qty")),
            PluginGrantInfo(privilege: "UPDATE", scope: Self.table())
        ]

        let statements = Self.revoke([PluginGrantInfo(privilege: "SELECT", scope: Self.table())], held: [], undecided: undecided)

        #expect(statements == ["REVOKE SELECT ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\""])
    }

    @Test("A column revoke of an undecided grant is refused, as the server may keep it")
    func columnRevokeOfAnUndecidedGrantIsRefused() {
        let column = PluginGrantInfo(privilege: "SELECT", scope: Self.column("Unit Price"))

        let plan = Self.plan([column], held: [], undecided: [column])

        #expect(plan.statements == nil)
        #expect(plan.refusal?.contains("\"Owner\"") == true)
    }

    @Test("Column grants of two privileges come back in a statement each")
    func regrantsGoOnePrivilegeAtATime() {
        let held = [
            PluginGrantInfo(privilege: "SELECT", scope: Self.column("Qty")),
            PluginGrantInfo(privilege: "UPDATE", scope: Self.column("Qty")),
            PluginGrantInfo(privilege: "SELECT", scope: Self.column("Unit Price"))
        ]

        let statements = Self.revoke([
            PluginGrantInfo(privilege: "SELECT", scope: Self.table()),
            PluginGrantInfo(privilege: "UPDATE", scope: Self.table())
        ], held: held)

        #expect(statements == [
            "REVOKE SELECT ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\"",
            "REVOKE UPDATE ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\"",
            "GRANT SELECT (\"Qty\", \"Unit Price\") ON TABLE \"Sales\".\"Order Lines\" TO \"Report\"\"er\"",
            "GRANT UPDATE (\"Qty\") ON TABLE \"Sales\".\"Order Lines\" TO \"Report\"\"er\""
        ])
    }

    @Test("A table privilege staged twice is revoked once")
    func tablePrivilegeStagedTwiceIsRevokedOnce() {
        let statements = Self.revoke([
            PluginGrantInfo(privilege: "SELECT", scope: Self.table()),
            PluginGrantInfo(privilege: "select", scope: Self.table(), isGrantable: true)
        ], held: [])

        #expect(statements == ["REVOKE SELECT ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\""])
    }

    @Test("The bytes a review keeps tell a taken grant from a kept or undecided one, NFC from NFD, and its grantor")
    func basisFingerprintTellsGrantsApart() {
        let composed = PluginGrantInfo(privilege: "SELECT", scope: Self.column("Caf\u{E9}"))
        let decomposed = PluginGrantInfo(privilege: "SELECT", scope: Self.column("Cafe\u{301}"))

        let taken = PostgreSQLRevokeBasis(taken: [Self.byOwner(composed)]).fingerprint
        #expect(taken == PostgreSQLRevokeBasis(taken: [Self.byOwner(composed)]).fingerprint)
        #expect(taken != PostgreSQLRevokeBasis(undecided: [Self.byOwner(composed)]).fingerprint)
        #expect(taken != PostgreSQLRevokeBasis(taken: [Self.byOwner(decomposed)]).fingerprint)
        #expect(taken != PostgreSQLRevokeBasis(kept: [Self.byOwner(composed)]).fingerprint)
        #expect(taken != PostgreSQLRevokeBasis(taken: [PostgreSQLRevokeBasis.Held(grant: composed, grantor: "Other")]).fingerprint)
        #expect(taken != PostgreSQLRevokeBasis().fingerprint)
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
            "REVOKE SELECT ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\"",
            "REVOKE SELECT (\"Qty\") ON TABLE \"Sales\".\"Order Lines\" FROM \"Report\"\"er\"",
            "GRANT SELECT (\"Unit Price\") ON TABLE \"Sales\".\"Order Lines\" TO \"Report\"\"er\""
        ])
    }

    @Test("A table revoke for a grantee whose grants were never read is refused")
    func tableRevokeWithoutHeldGrantsIsRefused() {
        let plan = Self.plan([PluginGrantInfo(privilege: "SELECT", scope: Self.table())], held: nil)

        #expect(plan.statements == nil)
        #expect(plan.refusal?.isEmpty == false)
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
