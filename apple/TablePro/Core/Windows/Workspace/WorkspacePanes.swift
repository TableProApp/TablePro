//
//  WorkspacePanes.swift
//  TablePro
//

import AppKit
import SwiftUI

internal struct WorkspacePaneRenderKey: Equatable {
    internal let pane: ConnectionWindowPane
    internal let connection: DatabaseConnection?
    internal let sessionRevision: Int
}

// One connection's panes, kept alive while the window hosts it, so a switch keeps scroll, selection and undo.
@MainActor
internal final class WorkspacePanes {
    internal let detail: NSHostingController<AnyView>
    internal let inspector: NSHostingController<AnyView>

    internal let assistant: NSHostingController<AnyView>
    // Each surface's header, which the window shows in the trailing pane's top bar.
    internal let inspectorHeader: NSHostingController<AnyView>
    internal let assistantHeader: NSHostingController<AnyView>

    internal let sidebar: NSHostingController<AnyView>
    // Kept per connection like the other panes, though the window shows it in the content column's top bar.
    internal let tabStrip: EditorTabStripPaneController

    internal private(set) var renderedKey: WorkspacePaneRenderKey?

    internal init() {
        detail = NSHostingController(rootView: AnyView(Color.clear))
        inspector = NSHostingController(rootView: AnyView(Color.clear))
        assistant = NSHostingController(rootView: AnyView(Color.clear))
        inspectorHeader = NSHostingController(rootView: AnyView(Color.clear))
        assistantHeader = NSHostingController(rootView: AnyView(Color.clear))
        sidebar = NSHostingController(rootView: AnyView(Color.clear))
        tabStrip = EditorTabStripPaneController()
        // Tab content must not publish a minimum width the split dividers cannot beat (#1872).
        for pane in panes {
            pane.sizingOptions = []
        }
    }

    private var panes: [NSHostingController<AnyView>] {
        [detail, inspector, assistant, inspectorHeader, assistantHeader, sidebar]
    }

    internal func trailingPane(for surface: TrailingPaneSurface) -> NSHostingController<AnyView> {
        switch surface {
        case .inspector: inspector
        case .assistant: assistant
        }
    }

    internal func trailingHeader(for surface: TrailingPaneSurface) -> NSHostingController<AnyView> {
        switch surface {
        case .inspector: inspectorHeader
        case .assistant: assistantHeader
        }
    }

    internal func markRendered(_ key: WorkspacePaneRenderKey) {
        renderedKey = key
    }

    internal func invalidate() {
        renderedKey = nil
    }

    internal func teardown() {
        renderedKey = nil
        for pane in panes {
            pane.rootView = AnyView(Color.clear)
            // A detached pane is never laid out, so without this pass the old tree and its coordinator stay mounted.
            pane.view.layoutSubtreeIfNeeded()
            pane.view.removeFromSuperview()
            pane.removeFromParent()
        }
        tabStrip.teardown()
    }
}
