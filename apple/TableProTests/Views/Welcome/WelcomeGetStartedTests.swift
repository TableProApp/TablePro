//
//  WelcomeGetStartedTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

struct WelcomeGetStartedTests {
    @Test("Get Started offers a connection, a theme and sign-in, in that order")
    func itemsInOrder() {
        let kinds = WelcomeGetStartedItem.items(isSignedIn: false).map { $0.kind }
        #expect(kinds == [.connection, .theme, .signIn])
    }

    @Test("Signing in ticks its item and drops its button")
    func signedInIsDone() throws {
        let signedOut = try #require(WelcomeGetStartedItem.items(isSignedIn: false).last)
        let signedIn = try #require(WelcomeGetStartedItem.items(isSignedIn: true).last)

        #expect(!signedOut.isDone)
        #expect(signedIn.isDone)
        #expect(signedIn.symbolName != signedOut.symbolName)
        #expect(signedIn.title != signedOut.title)
    }

    @Test("Every item's symbol exists on this Mac")
    func symbolsExist() {
        for item in WelcomeGetStartedItem.items(isSignedIn: false) + WelcomeGetStartedItem.items(isSignedIn: true) {
            #expect(NSImage(systemSymbolName: item.symbolName, accessibilityDescription: nil) != nil, "\(item.symbolName)")
        }
    }
}
