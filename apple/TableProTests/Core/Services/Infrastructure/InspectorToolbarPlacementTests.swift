//
//  InspectorToolbarPlacementTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
struct InspectorToolbarPlacementTests {
    private static let pinnedWindowSize = CGSize(width: 1_512, height: 861)
    private static let trailingEdgeTolerance: CGFloat = 80
    private static let paneTravel: CGFloat = 100

    @Test("The inspector toggle holds the window's trailing edge as the inspector opens and closes")
    func toggleHoldsTheTrailingEdgeThroughBothTransitions() async throws {
        let fixture = try OffscreenConnectionWindow(
            size: Self.pinnedWindowSize,
            connectedTo: TestFixtures.makeConnection(name: "Inspector toggle", type: .mysql)
        )
        defer { fixture.tearDown() }
        // Run is the trailing command that stands by default, and only over a query tab.
        let coordinator = try #require(fixture.workspace.sessionState?.coordinator)
        let tab = QueryTab(title: "Query", tabType: .query)
        coordinator.tabManager.tabs.append(tab)
        coordinator.tabManager.selectedTabId = tab.id
        try await waitUntil(timeout: .seconds(3)) {
            fixture.window.layoutIfNeeded()
            return control(sending: "performRun:", in: fixture) != nil
        }

        #expect(fixture.window.frame.size == Self.pinnedWindowSize)
        let initialGap = try toggleGapFromTrailingEdge(in: fixture)
        #expect(initialGap < Self.trailingEdgeTolerance, "The toggle starts \(initialGap)pt in from the trailing edge")

        for transition in 1 ... 2 {
            let detailWidthBefore = detailWidth(in: fixture)
            let runBefore = try runMaxX(in: fixture)

            fixture.setInspectorOpen(!fixture.split.isTrailingPaneOpen)

            #expect(
                abs(detailWidth(in: fixture) - detailWidthBefore) > Self.paneTravel,
                "Transition \(transition): the inspector did not move"
            )
            #expect(
                abs(try runMaxX(in: fixture) - runBefore) > Self.paneTravel,
                "Transition \(transition): the toolbar did not lay out again for the new pane width"
            )
            let gap = try toggleGapFromTrailingEdge(in: fixture)
            #expect(gap < Self.trailingEdgeTolerance, "Transition \(transition): the toggle is \(gap)pt in")
            #expect(abs(gap - initialGap) <= 1, "Transition \(transition): the toggle moved with the inspector")
        }
    }

    private func detailWidth(in fixture: OffscreenConnectionWindow) -> CGFloat {
        fixture.split.splitViewItems.first { $0.behavior == .default }?.viewController.view.frame.width ?? 0
    }

    private func toggleGapFromTrailingEdge(in fixture: OffscreenConnectionWindow) throws -> CGFloat {
        let toggle = try #require(
            control(sending: "toggleInspector:", in: fixture),
            "No inspector toggle in the toolbar"
        )
        return fixture.window.frame.width - toggle.convert(toggle.bounds, to: nil).maxX
    }

    private func runMaxX(in fixture: OffscreenConnectionWindow) throws -> CGFloat {
        let run = try #require(control(sending: "performRun:", in: fixture), "No Run item in the toolbar")
        return run.convert(run.bounds, to: nil).maxX
    }

    private func control(sending action: String, in fixture: OffscreenConnectionWindow) -> NSControl? {
        guard let frame = fixture.themeFrame else { return nil }
        return Self.firstControl(in: frame) { control in
            control.action.map(NSStringFromSelector) == action && !control.isHiddenOrHasHiddenAncestor
        }
    }

    private static func firstControl(in view: NSView, where matches: (NSControl) -> Bool) -> NSControl? {
        if let control = view as? NSControl, matches(control) { return control }
        for subview in view.subviews {
            if let found = firstControl(in: subview, where: matches) { return found }
        }
        return nil
    }
}
