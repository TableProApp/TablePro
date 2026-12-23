//
//  PendingChangeKindTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct PendingChangeKindTests {
    @Test("A first row edit on a table or query tab is when the unsaved edits tip shows", arguments: [TabType.table, .query])
    func firstRowEditStartsUnsavedEdits(tabType: TabType) {
        #expect(PendingChangeKind.startsUnsavedRowEdits(from: nil, to: .data, tabType: tabType))
        #expect(PendingChangeKind.startsUnsavedRowEdits(from: .file, to: .data, tabType: tabType))
        #expect(!PendingChangeKind.startsUnsavedRowEdits(from: .data, to: .data, tabType: tabType))
        #expect(!PendingChangeKind.startsUnsavedRowEdits(from: .data, to: nil, tabType: tabType))
        #expect(!PendingChangeKind.startsUnsavedRowEdits(from: nil, to: .structure, tabType: tabType))
        #expect(!PendingChangeKind.startsUnsavedRowEdits(from: nil, to: .file, tabType: tabType))
    }

    @Test("Other tabs keep their own commit bars", arguments: [
        TabType.createTable, .usersRoles, .erDiagram, .objectSource,
    ])
    func otherTabsNeverStartUnsavedRowEdits(tabType: TabType) {
        #expect(!PendingChangeKind.startsUnsavedRowEdits(from: nil, to: .data, tabType: tabType))
    }

    private static let contentKinds: [TabType] = [
        .query, .table, .erDiagram, .serverDashboard, .insights, .objectSource,
    ]

    @Test("Nothing staged leaves no kind", arguments: contentKinds + [.createTable, .usersRoles])
    func nothingStaged(tabType: TabType) {
        #expect(
            PendingChangeKind.resolve(
                tabType: tabType,
                hasDataChanges: false,
                hasStructureChanges: false,
                hasCreateTablePending: false,
                hasPrincipalChanges: false,
                isFileDirty: false
            ) == nil
        )
    }

    @Test("Each source names its own kind", arguments: contentKinds)
    func eachSource(tabType: TabType) {
        let data = PendingChangeKind.resolve(
            tabType: tabType,
            hasDataChanges: true,
            hasStructureChanges: false,
            hasCreateTablePending: false,
            hasPrincipalChanges: false,
            isFileDirty: false
        )
        let structure = PendingChangeKind.resolve(
            tabType: tabType,
            hasDataChanges: false,
            hasStructureChanges: true,
            hasCreateTablePending: false,
            hasPrincipalChanges: false,
            isFileDirty: false
        )
        let file = PendingChangeKind.resolve(
            tabType: tabType,
            hasDataChanges: false,
            hasStructureChanges: false,
            hasCreateTablePending: false,
            hasPrincipalChanges: false,
            isFileDirty: true
        )

        #expect(data == .data)
        #expect(structure == .structure)
        #expect(file == .file)
    }

    /// The defect this type exists for: the commit control was dim on a Users & Roles tab with
    /// staged principals, because the one function that fed it never read that flag.
    @Test("Staged principals are a pending change on a Users & Roles tab")
    func principalsAreAPendingChange() {
        #expect(
            PendingChangeKind.resolve(
                tabType: .usersRoles,
                hasDataChanges: false,
                hasStructureChanges: false,
                hasCreateTablePending: false,
                hasPrincipalChanges: true,
                isFileDirty: false
            ) == .principals
        )
    }

    @Test("A committable definition is a pending change on a Create Table tab")
    func createTableIsAPendingChange() {
        #expect(
            PendingChangeKind.resolve(
                tabType: .createTable,
                hasDataChanges: true,
                hasStructureChanges: true,
                hasCreateTablePending: true,
                hasPrincipalChanges: true,
                isFileDirty: true
            ) == .createTable
        )
    }

    /// A Create Table tab whose definition is not yet valid stages nothing, whatever else is true
    /// elsewhere in the window.
    @Test("An incomplete definition stages nothing, whatever else is set")
    func incompleteDefinitionStagesNothing() {
        #expect(
            PendingChangeKind.resolve(
                tabType: .createTable,
                hasDataChanges: true,
                hasStructureChanges: true,
                hasCreateTablePending: false,
                hasPrincipalChanges: true,
                isFileDirty: true
            ) == nil
        )
    }

    @Test("Structure outranks data, and data outranks a dirty file", arguments: contentKinds)
    func precedence(tabType: TabType) {
        let structureOverData = PendingChangeKind.resolve(
            tabType: tabType,
            hasDataChanges: true,
            hasStructureChanges: true,
            hasCreateTablePending: false,
            hasPrincipalChanges: false,
            isFileDirty: true
        )
        let dataOverFile = PendingChangeKind.resolve(
            tabType: tabType,
            hasDataChanges: true,
            hasStructureChanges: false,
            hasCreateTablePending: false,
            hasPrincipalChanges: false,
            isFileDirty: true
        )

        #expect(structureOverData == .structure)
        #expect(dataOverFile == .data)
    }

    /// Principals belong to their own tab. A stale flag left by a tab the user closed must not
    /// light the commit control somewhere else.
    @Test("Staged principals stage nothing outside a Users & Roles tab", arguments: contentKinds)
    func principalsAreTabScoped(tabType: TabType) {
        #expect(
            PendingChangeKind.resolve(
                tabType: tabType,
                hasDataChanges: false,
                hasStructureChanges: false,
                hasCreateTablePending: false,
                hasPrincipalChanges: true,
                isFileDirty: false
            ) == nil
        )
    }

    @Test("A window with no selected tab still answers for its content sources")
    func noSelectedTab() {
        #expect(
            PendingChangeKind.resolve(
                tabType: nil,
                hasDataChanges: true,
                hasStructureChanges: false,
                hasCreateTablePending: false,
                hasPrincipalChanges: false,
                isFileDirty: false
            ) == .data
        )
        #expect(
            PendingChangeKind.resolve(
                tabType: nil,
                hasDataChanges: false,
                hasStructureChanges: false,
                hasCreateTablePending: false,
                hasPrincipalChanges: false,
                isFileDirty: false
            ) == nil
        )
    }

    // A session previews only from its Structure view; lit over ALTERs staged behind Data, Preview showed nothing.
    @Test("Review Changes needs statements it can show")
    func previewNeedsStatementsItCanShow() {
        #expect(!PendingChangeKind.offersPreview(of: .structure, hasDataChanges: false, previewsSchemaChanges: false))
        #expect(PendingChangeKind.offersPreview(of: .structure, hasDataChanges: false, previewsSchemaChanges: true))
        #expect(PendingChangeKind.offersPreview(of: .structure, hasDataChanges: true, previewsSchemaChanges: false))
        #expect(PendingChangeKind.offersPreview(of: .data, hasDataChanges: true, previewsSchemaChanges: false))
        #expect(PendingChangeKind.offersPreview(of: .createTable, hasDataChanges: false, previewsSchemaChanges: false))
        #expect(!PendingChangeKind.offersPreview(of: .file, hasDataChanges: false, previewsSchemaChanges: false))
        #expect(!PendingChangeKind.offersPreview(of: .principals, hasDataChanges: false, previewsSchemaChanges: false))
        #expect(!PendingChangeKind.offersPreview(of: nil, hasDataChanges: false, previewsSchemaChanges: false))
    }

    @Test("The count is the rows and table operations Save writes")
    func dataCountsRowsAndTableOperations() {
        #expect(Self.count(of: .data, rows: 3) == 3)
        #expect(Self.count(of: .data, rows: 2, tableOperations: 1) == 3)
        #expect(Self.count(of: .data, tableOperations: 2) == 2)
        #expect(Self.count(of: .data) == nil)
    }

    // The Structure view saves the session; the Data view saves the rows while any are staged, the session otherwise.
    @Test("A structure count follows what Save commits from the view on screen")
    func structureCountFollowsTheView() {
        #expect(Self.count(of: .structure, structure: 4, showsStructure: true) == 4)
        #expect(Self.count(of: .structure, rows: 2, structure: 4, showsStructure: true) == 4)
        #expect(Self.count(of: .structure, rows: 2, structure: 4, showsStructure: false) == 2)
        #expect(Self.count(of: .structure, structure: 4, showsStructure: false) == 4)
    }

    // A diagram or a type tab saves ahead of the session and counts nothing, so the title keeps the verb.
    @Test("Edits with no count of their own leave the verb")
    func uncountedEditsLeaveTheVerb() {
        #expect(Self.count(of: .structure, structure: 4, showsStructure: true, uncounted: true) == nil)
        #expect(Self.count(of: .data, rows: 3, uncounted: true) == nil)
        #expect(Self.count(of: .structure) == nil)
    }

    @Test("Kinds that commit one thing have no count", arguments: [PendingChangeKind.createTable, .principals, .file])
    func singleCommitKindsHaveNoCount(kind: PendingChangeKind) {
        #expect(Self.count(of: kind, rows: 3, tableOperations: 1, structure: 2) == nil)
    }

    private static func count(
        of kind: PendingChangeKind?,
        rows: Int = 0,
        tableOperations: Int = 0,
        structure: Int = 0,
        showsStructure: Bool = false,
        uncounted: Bool = false
    ) -> Int? {
        PendingChangeKind.commitCount(
            of: kind,
            rowChanges: rows,
            tableOperations: tableOperations,
            structureChanges: structure,
            showsStructure: showsStructure,
            hasUncountedSchemaEdits: uncounted
        )
    }
}
