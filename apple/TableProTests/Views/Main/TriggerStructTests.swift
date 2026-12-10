//
//  TriggerStructTests.swift
//  TableProTests
//
//  Tests for InspectorTrigger and PendingChangeTrigger equality logic.
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// MARK: - InspectorTrigger Tests

struct InspectorTriggerTests {
    private func trigger(
        tableName: String? = "users",
        schemaVersion: Int = 1,
        metadataVersion: Int = 0,
        resultsViewMode: ResultsViewMode = .data,
        inspectorRowSourceRevision: Int = 0,
        gridDisplayRevision: Int = 0
    ) -> InspectorTrigger {
        InspectorTrigger(
            tableName: tableName,
            schemaVersion: schemaVersion,
            metadataVersion: metadataVersion,
            resultsViewMode: resultsViewMode,
            inspectorRowSourceRevision: inspectorRowSourceRevision,
            gridDisplayRevision: gridDisplayRevision
        )
    }

    @Test("Same values are equal")
    func sameValuesAreEqual() {
        let a = trigger()
        let b = trigger()
        #expect(a == b)
    }

    @Test("Both nil fields are equal")
    func bothNilFieldsAreEqual() {
        let a = trigger(tableName: nil, schemaVersion: 0)
        let b = trigger(tableName: nil, schemaVersion: 0)
        #expect(a == b)
    }

    @Test("Different tableName produces unequal triggers")
    func differentTableName() {
        #expect(trigger(tableName: "users") != trigger(tableName: "orders"))
    }

    @Test("nil vs non-nil tableName produces unequal triggers")
    func nilVsNonNilTableName() {
        #expect(trigger(tableName: nil) != trigger(tableName: "users"))
    }

    @Test("Different schemaVersion produces unequal triggers")
    func differentSchemaVersion() {
        #expect(trigger(schemaVersion: 1) != trigger(schemaVersion: 2))
    }

    @Test("Different metadataVersion produces unequal triggers")
    func differentMetadataVersion() {
        #expect(trigger(metadataVersion: 0) != trigger(metadataVersion: 1))
    }

    @Test("Switching results view mode produces unequal triggers")
    func differentResultsViewMode() {
        #expect(trigger(resultsViewMode: .data) != trigger(resultsViewMode: .structure))
    }

    @Test("A changed schema row produces unequal triggers")
    func differentRowSourceRevision() {
        #expect(trigger(inspectorRowSourceRevision: 0) != trigger(inspectorRowSourceRevision: 1))
    }

    @Test("A changed grid display produces unequal triggers")
    func differentGridDisplayRevision() {
        #expect(trigger(gridDisplayRevision: 0) != trigger(gridDisplayRevision: 1))
    }

    // A Structure view's session appears after its view first mounts, and the inspector has to pick it up.
    @Test("A structure editor appearing produces unequal triggers")
    func structureEditorAppearing() {
        let editor = NSObject()
        var withEditor = trigger(resultsViewMode: .structure)
        withEditor.structureEditor = ObjectIdentifier(editor)
        #expect(trigger(resultsViewMode: .structure) != withEditor)
    }

    @Test("Selecting a Live Messages tab produces unequal triggers")
    func liveMessagesTabSelected() {
        var live = trigger(tableName: nil)
        live.liveMessageTab = UUID()
        #expect(trigger(tableName: nil) != live)
    }
}

// MARK: - PendingChangeTrigger Tests

struct PendingChangeTriggerTests {
    private func makeTrigger(
        hasDataChanges: Bool = false,
        pendingTruncates: Set<DatabaseTreeTableRef> = [],
        pendingDeletes: Set<DatabaseTreeTableRef> = [],
        hasStructureChanges: Bool = false,
        isFileDirty: Bool = false,
        hasCreateTablePending: Bool = false,
        hasPrincipalChanges: Bool = false,
        hasTypeChanges: Bool = false
    ) -> PendingChangeTrigger {
        PendingChangeTrigger(
            hasDataChanges: hasDataChanges,
            pendingTruncates: pendingTruncates,
            pendingDeletes: pendingDeletes,
            hasStructureChanges: hasStructureChanges,
            isFileDirty: isFileDirty,
            hasCreateTablePending: hasCreateTablePending,
            hasPrincipalChanges: hasPrincipalChanges,
            hasTypeChanges: hasTypeChanges
        )
    }

