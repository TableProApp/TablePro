//
//  ConnectionEditorRenderCostTests.swift
//  TableProTests
//

import AppKit
import Foundation
import SwiftUI
import TableProPluginKit
import Testing

@testable import TablePro

@MainActor
private final class RenderCounter {
    var counts: [ConnectionEditorPane: Int] = [:]

    func hit(_ pane: ConnectionEditorPane) -> Int {
        counts[pane, default: 0] += 1
        return counts[pane, default: 0]
    }
}

// Observes the store the way every pane view does, so its body runs exactly when the pane's would.
private struct CountingPanePage: View {
    @ObservedObject var store: ConnectionEditorStore
    let pane: ConnectionEditorPane
    let counter: RenderCounter

    var body: some View {
        let _ = counter.hit(pane)
        ConnectionEditorPaneView(store: store, pane: pane)
    }
}

@MainActor
struct ConnectionEditorRenderCostTests {
    // A quarter of a 60 Hz frame for the pure part of a keystroke, on the slowest runner.
    private static let engineBudget = Duration.milliseconds(4)

    private func flush(_ window: NSWindow) {
        for _ in 0..<3 {
            RunLoop.main.run(until: Date())
            window.contentView?.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
        }
    }

    // Every transport a type offers, with an SSH host, a jump host and a masking rule, so each facet has rows.
    private func heaviestKeystroke(_ type: DatabaseType) -> (cost: Duration, label: String) {
        let traits = ConnectionTypeTraits.live(for: type, pluginManager: .shared)
        let base = ConnectionDraft.new(type: type, traits: traits)
        var worst = (cost: Duration.zero, label: "")
        for transport in ConnectionEditorEngine.availableTransports(base, traits, EditorContext()) {
            var draft = base
            draft.selectTransport(transport)
            draft.ssh.host = "bastion.example.com"
            _ = draft.addJumpHost()
            _ = draft.addMaskingRule()
            let iterations = 40
            let elapsed = ContinuousClock().measure {
                for index in 0..<iterations {
                    var typed = draft
                    typed.host = "db\(index).example.com"
                    let layout = ConnectionEditorEngine.layout(typed, traits, EditorContext())
                    _ = ConnectionEditorEngine.issues(typed, traits, EditorContext(), layout: layout)
                }
            }
            if elapsed / iterations > worst.cost {
                worst = (elapsed / iterations, "\(type.rawValue) via \(transport?.rawValue ?? "direct")")
            }
        }
        return worst
    }

    @Test("Layout and issues for a keystroke stay within budget for every registered type")
    func engineStaysWithinBudget() {
        let rows = DatabaseType.allKnownTypes.map(heaviestKeystroke).sorted { $0.cost > $1.cost }
        for row in rows {
            #expect(row.cost < Self.engineBudget, "\(row.label): \(row.cost)")
        }
    }

    @Test("Typing in General renders General only, however many panes were visited")
    func typingRendersTheShownPaneOnly() throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = fixture.makeStore(.new(type: .postgresql, parsedURL: nil))
        store.selectTransport(.ssh)
        let counter = RenderCounter()
        let detail = ConnectionEditorDetailViewController(store: store, onCloseMissingRecord: {}) { pane in
            AnyView(CountingPanePage(store: store, pane: pane, counter: counter))
        }
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 640, height: 700),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        defer { window.orderOut(nil) }
        detail.view.frame = NSRect(x: 0, y: 0, width: 640, height: 700)
        detail.view.autoresizingMask = [.width, .height]
        window.contentView?.addSubview(detail.view)
        let panes = store.layout.panes
        for pane in panes + [.general] {
            detail.show(.pane(pane))
            flush(window)
        }
        #expect(detail.visitedPanes == Set(panes))
        for pane in panes where pane != .general {
            #expect(detail.host(for: pane)?.view.window == nil, "\(pane)")
        }

        let before = counter.counts
        let keystrokes = 10
        for index in 0..<keystrokes {
            store.setHost("db\(index).example.com", undoManager: nil)
            flush(window)
        }
        let rendered = panes.reduce(into: [ConnectionEditorPane: Int]()) { result, pane in
            result[pane] = counter.counts[pane, default: 0] - before[pane, default: 0]
        }
        #expect(rendered[.general, default: 0] >= 1)
        #expect(rendered[.general, default: 0] <= keystrokes)
        for pane in panes where pane != .general {
            #expect(rendered[pane] == 0, "\(pane)")
        }

        let parked = counter.counts[.advanced, default: 0]
        detail.show(.pane(.advanced))
        flush(window)
        #expect(counter.counts[.advanced, default: 0] > parked)
    }
}
