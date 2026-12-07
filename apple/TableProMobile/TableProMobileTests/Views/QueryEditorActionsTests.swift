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
            runTitle: "Run Statement", canRun: true, isExecuting: false,
            run: {}, runAll: {}, stop: {}, clear: {}
        )
        state.publishQueryEditor(actions, from: first)
        state.publishQueryEditor(actions, from: second)
        state.withdrawQueryEditor(first)
        #expect(state.queryEditor != nil)
        state.withdrawQueryEditor(second)
        #expect(state.queryEditor == nil)

        state.publishNavigators(ConnectionNavigatorActions { _ in }, from: first)
        state.publishNavigators(ConnectionNavigatorActions { _ in }, from: second)
        state.withdrawNavigators(first)
        #expect(state.navigators != nil)
        state.withdrawNavigators(second)
        #expect(state.navigators == nil)
    }
}

