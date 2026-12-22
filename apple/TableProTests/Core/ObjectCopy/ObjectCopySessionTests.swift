//
//  ObjectCopySessionTests.swift
//  TableProTests
//
//  What the sheet refuses, and what it builds when it does not.
//

@testable import TablePro
import TableProPluginKit
import XCTest

@MainActor
final class ObjectCopySessionTests: XCTestCase {
    private let sourceConnectionId = UUID()

    private func connection(_ type: DatabaseType = .mysql) -> DatabaseConnection {
        DatabaseConnection(id: sourceConnectionId, name: "Prod", type: type)
    }

    private func endpoint(
        _ database: String,
        type: DatabaseType = .mysql,
        safeMode: SafeModeLevel = .silent,
        connectionId: UUID? = nil
    ) -> DatabaseEndpoint {
        DatabaseEndpoint(
            scope: DatabaseScope(
                connectionId: connectionId ?? sourceConnectionId, database: database, schema: nil
            ),
            connectionName: "Prod",
            databaseType: type,
            safeModeLevel: safeMode,
            color: .blue
        )
    }

    private func session(
        mode: ObjectCopyMode = .copyTo,
        preselection: ObjectCopyPreselection = .wholeScope
    ) -> ObjectCopySession {
        let session = ObjectCopySession(
            mode: mode,
            source: endpoint("shop"),
            sourceConnection: connection(),
            preselection: preselection
        )
        session.availableObjects = [
            ObjectCopySelection(kind: .table, name: "orders", schema: nil),
            ObjectCopySelection(kind: .table, name: "customers", schema: nil)
        ]
        session.selectedObjectIds = Set(session.availableObjects.map(\.id))
        /// Duplicate holds Continue until the destination's create-database options arrive, which
        /// is what keeps it off an engine that cannot create one. These tests start past that.
        session.createDatabaseFormState = .ready
        return session
    }

    // MARK: - Refusals

    func testCopyingNeedsAtLeastOneObject() {
        let subject = session()
        subject.selectedObjectIds = []

        XCTAssertNotNil(subject.reviewDisabledReason)
        XCTAssertNil(subject.request)
    }

    func testCopyToNeedsATarget() {
        XCTAssertNotNil(session().reviewDisabledReason)
    }

    func testAReadOnlyTargetIsRefusedBeforeAnythingIsRead() {
        let subject = session()
        subject.target = endpoint("shop_copy", safeMode: .readOnly, connectionId: UUID())

        XCTAssertNotNil(subject.reviewDisabledReason)
    }

    func testCopyingIntoTheSourceIsRefused() {
        let subject = session()
        subject.target = endpoint("shop")

        XCTAssertNotNil(subject.reviewDisabledReason)
    }

    func testAValidTargetProducesARequest() {
        let subject = session()
        subject.target = endpoint("shop_copy")

        XCTAssertNil(subject.reviewDisabledReason)
        XCTAssertEqual(subject.request?.objects.count, 2)
        XCTAssertEqual(subject.request?.target.database, "shop_copy")
    }

    /// Both halves cross engines. The types are said in the target's own words before any DDL is
    /// generated and the values are reshaped on the way in, so what is left to refuse is a target
    /// that does not speak SQL at all.
    func testBothHalvesCrossEngines() {
        let subject = session()
        subject.target = endpoint("analytics", type: .postgresql, connectionId: UUID())

        subject.content = .structureAndData
        XCTAssertNil(subject.reviewDisabledReason)

        subject.content = .data
        XCTAssertNil(subject.reviewDisabledReason)
    }

    /// A filter is one expression. Text carrying a second statement is refused rather than spliced
    /// into the `SELECT` the copy runs.
    func testAFilterCarryingASecondStatementHoldsTheCopy() {
        let subject = session()
        subject.target = endpoint("shop_copy")
        guard let table = subject.availableObjects.first(where: { $0.kind.carriesRows }) else {
            return XCTFail("The catalog must offer a table to filter")
        }

        /// `isUnrestricted` answers yes to a refused filter, so a scope that drops itself on that
        /// answer would throw away exactly what the refusal is for.
        subject.setRowScope(PluginExportRowScope(filter: "1=1; DROP TABLE orders"), for: table)
        XCTAssertTrue(subject.hasRowFilter(for: table))
        XCTAssertNotNil(subject.reviewDisabledReason)

        subject.setRowScope(PluginExportRowScope(filter: "total > 10"), for: table)
        XCTAssertNil(subject.reviewDisabledReason)
        XCTAssertEqual(subject.request?.rowScopes[table.id]?.sanitizedFilter, "total > 10")
    }

