//
//  PostgreSQLTableAccessTests.swift
//  PostgreSQLDriverTests
//

import Foundation
import TableProPluginKit
import TableProPostgreSQLCore
import Testing

// The ACL text and the statements are what PostgreSQL 18.7 and its pg_dump gave for the same table.
struct PostgreSQLTableAccessTests {
    private static let v18 = PostgreSQLCapabilities(serverVersion: 180_007)
    private static let v16 = PostgreSQLCapabilities(serverVersion: 160_004)

    private static let ordersRows: [[String?]] = [
        ["0", #""sales"."orders""#, "r", "app_owner",
         #"{app_owner=arwdDxtm/app_owner,support=a*r*/app_owner,reporting=r/app_owner,=r/app_owner,analyst=m/app_owner,analyst=r/support}"#,
         nil, "0"],
        ["0", #""sales"."orders""#, "r", nil, #"{"\"Data Team\"=r/app_owner"}"#, "customer_id", "2"],
        ["0", #""sales"."orders""#, "r", nil, #"{"\"Data Team\"=w/app_owner"}"#, "notes", "10"]
    ]

    @Test("An ACL item reads its grantee, privileges, grant options and grantor, quoted names included")
    func parsesItems() throws {
        let item = try #require(PostgreSQLTableAccess.parseItem("support=a*r*/app_owner"))
        #expect(item.grantee == "support")
        #expect(item.grantor == "app_owner")
        #expect(item.privileges == ["a", "r"])
        #expect(item.grantable == ["a", "r"])

        let publicItem = try #require(PostgreSQLTableAccess.parseItem("=r/app_owner"))
        #expect(publicItem.grantee.isEmpty)

        let quoted = try #require(PostgreSQLTableAccess.parseItem(#""Data ""Team"""=w/"o'brien x""#))
        #expect(quoted.grantee == #"Data "Team""#)
        #expect(quoted.grantor == "o'brien x")
        #expect(PostgreSQLTableAccess.parseItem("broken") == nil)
    }

    @Test("The statements are pg_dump's: revokes, the owner's own grants, then the rest, a grantor's under its name")
    func statementsMatchPgDump() {
        let relations = PostgreSQLTableAccess.relations(from: Self.ordersRows)
        let ddl = PostgreSQLTableAccess.statements(for: relations, capabilities: Self.v18)

        #expect(ddl.ownership == [#"ALTER TABLE "sales"."orders" OWNER TO "app_owner";"#])
        #expect(ddl.privileges == [
            #"GRANT SELECT,INSERT ON TABLE "sales"."orders" TO "support" WITH GRANT OPTION;"#,
            #"GRANT SELECT ON TABLE "sales"."orders" TO "reporting";"#,
            #"GRANT SELECT ON TABLE "sales"."orders" TO PUBLIC;"#,
            #"GRANT MAINTAIN ON TABLE "sales"."orders" TO "analyst";"#,
            #"SET SESSION AUTHORIZATION "support";"#,
            #"GRANT SELECT ON TABLE "sales"."orders" TO "analyst";"#,
            "RESET SESSION AUTHORIZATION;",
            #"GRANT SELECT("customer_id") ON TABLE "sales"."orders" TO "Data Team";"#,
            #"GRANT UPDATE("notes") ON TABLE "sales"."orders" TO "Data Team";"#
        ])
    }

