//
//  SignInSheetTests.swift
//  TableProTests
//

import AppKit
import ApplicationServices
import SwiftUI
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct SignInSheetTests {
    nonisolated private static let now = Date(timeIntervalSince1970: 1_793_000_000)

    private static func element(_ identifier: String, in window: NSWindow) -> AXUIElement? {
        HostedAccessibility.element(identifier, in: window)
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
        await fixture.server.set { $0.deviceLimitReached = false }
        await model.keys.remove(pending)

        try await waitUntil { model.keys.sheet != nil }
        try await waitUntil { Self.element("device-limit-sheet", in: window) == nil }
        #expect(window.attachedSheet == nil)
    }
}
