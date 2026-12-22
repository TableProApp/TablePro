//
//  ObjectCopyPlannerOrderingTests.swift
//  TableProTests
//
//  What order the plan runs in. A foreign key inside a CREATE TABLE names a
//  table that has to exist already, and a view selects from a table.
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct ObjectCopyPlannerOrderingTests {
    private func selection(
        _ name: String,
        kind: CompareObjectKind = .table,
        schema: String? = "public",
        signature: String? = nil,
        owner: String? = nil
    ) -> ObjectCopySelection {
        ObjectCopySelection(kind: kind, name: name, schema: schema, signature: signature, owner: owner)
    }

    /// `schema: nil` on the table is what MySQL and PostgreSQL actually report, and it is the case
    /// the ordering used to get wrong.
    private func read(
        _ name: String,
        tableSchema: String? = nil,
        referencing parents: [String] = [],
        referencedSchema: String? = "public"
    ) -> TableStructureRead {
        TableStructureRead(
            table: PluginTableInfo(name: name, type: "TABLE", schema: tableSchema, comment: nil),
            columns: [PluginColumnInfo(name: "id", dataType: "int")],
            indexes: [],
            foreignKeys: parents.map { parent in
                PluginForeignKeyInfo(
                    name: "fk_\(name)_\(parent)",
                    column: "\(parent)_id",
                    referencedTable: parent,
                    referencedColumn: "id",
                    referencedSchema: referencedSchema
                )
            },
            metadata: nil,
            failure: nil
        )
    }

    private func parentsFirst(
        _ selections: [ObjectCopySelection],
        reads: [ObjectCopySelection: TableStructureRead]
    ) -> [ObjectCopySelection] {
        ObjectCopyPlanner.orderedByDependency(
            [(namespace: "public", tables: selections)], reads: reads
        )
    }

    @Test
    func aParentIsCreatedBeforeItsChild() {
        let orders = selection("orders")
        let customers = selection("customers")
        let reads: [ObjectCopySelection: TableStructureRead] = [
            orders: read("orders", referencing: ["customers"]),
            customers: read("customers")
        ]

        let ordered = parentsFirst([orders, customers], reads: reads)

        #expect(ordered.map(\.name) == ["customers", "orders"])
    }

    /// The regression this guards: `fetchTables` reports no schema while the foreign key reports
    /// one, so a node keyed `orders` never matched the dependency `public.customers`. Every edge
    /// vanished and the sort fell through to alphabetical order, which puts the child first.
    @Test
    func theEffectiveSchemaIsUsedWhenTheTableReportsNone() {
        let orders = selection("orders", schema: nil)
        let customers = selection("customers", schema: nil)
        let reads: [ObjectCopySelection: TableStructureRead] = [
            orders: read("orders", referencing: ["customers"], referencedSchema: "public"),
            customers: read("customers")
        ]

        let ordered = parentsFirst([orders, customers], reads: reads)

        #expect(ordered.map(\.name) == ["customers", "orders"],
            "the edge has to survive the schema the table itself does not report")
    }

    /// Sorted one scope at a time, a PostgreSQL database copy created `app.orders` before the
    /// `core.users` it references, because `app` was the first scope.
    @Test
    func aParentInAnotherScopeIsCreatedFirst() {
        let orders = selection("orders", schema: "app")
        let users = selection("users", schema: "core")
        let reads: [ObjectCopySelection: TableStructureRead] = [
            orders: read("orders", referencing: ["users"], referencedSchema: "core"),
            users: read("users")
        ]

        let ordered = ObjectCopyPlanner.orderedByDependency(
            [(namespace: "app", tables: [orders]), (namespace: "core", tables: [users])],
            reads: reads
        )

        #expect(ordered.map(\.qualifiedName) == ["core.users", "app.orders"])
    }

    /// Two tables whose names differ only in Unicode form are two nodes: the child of the first goes after it, and
    /// the second is no stand-in for either.
    @Test
    func twoSpellingsOfATableAreTwoNodes() {
        let composed = selection("caf\u{E9}")
        let decomposed = selection("cafe\u{301}")
        let reads: [ObjectCopySelection: TableStructureRead] = [
            decomposed: read("cafe\u{301}", referencing: ["caf\u{E9}"]),
            composed: read("caf\u{E9}")
        ]

        let ordered = parentsFirst([decomposed, composed], reads: reads)

        #expect(ordered.count == 2)
        #expect(ordered.first?.name.utf8.elementsEqual("caf\u{E9}".utf8) == true)
    }

    /// PostgreSQL holds quoted `K` and Kelvin `\u{212A}` side by side; both fold to `k`.
    @Test
    func aFoldedMatchPairsOnlyOneToOne() {
        let letter = selection("K")
        let kelvin = selection("\u{212A}")

        let intoOne = ObjectCopyPlanner.pairedByName([letter, kelvin], ["K"], name: { $0 })
        #expect(intoOne.map(\.0) == [letter], "the Kelvin table does not land in K")

        let both = ObjectCopyPlanner.pairedByName([kelvin], ["K", "\u{212A}"], name: { $0 })
        #expect(both.count == 1)
        #expect(both.first?.1.utf8.elementsEqual("\u{212A}".utf8) == true)

        let folded = ObjectCopyPlanner.pairedByName([selection("Orders")], ["orders"], name: { $0 })
        #expect(folded.map(\.1) == ["orders"], "a case fold still pairs one to one")

        let ambiguous = ObjectCopyPlanner.pairedByName([selection("Foo"), selection("FOO")], ["Foo", "foo"], name: { $0 })
        #expect(ambiguous.map(\.0.name) == ["Foo"], "FOO names neither Foo nor foo while both exist")

        let owners = ObjectCopyPlanner.pairedByName(
            [selection("audit", kind: .trigger, owner: "orders")],
            [("audit", "Orders"), ("audit", "orders")],
            name: { $0.0 },
            fits: { selection, read, exactly in
                exactly ? CatalogName.same(selection.owner, read.1) : ObjectCopyPlanner.foldsAlike(selection.owner ?? "", read.1)
            }
        )
        #expect(owners.map(\.1.1) == ["orders"], "the trigger on the table selected, not the other spelling's")

        let beside = ObjectCopyPlanner.pairedByName([kelvin], ["k"], name: { $0 }, rivals: [kelvin, selection("K")])
        #expect(beside.isEmpty, "Kelvin beside an unselected K in the source does not land in the target's k")

        let caseRival = ObjectCopyPlanner.pairedByName([selection("Foo")], ["FOO"], name: { $0 }, rivals: [selection("foo")])
        #expect(caseRival.isEmpty, "Foo beside an unselected foo in the source names neither in the target's FOO")

        let twoTriggers = ObjectCopyPlanner.pairedByName(
            [selection("audit", kind: .trigger, owner: "Orders"), selection("audit", kind: .trigger, owner: "orders")],
            [("audit", "ORDERS")],
            name: { $0.0 },
            fits: { selection, read, exactly in
                exactly ? CatalogName.same(selection.owner, read.1) : ObjectCopyPlanner.foldsAlike(selection.owner ?? "", read.1)
            }
        )
        #expect(twoTriggers.isEmpty, "two triggers on two spellings of a table do not share one target trigger")

        let lowerAndUpper = ObjectCopyPlanner.pairedByName([kelvin], ["k", "K"], name: { $0 })
        #expect(lowerAndUpper.isEmpty, "Kelvin names neither k nor K while both exist")

        let targets = ObjectCopyTargetObjects([selection("audit", kind: .trigger, owner: "K")])
        let kelvinOwner = selection("audit", kind: .trigger, owner: "\u{212A}")
        #expect(targets.matched([kelvinOwner]).matches.isEmpty, "a trigger on Kelvin does not stand for the trigger on K")
        let lowerOwner = selection("audit", kind: .trigger, owner: "k")
        #expect(targets.matched([lowerOwner]).matches.count == 1, "a trigger on k still finds the one on K")

        let besideItsTable = ObjectCopyTargetObjects([
            selection("audit", kind: .trigger, owner: "orders"), selection("Orders"), selection("orders")
        ])
        let onUpper = selection("audit", kind: .trigger, owner: "Orders")
        #expect(besideItsTable.matched([onUpper]).matches.isEmpty, "the target's Orders has no audit; orders' is another's")
        let onShouted = selection("audit", kind: .trigger, owner: "ORDERS")
        #expect(besideItsTable.matched([onShouted]).matches.isEmpty, "ORDERS names neither Orders nor orders")

        let viewsApart = ObjectCopyTargetObjects([
            selection("audit", kind: .trigger, owner: "orders"), selection("Orders", kind: .view), selection("orders", kind: .view)
        ])
        #expect(viewsApart.matched([onUpper]).matches.isEmpty, "a trigger on a view is weighed as on a table")

        let lone = ObjectCopyTargetObjects([selection("audit", kind: .trigger, owner: "orders")])
        let twoInSource = lone.matched([onUpper], rivals: [selection("Orders"), selection("orders")])
        #expect(twoInSource.matches.isEmpty, "the source holds Orders and orders, so the fold names neither")

        let targetView = ObjectCopyTargetObjects([selection("orders", kind: .view)])
        let sourceView = selection("Orders", kind: .view)
        #expect(targetView.matched([sourceView], rivals: [sourceView]).matches.count == 1)
        #expect(
            targetView.matched([sourceView], rivals: [sourceView, selection("orders")]).matches.isEmpty,
            "a source table orders beside the view Orders leaves the fold unsettled"
        )

        let twoOwners = ObjectCopyTargetObjects([
            selection("audit", kind: .trigger, owner: "K"), selection("audit", kind: .trigger, owner: "k")
        ])
        #expect(twoOwners.matched([kelvinOwner]).matches.isEmpty, "a trigger on Kelvin names neither the one on K nor on k")
        #expect(twoOwners.matched([kelvinOwner]).ambiguous == [kelvinOwner], "and is not taken as absent from the target")

        let rivalled = ObjectCopyPlanner.pairing([selection("Orders")], ["orders"], name: { $0 }, rivals: [selection("orders")])
        #expect(rivalled.pairs.isEmpty)
        #expect(rivalled.ambiguous.map(\.name) == ["Orders"], "a rivalled fold is held back, not read as a missing table")

        let composed = ObjectCopyPlanner.pairing([selection("caf\u{E9}")], ["cafe\u{301}"], name: { $0 })
        #expect(composed.pairs.isEmpty)
        #expect(composed.ambiguous.count == 1, "a collation may equate the two spellings, so the table is not absent")

        let view = selection("caf\u{E9}", kind: .view)
        let decomposedView = ObjectCopyTargetObjects([selection("cafe\u{301}", kind: .view)]).matched([view])
        #expect(decomposedView.matches.isEmpty && decomposedView.ambiguous == [view], "and neither is the view")

        let onComposed = selection("audit", kind: .trigger, owner: "caf\u{E9}")
        let onDecomposed = ObjectCopyTargetObjects([selection("audit", kind: .trigger, owner: "cafe\u{301}")])
        #expect(onDecomposed.matched([onComposed]).ambiguous == [onComposed], "nor a trigger on the other spelling")

        let upperAndTwin = ObjectCopyPlanner.pairing(
            [selection("caf\u{E9}")], ["CAF\u{C9}", "cafe\u{301}"], name: { $0 }
        )
        #expect(upperAndTwin.pairs.isEmpty, "CAFÉ is not the one café meant while a decomposed café is there too")

        let unknown = ObjectCopyPlanner.pairing([selection("Orders")], ["orders"], name: { $0 }, rivals: nil)
        #expect(unknown.pairs.isEmpty && unknown.ambiguous.count == 1, "an unread source catalog settles no fold")
    }

    @Test
    func twoScopesClaimingOneTargetTableAreBothRefused() {
        func claim(_ scope: Int, _ table: String, schema: String = "public") -> (scope: Int, key: String, table: String) {
            (scope, ObjectCopyPlanner.targetClaimKey(endpoint: "target", schema: schema, table: table), table)
        }
        #expect(claim(0, "orders").key == claim(0, "Orders").key, "a folding server puts Orders and orders in one table")

        #expect(ObjectCopyPlanner.sharedClaims([claim(0, "orders"), claim(0, "items"), claim(1, "Orders")]) == [0, 2])
        #expect(ObjectCopyPlanner.sharedClaims([claim(0, "orders"), claim(1, "items")]).isEmpty)
        #expect(
            ObjectCopyPlanner.sharedClaims([claim(0, "caf\u{E9}"), claim(0, "cafe\u{301}")]) == [0, 1],
            "a collation may make one table of two Unicode forms, even from one schema"
        )
        #expect(ObjectCopyPlanner.sharedClaims([claim(0, "\u{212A}"), claim(0, "K")]) == [0, 1], "nor is Kelvin a K")
        #expect(ObjectCopyPlanner.sharedClaims([claim(0, "Orders"), claim(0, "orders")]).isEmpty)
        #expect(ObjectCopyPlanner.sharedClaims([claim(0, "orders"), claim(1, "orders", schema: "sales")]).isEmpty)
    }

    @Test
    func aFoldMatchesCaseOnly() {
        #expect(ObjectCopyPlanner.sameFolded("Orders", "orders"))
        #expect(ObjectCopyPlanner.sameFolded("CAFE\u{301}", "cafe\u{301}"))
        #expect(!ObjectCopyPlanner.sameFolded("\u{212A}EY", "Key"), "Kelvin is not a capital K")
        #expect(!ObjectCopyPlanner.sameFolded("caf\u{E9}", "cafe\u{301}"))
    }

    @Test
    func twoSpellingsOfASchemaAreTwoNamespaces() {
        #expect(!ObjectCopyNamespace.isSame("caf\u{E9}", "cafe\u{301}"))
        #expect(ObjectCopyNamespace.isSame("Public", "public"))
        #expect(!ObjectCopyNamespace.isSame("K", "\u{212A}"), "PostgreSQL holds quoted K and Kelvin as two schemas")
    }

    /// A case-sensitive MySQL server holds `Shop` and `shop` side by side, so a key into `shop` is
    /// no edge in `Shop`. Without one the tie-break puts `buildings` first.
    @Test
    func aDatabaseSpelledInAnotherCaseIsAnotherDatabase() {
        let buildings = selection("buildings", schema: nil)
        let estates = selection("estates", schema: nil)
        let reads: [ObjectCopySelection: TableStructureRead] = [
            buildings: read("buildings", referencing: ["estates"], referencedSchema: "shop"),
            estates: read("estates")
        ]

        let ordered = ObjectCopyPlanner.orderedByDependency(
            [(namespace: "Shop", tables: [buildings, estates])], reads: reads
        )

        #expect(ordered.map(\.name) == ["buildings", "estates"])
    }

    /// PostgreSQL schemas `App` and `app` are two schemas, so a key into `App` is no edge in `app`.
    /// Without one the tie-break puts `orders` first.
    @Test
    func aSchemaSpelledInAnotherCaseIsAnotherSchema() {
        let orders = selection("orders", schema: "app")
        let users = selection("users", schema: "app")
        let reads: [ObjectCopySelection: TableStructureRead] = [
            orders: read("orders", referencing: ["users"], referencedSchema: "App"),
            users: read("users")
        ]

        let ordered = ObjectCopyPlanner.orderedByDependency(
            [(namespace: "app", tables: [users, orders])], reads: reads
        )

        #expect(ordered.map(\.name) == ["orders", "users"])
    }

    /// A cycle cannot be ordered, and dropping one of its tables would be worse than letting the
    /// server refuse the second CREATE, so every input still comes back exactly once.
    @Test
    func aCycleStillReturnsEveryTableOnce() {
        let first = selection("a")
        let second = selection("b")
        let reads: [ObjectCopySelection: TableStructureRead] = [
            first: read("a", referencing: ["b"]),
            second: read("b", referencing: ["a"])
        ]

        let ordered = parentsFirst([first, second], reads: reads)

        #expect(Set(ordered.map(\.name)) == ["a", "b"])
        #expect(ordered.count == 2)
    }

    @Test
    func aSingleTableIsReturnedUnchanged() {
        let only = selection("orders")
        #expect(parentsFirst([only], reads: [only: read("orders")]).map(\.name) == ["orders"])
    }

    @Test
    func viewsRunBeforeRoutinesAndTriggersRunLast() {
        let ordered = ObjectCopyPlanner.orderedByKind([
            selection("audit_trigger", kind: .trigger),
            selection("total_sales", kind: .procedure),
            selection("active_users", kind: .view),
            selection("tax_rate", kind: .function)
        ])

        #expect(ordered.map(\.name) == ["active_users", "tax_rate", "total_sales", "audit_trigger"])
    }

    @Test
    func twoObjectsOfOneKindKeepTheirGivenOrder() {
        let ordered = ObjectCopyPlanner.orderedByKind([
            selection("second", kind: .view),
            selection("first", kind: .view)
        ])

        #expect(ordered.map(\.name) == ["second", "first"])
    }

    // MARK: - Matching what the target already has

    /// Engines fold identifier case differently, and a target that already has the object has to
    /// be recognised whichever way it spells it, or Skip does not skip and Replace does not drop.
    @Test
    func anExistingObjectMatchesWithoutRegardToCase() {
        #expect(ObjectCopyPlanner.objectKey(for: selection("Active_Users", kind: .view)) == ObjectCopyPlanner.objectKey(for: selection("active_users", kind: .view)))
    }

    /// A table and a trigger may share a name, and only the trigger's own presence decides the
    /// trigger's step.
    @Test
    func twoKindsSharingANameAreDifferentObjects() {
        #expect(ObjectCopyPlanner.objectKey(for: selection("audit", kind: .table)) != ObjectCopyPlanner.objectKey(for: selection("audit", kind: .trigger, owner: "orders")))
    }

    /// A materialized view occupies a view's name, and a function occupies a procedure's on
    /// several engines, so each pair is one object for the purpose of "is it already there".
    @Test
    func viewsAndRoutinesFoldIntoOneFamilyEach() {
        #expect(ObjectCopyPlanner.objectKey(for: selection("sales", kind: .view)) == ObjectCopyPlanner.objectKey(for: selection("sales", kind: .materializedView)))
        #expect(ObjectCopyPlanner.objectKey(for: selection("total", kind: .procedure)) == ObjectCopyPlanner.objectKey(for: selection("total", kind: .function)))
    }

    /// `f(integer)` and `f(text)` are two routines, and copying one must not be taken for the
    /// other already being there.
    @Test
    func twoOverloadsAreTwoObjects() {
        #expect(ObjectCopyPlanner.objectKey(for: selection("f", kind: .function, signature: "(integer)")) != ObjectCopyPlanner.objectKey(for: selection("f", kind: .function, signature: "(text)")))
    }

    @Test
    func twoTriggersOnDifferentTablesAreTwoObjects() {
        #expect(ObjectCopyPlanner.objectKey(for: selection("audit", kind: .trigger, owner: "orders")) != ObjectCopyPlanner.objectKey(for: selection("audit", kind: .trigger, owner: "customers")))
    }

    // MARK: - Namespace scopes

    private func request(
        _ objects: [ObjectCopySelection],
        duplicates: Bool = false
    ) -> ObjectCopyRequest {
        let source = DatabaseEndpoint(
            scope: DatabaseScope(connectionId: UUID(), database: "shop", schema: nil),
            connectionName: "server",
            databaseType: .postgresql,
            safeModeLevel: .silent,
            color: .blue
        )
        return ObjectCopyRequest(
            source: source,
            destination: duplicates
                ? .newDatabase(base: source, name: "shop_copy", values: [:])
                : .existing(source.withDatabase("other").withSchema("archive")),
            objects: objects,
            content: .structureAndData,
            existingPolicy: .skip
        )
    }

    /// A database-level copy on PostgreSQL spans every schema, and each has to be read and written
    /// in its own scope: one read against a nil schema answers only whatever the connection is on.
    @Test
    func objectsAreGroupedByTheSchemaTheyWereFoundIn() {
        let scopes = ObjectCopyPlanner.scopes(of: request([
            selection("orders", schema: "sales"),
            selection("audit", schema: "logging"),
            selection("customers", schema: "sales")
        ]))

        #expect(scopes.map(\.namespace) == ["sales", "logging"])
        #expect(scopes.first?.objects.map(\.name) == ["orders", "customers"])
    }

    @Test
    func twoSchemasWhoseNamesDifferOnlyInUnicodeFormAreTwoScopes() {
        let scopes = ObjectCopyPlanner.scopes(of: request([
            selection("orders", schema: "caf\u{E9}"),
            selection("orders", schema: "cafe\u{301}")
        ]))

        #expect(scopes.count == 2)
        #expect(scopes.last?.namespace?.utf8.elementsEqual("cafe\u{301}".utf8) == true)
    }

    /// A duplicate keeps every schema name, so each schema's objects land in a schema of the same
    /// name in the new database. A copy to a chosen target puts them all in the schema chosen.
    @Test
    func aDuplicateKeepsEachSchemaNameAndACopyDoesNot() {
        let objects = [selection("orders", schema: "sales")]
        let duplicate = ObjectCopyPlanner.scopes(of: request(objects, duplicates: true))
        let copy = ObjectCopyPlanner.scopes(of: request(objects))

        #expect(duplicate.first?.targetNamespace(for: request(objects, duplicates: true)) == "sales")
        #expect(copy.first?.targetNamespace(for: request(objects)) == "archive")
    }

    @Test
    func anEngineWithoutSchemasIsOneScope() {
        let scopes = ObjectCopyPlanner.scopes(of: request([
            selection("orders", schema: nil),
            selection("customers", schema: nil)
        ]))

        #expect(scopes.count == 1)
        #expect(scopes.first?.namespace == nil)
    }

    // MARK: - Retargeting foreign keys

    private func snapshot(referencedSchema: String?) -> TableStructureSnapshot {
        TableStructureSnapshot(
            name: "orders",
            schema: "sales",
            columns: [],
            foreignKeys: [EditableForeignKeyDefinition(
                id: UUID(),
                name: "fk",
                columns: ["customer_id"],
                referencedTable: "customers",
                referencedColumns: ["id"],
                referencedSchema: referencedSchema,
                onDelete: .noAction,
                onUpdate: .noAction
            )]
        )
    }

    /// Left as it was, the copied child kept referencing the source's parent, so `prod_copy.orders`
    /// stayed wired to `prod.customers` and the duplicate was never independent of its original.
    @Test
    func aForeignKeyIntoTheSourceIsMovedToTheTarget() {
        let moved = ObjectCopyPlanner.retargeted(
            snapshot(referencedSchema: "sales"), from: "sales", to: "archive", schema: "archive"
        )

        #expect(moved.schema == "archive")
        #expect(moved.foreignKeys.first?.referencedSchema == "archive")
    }

    /// A reference that names neither side's schema points at something the copy never touched.
    @Test
    func aForeignKeyIntoAThirdSchemaIsLeftAlone() {
        let moved = ObjectCopyPlanner.retargeted(
            snapshot(referencedSchema: "reference"), from: "sales", to: "archive", schema: "archive"
        )

        #expect(moved.foreignKeys.first?.referencedSchema == "reference")
    }

    /// An unqualified reference means "my own schema", so it follows the table into the target.
    @Test
    func anUnqualifiedForeignKeyFollowsTheTable() {
        let moved = ObjectCopyPlanner.retargeted(
            snapshot(referencedSchema: nil), from: "sales", to: "archive", schema: "archive"
        )

        #expect(moved.foreignKeys.first?.referencedSchema == "archive")
    }

    @Test
    func aSchemaThatDoesNotChangeLeavesTheSnapshotAlone() {
        let moved = ObjectCopyPlanner.retargeted(
            snapshot(referencedSchema: "sales"), from: "sales", to: "sales", schema: "sales"
        )

        #expect(moved.foreignKeys.first?.referencedSchema == "sales")
    }

    /// A table the sort could not place is appended in the caller's own order, which is why the
    /// caller has to hand one in. Seeded from `reads.keys` the tail came out in whatever order
    /// Swift's per-process hash seed gave the dictionary that launch, so the same copy produced a
    /// different approved script, progress order and outcome list from one run to the next.
    @Test
    func tablesTheSortCannotPlaceFollowTheOrderTheyWereGivenIn() {
        let placed = selection("customers")
        let names = ["zulu", "alpha", "mike"]
        let unread = names.map { selection($0) }
        let reads: [ObjectCopySelection: TableStructureRead] = [placed: read("customers")]

        let ordered = parentsFirst([placed] + unread, reads: reads)

        #expect(ordered.map(\.name) == ["customers"] + names)
    }

    /// The same selections in the same order answer the same way every time, whatever order the
    /// reads were built in.
    @Test
    func theOrderDoesNotDependOnHowTheReadsWereBuilt() {
        let names = ["zulu", "alpha", "mike", "bravo", "yankee"]
        let selections = names.map { selection($0) }
        var forwards: [ObjectCopySelection: TableStructureRead] = [:]
        for (selection, name) in zip(selections, names) { forwards[selection] = read(name) }
        var backwards: [ObjectCopySelection: TableStructureRead] = [:]
        for (selection, name) in zip(selections, names).reversed() { backwards[selection] = read(name) }

        let first = parentsFirst(selections, reads: forwards)
        let second = parentsFirst(selections, reads: backwards)

        #expect(first.map(\.name) == second.map(\.name))
        #expect(Set(first.map(\.name)) == Set(names))
        #expect(first.count == names.count)
    }

    /// The tie-break holds while a real dependency still moves the tables it names.
    @Test
    func theGivenOrderYieldsToAForeignKey() {
        let orders = selection("orders")
        let customers = selection("customers")
        let audit = selection("audit")
        let reads: [ObjectCopySelection: TableStructureRead] = [
            orders: read("orders", referencing: ["customers"]),
            customers: read("customers"),
            audit: read("audit")
        ]

        let ordered = parentsFirst([orders, audit, customers], reads: reads)

        guard let parent = ordered.firstIndex(of: customers),
              let child = ordered.firstIndex(of: orders) else {
            Issue.record("the sort dropped a table")
            return
        }
        #expect(parent < child)
        #expect(ordered.count == 3)
    }

    // MARK: - Keys inside the copy

    private func keysInside(
        _ selections: [ObjectCopySelection],
        reads: [ObjectCopySelection: TableStructureRead],
        created: Set<ObjectCopySelection>? = nil,
        rows: [ObjectCopySelection: Bool]
    ) -> ObjectCopyKeysInside {
        ObjectCopyPlanner.keysInside(
            [(namespace: "public", tables: selections)], reads: reads, created: created ?? Set(selections), rows: rows
        )
    }

    @Test
    func aCycleCopiedWholeKeepsItsKeysInside() {
        let orders = selection("orders", schema: nil)
        let customers = selection("customers", schema: nil)
        let reads = [
            orders: read("orders", referencing: ["customers"]),
            customers: read("customers", referencing: ["orders", "customers"])
        ]

        let inside = keysInside([orders, customers], reads: reads, rows: [orders: true, customers: true])

        #expect(inside == ObjectCopyKeysInside(created: true, rows: true))
    }

    @Test
    func aChildWithoutItsParentPointsOutside() {
        let orders = selection("orders")

        let inside = keysInside([orders], reads: [orders: read("orders", referencing: ["customers"])], rows: [orders: true])

        #expect(inside == ObjectCopyKeysInside(created: false, rows: false))
    }

    /// A table that gets no rows only needs its parent created, not filled.
    @Test
    func aParentMissingRowsLeavesOnlyTheRowsOutside() {
        let orders = selection("orders")
        let customers = selection("customers")
        let reads = [orders: read("orders", referencing: ["customers"]), customers: read("customers")]

        #expect(keysInside([orders, customers], reads: reads, rows: [orders: true, customers: false])
            == ObjectCopyKeysInside(created: true, rows: false))
        #expect(keysInside([orders, customers], reads: reads, rows: [orders: true])
            == ObjectCopyKeysInside(created: true, rows: false))
        #expect(keysInside([orders, customers], reads: reads, rows: [:])
            == ObjectCopyKeysInside(created: true, rows: true))
    }

    /// The source's keys say nothing about a table the target keeps, which may reference a parent the copy never touches.
    @Test
    func aTableTheTargetKeepsLeavesTheRowsOutside() {
        let orders = selection("orders")

        let inside = keysInside([orders], reads: [orders: read("orders")], created: [], rows: [orders: true])

        #expect(inside == ObjectCopyKeysInside(created: true, rows: false))
    }

    @Test
    func aKeyIntoAnotherSchemaNeedsThatSchemasTable() {
        let orders = selection("orders", schema: "app")
        let users = selection("users", schema: "core")
        let reads = [
            orders: read("orders", tableSchema: "app", referencing: ["users"], referencedSchema: "core"),
            users: read("users", tableSchema: "core")
        ]

        let whole = ObjectCopyPlanner.keysInside(
            [(namespace: "app", tables: [orders]), (namespace: "core", tables: [users])],
            reads: reads,
            created: [orders, users],
            rows: [orders: true, users: true]
        )
        let alone = ObjectCopyPlanner.keysInside(
            [(namespace: "app", tables: [orders])], reads: reads, created: [orders], rows: [orders: true]
        )

        #expect(whole == ObjectCopyKeysInside(created: true, rows: true))
        #expect(alone == ObjectCopyKeysInside(created: false, rows: false))
    }

    // MARK: - Key checks

    private func key(
        _ name: String, _ columns: [String], references table: String, _ referenced: [String]
    ) -> EditableForeignKeyDefinition {
        EditableForeignKeyDefinition(
            id: UUID(), name: name, columns: columns, referencedTable: table, referencedColumns: referenced,
            referencedSchema: nil, onDelete: .noAction, onUpdate: .noAction
        )
    }

    private func keyChecks(_ keys: [EditableForeignKeyDefinition]) -> [ObjectCopyKeyCheck]? {
        ObjectCopyPlanner.keyChecks(
            for: TableStructureSnapshot(name: "lines", columns: [], foreignKeys: keys),
            schema: nil,
            driver: QuotingDriver(),
            databaseType: .sqlite
        )
    }

    @Test
    func aCompositeKeyIsCheckedOnEveryColumnAndSkipsNulls() {
        let checks = keyChecks([key("fk_order", ["order_id", "shop_id"], references: "orders", ["id", "shop_id"])])

        #expect(checks == [ObjectCopyKeyCheck(
            constraint: "fk_order",
            sql: #"SELECT COUNT(*) FROM "lines" c WHERE c."order_id" IS NOT NULL AND c."shop_id" IS NOT NULL "#
                + #"AND NOT EXISTS (SELECT 1 FROM "orders" p WHERE p."id" = c."order_id" AND p."shop_id" = c."shop_id")"#
        )])
    }

    @Test
    func aSelfReferenceIsCheckedAgainstItsOwnTable() {
        let checks = keyChecks([key("fk_parent", ["parent_id"], references: "lines", ["id"])])

        #expect(checks?.first?.sql.contains(#"FROM "lines" c"#) == true)
        #expect(checks?.first?.sql.contains(#"FROM "lines" p"#) == true)
    }

    @Test
    func aKeyWhoseColumnsDoNotPairCannotBeChecked() {
        #expect(keyChecks([key("fk_bad", ["a", "b"], references: "orders", ["id"])]) == nil)
        #expect(keyChecks([]) == [])
    }
}

private final class QuotingDriver: PluginDriverStub, @unchecked Sendable {}
