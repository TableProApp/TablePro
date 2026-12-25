import Foundation
@testable import TableProMobile
import TableProModels
import Testing

@MainActor
struct QueryEditorActionsTests {
    @Test("The Query menu acts on the editor only while it shows")
    func publishesOnlyWhileShown() {
        #expect(QueryEditorActions.publishes(isOnScreen: true, detail: .queryEditor))
        #expect(!QueryEditorActions.publishes(isOnScreen: false, detail: .queryEditor))
        #expect(!QueryEditorActions.publishes(isOnScreen: true, detail: .table(TableInfo(name: "users"))))
        #expect(!QueryEditorActions.publishes(isOnScreen: true, detail: nil))
    }

    @Test("A view leaving after another took its place leaves the newer menu actions alone")
    func withdrawKeepsTheNewerOwner() {
        let state = SceneMenuState()
        let first = UUID()
        let second = UUID()
        let actions = QueryEditorActions(
            canRun: true, isExecuting: false, canSave: true, isCovered: false,
            run: {}, runAll: {}, stop: {}, save: {}, clear: {}
        )
        state.publishQueryEditor(actions, from: first)
        state.publishQueryEditor(actions, from: second)
        state.withdrawQueryEditor(first)
        #expect(state.queryEditor != nil)
        state.withdrawQueryEditor(second)
        #expect(state.queryEditor == nil)

        let navigators = ConnectionNavigatorActions(
            canShowQueryEditor: true, hasDetail: false, select: { _ in }, showQueryEditor: {}
        )
        state.publishNavigators(navigators, from: first)
        state.publishNavigators(navigators, from: second)
        state.withdrawNavigators(first)
        #expect(state.navigators != nil)
        state.withdrawNavigators(second)
        #expect(state.navigators == nil)

        let table = TableMenuActions(
            canAddRow: true, canDeleteSelection: false, canRefresh: true, canGoToPreviousPage: false,
            canGoToNextPage: true, canFind: true, addRow: {}, deleteSelection: {}, refresh: {}, previousPage: {}, nextPage: {}, find: {}
        )
        state.publishTable(table, from: first)
        state.publishTable(table, from: second)
        state.withdrawTable(first)
        #expect(state.table != nil)
        state.withdrawTable(second)
        #expect(state.table == nil)

        let search = NavigatorSearchActions(isCovered: false, focus: {})
        state.publishNavigatorSearch(search, from: first)
        state.publishNavigatorSearch(search, from: second)
        state.withdrawNavigatorSearch(first)
        #expect(state.navigatorSearch != nil)
        state.withdrawNavigatorSearch(second)
        #expect(state.navigatorSearch == nil)
    }
}

