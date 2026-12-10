import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct SidebarContentStateTests {
    private func table(_ name: String) -> TableInfo {
        TableInfo(name: name, type: .table, rowCount: nil, schema: nil)
    }

    private func resolve(
        _ state: SchemaState,
        hasActiveFilter: Bool = false,
        hasAnyMatch: Bool = true,
        hasOutlastedGrace: Bool = true,
        needsDatabaseSelection: Bool = false,
        awaitsSearchListing: Bool = false,
        holdsNoObjects: Bool = false
    ) -> SidebarContentState {
        SidebarContentState.resolve(
            state: state,
            hasActiveFilter: hasActiveFilter,
            hasAnyMatch: hasAnyMatch,
            hasOutlastedGrace: hasOutlastedGrace,
            needsDatabaseSelection: needsDatabaseSelection,
            awaitsSearchListing: awaitsSearchListing,
            holdsNoObjects: holdsNoObjects
        )
    }

    @Test("A search with no match yet waits for the other schemas' listing instead of reporting a miss")
    func searchAwaitingTheListingIsNotAMiss() {
        #expect(resolve(.loaded([table("users")]), hasActiveFilter: true, hasAnyMatch: false, awaitsSearchListing: true) == .loading)
        #expect(resolve(
            .loaded([table("users")]), hasActiveFilter: true, hasAnyMatch: false, hasOutlastedGrace: false, awaitsSearchListing: true
        ) == .preparing)
        #expect(resolve(.loaded([table("users")]), hasActiveFilter: true, hasAnyMatch: false) == .filteredEmpty)
        #expect(resolve(.loaded([table("users")]), hasActiveFilter: true, hasAnyMatch: true, awaitsSearchListing: true) == .list)
    }

    // MARK: - No database selected

    @Test("A loaded list with no database selected asks for one")
    func loadedWithoutDatabaseAsksForOne() {
        #expect(resolve(.loaded([]), needsDatabaseSelection: true) == .noDatabaseSelected)
    }

    @Test("A filter never hides that no database is selected")
    func noDatabaseOutranksTheFilter() {
        #expect(
            resolve(.loaded([]), hasActiveFilter: true, hasAnyMatch: false, needsDatabaseSelection: true)
                == .noDatabaseSelected
        )
    }

    @Test("A load in flight or a failure still reports itself with no database selected")
    func loadStatesOutrankNoDatabase() {
        #expect(resolve(.loading, needsDatabaseSelection: true) == .loading)
        #expect(resolve(.idle, hasOutlastedGrace: false, needsDatabaseSelection: true) == .preparing)
        #expect(resolve(.failed("boom"), needsDatabaseSelection: true) == .failed("boom"))
    }

    @Test("A connection whose schema has never loaded is still loading, not empty")
    func idleIsLoadingNotEmpty() {
        #expect(resolve(.idle) == .loading)
    }

    @Test("A load in flight shows the spinner")
    func loadingShowsSpinner() {
        #expect(resolve(.loading) == .loading)
    }

    @Test("A loaded database with no tables still renders the list")
    func loadedWithoutTablesRendersList() {
        #expect(resolve(.loaded([])) == .list)
    }

    @Test("A database holding no objects of any kind says it is empty")
    func loadedWithNothingIsEmpty() {
        #expect(resolve(.loaded([]), holdsNoObjects: true) == .empty)
    }

    @Test("A filter over an empty database reports no match, not an empty database")
    func filterOverEmptyDatabaseSaysNoMatch() {
        #expect(resolve(.loaded([]), hasActiveFilter: true, hasAnyMatch: false, holdsNoObjects: true) == .filteredEmpty)
    }

    @Test("No database selected outranks an empty database")
    func noDatabaseOutranksEmpty() {
        #expect(resolve(.loaded([]), needsDatabaseSelection: true, holdsNoObjects: true) == .noDatabaseSelected)
    }

    @Test("Loaded objects render the list")
    func loadedRendersList() {
        #expect(resolve(.loaded([table("users")])) == .list)
    }

    @Test("A filter that matches nothing reports no match rather than an empty database")
    func filterWithoutMatchesSaysNoMatch() {
        let presentation = resolve(
            .loaded([table("users")]),
            hasActiveFilter: true,
            hasAnyMatch: false
        )
        #expect(presentation == .filteredEmpty)
    }

    @Test("A filter that matches keeps rendering the list")
    func filterWithMatchesRendersList() {
        let presentation = resolve(
            .loaded([table("users")]),
            hasActiveFilter: true,
            hasAnyMatch: true
        )
        #expect(presentation == .list)
    }

    @Test("A failed load surfaces its message instead of claiming the database is empty")
    func failureSurfacesMessage() {
        #expect(resolve(.failed("boom")) == .failed("boom"))
    }

    // MARK: - The grace

    @Test("A schema read too young to report leaves the column blank")
    func loadingInsideTheGracePrepares() {
        #expect(resolve(.idle, hasOutlastedGrace: false) == .preparing)
        #expect(resolve(.loading, hasOutlastedGrace: false) == .preparing)
    }

    @Test("A schema read that outlasts the grace gets its spinner")
    func loadingPastTheGraceShowsTheSpinner() {
        #expect(resolve(.idle, hasOutlastedGrace: false) != resolve(.idle))
        #expect(resolve(.loading) == .loading)
    }

    @Test("The grace never delays a failure or a finished list")
    func settledStatesIgnoreTheGrace() {
        #expect(resolve(.failed("boom"), hasOutlastedGrace: false) == .failed("boom"))
        #expect(resolve(.loaded([]), hasOutlastedGrace: false) == .list)
        #expect(resolve(.loaded([table("users")]), hasOutlastedGrace: false) == .list)
    }

    // MARK: - The schema tree

    @Test("The schema tree holds its spinner back on the same grace as the flat list")
    func treeHonoursTheSameGrace() {
        #expect(SidebarContentState.resolveDeferringEmptyStates(
            state: .idle,
            hasOutlastedGrace: false
        ) == .preparing)
        #expect(SidebarContentState.resolveDeferringEmptyStates(
            state: .loading,
            hasOutlastedGrace: false
        ) == .preparing)
        #expect(SidebarContentState.resolveDeferringEmptyStates(state: .loading) == .loading)
    }

    @Test("A loaded schema is always a list to the tree, empty or not")
    func treeDefersItsOwnEmptyStates() {
        #expect(SidebarContentState.resolveDeferringEmptyStates(state: .loaded([])) == .list)
        #expect(
            SidebarContentState.resolveDeferringEmptyStates(state: .loaded([table("users")])) == .list
        )
    }

    @Test("A refused schema read reaches the tree at once")
    func treeReportsFailureImmediately() {
        #expect(SidebarContentState.resolveDeferringEmptyStates(
            state: .failed("boom"),
            hasOutlastedGrace: false
        ) == .failed("boom"))
    }
    @Test("A loaded catalog waiting for its turn still reads as loading, and every other state passes through")
    func heldCatalogReadsAsLoading() {
        let loaded = SchemaState.loaded([table("users")])
        #expect(SidebarContentState.presentedState(loaded, showsLoaded: false) == .loading)
        #expect(SidebarContentState.presentedState(loaded, showsLoaded: true) == loaded)
        #expect(SidebarContentState.presentedState(.failed("boom"), showsLoaded: false) == .failed("boom"))
        #expect(SidebarContentState.presentedState(.idle, showsLoaded: true) == .idle)
    }
}