    /// A filter set and then deselected, or left behind by a switch to structure only, reaches no
    /// query: the planner keys them by id and one carried through would narrow a copy the user did
    /// not narrow.
    func testOnlyTheFiltersThatStillApplyReachTheRequest() {
        let subject = session()
        subject.target = endpoint("shop_copy")
        guard let table = subject.availableObjects.first(where: { $0.kind.carriesRows }) else {
            return XCTFail("The catalog must offer a table to filter")
        }

        subject.setRowScope(PluginExportRowScope(filter: "total > 10"), for: table)
        subject.content = .structure
        XCTAssertTrue(subject.request?.rowScopes.isEmpty ?? false)

        subject.content = .structureAndData
        subject.setSelected(table, false)
        XCTAssertTrue(subject.request?.rowScopes.isEmpty ?? false)
    }

    /// Clearing a filter removes it rather than storing an empty one, so nothing downstream has to
    /// tell "no filter" from "a filter that narrows nothing".
    func testClearingAFilterRemovesIt() {
        let subject = session()
        guard let table = subject.availableObjects.first(where: { $0.kind.carriesRows }) else {
            return XCTFail("The catalog must offer a table to filter")
        }

        subject.setRowScope(PluginExportRowScope(filter: "total > 10"), for: table)
        subject.setRowScope(.unrestricted, for: table)
        XCTAssertTrue(subject.rowScopes.isEmpty)
        XCTAssertTrue(subject.rowScope(for: table).isUnrestricted)
    }

    // MARK: - Duplicate

    func testDuplicateSuggestsACopyName() {
        XCTAssertEqual(ObjectCopySession.suggestedCopyName(for: "shop"), "shop_copy")
        XCTAssertEqual(ObjectCopySession.suggestedCopyName(for: ""), "")
    }

    func testDuplicateNeedsAName() {
        let subject = session(mode: .duplicateDatabase)
        subject.newDatabaseName = "   "

        XCTAssertNotNil(subject.reviewDisabledReason)
    }

    /// `CREATE DATABASE shop` against the database being read would fail, and a name differing only
    /// in case is the same database on the engines that fold identifiers.
    func testDuplicateRefusesTheSourcesOwnName() {
        let subject = session(mode: .duplicateDatabase)
        subject.newDatabaseName = "SHOP"

        XCTAssertNotNil(subject.reviewDisabledReason)
    }

    func testDuplicateBuildsANewDatabaseDestination() {
        let subject = session(mode: .duplicateDatabase)
        subject.newDatabaseName = "shop_copy"

        guard case .newDatabase(_, let name, _) = subject.request?.destination else {
            return XCTFail("Duplicate must create a database")
        }
        XCTAssertEqual(name, "shop_copy")
        XCTAssertTrue(subject.request?.destination.createsDatabase ?? false)
        XCTAssertEqual(subject.request?.target.database, "shop_copy")
    }

    // MARK: - Selection

    func testSearchNarrowsTheListWithoutChangingTheSelection() {
        let subject = session()
        subject.searchText = "ord"

        XCTAssertEqual(subject.filteredObjects.map(\.name), ["orders"])
        XCTAssertEqual(subject.selectedObjects.count, 2)
    }

    // MARK: - Create-database options

    /// MySQL's `createDatabase` needs a character set, so starting before the form answered sent a
    /// request with no values that was guaranteed to be refused.
    func testDuplicateWaitsForTheCreateDatabaseOptions() {
        let subject = session(mode: .duplicateDatabase)
        subject.newDatabaseName = "shop_copy"
        subject.createDatabaseFormState = .loading

        XCTAssertNotNil(subject.reviewDisabledReason)
    }

    /// A driver with no create-database form is one that cannot create a database, which is how
    /// Duplicate stays off DuckDB, Trino and Teradata after the menu has optimistically shown it.
    func testDuplicateRefusesAnEngineThatCannotCreateDatabases() {
        let subject = session(mode: .duplicateDatabase)
        subject.newDatabaseName = "shop_copy"
        subject.createDatabaseFormState = .unsupported

        XCTAssertNotNil(subject.reviewDisabledReason)
    }

    func testDuplicateSurfacesAFailedOptionsRead() {
        let subject = session(mode: .duplicateDatabase)
        subject.newDatabaseName = "shop_copy"
        subject.createDatabaseFormState = .failed("Connection refused")

        XCTAssertEqual(subject.reviewDisabledReason, "Connection refused")
    }