    @Test("A sequence the table's defaults read takes the owner too, so its OWNED BY after the table holds")
    func dependentSequenceTakesTheOwner() {
        let relations = PostgreSQLTableAccess.relations(from: Self.ordersRows + [
            ["1000000", #""sales"."orders_id_seq""#, "S", "app_owner", "{app_owner=rwU/app_owner,support=U/app_owner}", nil, "0"]
        ])
        let ddl = PostgreSQLTableAccess.statements(for: relations, capabilities: Self.v18)
        #expect(ddl.ownership == [
            #"ALTER TABLE "sales"."orders" OWNER TO "app_owner";"#,
            #"ALTER SEQUENCE "sales"."orders_id_seq" OWNER TO "app_owner";"#
        ])
        #expect(ddl.privileges.last == #"GRANT USAGE ON SEQUENCE "sales"."orders_id_seq" TO "support";"#)
        #expect(PostgreSQLTableAccess.query(schema: "sales", table: "orders").contains("seq.relkind = 'S'"))
    }

    // pg_dump 18.7 for app.items: no owner statement for either identity sequence, then each sequence's grants.
    @Test("An identity column's sequence gets its grants under the name the DDL gives it, and no owner of its own")
    func identitySequenceGrants() {
        let relations = PostgreSQLTableAccess.relations(from: [
            ["0", "app.items", "r", "app_owner", "{app_owner=arwdDxtm/app_owner,writer=ar/app_owner}", nil, "0", "f"],
            ["1000000", #"app."Custom Big Seq""#, "S", "app_owner", "{app_owner=rwU/app_owner,reader=rw/app_owner}", nil, "0", "t"],
            ["1000000", "app.items_id_seq", "S", "app_owner", "{app_owner=rwU/app_owner,writer=U/app_owner}", nil, "0", "t"]
        ])
        #expect(relations.map(\.isIdentitySequence) == [false, true, true])
        let ddl = PostgreSQLTableAccess.statements(for: relations, capabilities: Self.v18)
        #expect(ddl.ownership == ["ALTER TABLE app.items OWNER TO \"app_owner\";"])
        #expect(ddl.privileges == [
            "GRANT SELECT,INSERT ON TABLE app.items TO \"writer\";",
            #"GRANT SELECT,UPDATE ON SEQUENCE app."Custom Big Seq" TO "reader";"#,
            "GRANT USAGE ON SEQUENCE app.items_id_seq TO \"writer\";"
        ])
    }

    @Test("The access read follows an identity column's own sequence as well as a default's")
    func accessQueryReadsIdentitySequences() {
        let sql = PostgreSQLTableAccess.query(schema: "app", table: "items")
        #expect(sql.contains("dep.deptype = 'i'"))
        #expect(sql.contains("own.refobjid = c.oid"))
        #expect(sql.contains("rels.is_identity"))
        #expect(PostgreSQLCatalogQualificationTests.unqualifiedCalls(in: sql).isEmpty)
    }

    @Test("A NULL ACL is the default and writes only the owner")
    func defaultACLWritesOnlyTheOwner() {
        let relations = PostgreSQLTableAccess.relations(from: [["0", #""sales"."plain""#, "r", "app_owner", nil, nil, "0"]])
        let ddl = PostgreSQLTableAccess.statements(for: relations, capabilities: Self.v18)
        #expect(ddl.ownership == [#"ALTER TABLE "sales"."plain" OWNER TO "app_owner";"#])
        #expect(ddl.privileges.isEmpty)

        let info = PostgreSQLTableAccess.privileges(of: relations[0], capabilities: Self.v18)
        #expect(info.map(\.privilege) == ["SELECT", "INSERT", "UPDATE", "DELETE", "TRUNCATE", "REFERENCES", "TRIGGER", "MAINTAIN"])
        #expect(info.allSatisfy { $0.grantee == "app_owner" && $0.isGrantable && $0.principal?.name == "app_owner" })
    }

    @Test("An owner that revoked one of its own privileges is revoked in full and granted the rest, before 17 too")
    func ownerRevocation() {
        let relations = PostgreSQLTableAccess.relations(from: [
            ["0", #""app"."orders""#, "r", "alice", "{alice=arwdxt/alice,bob=arwdDxt/alice}", nil, "0"]
        ])
        let ddl = PostgreSQLTableAccess.statements(for: relations, capabilities: Self.v16)
        #expect(ddl.privileges == [
            #"REVOKE ALL ON TABLE "app"."orders" FROM "alice";"#,
            #"GRANT SELECT,INSERT,REFERENCES,DELETE,TRIGGER,UPDATE ON TABLE "app"."orders" TO "alice";"#,
            #"GRANT ALL ON TABLE "app"."orders" TO "bob";"#
        ])
    }

    @Test("A partition the script creates gets its own owner and grants; views use their own keyword")
    func partitionsAndViews() {
        let relations = PostgreSQLTableAccess.relations(from: [
            ["0", #""sales"."events""#, "p", "app_owner", "{app_owner=arwdDxtm/app_owner,reporting=r/app_owner}", nil, "0"],
            ["1", #""sales"."events_2026""#, "r", "app_owner", nil, nil, "0"]
        ])
        let ddl = PostgreSQLTableAccess.statements(for: relations, capabilities: Self.v18)
        #expect(ddl.ownership == [
            #"ALTER TABLE "sales"."events" OWNER TO "app_owner";"#,
            #"ALTER TABLE "sales"."events_2026" OWNER TO "app_owner";"#
        ])
        #expect(ddl.privileges == [#"GRANT SELECT ON TABLE "sales"."events" TO "reporting";"#])

        #expect(PostgreSQLTableAccess.ownerKeyword(relkind: "v") == "VIEW")
        #expect(PostgreSQLTableAccess.ownerKeyword(relkind: "m") == "MATERIALIZED VIEW")
        #expect(PostgreSQLTableAccess.ownerKeyword(relkind: "f") == "FOREIGN TABLE")
    }

    @Test("The pane lists PUBLIC and predefined roles with no Users & Roles entry, and column grants by column")
    func paneRows() {
        let relations = PostgreSQLTableAccess.relations(from: Self.ordersRows)
        let privileges = PostgreSQLTableAccess.privileges(of: relations[0], capabilities: Self.v18)
        let publicGrant = privileges.first { $0.grantee == nil }
        #expect(publicGrant?.privilege == "SELECT")
        #expect(publicGrant?.principal == nil)
        #expect(privileges.filter { $0.grantee == "support" }.map(\.privilege) == ["SELECT", "INSERT"])
        #expect(privileges.filter { $0.grantee == "support" }.allSatisfy { $0.isGrantable })
        #expect(privileges.filter { $0.column == "notes" }.map(\.privilege) == ["UPDATE"])

        let predefined = PostgreSQLTableAccess.relations(from: [
            ["0", #""app"."t""#, "r", "alice", "{alice=arwdDxtm/alice,pg_monitor=r/alice}", nil, "0"]
        ])
        let monitor = PostgreSQLTableAccess.privileges(of: predefined[0], capabilities: Self.v18).first { $0.grantee == "pg_monitor" }
        #expect(monitor != nil)
        #expect(monitor?.principal == nil)
    }

    @Test("The read lists the relation, its partitions and its column ACLs under the names it was given")
    func queryNamesTheRelation() {
        let sql = PostgreSQLTableAccess.query(schema: "sa'les", table: "orders")
        #expect(sql.contains("c.relname = 'orders'"))
        #expect(sql.contains("n.nspname = 'sa''les'"))
        #expect(sql.contains("WITH RECURSIVE parts AS"))
        #expect(sql.contains("a.attacl IS NOT NULL"))
    }
}

// One table's DDL shown alone, and the pieces a dump runs after the rows.
struct PostgreSQLStandaloneTableDDLTests {
    private static let v18 = PostgreSQLCapabilities(serverVersion: 180_007)

    private static func catalog(_ recorder: CatalogReadRecorder, capabilities: PostgreSQLCapabilities = v18) -> PostgreSQLCatalogExport {
        PostgreSQLCatalogExport(
            read: recorder.postgreSQLRead,
            currentSchema: "app",
            capabilities: capabilities,
            catalogCapabilities: capabilities,
            catalogPresence: nil
        )
    }

    @Test("Enum types come first under their own schema, foreign keys and their comments after the table")
    func standaloneDDLQualifiesAndOrders() async throws {
        let enums = PostgreSQLSchemaQueries.qualifiedDependentEnumTypes(schema: "app", table: "orders")
        let keys = PostgreSQLTableDDL.foreignKeyStatementsQuery(schema: "app", table: "orders")
        let keyComments = PostgreSQLTableDDL.foreignKeyCommentsQuery(schema: "app", table: "orders")
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case enums: return [[#""shared".mood"#, "{ok,\"it's\"}"].cells]
            case keys: return [[#"ALTER TABLE ONLY app.orders ADD CONSTRAINT fk_parent FOREIGN KEY (parent_id) REFERENCES app.parent(id)"#].cells]
            case keyComments: return [[#"COMMENT ON CONSTRAINT fk_parent ON app.orders IS 'parent'"#].cells]
            default: return []
            }
        }
        let ddl = try await Self.catalog(recorder).fetchStandaloneTableDDL(table: "orders", schema: nil)

        #expect(ddl.before == [#"CREATE TYPE "shared".mood AS ENUM ('ok', 'it''s');"#])
        #expect(ddl.after == [
            "ALTER TABLE ONLY app.orders ADD CONSTRAINT fk_parent FOREIGN KEY (parent_id) REFERENCES app.parent(id)",
            "COMMENT ON CONSTRAINT fk_parent ON app.orders IS 'parent'"
        ])
    }

    @Test("A NOT VALID check and the post-data statements follow the indexes")
    func notValidChecksFollowIndexes() async throws {
        let checks = PostgreSQLSchemaQueries.notValidChecksQuery(schema: "app", table: "orders")
        let postData = PostgreSQLTableDDL.postDataQuery(schema: "app", table: "orders", capabilities: Self.v18)
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case checks: return [["ALTER TABLE app.orders ADD CONSTRAINT nv CHECK (a > 0) NOT VALID", "orders"].cells]
            case postData: return [["ALTER TABLE app.orders ENABLE ROW LEVEL SECURITY", "orders"].cells]
            default: return []
            }
        }
        let ddl = try await Self.catalog(recorder).fetchIndexDDL(table: "orders", schema: nil)
        #expect(ddl == [
            "ALTER TABLE app.orders ADD CONSTRAINT nv CHECK (a > 0) NOT VALID",
            "ALTER TABLE app.orders ENABLE ROW LEVEL SECURITY"
        ])
    }

    @Test("Constraints in CREATE TABLE are named and leave NOT VALID checks out")
    func constraintsAreNamed() {
        let sql = PostgreSQLSchemaQueries.tableDDLConstraintsQuery(schema: "app", table: "orders")
        #expect(sql.contains("'CONSTRAINT ' || pg_catalog.quote_ident(con.conname)"))
        #expect(sql.contains("(con.contype <> 'c' OR con.convalidated)"))
        let bulk = PostgreSQLSchemaQueries.allTablesDDLConstraintsQuery(schema: "app", capabilities: Self.v18)
        #expect(bulk.contains("(con.contype <> 'c' OR con.convalidated)"))
    }

    @Test("Row-level security and replica identity are read only where the server has them")
    func postDataFollowsTheServerVersion() {
        let v94 = PostgreSQLTableDDL.postDataQuery(schema: "app", table: "t", capabilities: PostgreSQLCapabilities(serverVersion: 90_400))
        #expect(v94.contains("relreplident"))
        #expect(!v94.contains("pg_policy"))
        let v96 = PostgreSQLTableDDL.postDataQuery(schema: "app", table: "t", capabilities: PostgreSQLCapabilities(serverVersion: 90_600))
        #expect(v96.contains("pg_policy"))
        #expect(!v96.contains("polpermissive"))
        #expect(PostgreSQLTableDDL.postDataQuery(schema: "app", table: "t", capabilities: Self.v18).contains("polpermissive"))
    }

    @Test("An inherited NOT VALID check is left to the parent's, for a partition and an inheritance child alike")
    func inheritedNotValidChecks() {
        let sql = PostgreSQLSchemaQueries.notValidChecksQuery(schema: "app", table: "t")
        #expect(sql.contains("AND con.conislocal"))
        #expect(!sql.contains("relispartition"))
    }

    @Test("A rule keeps its firing mode, and comments go only to constraints and indexes the script creates")
    func postDataKeepsRuleModesAndCreatedObjects() {
        let sql = PostgreSQLTableDDL.postDataQuery(schema: "app", table: "t", capabilities: Self.v18)
        #expect(sql.contains("' DISABLE RULE '"))
        #expect(sql.contains("r.ev_enabled IN ('D', 'R', 'A')"))
        #expect(sql.contains("con.contype IN ('p', 'u', 'c', 'x')"))
        #expect(sql.contains("i.indexrelid") && sql.contains("AND i.indisvalid"))
    }
}
