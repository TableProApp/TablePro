//
//  JumpHostListSelectionTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
import Testing

@testable import TablePro

@MainActor
struct JumpHostListSelectionTests {
    // The list is in a window because it is AppKit's table that reports the selection back.
    @Test("An added jump host is selected and stays selected, so its fields show")
    func addedHopStaysSelected() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let store = fixture.makeStore(.new(type: .postgresql, parsedURL: nil))
        store.selectTransport(.ssh)
        store.select(.network)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 640, height: 900), styleMask: [.titled], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: ConnectionEditorPaneView(store: store, pane: .network))
        window.orderBack(nil)
        defer { window.close() }
        try await Task.sleep(for: .milliseconds(500))

        for _ in 0..<3 {
            let id = store.addJumpHost()
            store.focus(facet: .sshAndProxies, row: .builtIn(.jumpHost(id)))
            try await Task.sleep(for: .milliseconds(600))
            #expect(store.selectedJumpHosts == [id])
        }
    }
}