    /// Saving or discarding a type tab's queue writes only this flag, so without it the commit
    /// control stayed lit over an empty queue.
    @Test("Different hasTypeChanges produces unequal triggers")
    func differentHasTypeChanges() {
        #expect(makeTrigger(hasTypeChanges: true) != makeTrigger(hasTypeChanges: false))
    }

    /// The fifth source, and the reason the commit control was dim on a Users & Roles tab however
    /// many principal edits were staged: without this field the trigger never changed, so the one
    /// function that recomputes what is pending was never re-run.
    @Test("Different hasPrincipalChanges produces unequal triggers")
    func differentHasPrincipalChanges() {
        #expect(makeTrigger(hasPrincipalChanges: true) != makeTrigger(hasPrincipalChanges: false))
    }

    @Test("A diagram staging an edit, or another tab being selected, produces unequal triggers")
    func diagramEditsAndTabSwitchChangeTheTrigger() {
        var staged = makeTrigger()
        staged.diagramEditsRevision = 1
        #expect(staged != makeTrigger())

        var switched = makeTrigger()
        switched.selectedTabId = UUID()
        #expect(switched != makeTrigger())
    }

    // `hasDataChanges` stays true from the first staged row on, so the commit title's count needs its own fields.
    @Test("Another staged row or column, or a switch to Structure, produces unequal triggers")
    func countsAndTheViewChangeTheTrigger() {
        var oneRow = makeTrigger(hasDataChanges: true)
        oneRow.rowChangeCount = 1
        var twoRows = oneRow
        twoRows.rowChangeCount = 2
        #expect(oneRow != twoRows)

        var twoColumns = makeTrigger(hasStructureChanges: true)
        twoColumns.structureChangeCount = 2
        #expect(twoColumns != makeTrigger(hasStructureChanges: true))

        var structure = makeTrigger()
        structure.showsStructure = true
        #expect(structure != makeTrigger())
    }

    @Test("Same values are equal")
    func sameValuesAreEqual() {
        let truncate = TestFixtures.makeTableRef(name: "t1")
        let delete = TestFixtures.makeTableRef(name: "t2")
        let a = makeTrigger(hasDataChanges: true, pendingTruncates: [truncate], pendingDeletes: [delete])
        let b = makeTrigger(hasDataChanges: true, pendingTruncates: [truncate], pendingDeletes: [delete])
        #expect(a == b)
    }

    @Test("Empty sets are equal")
    func emptySetsAreEqual() {
        let a = makeTrigger()
        let b = makeTrigger()
        #expect(a == b)
    }

    @Test("Different hasDataChanges produces unequal triggers")
    func differentHasDataChanges() {
        let a = makeTrigger(hasDataChanges: true)
        let b = makeTrigger(hasDataChanges: false)
        #expect(a != b)
    }

    @Test("Different pendingTruncates produces unequal triggers")
    func differentPendingTruncates() {
        let a = makeTrigger(pendingTruncates: [TestFixtures.makeTableRef(name: "t1")])
        let b = makeTrigger(pendingTruncates: [TestFixtures.makeTableRef(name: "t2")])
        #expect(a != b)
    }

    @Test("Different pendingDeletes produces unequal triggers")
    func differentPendingDeletes() {
        let a = makeTrigger(pendingDeletes: [TestFixtures.makeTableRef(name: "d1")])
        let b = makeTrigger(pendingDeletes: [TestFixtures.makeTableRef(name: "d2")])
        #expect(a != b)
    }

    @Test("Different hasStructureChanges produces unequal triggers")
    func differentHasStructureChanges() {
        let a = makeTrigger(hasStructureChanges: true)
        let b = makeTrigger(hasStructureChanges: false)
        #expect(a != b)
    }

    @Test("Different hasCreateTablePending produces unequal triggers")
    func differentHasCreateTablePending() {
        let a = makeTrigger(hasCreateTablePending: true)
        let b = makeTrigger(hasCreateTablePending: false)
        #expect(a != b)
    }
}
