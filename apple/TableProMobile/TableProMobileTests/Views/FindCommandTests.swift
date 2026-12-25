import Foundation
import SwiftUI
@testable import TableProMobile
import Testing

@MainActor
struct FindTargetTests {
    private func resolve(
        _ column: NavigationSplitViewColumn,
        _ fields: Set<FindTarget>,
        visibility: NavigationSplitViewVisibility = .all,
        isCollapsed: Bool = false,
        detailShowsRow: Bool = false
    ) -> FindTarget? {
        FindTarget.resolve(
            columnInUse: column,
            visibility: visibility,
            isCollapsed: isCollapsed,
            fields: fields,
            detailShowsRow: detailShowsRow
        )
    }

    @Test("Side by side, Find goes to the column last used")
    func columnInUseWins() {
        let all: Set<FindTarget> = [.library, .navigator, .table]
        #expect(resolve(.sidebar, all) == .library)
        #expect(resolve(.content, all) == .navigator)
        #expect(resolve(.detail, all) == .table)
    }

    @Test("Collapsed, Find reaches only the screen that shows")
    func collapsedReachesOnlyItsScreen() {
        #expect(resolve(.sidebar, [.library], isCollapsed: true) == .library)
        #expect(resolve(.content, [.library, .navigator], isCollapsed: true) == .navigator)
        #expect(resolve(.detail, [.library, .navigator], isCollapsed: true) == nil)
    }

    @Test("Beside the query editor, which has no search field, Find goes to the navigator")
    func editorFallsBackToTheNavigator() {
        #expect(resolve(.detail, [.library, .navigator]) == .navigator)
    }

    @Test("A row open in the detail column keeps Command-F for its own text")
    func openRowKeepsTheShortcut() {
        #expect(resolve(.detail, [.library, .navigator], detailShowsRow: true) == nil)
        #expect(resolve(.content, [.library, .navigator], detailShowsRow: true) == .navigator)
        #expect(resolve(.detail, [.library], detailShowsRow: true) == .library)
    }

    @Test("Find never reaches a column that is tucked away, except the library when it is the only list")
    func hiddenColumnsAreSkipped() {
        #expect(resolve(.content, [.library, .navigator, .table], visibility: .detailOnly) == .table)
        #expect(resolve(.detail, [.library, .navigator], visibility: .detailOnly) == nil)
        #expect(resolve(.sidebar, [.library, .navigator], visibility: .doubleColumn) == .navigator)
        #expect(resolve(.sidebar, [.library], visibility: .doubleColumn) == .library)
    }

    @Test("With no search field on screen there is nothing to find in")
    func noFieldsNoTarget() {
        #expect(resolve(.sidebar, []) == nil)
        #expect(resolve(.content, []) == nil)
    }
}

@MainActor
struct FindCommandTests {
    private final class Focused {
        var fields: [FindTarget] = []
    }

    private let state = SceneMenuState()
    private let focused = Focused()

    private func publishLibrary(canFind: Bool = true) {
        state.publishLibrary(LibraryMenuActions(
            canEditLibrary: true, offersSample: true, canOpenConnection: true, canFind: canFind,
            newConnection: {}, openSample: {}, welcomeTour: {}, settings: {},
            find: { [focused] in focused.fields.append(.library) }
        ))
    }

    private func publishNavigator(isCovered: Bool = false, hasDetail: Bool = false) {
        state.publishNavigators(
            ConnectionNavigatorActions(
                canShowQueryEditor: true, hasDetail: hasDetail, select: { _ in }, showQueryEditor: {}
            ),
            from: UUID()
        )
        state.publishNavigatorSearch(
            NavigatorSearchActions(isCovered: isCovered, focus: { [focused] in focused.fields.append(.navigator) }),
            from: UUID()
        )
    }

    private func publishTable(canFind: Bool) {
        state.publishTable(TableMenuActions(
            canAddRow: true, canDeleteSelection: false, canRefresh: true, canGoToPreviousPage: false,
            canGoToNextPage: true, canFind: canFind, addRow: {}, deleteSelection: {}, refresh: {},
            previousPage: {}, nextPage: {}, find: { [focused] in focused.fields.append(.table) }
        ), from: UUID())
    }

    private func publishEditor(isCovered: Bool) {
        state.publishQueryEditor(QueryEditorActions(
            canRun: true, isExecuting: false, canSave: true, isCovered: isCovered,
            run: {}, runAll: {}, stop: {}, save: {}, clear: {}
        ), from: UUID())
    }

    private func find(_ column: NavigationSplitViewColumn) -> FindMenuAction? {
        state.find(columnInUse: column, visibility: .all, isCollapsed: false)
    }

    @Test("Find focuses the search field of the column in use")
    func focusesTheColumnInUse() {
        publishLibrary()
        publishNavigator(hasDetail: true)
        publishTable(canFind: true)

        find(.sidebar)?.run()
        find(.content)?.run()
        find(.detail)?.run()
        #expect(focused.fields == [.library, .navigator, .table])
    }

    @Test("A table that can't be searched leaves Find to the navigator beside it")
    func unsearchableTable() {
        publishNavigator(hasDetail: true)
        publishTable(canFind: false)
        find(.detail)?.run()
        #expect(focused.fields == [.navigator])
    }

    @Test("Find is off under a sheet of the navigator or the editor")
    func sheetsTurnFindOff() {
        publishLibrary()
        publishNavigator(isCovered: true)
        #expect(find(.content) == nil)

        publishNavigator(hasDetail: true)
        publishEditor(isCovered: true)
        #expect(find(.detail) == nil)
        publishEditor(isCovered: false)
        #expect(find(.detail) != nil)
    }

    @Test("Find is off while an opened row fills the detail column")
    func openRowTurnsFindOff() {
        publishLibrary()
        publishNavigator(hasDetail: true)
        #expect(find(.detail) == nil)
    }

    @Test("With no list in the library and nothing open, Find is off")
    func emptyLibrary() {
        publishLibrary(canFind: false)
        #expect(find(.sidebar) == nil)
    }
}