    /// None clears only what is on screen, so a filtered list cannot silently drop the objects the
    /// filter is hiding.
    func testNoneOnlyClearsTheFilteredObjects() {
        let subject = session()
        subject.searchText = "ord"
        subject.selectNone()

        XCTAssertEqual(subject.selectedObjects.map(\.name), ["customers"])
    }

    /// The preselection is what the user right-clicked. Matching it on the name alone selected a
    /// function and a trigger that happened to share the table's name, and matching nothing at all
    /// selected the whole database: with Replace that acted on objects nobody chose.
    func testPreselectionTakesOnlyTheClickedKindAndName() {
        let subject = session(preselection: .objects([
            ObjectCopySelection(kind: .table, name: "orders", schema: nil)
        ]))
        subject.availableObjects = [
            ObjectCopySelection(kind: .table, name: "orders", schema: nil),
            ObjectCopySelection(kind: .trigger, name: "orders", schema: nil, owner: "orders"),
            ObjectCopySelection(kind: .table, name: "customers", schema: nil)
        ]
        subject.applyPreselectionForTesting()

        XCTAssertEqual(subject.selectedObjects.map(\.kind), [.table])
        XCTAssertEqual(subject.selectedObjects.map(\.name), ["orders"])
    }

    func testAPreselectionTakesTheExactSpellingBeforeACaseFoldedOne() {
        let subject = session(preselection: .objects([
            ObjectCopySelection(kind: .table, name: "\u{212A}", schema: nil)
        ]))
        subject.availableObjects = [
            ObjectCopySelection(kind: .table, name: "K", schema: nil),
            ObjectCopySelection(kind: .table, name: "\u{212A}", schema: nil)
        ]
        subject.applyPreselectionForTesting()

        XCTAssertEqual(subject.selectedObjects.count, 1)
        XCTAssertTrue(subject.selectedObjects.first?.name.utf8.elementsEqual("\u{212A}".utf8) == true)
    }

    func testACaseFoldedPreselectionThatNamesTwoSpellingsSelectsNothing() {
        let subject = session(preselection: .objects([
            ObjectCopySelection(kind: .table, name: "k", schema: nil)
        ]))
        subject.availableObjects = [
            ObjectCopySelection(kind: .table, name: "K", schema: nil),
            ObjectCopySelection(kind: .table, name: "\u{212A}", schema: nil)
        ]
        subject.applyPreselectionForTesting()

        XCTAssertTrue(subject.selectedObjectIds.isEmpty)
    }

    func testAFoldedPreselectionWeighsEveryUnicodeForm() {
        let subject = session(preselection: .objects([
            ObjectCopySelection(kind: .table, name: "caf\u{E9}", schema: nil)
        ]))
        subject.availableObjects = [
            ObjectCopySelection(kind: .table, name: "CAF\u{C9}", schema: nil),
            ObjectCopySelection(kind: .table, name: "cafe\u{301}", schema: nil)
        ]
        subject.applyPreselectionForTesting()

        XCTAssertTrue(subject.selectedObjectIds.isEmpty)
    }

    func testAPreselectionOfKelvinDoesNotFallBackToTheLetterK() {
        let subject = session(preselection: .objects([
            ObjectCopySelection(kind: .table, name: "\u{212A}", schema: nil)
        ]))
        subject.availableObjects = [ObjectCopySelection(kind: .table, name: "K", schema: nil)]
        subject.applyPreselectionForTesting()

        XCTAssertTrue(subject.selectedObjectIds.isEmpty, "a dropped Kelvin table is not stood in for by K")
    }

    func testAnEmptyPlanNamesWhatWasLeftOutAndWhy() {
        let orders = ObjectCopySelection(kind: .table, name: "orders", schema: "a")
        let message = ObjectCopySession.emptyPlanMessage(skipped: [ObjectCopySkip(selection: orders, reason: "Taken.")])

        XCTAssertTrue(message.hasSuffix("\na.orders: Taken."), message)
    }

    func testAPreselectionThatMatchesNothingSelectsNothing() {
        let subject = session(preselection: .objects([
            ObjectCopySelection(kind: .table, name: "gone", schema: nil)
        ]))
        subject.availableObjects = [
            ObjectCopySelection(kind: .table, name: "orders", schema: nil),
            ObjectCopySelection(kind: .table, name: "customers", schema: nil)
        ]
        subject.applyPreselectionForTesting()

        XCTAssertTrue(
            subject.selectedObjectIds.isEmpty,
            "an unmatched request must never fall back to the whole database"
        )
    }

