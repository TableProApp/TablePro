//
//  TrailingPaneHeaderBar.swift
//  TablePro
//

import AppKit
import SwiftUI

// The header of the window's trailing pane, in the inspector split item's top accessory: AppKit draws the automatic
// scroll edge under it, where a fixed row over a plain divider cut the transcript hard. It follows the connection on
// screen, so a switch changes what it shows without rebuilding the host.
@MainActor
internal final class TrailingPaneHeaderSource: ObservableObject {
    internal enum Pane {
        case inspector(TrailingPaneState)
        case assistant(TrailingPaneState)
        case unavailable(TrailingPaneSurface, TrailingPaneState?)
    }

    @Published internal var pane: Pane?
}

internal struct TrailingPaneHeaderBar: View {
    @ObservedObject var source: TrailingPaneHeaderSource

    var body: some View {
        switch source.pane {
        case .inspector(let paneState):
            InspectorPaneHeader(paneState: paneState, inspector: paneState.inspector)
        case .assistant(let paneState):
            AssistantPaneHeader(paneState: paneState, assistant: paneState.assistant)
        case let .unavailable(surface, paneState):
            TrailingPaneHeaderView(surface: surface, paneState: paneState, hasContent: false) { _ in
                EmptyView()
            }
        case nil:
            EmptyView()
        }
    }
}

private struct InspectorPaneHeader: View {
    let paneState: TrailingPaneState
    @ObservedObject var inspector: RowInspectorState

    var body: some View {
        TrailingPaneHeaderView(
            surface: .inspector,
            paneState: paneState,
            inspectorRendering: inspector.offeredRendering
        ) { section in
            switch section {
            case .jsonReading:
                JSONReadingCommands(viewModel: inspector.jsonViewModel)
            case .conversations, .clearRecents:
                EmptyView()
            }
        }
    }
}

// Hosts the header with no sizing of its own, so the split item's width never follows it; the height is the header's
// while a pane is shown and nothing otherwise.
@MainActor
internal final class TrailingPaneHeaderController: NSViewController {
    let source = TrailingPaneHeaderSource()
    private var heightConstraint: NSLayoutConstraint?

    override func loadView() {
        let host = NSHostingView(rootView: TrailingPaneHeaderBar(source: source))
        host.sizingOptions = []
        let height = host.heightAnchor.constraint(equalToConstant: 0)
        height.isActive = true
        heightConstraint = height
        view = host
    }

    func show(_ pane: TrailingPaneHeaderSource.Pane?) {
        source.pane = pane
        _ = view
        heightConstraint?.constant = pane == nil ? 0 : TrailingPaneHeaderMetrics.height
    }
}
