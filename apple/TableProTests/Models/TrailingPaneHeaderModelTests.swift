// The pane's three surfaces drew three different headers: a title over a subtitle beside a picker,
// a headline beside two buttons, and an icon-only picker as the whole top edge. They draw one now,
// from one value, and these pin what that value says for each surface in each mode.

import AppKit
import Foundation
import SwiftUI
@testable import TablePro
import Testing

extension GlobalStateSuites {
    @MainActor
    struct TrailingPaneHeaderModelTests {
        // MARK: - Segments and title

        @Test("Browsing with AI on offers a picker between the inspector and the assistant")
        func browsingOffersBothSurfaces() {
            for surface in [TrailingPaneSurface.inspector, .assistant] {
                let model = TrailingPaneHeaderModel(surface: surface, contentMode: .browse, isAIEnabled: true)
                #expect(model.segments == [.inspector, .assistant], "\(surface)")
                #expect(model.showsPicker, "\(surface)")
            }
        }

        @Test("With AI off the header names the inspector rather than drawing a one-segment picker")
        func aiOffDrawsATitle() {
            let model = TrailingPaneHeaderModel(surface: .inspector, contentMode: .browse, isAIEnabled: false)
            #expect(model.segments == [.inspector])
            #expect(!model.showsPicker)
            #expect(model.title == TrailingPaneSurface.inspector.localizedTitle)
        }

        @Test("Agent mode names the result, with nothing to choose")
        func agentModeDrawsTheResultTitle() {
            let model = TrailingPaneHeaderModel(surface: .agentResult, contentMode: .agent, isAIEnabled: true)
            #expect(model.segments.isEmpty)
            #expect(!model.showsPicker)
            #expect(model.title == String(localized: "Result"))
        }

        // The picker draws its surface as selected, so a surface outside the segments would select nothing.
        @Test("A surface the picker does not offer never draws the picker")
        func unofferedSurfaceDrawsATitle() {
            let model = TrailingPaneHeaderModel(surface: .agentResult, contentMode: .browse, isAIEnabled: true)
            #expect(!model.showsPicker)
        }

        // MARK: - The menu

        // The Fields and JSON switcher sits on top of the inspector's content, so the menu keeps only what acts on JSON.
        @Test("The inspector's menu offers the JSON commands over JSON, and nothing over fields")
        func inspectorMenu() {
            let fields = TrailingPaneHeaderModel(
                surface: .inspector,
                contentMode: .browse,
                isAIEnabled: true,
                inspectorRendering: .fields
            )
            #expect(fields.menuSections.isEmpty)

            let json = TrailingPaneHeaderModel(
                surface: .inspector,
                contentMode: .browse,
                isAIEnabled: true,
                inspectorRendering: .json
            )
            #expect(json.menuSections == [.jsonReading])
        }

        // A schema grid's column definition has no JSON form, and a pane with no row draws table info or nothing.
        @Test("A selection with one rendering offers no JSON commands")
        func singleRenderingOffersNoJSONCommands() {
            let model = TrailingPaneHeaderModel(
                surface: .inspector,
                contentMode: .browse,
                isAIEnabled: true,
                inspectorRendering: nil
            )
            #expect(model.menuSections.isEmpty)
        }

        @Test("The assistant's menu offers its conversations, with Clear Recents apart")
        func assistantMenu() {
            let model = TrailingPaneHeaderModel(surface: .assistant, contentMode: .browse, isAIEnabled: true)
            #expect(model.menuSections == [.conversations, .clearRecents])
        }

        @Test("The result's menu offers its views")
        func resultMenu() {
            let model = TrailingPaneHeaderModel(surface: .agentResult, contentMode: .agent, isAIEnabled: true)
            #expect(model.menuSections == [.resultView])
        }

        @Test("A pane with nothing behind it offers no menu")
        func noContentNoMenu() {
            for surface in TrailingPaneSurface.allCases {
                let model = TrailingPaneHeaderModel(
                    surface: surface,
                    contentMode: .browse,
                    isAIEnabled: true,
                    hasContent: false
                )
                #expect(model.menuSections.isEmpty, "\(surface)")
            }
        }

        @Test("Each surface's menu has a name of its own")
        func menuLabelsAreDistinct() {
            let labels = TrailingPaneSurface.allCases.map {
                TrailingPaneHeaderModel(surface: $0, contentMode: .browse, isAIEnabled: true).menuLabel
            }
            #expect(Set(labels).count == labels.count)
            #expect(!labels.contains { $0.isEmpty })
        }

        @Test("Each surface has a glyph of its own, none of them the pane's")
        func surfaceGlyphsAreDistinct() {
            let symbols = TrailingPaneSurface.allCases.map(\.symbolName)
            #expect(Set(symbols).count == symbols.count)
            #expect(!symbols.contains("sidebar.right"))
        }

        // MARK: - The view

        // Switching surface used to change the header's height, so everything under it jumped.
        @Test("The header is the same height on every surface", .appSettings { $0.ai.enabled = true })
        func headerHeightIsConstant() {
            let paneState = TrailingPaneState()
            let heights = [
                measuredHeight(TrailingPaneHeaderView(surface: .inspector, contentMode: .browse, paneState: paneState) { _ in
                    EmptyView()
                }),
                measuredHeight(TrailingPaneHeaderView(surface: .assistant, contentMode: .browse, paneState: paneState) { _ in
                    EmptyView()
                }),
                measuredHeight(TrailingPaneHeaderView(surface: .agentResult, contentMode: .agent, paneState: nil) { _ in
                    EmptyView()
                }),
                measuredHeight(TrailingPaneHeaderView(
                    surface: .inspector,
                    contentMode: .browse,
                    paneState: nil,
                    hasContent: false
                ) { _ in
                    EmptyView()
                }),
            ]
            #expect(Set(heights).count == 1, "heights: \(heights)")
            #expect(heights.allSatisfy { $0 >= TrailingPaneHeaderMetrics.height })
        }

        private func measuredHeight(_ header: some View) -> CGFloat {
            let host = NSHostingView(rootView: header.frame(width: 270))
            host.frame = NSRect(x: 0, y: 0, width: 270, height: 200)
            host.layoutSubtreeIfNeeded()
            return host.fittingSize.height
        }
    }
}

// A down connection is the reason no session can run, so it is named rather than shown as no sessions.
struct TrailingPaneUnavailableReasonTests {
    @Test("A live connection with no session says no session is open")
    func liveConnectionHasNoSession() {
        #expect(TrailingPaneUnavailableView.Reason.agentResult(pane: .content, hasSession: false) == .noSession)
    }

    @Test("A live connection with a session draws it")
    func liveConnectionDrawsItsSession() {
        #expect(TrailingPaneUnavailableView.Reason.agentResult(pane: .content, hasSession: true) == nil)
    }

    // The column used to keep a session's SQL and results over a dropped connection.
    @Test("A connection that is dialing says Connecting, with or without a session", arguments: [false, true])
    func dialingConnectionSaysConnecting(hasSession: Bool) {
        #expect(TrailingPaneUnavailableView.Reason.agentResult(pane: .connecting, hasSession: hasSession) == .connecting)
    }

    @Test("A connection that is not up says so, with or without a session", arguments: [false, true])
    func downConnectionIsNamed(hasSession: Bool) {
        let panes: [ConnectionWindowPane] = [
            .unavailable(.notConnected),
            .unavailable(.disconnected(nil)),
            .empty,
        ]
        for pane in panes {
            #expect(
                TrailingPaneUnavailableView.Reason.agentResult(pane: pane, hasSession: hasSession) == .notConnected,
                "\(pane)"
            )
        }
    }
}
