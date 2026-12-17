//
//  EditorAreaController.swift
//  TablePro
//

import AppKit
import SwiftUI

// What the connection's editor area shows.
enum EditorAreaContent {
    case query(QueryTabInput)
    case tableTab(TableTabInput)
    case terminal(TerminalTabInput)
    case view(AnyView)
}

struct TerminalTabInput {
    let session: TerminalTabSession
    let onReopen: @MainActor () -> Void
    let onClose: @MainActor () -> Void
}

struct QueryTabInput {
    var pane: QueryEditorPaneInput
    var results: AnyView
    var isResultsCollapsed: Binding<Bool>
    var resultsAutosaveName: String
}

struct EditorAreaInput {
    var content: EditorAreaContent
}

// The query tab in AppKit: the editor pane over a collapsible results pane, SwiftUI only in the panes' leaves.
@MainActor
final class QueryTabSplitController {
    let split: CollapsibleSplitController
    let pane: QueryEditorPaneController
    private let results: NSHostingController<AnyView>
    private var isResultsCollapsed: Binding<Bool>

    init(input: QueryTabInput) {
        pane = QueryEditorPaneController(input: input.pane)
        results = NSHostingController(rootView: input.results)
        results.sizingOptions = []
        isResultsCollapsed = input.isResultsCollapsed
        split = CollapsibleSplitController(
            top: pane,
            bottom: results,
            autosaveName: input.resultsAutosaveName,
            isBottomCollapsed: input.isResultsCollapsed.wrappedValue
        )
        split.onUserCollapseChange = { [weak self] collapsed in
            guard let self, self.isResultsCollapsed.wrappedValue != collapsed else { return }
            self.isResultsCollapsed.wrappedValue = collapsed
        }
    }

    func apply(_ input: QueryTabInput) {
        isResultsCollapsed = input.isResultsCollapsed
        pane.apply(input.pane)
        results.rootView = input.results
        split.setBottomCollapsed(input.isResultsCollapsed.wrappedValue)
    }

    func teardown() {
        pane.teardown()
    }
}

// The connection's editor area: the selected tab's content. It is AppKit down to the panes because every SwiftUI host
// above the SQL editor made the window lay out each host again, nested, as the editor's views went in; opening a
// connection on a saved query tab stalled the main thread for that.
@MainActor
final class EditorAreaController {
    let root = WorkspacePaneHost()
    private var querySplit: QueryTabSplitController?
    private(set) var tableTab: TableTabController?
    private var otherContent: NSHostingController<AnyView>?
    private var terminal: TerminalTabController?

    init(input: EditorAreaInput) {
        show(input.content)
    }

    func apply(_ input: EditorAreaInput) {
        TabInvalidationSignposts.shared.record(.editorAreaApply)
        show(input.content)
    }

    func teardown() {
        tearDownEditor()
        tearDownTableTab()
        tearDownTerminal()
        root.show(nil)
        otherContent = nil
    }

    private func show(_ content: EditorAreaContent) {
        switch content {
        case .query(let input):
            if let querySplit {
                querySplit.apply(input)
            } else {
                querySplit = QueryTabSplitController(input: input)
            }
            root.show(querySplit?.split)
            otherContent = nil
            tearDownTableTab()
            tearDownTerminal()
        case .tableTab(let input):
            // Kept only across consecutive table tabs: it reuses one grid controller (#4873) and holds the bars
            // still, so switching between tables neither rebuilds the chrome nor remounts the grid. A switch to any
            // other tab kind tears it down (below), as #4873 did, so a closed table's rows are freed and the next
            // grid reclaims the shared selection summary.
            if let tableTab {
                tableTab.apply(input)
            } else {
                tableTab = TableTabController(input: input)
            }
            root.show(tableTab)
            tearDownEditor()
            tearDownTerminal()
            otherContent = nil
        case .terminal(let input):
            // A tab switch frees the controller and its frame reader; the session keeps running and the next view
            // draws a full frame.
            if terminal?.session !== input.session {
                tearDownTerminal()
                terminal = TerminalTabController(session: input.session, onReopen: input.onReopen, onClose: input.onClose)
            }
            root.show(terminal)
            tearDownEditor()
            tearDownTableTab()
            otherContent = nil
        case .view(let view):
            if let otherContent {
                otherContent.rootView = view
            } else {
                let host = NSHostingController(rootView: view)
                host.sizingOptions = []
                otherContent = host
            }
            root.show(otherContent)
            tearDownEditor()
            tearDownTableTab()
            tearDownTerminal()
        }
    }

    // Torn down rather than kept, as before: the editor latches a new query tab's focus and saved selection
    // only while it goes into the window, so a kept editor would leave both unapplied.
    private func tearDownEditor() {
        querySplit?.teardown()
        querySplit = nil
    }

    // Its leaves capture the shown table's rows, and its grid owns the shared selection summary, so a switch to
    // another tab kind releases both instead of pinning a closed table's data behind the next tab.
    private func tearDownTableTab() {
        tableTab?.teardown()
        tableTab = nil
    }

    private func tearDownTerminal() {
        terminal?.teardown()
        terminal = nil
    }
}

// The one SwiftUI boundary of the editor area.
struct EditorAreaHost: NSViewControllerRepresentable {
    let input: EditorAreaInput

    final class Coordinator {
        var area: EditorAreaController?
    }

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeNSViewController(context: Context) -> WorkspacePaneHost {
        let area = EditorAreaController(input: input)
        context.coordinator.area = area
        return area.root
    }

    func updateNSViewController(_ controller: WorkspacePaneHost, context: Context) {
        context.coordinator.area?.apply(input)
    }

    static func dismantleNSViewController(_ controller: WorkspacePaneHost, coordinator: Coordinator) {
        coordinator.area?.teardown()
        coordinator.area = nil
    }

    // The area fills what it is offered; measuring it would lay out every pane it holds.
    func sizeThatFits(
        _ proposal: ProposedViewSize,
        nsViewController: WorkspacePaneHost,
        context: Context
    ) -> CGSize? {
        proposal.replacingUnspecifiedDimensions()
    }
}
