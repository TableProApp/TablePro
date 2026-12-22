//
//  ObjectCopyPlannerTargetClaimTests.swift
//  TableProTests
//
//  Which target object each selected view, routine or trigger stands for, and what a replaced table
//  takes with it.
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private struct ListingFailure: Error {}

private final class PartialCatalogDriver: PluginDriverStub, @unchecked Sendable {
    private let failsRoutines: Bool
    private let failsTriggers: Bool

    init(failsRoutines: Bool = false, failsTriggers: Bool = false) {
        self.failsRoutines = failsRoutines
        self.failsTriggers = failsTriggers
    }

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        [PluginTableInfo(name: "orders", type: "TABLE", schema: nil, comment: nil)]
    }

    func fetchRoutines(schema: String?) async throws -> [PluginRoutineInfo] {
        if failsRoutines { throw ListingFailure() }
        return [PluginRoutineInfo(name: "total", kind: .function)]
    }

    func fetchAllTriggers(schema: String?) async throws -> [PluginTriggerInfo] {
        if failsTriggers { throw ListingFailure() }
        return [PluginTriggerInfo(
            name: "stamped", table: "orders", timing: "BEFORE", event: "INSERT", statement: "",
            definition: "CREATE TRIGGER stamped BEFORE INSERT ON orders FOR EACH ROW EXECUTE FUNCTION stamp()"
        )]
    }
}

struct ObjectCopyPlannerTargetClaimTests {
    private func selection(
        _ name: String,
        kind: CompareObjectKind,
        schema: String? = "public",
        signature: String? = nil,
        owner: String? = nil
    ) -> ObjectCopySelection {
        ObjectCopySelection(kind: kind, name: name, schema: schema, signature: signature, owner: owner)
    }

    private func claim(
        _ scope: Int, _ selection: ObjectCopySelection, routinesShareOneNamespace: Bool = true
    ) -> (scope: Int, key: String, table: String) {
        (scope, ObjectCopyPlanner.definitionClaimKey(
            endpoint: "target", schema: "public", selection: selection,
            routinesShareOneNamespace: routinesShareOneNamespace
        ), selection.name)
    }

    // MARK: - Routine namespaces

    @Test("On MySQL a function finds the target's function, not the procedure spelled as it is")
    func mysqlFunctionSkipsTheProcedure() {
        let function = selection("Calc", kind: .function, signature: "()")
        let targetFunction = selection("calc", kind: .function, signature: "()")
        let targetProcedure = selection("Calc", kind: .procedure, signature: "()")
        let targets = ObjectCopyTargetObjects([targetFunction, targetProcedure], routinesShareOneNamespace: false)

        #expect(targets.matched([function]).matches[function] == targetFunction)
    }

    @Test("Where functions and procedures share a namespace the procedure is the object the function replaces")
    func sharedNamespacePairsTheProcedure() {
        let function = selection("Calc", kind: .function, signature: "()")
        let targetProcedure = selection("Calc", kind: .procedure, signature: "()")
        let targets = ObjectCopyTargetObjects([targetProcedure])

        #expect(targets.matched([function]).matches[function] == targetProcedure)
    }

    @Test("On MySQL a function with no function of its name in the target is absent, beside a procedure of that name")
    func mysqlFunctionBesideAProcedureIsNew() {
        let function = selection("calc", kind: .function, signature: "()")
        let targets = ObjectCopyTargetObjects(
            [selection("calc", kind: .procedure, signature: "()")], routinesShareOneNamespace: false
        )

        let matched = targets.matched([function])
        #expect(matched.matches.isEmpty)
        #expect(matched.ambiguous.isEmpty)
    }

    // MARK: - Shared definition targets

    @Test("Two schemas' view v copied into one schema both claim its v, so both are refused")
    func twoScopesClaimOneView() {
        let refused = ObjectCopyPlanner.sharedClaims([
            claim(0, selection("v", kind: .view, schema: "sales")),
            claim(1, selection("v", kind: .view, schema: "billing")),
            claim(1, selection("w", kind: .view, schema: "billing")),
        ])

        #expect(refused == [0, 1])
    }

    @Test("Two Unicode spellings of one view's name in one schema are refused, two cases of it are not")
    func unicodeTwinsInOneScopeAreRefused() {
        let twins = ObjectCopyPlanner.sharedClaims([
            claim(0, selection("caf\u{E9}", kind: .view)),
            claim(0, selection("cafe\u{301}", kind: .view)),
        ])
        let cases = ObjectCopyPlanner.sharedClaims([
            claim(0, selection("Recent", kind: .view)),
            claim(0, selection("recent", kind: .view)),
        ])

        #expect(twins == [0, 1])
        #expect(cases.isEmpty)
    }

