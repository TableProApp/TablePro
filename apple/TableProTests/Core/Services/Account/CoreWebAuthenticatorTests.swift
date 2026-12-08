//
//  CoreWebAuthenticatorTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct CoreWebAuthenticatorTests {
    nonisolated private static let page = "https://account.tablepro.app/oauth/authorize?client_id=tablepro-macos&state=fake"

    // As a core thread: blocks on the page until it answers.
    private static func ask(_ bridge: CoreWebAuthenticator) async -> String? {
        await BoundedCall.resultOnItsOwnThread {
            do {
                return try bridge.authenticate(url: page, callbackScheme: "app.tablepro")
            } catch HostBrowserError.Cancelled {
                return "canceled"
            } catch {
                return "failed"
            }
        }
    }

    @Test("A sign-in call that returns closes the page the core gave up on")
    func endClosesTheOpenPage() async throws {
        let bridge = CoreWebAuthenticator()
        let browser = OpenBrowser()
        defer { browser.cancel() }
        let call = bridge.begin(browser)

        let answer = Task { await Self.ask(bridge) }
        try await waitUntil { browser.isOpen }
        bridge.end(call)

        #expect(await answer.value == "canceled")
        #expect(browser.opened == 1)
    }

    @Test("A sign-in call that ended opens no page")
    func endedCallOpensNothing() async {
        let bridge = CoreWebAuthenticator()
        let browser = OpenBrowser()
        defer { browser.cancel() }
        bridge.end(bridge.begin(browser))

        #expect(await Self.ask(bridge) == "failed")
        #expect(browser.opened == 0)
    }

    @Test("A call that ends while a later one runs closes its own page and no other")
    func overlappingCallsKeepTheirPages() async throws {
        let bridge = CoreWebAuthenticator()
        let first = OpenBrowser()
        let second = OpenBrowser()
        defer {
            first.cancel()
            second.cancel()
        }
        let firstCall = bridge.begin(first)
        let firstAnswer = Task { await Self.ask(bridge) }
        try await waitUntil { first.isOpen }
        let secondCall = bridge.begin(second)
        let secondAnswer = Task { await Self.ask(bridge) }
        try await waitUntil { second.isOpen }

        bridge.end(firstCall)

        #expect(await firstAnswer.value == "canceled")
        #expect(second.isOpen)
        bridge.end(secondCall)
        #expect(await secondAnswer.value == "canceled")
    }

    @Test("The core's cancel, which names no call, leaves the next call's page open")
    func lateCancelSparesTheNextCall() async throws {
        let bridge = CoreWebAuthenticator()
        bridge.end(bridge.begin(OpenBrowser()))
        let browser = OpenBrowser()
        defer { browser.cancel() }
        let call = bridge.begin(browser)

        let answer = Task { await Self.ask(bridge) }
        try await waitUntil { browser.isOpen }
        bridge.cancel()
        let stillOpen = Task { @MainActor in browser.isOpen }

        #expect(await stillOpen.value)
        bridge.end(call)
        #expect(await answer.value == "canceled")
    }
}