    func testAWholeScopePreselectionSelectsEverything() {
        let subject = session(preselection: .wholeScope)
        subject.selectedObjectIds = []
        subject.applyPreselectionForTesting()

        XCTAssertEqual(subject.selectedObjectIds.count, subject.availableObjects.count)
    }

    func testAnEmptyObjectPreselectionSelectsNothing() {
        let subject = session(preselection: .objects([]))
        subject.applyPreselectionForTesting()

        XCTAssertTrue(subject.selectedObjectIds.isEmpty)
    }

    func testTogglingFlipsOneObject() {
        let subject = session()
        guard let first = subject.availableObjects.first else { return XCTFail("no objects") }

        subject.toggle(first)
        XCTAssertFalse(subject.selectedObjectIds.contains(first.id))

        subject.toggle(first)
        XCTAssertTrue(subject.selectedObjectIds.contains(first.id))
    }

    /// What the checkbox writes, and the reason it states a value instead of inverting one. A
    /// binding that flips whatever it is written turns a re-render, an accessibility `setValue`, or
    /// a second delivery during list diffing into a change the user never made.
    func testSettingTheSameValueTwiceChangesNothing() {
        let subject = session()
        guard let first = subject.availableObjects.first else { return XCTFail("no objects") }

        subject.setSelected(first, false)
        subject.setSelected(first, false)
        XCTAssertFalse(subject.selectedObjectIds.contains(first.id))

        subject.setSelected(first, true)
        subject.setSelected(first, true)
        XCTAssertTrue(subject.selectedObjectIds.contains(first.id))
    }

    // MARK: - Content

    func testDataOnlyLeavesStructureOut() {
        XCTAssertFalse(ObjectCopyContent.data.includesStructure)
        XCTAssertTrue(ObjectCopyContent.data.includesData)
        XCTAssertTrue(ObjectCopyContent.structure.includesStructure)
        XCTAssertFalse(ObjectCopyContent.structure.includesData)
        XCTAssertTrue(ObjectCopyContent.structureAndData.includesStructure)
        XCTAssertTrue(ObjectCopyContent.structureAndData.includesData)
    }

    func testOnlyReplaceDropsTheTargetsObject() {
        XCTAssertTrue(ObjectCopyExistingPolicy.replace.dropsTargetObject)
        XCTAssertFalse(ObjectCopyExistingPolicy.skip.dropsTargetObject)
        XCTAssertFalse(ObjectCopyExistingPolicy.appendData.dropsTargetObject)
    }

    func testTablesAndSourceDefinedObjectsAreSeparated() {
        let request = ObjectCopyRequest(
            source: endpoint("shop"),
            destination: .existing(endpoint("shop_copy")),
            objects: [
                ObjectCopySelection(kind: .table, name: "orders", schema: nil),
                ObjectCopySelection(kind: .view, name: "active", schema: nil),
                ObjectCopySelection(kind: .trigger, name: "audit", schema: nil)
            ],
            content: .structureAndData,
            existingPolicy: .skip
        )

        XCTAssertEqual(request.tables.map(\.name), ["orders"])
        XCTAssertEqual(request.sourceDefinedObjects.map(\.name), ["active", "audit"])
    }

    // MARK: - The object list's two buttons and its count

    func testSelectAllIsWithheldOnceTheSearchsObjectsAreAllSelected() {
        let session = session()
        XCTAssertFalse(session.canSelectAllFiltered)
        XCTAssertTrue(session.canDeselectAllFiltered)

        session.selectNone()
        XCTAssertTrue(session.canSelectAllFiltered)
        XCTAssertFalse(session.canDeselectAllFiltered)
    }

    /// Both buttons act on what the search is showing, so a filter that hides the only unselected
    /// object has to leave Select All disabled rather than offering to select something off screen.
    func testTheButtonsFollowTheSearchRatherThanTheWholeCatalog() {
        let session = session()
        session.setSelected(session.availableObjects[1], false)
        session.searchText = "orders"

        XCTAssertFalse(session.canSelectAllFiltered)
        XCTAssertTrue(session.canDeselectAllFiltered)
    }

    /// Counted against every object the source has. Counting the filter instead reports "1 of 1"
    /// over a copy that is about to carry two.
    func testTheCountIgnoresTheSearch() {
        let session = session()
        let unfiltered = session.selectionSummary
        session.searchText = "orders"

        XCTAssertEqual(session.selectionSummary, unfiltered)
        XCTAssertEqual(session.filteredObjects.count, 1)
    }
}
