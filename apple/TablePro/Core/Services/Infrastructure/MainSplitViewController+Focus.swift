//
//  MainSplitViewController+Focus.swift
//  TablePro
//

import AppKit
import TableProTextEngine

internal extension MainSplitViewController {
    // AppKit picks a first responder once, at first show, from the views that exist then, and the editor, the grid
    // and the object list are SwiftUI that arrives later. This container takes no focus and names no key view after
    // it until the window is on screen (`WorkspacePaneHost`), so the window stays vacant and the content adopts it
    // once built (`SQLEditorCoordinator`, `SidebarOutlineView`). Left to AppKit, the pick was the connections strip
    // (Command W closed the connection) or the sidebar filter.
    var initialFirstResponderContainer: NSView {
        detailPaneHost.view
    }

    var detailPaneHoldsKeyboard: Bool {
        guard let responder = view.window?.firstResponder as? NSView else { return false }
        return responder.isDescendant(of: detailPaneHost.view)
    }

    // A connection switch takes the outgoing editor or grid out of the window. The keyboard follows into the incoming
    // connection's editor or grid; with neither built yet, its object list adopts the empty window (`SidebarOutlineView`).
    func keepKeyboardInDetailPane(detailHeldKeyboard: Bool) {
        guard detailHeldKeyboard, let window = view.window, window.firstResponder === window,
              let selected = workspaces.selected else { return }
        guard !focusQueryEditor() else { return }
        // Not the Focus Results command: a switch must not expand a results pane the user collapsed.
        _ = selected.sessionState?.coordinator.focusActiveGrid()
    }

    @discardableResult
    func focusQueryEditor() -> Bool {
        guard let textView = mountedQueryEditor, let window = view.window else { return false }
        return window.makeFirstResponder(textView)
    }

    var canFocusEditor: Bool {
        mountedQueryEditor != nil
    }

    @discardableResult
    func focusResultGrid() -> Bool {
        commandActions?.focusActiveGrid() ?? false
    }

    var canFocusResults: Bool {
        commandActions?.canFocusActiveGrid ?? false
    }

    @discardableResult
    func focusInspectorPane() -> Bool {
        guard canFocusInspector else { return false }
        showInspector()
        return focusFirstKeyView(in: workspaces.selected?.panes.inspector.view)
    }

    // An inspector with nothing to inspect holds no key view, so focusing it would report a success that is not one.
    var canFocusInspector: Bool {
        guard TrailingPaneCommandResolver.inspectorFocus(trailingPaneCommandContext) != nil else { return false }
        guard isInspectorVisible else { return true }
        return workspaces.selected?.panes.inspector.view.firstKeyViewDescendant != nil
    }

    @discardableResult
    func focusAssistantPane() -> Bool {
        guard TrailingPaneCommandResolver.assistantFocus(trailingPaneCommandContext) != nil else { return false }
        showAssistant()
        return focusComposer(in: workspaces.selected?.panes.assistant.view)
    }

    var canFocusAssistant: Bool {
        TrailingPaneCommandResolver.assistantFocus(trailingPaneCommandContext) != nil
    }

    private var mountedQueryEditor: TextView? {
        workspaces.selected?.panes.detail.view.firstDescendant(of: TextView.self)
    }

    // A pane revealed by the same command is parented on the next layout pass, so the search runs after one.
    private func focusFirstKeyView(in paneView: NSView?) -> Bool {
        guard let paneView, let window = view.window else { return false }
        paneView.layoutSubtreeIfNeeded()
        guard let target = paneView.firstKeyViewDescendant else { return false }
        return window.makeFirstResponder(target)
    }

    // The composer, not the first key view: the transcript's selectable text comes first in the tree.
    private func focusComposer(in paneView: NSView?) -> Bool {
        guard let paneView, let window = view.window else { return false }
        paneView.layoutSubtreeIfNeeded()
        let composer: NSView? = paneView.firstDescendant(of: ChatComposerNSTextView.self)
        guard let target = composer ?? paneView.firstKeyViewDescendant else { return false }
        return window.makeFirstResponder(target)
    }
}