    @Test("A function and a procedure of one name from two schemas collide only where they share a namespace")
    func routinesCollideByNamespace() {
        let function = selection("calc", kind: .function, schema: "sales", signature: "()")
        let procedure = selection("calc", kind: .procedure, schema: "billing", signature: "()")

        #expect(ObjectCopyPlanner.sharedClaims([claim(0, function), claim(1, procedure)]) == [0, 1])
        #expect(ObjectCopyPlanner.sharedClaims([
            claim(0, function, routinesShareOneNamespace: false),
            claim(1, procedure, routinesShareOneNamespace: false),
        ]).isEmpty)
    }

    @Test("Triggers of one name on two tables are two claims")
    func triggersOnTwoTablesStayApart() {
        let refused = ObjectCopyPlanner.sharedClaims([
            claim(0, selection("stamped", kind: .trigger, schema: "sales", owner: "orders")),
            claim(1, selection("stamped", kind: .trigger, schema: "billing", owner: "invoices")),
        ])

        #expect(refused.isEmpty)
    }

    // MARK: - Unlisted target kinds

    @Test("A target whose trigger listing fails reports triggers as unlisted and keeps the rest")
    func failedTriggerListingIsUnlisted() async throws {
        let listing = try await ObjectCopyCatalog.read(from: PartialCatalogDriver(failsTriggers: true), schema: nil)

        #expect(listing.unlisted == [.trigger])
        #expect(listing.objects.map { $0.name } == ["orders", "total"])
    }

    @Test("A target whose routine listing fails reports both routine kinds as unlisted")
    func failedRoutineListingIsUnlisted() async throws {
        let listing = try await ObjectCopyCatalog.read(from: PartialCatalogDriver(failsRoutines: true), schema: nil)

        #expect(listing.unlisted == [.function, .procedure])
        #expect(listing.objects.map { $0.kind } == [.table, .trigger])
    }

    @Test("A complete read throws on a listing that fails")
    func completeReadThrows() async {
        await #expect(throws: ListingFailure.self) {
            _ = try await ObjectCopyCatalog.read(
                from: PartialCatalogDriver(failsTriggers: true), schema: nil, complete: true
            )
        }
    }

    // MARK: - Triggers a replaced table removes

    @Test("Replacing a table names the target trigger on it that the copy does not put back")
    func replacedTableNamesItsLostTrigger() {
        let stamped = selection("stamped", kind: .trigger, owner: "orders")
        let audited = selection("audited", kind: .trigger, owner: "orders")
        let elsewhere = selection("logged", kind: .trigger, owner: "invoices")
        let target = ObjectCopyTargetObjects([selection("orders", kind: .table), stamped, audited, elsewhere])

        let removed = ObjectCopyPlanner.removedTriggers(
            on: "orders", schema: "public", in: target, recreated: [audited]
        )

        #expect(removed == [stamped])
        #expect(ObjectCopyPlanner.triggerRemovalNote(removing: removed, unlisted: false)?.contains("stamped") == true)
    }

    @Test("A trigger on another table spelled in another case is not counted where the target holds both tables")
    func caseTwinTableKeepsItsTrigger() {
        let onLower = selection("stamped", kind: .trigger, owner: "orders")
        let target = ObjectCopyTargetObjects([
            selection("Orders", kind: .table), selection("orders", kind: .table), onLower,
        ])

        #expect(ObjectCopyPlanner.removedTriggers(on: "Orders", schema: "public", in: target, recreated: []).isEmpty)
    }

    @Test("A replaced table says it may remove triggers when the target's triggers could not be listed")
    func unlistedTriggersAreNamedAsUnknown() {
        #expect(ObjectCopyPlanner.triggerRemovalNote(removing: [], unlisted: true) != nil)
        #expect(ObjectCopyPlanner.triggerRemovalNote(removing: [], unlisted: false) == nil)
    }

    @Test("A trigger declared on another case of the table's only spelling is counted, as SQLite keeps it")
    func caseVariantOwnerOfTheOnlyTableIsCounted() {
        let onLower = selection("stamped", kind: .trigger, owner: "orders")
        let target = ObjectCopyTargetObjects([selection("Orders", kind: .table), onLower])

        #expect(ObjectCopyPlanner.removedTriggers(on: "Orders", schema: "public", in: target, recreated: []) == [onLower])
    }
}
