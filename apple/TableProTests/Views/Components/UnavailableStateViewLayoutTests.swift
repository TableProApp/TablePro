//
//  UnavailableStateViewLayoutTests.swift
//  TableProTests
//
//  The connection failure pane offers four buttons. Under the text's 420-point cap they shared
//  356 points and each title truncated, the new Open System Settings to "Open Syst…".
//

import AppKit
import SwiftUI
@testable import TablePro
import Testing

@MainActor
struct UnavailableStateViewLayoutTests {
    // macOS 14 and later draw the system view, which sets its own action column; this is the macOS 13 layout.
    @Test("On macOS 13 a row of actions wider than the text column keeps its own width")
    func fallbackActionsAreNotCappedByTheTextWidth() {
        let view = StatePaneFallbackLayout(
            label: Text("Local Network Access Required"),
            description: Text("A description long enough to wrap at the text column's width, the way a driver error does."),
            actions: Color.clear.frame(width: 560, height: 20)
        )

        #expect(NSHostingView(rootView: view).fittingSize.width >= 560)
    }

    // The least height a results pane takes cut the symbol off at the top edge.
    @Test("On macOS 13 a pane too short for the whole state leaves its symbol out", arguments: [(150, false), (400, true)])
    func fallbackDropsTheSymbolWhenTight(height: CGFloat, showsSymbol: Bool) {
        var isSymbolShown = false
        let view = StatePaneFallbackLayout(
            label: Label {
                Text("Run a Query to See Results")
            } icon: {
                Color.clear
                    .frame(width: 40, height: 40)
                    .onAppear { isSymbolShown = true }
            },
            description: Text("To browse a table without writing a query, click it in the sidebar."),
            actions: Color.clear.frame(width: 90, height: 28)
        )
        let host = NSHostingView(rootView: view)
        host.sizingOptions = []
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 420, height: height), styleMask: [.borderless], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = host
        host.layoutSubtreeIfNeeded()

        #expect(isSymbolShown == showsSymbol)
    }

    @Test("The description still wraps at the text column")
    func descriptionStaysInTheTextColumn() {
        let view = UnavailableStateView {
            Text("Title")
        } description: {
            Text(String(repeating: "word ", count: 80))
        }

        #expect(NSHostingView(rootView: view).fittingSize.width <= 420)
    }
}
