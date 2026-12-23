//
//  ImportFromAppSheetTests.swift
//  TableProTests
//

import AppKit
import Foundation
import SwiftUI
@testable import TablePro
import TableProImport
import TableProTestSupport
import Testing

@MainActor
struct ImportFromAppSheetTests {
    private struct StubImporter: ForeignAppImporter {
        // Longer than the grace the spinner waits for, or shorter: the sheet has to finish both ways.
        let readTime: TimeInterval
        let calls = RecordingImporter.Calls()

        var id: String { "stub" }
        var displayName: String { "Stub" }
        var symbolName: String { "cylinder" }
        var appBundleIdentifier: String { "test.stub" }
        var readsPasswordsFromKeychain: Bool { false }
        var savedQuerySupport: ForeignSavedQuerySupport { .unavailable(reason: "none") }

        func installedAppURL() -> URL? { nil }
        func hasDataAtDefaultLocation() -> Bool { true }
        func inventory() throws -> ForeignAppInventory { .empty }

        func collect(_ request: ForeignImportRequest) throws -> CollectedImport {
            calls.record("collect")
            Thread.sleep(forTimeInterval: readTime)
            return CollectedImport(
                bundle: try ConnectionBundleBuilder(appVersion: "Tests").build(),
                source: .file(name: "stub.tablepro")
            )
        }
    }

    // The welcome window picks this sheet from several in a `switch`. Hosted alone, SwiftUI gives the sheet a stable
    // place that hides a step losing its task.
    private struct SheetHost: View {
        let sheet: ImportFromAppSheet?

        var body: some View {
            if let sheet {
                sheet
            } else {
                EmptyView()
            }
        }
    }

    // The picker and the review answer Escape through their Cancel button. The spinner between them doesn't, so once
    // the read has started, an Escape that is answered means the review is up.
    @Test("Continue leads to the review, whether or not the read outlasts the spinner's grace", arguments: [0, 1])
    func continueReachesTheReview(readTime: TimeInterval) async throws {
        let importer = StubImporter(readTime: readTime)
        let row = ForeignSourceRow(
            importer: importer,
            availability: .available,
            inventory: ForeignAppInventory(connections: 1, savedQueries: 0)
        )
        let sources = ForeignSourcePickerModel(scan: { [row] })
        var cancels = 0
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 640, height: 560),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: SheetHost(
            sheet: ImportFromAppSheet(sources: sources, onCancel: { cancels += 1 }, onDone: { _, _ in })
        ))
        window.orderFront(nil)
        defer { window.orderOut(nil) }

        try await waitUntil { sources.selectedRow != nil }
        try await waitUntil { HostedAccessibility.performKeyEquivalent("\r", keyCode: 36, in: window) }
        try await waitUntil { importer.calls.count(of: "collect") == 1 }
        try await waitUntil { HostedAccessibility.performKeyEquivalent("\u{1b}", keyCode: 53, in: window) }

        #expect(cancels == 1)
        #expect(importer.calls.count(of: "collect") == 1)
    }
}
