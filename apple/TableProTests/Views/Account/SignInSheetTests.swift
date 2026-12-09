//
//  SignInSheetTests.swift
//  TableProTests
//

import AppKit
import ApplicationServices
import Combine
import SwiftUI
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct SignInSheetTests {
    nonisolated private static let now = Date(timeIntervalSince1970: 1_793_000_000)

    private struct OfflineBrowser: WebAuthenticating {
        func authenticate(url: URL, callbackScheme: String) async throws(AccountError) -> URL {
            throw .network("offline")
        }
    }

    final class Presented: ObservableObject {
        @Published var isOn = true
    }

    private static func element(_ identifier: String, in window: NSWindow) -> AXUIElement? {
        HostedAccessibility.element(identifier, in: window)
    }

    private static func isEnabled(_ identifier: String, in window: NSWindow) -> Bool? {
        guard let element = element(identifier, in: window) else { return nil }
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXEnabledAttribute as CFString, &value) == .success else { return nil }
        return (value as? Bool) ?? (value as? NSNumber)?.boolValue
    }

    @Test("The sheet opens on the sign-in step, with Use a Company Server… as a step of it")
    func opensOnSignIn() async throws {
        let fixture = try AccountFixture()
        let window = try await HostedAccessibility.host(
            SignInSheet(services: fixture.services, authenticator: { FakeAuthenticator(server: fixture.server) }),
            showing: "sign-in-sign-in"
        )
        defer { window.orderOut(nil) }

        #expect(Self.element("sign-in-cancel", in: window) != nil)
        let companyServer = try #require(Self.element("sign-in-use-company-server", in: window))

        HostedAccessibility.press(companyServer)

        try await waitUntil { Self.element("sign-in-company-server-address", in: window) != nil }
        #expect(Self.element("sign-in-company-server-back", in: window) != nil)
        #expect(window.attachedSheet == nil)
    }

    @Test("Opened from Use a Company Server…, the sheet starts at the address with no Back")
    func opensOnTheAddress() async throws {
        let fixture = try AccountFixture()
        let window = try await HostedAccessibility.host(
            SignInSheet(services: fixture.services, entersCompanyServer: true),
            showing: "sign-in-company-server-address"
        )
        defer { window.orderOut(nil) }

        #expect(Self.element("sign-in-company-server-back", in: window) == nil)
        #expect(Self.element("sign-in-company-server-continue", in: window) != nil)
        #expect(Self.element("sign-in-cancel", in: window) != nil)
    }

    @Test("Signing in past the device limit leads into the device list in the same sheet")
    func deviceLimitIsAStep() async throws {
        let fixture = try AccountFixture()
        await fixture.server.set { $0.deviceLimitReached = true }
        let keys = AccountKeysFixture()
        let window = try await HostedAccessibility.host(
            SignInSheet(
                services: fixture.services,
                authenticator: { FakeAuthenticator(server: fixture.server) },
                keys: { keys.model() }
            ),
            showing: "sign-in-sign-in"
        )
        defer { window.orderOut(nil) }

        HostedAccessibility.press(try #require(Self.element("sign-in-sign-in", in: window)))

        try await waitUntil { Self.element("device-limit-sheet", in: window) != nil }
        #expect(Self.element("device-limit-back", in: window) != nil)
        #expect(Self.element("sign-in-sheet", in: window) == nil)
        #expect(fixture.access.state.isSignedIn)
        #expect(window.attachedSheet == nil, "The device list is a step of the sheet, never a sheet on it")
    }

    @Test("Cancel is off once the browser answered, while the core keeps the sign-in")
    func cancelIsOffOnceAnswered() async throws {
        let fixture = try AccountFixture()
        let exchange = AsyncGate()
        fixture.backend.tokenExchange = exchange
        defer { Task { await exchange.open() } }
        let window = try await HostedAccessibility.host(
            SignInSheet(services: fixture.services, authenticator: { FakeAuthenticator(server: fixture.server) }),
            showing: "sign-in-sign-in"
        )
        defer { window.orderOut(nil) }
        #expect(Self.isEnabled("sign-in-cancel", in: window) == true)

        HostedAccessibility.press(try #require(Self.element("sign-in-sign-in", in: window)))

        try await waitUntil { Self.isEnabled("sign-in-cancel", in: window) == false }
        await exchange.open()
        try await waitUntil { Self.element("sign-in-done", in: window) != nil }
        #expect(fixture.access.state.isSignedIn)
    }

    @Test("A sheet that goes away by any path ends the browser page it opened")
    func goingAwayEndsTheBrowserPage() async throws {
        let fixture = try AccountFixture()
        let browser = OpenBrowser()
        defer { browser.cancel() }
        let window = try await HostedAccessibility.host(
            SignInSheet(services: fixture.services, authenticator: { browser }),
            showing: "sign-in-sign-in"
        )
        defer { window.orderOut(nil) }

        HostedAccessibility.press(try #require(Self.element("sign-in-sign-in", in: window)))
        try await waitUntil { browser.isOpen }
        window.contentView = NSView()

        try await waitUntil { !browser.isOpen }
        #expect(browser.opened == 1)
        #expect(!fixture.access.state.isSignedIn)
    }

    @Test("A notice that appears grows the sheet, so its buttons stay in view")
    func noticeGrowsTheSheet() async throws {
        let fixture = try AccountFixture()
        let presented = Presented()
        let host = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 640, height: 480),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        host.isReleasedWhenClosed = false
        host.contentView = NSHostingView(rootView: SheetHost(presented: presented) {
            SignInSheet(services: fixture.services, authenticator: { OfflineBrowser() })
        })
        host.orderFront(nil)
        defer {
            presented.isOn = false
            host.orderOut(nil)
        }
        try await waitUntil { (host.attachedSheet?.frame.height ?? 0) > 100 }
        let sheet = try #require(host.attachedSheet)
        let opened = sheet.frame.height

        #expect(HostedAccessibility.performKeyEquivalent("\r", keyCode: 36, in: sheet))

        try await waitUntil { sheet.frame.height > opened }
    }

    @Test("A key step a removal opens shows in place of the device list, never as a sheet on it")
    func keyStepsShowInPlace() async throws {
        let fixture = try AccountFixture(now: { Self.now })
        await fixture.server.set {
            $0.deviceLimitReached = true
            $0.limitHolders = [FakeAccountServer.device(id: "dev_mini", name: "Mac mini", machineID: String(repeating: "3", count: 64))]
            $0.devices += $0.limitHolders
        }
        try await fixture.signIn()
        let keys = AccountKeysFixture()
        keys.flows.state = .approved(av: 3, keyDevice: "key-this")
        keys.flows.devices = [FakeAccountKeyFlows.device("key-mini", row: "dev_mini", name: "Mac mini")]
        let model = DeviceLimitModel(services: fixture.services, keys: keys.model(), now: { Self.now })
        let window = try await HostedAccessibility.host(
            DeviceLimitView(model: model, step: DeviceLimitView.Step(back: {}, resolved: {}, leave: {})),
            showing: "device-limit-sheet",
            size: NSSize(width: 640, height: 640)
        )
        defer { window.orderOut(nil) }
        let row = try #require(model.rows.first { $0.id == "dev_mini" })

        await model.requestRemoval(row)
        let pending = try #require(model.keys.pendingRemoval)
        // The Remove confirmation is an alert, so a sheet on this window until its close animation ends.
        try await waitUntil { window.attachedSheet != nil }
        await fixture.server.set { $0.deviceLimitReached = false }
        await model.keys.remove(pending)

        try await waitUntil { model.keys.sheet != nil }
        try await waitUntil { Self.element("device-limit-sheet", in: window) == nil }
        try await waitUntil { window.attachedSheet == nil }
        #expect(model.keys.sheet != nil)
    }
}

private struct SheetHost<Sheet: View>: View {
    @ObservedObject var presented: SignInSheetTests.Presented
    @ViewBuilder let sheet: () -> Sheet

    var body: some View {
        Color.clear
            .frame(width: 640, height: 480)
            .sheet(isPresented: $presented.isOn, content: sheet)
    }
}
