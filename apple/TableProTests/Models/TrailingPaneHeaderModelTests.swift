// Each surface draws its header from one value, and these pin what that value says for each surface.

import AppKit
import Foundation
import SwiftUI
@testable import TablePro
import Testing

extension GlobalStateSuites {
    @MainActor
    struct TrailingPaneHeaderModelTests {
        // MARK: - Segments and title

        @Test("With AI on the header offers a picker between the inspector and the assistant")
        func browsingOffersBothSurfaces() {
            for surface in [TrailingPaneSurface.inspector, .assistant] {
                let model = TrailingPaneHeaderModel(surface: surface, isAIEnabled: true)
                #expect(model.segments == [.inspector, .assistant], "\(surface)")
                #expect(model.showsPicker, "\(surface)")
            }
        }

        @Test("With AI off the header names the inspector rather than drawing a one-segment picker")
        func aiOffDrawsATitle() {
            let model = TrailingPaneHeaderModel(surface: .inspector, isAIEnabled: false)
            #expect(model.segments == [.inspector])
            #expect(!model.showsPicker)
            #expect(model.title == TrailingPaneSurface.inspector.localizedTitle)
        }

        // The picker draws its surface as selected, so a surface outside the segments would select nothing.
        @Test("A surface the picker does not offer never draws the picker")
        func unofferedSurfaceDrawsATitle() {
            let model = TrailingPaneHeaderModel(surface: .assistant, isAIEnabled: false)
            #expect(!model.showsPicker)
        }

        // MARK: - The menu

        // The Fields and JSON switcher sits on top of the inspector's content, so the menu keeps only what acts on JSON.
        @Test("The inspector's menu offers the JSON commands over JSON, and nothing over fields")
        func inspectorMenu() {
            let fields = TrailingPaneHeaderModel(
                surface: .inspector,
                isAIEnabled: true,
                inspectorRendering: .fields
            )
            #expect(fields.menuSections.isEmpty)

            let json = TrailingPaneHeaderModel(
                surface: .inspector,
                isAIEnabled: true,
                inspectorRendering: .json
            )
            #expect(json.menuSections == [.jsonReading])
        }

        @Test("The inspector's menu offers the step's copies over a query plan")
        func queryPlanMenu() {
            let plan = TrailingPaneHeaderModel(surface: .inspector, isAIEnabled: true, showsQueryPlan: true)
            #expect(plan.menuSections == [.queryPlanStep])

            let assistant = TrailingPaneHeaderModel(surface: .assistant, isAIEnabled: true, showsQueryPlan: true)
            #expect(!assistant.menuSections.contains(.queryPlanStep))
        }

        // A schema grid's column definition has no JSON form, and a pane with no row draws table info or nothing.
        @Test("A selection with one rendering offers no JSON commands")
        func singleRenderingOffersNoJSONCommands() {
            let model = TrailingPaneHeaderModel(
                surface: .inspector,
                isAIEnabled: true,
                inspectorRendering: nil
            )
            #expect(model.menuSections.isEmpty)
        }

        @Test("The assistant's menu offers its conversations, with Clear Recents apart")
        func assistantMenu() {
            let model = TrailingPaneHeaderModel(surface: .assistant, isAIEnabled: true)
            #expect(model.menuSections == [.conversations, .clearRecents])
        }

        @Test("A pane with nothing behind it offers no menu")
        func noContentNoMenu() {
            for surface in TrailingPaneSurface.allCases {
                let model = TrailingPaneHeaderModel(
                    surface: surface,
                        isAIEnabled: true,
                    hasContent: false
                )
                #expect(model.menuSections.isEmpty, "\(surface)")
            }
        }

        @Test("Each surface's menu has a name of its own")
        func menuLabelsAreDistinct() {
            let labels = TrailingPaneSurface.allCases.map {
                TrailingPaneHeaderModel(surface: $0, isAIEnabled: true).menuLabel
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
                measuredHeight(TrailingPaneHeaderView(surface: .inspector, paneState: paneState) { _ in
                    EmptyView()
                }),
                measuredHeight(TrailingPaneHeaderView(surface: .assistant, paneState: paneState) { _ in
                    EmptyView()
                }),
                measuredHeight(TrailingPaneHeaderView(surface: .assistant, paneState: nil) { _ in
                    EmptyView()
                }),
                measuredHeight(TrailingPaneHeaderView(
                    surface: .inspector,
                        paneState: nil,
                    hasContent: false
                ) { _ in
                    EmptyView()
                }),
            ]
            #expect(heights.allSatisfy { $0 == TrailingPaneHeaderMetrics.height() }, "heights: \(heights)")
        }

        // The accessory insets the bar and draws the scroll edge; stacked, the header brings its margins and its line.
        @Test("Only a header stacked over the pane adds its own margins and line")
        func stackedHeaderIsTaller() {
            let heights = [true, false].map { isStacked in
                measuredHeight(TrailingPaneHeaderView(surface: .inspector, paneState: nil, isStacked: isStacked) { _ in
                    EmptyView()
                })
            }
            #expect(heights == [31, TrailingPaneHeaderMetrics.rowHeight])
        }

        private func measuredHeight(_ header: some View) -> CGFloat {
            let host = NSHostingView(rootView: header.frame(width: 270))
            host.frame = NSRect(x: 0, y: 0, width: 270, height: 200)
            host.layoutSubtreeIfNeeded()
            return host.fittingSize.height
        }
    }
}
