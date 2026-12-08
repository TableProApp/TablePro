//
//  TransferScaffoldTests.swift
//  TableProTests
//

import AppKit
import Combine
import SwiftUI
@testable import TablePro
import TableProTestSupport
import Testing

// The CI runner's connection window: 1024 by 677 under a toolbar, on a 768 pt screen.
@MainActor
struct TransferScaffoldTests {
    final class Form: ObservableObject {
        @Published var isPresented = true
        @Published var minWidth: CGFloat = 520
    }

    private struct FormContent: View {
        @ObservedObject var form: Form

        var body: some View {
            VStack(spacing: 12) {
                Color.clear.frame(height: 127)
                Color.clear.frame(maxWidth: .infinity, maxHeight: .infinity)
                Color.clear.frame(height: 184)
            }
            .frame(minWidth: form.minWidth, idealWidth: form.minWidth, minHeight: 390, idealHeight: 600)
        }
    }

    private struct Host: View {
        @ObservedObject var form: Form

        var body: some View {
            Color.clear
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .sheet(isPresented: $form.isPresented) {
                    TransferScaffold("Import", lead: "Import rows into a table", stage: .form) {
                        FormContent(form: form)
                    } actions: {
                        Button("Cancel") {}
                        Button("Import") {}
                    } running: {
                        EmptyView()
                    } finished: {
                        EmptyView()
                    }
                }
        }
    }

    private static func present(_ form: Form) async throws -> (host: NSWindow, sheet: NSWindow) {
        let host = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1024, height: 600),
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        host.isReleasedWhenClosed = false
        host.toolbar = NSToolbar(identifier: "TransferScaffoldTests")
        let visible = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1024, height: 768)
        host.setFrame(NSRect(x: visible.minX, y: visible.maxY - 677, width: 1024, height: 677), display: false)
        host.contentView = NSHostingView(rootView: Host(form: form))
        host.orderFront(nil)
        try await waitUntil { (host.attachedSheet?.frame.height ?? 0) > 100 }
        return (host, try #require(host.attachedSheet))
    }

    @Test("A form that widens after the sheet opens widens the sheet, so nothing runs past its edges")
    func sheetFollowsAWiderForm() async throws {
        let form = Form()
        let (host, sheet) = try await Self.present(form)
        defer {
            form.isPresented = false
            host.orderOut(nil)
        }

        form.minWidth = 660

        try await waitUntil { sheet.frame.width >= 660 }
    }

    @Test("A form taller than its window opens inside the window, with no minimum past it")
    func tallFormStaysInsideItsWindow() async throws {
        let form = Form()
        let (host, sheet) = try await Self.present(form)
        defer {
            form.isPresented = false
            host.orderOut(nil)
        }
        let room = host.contentLayoutRect.height

        #expect(sheet.frame.height <= room)
        #expect(sheet.contentMinSize.height <= room)
    }
}
