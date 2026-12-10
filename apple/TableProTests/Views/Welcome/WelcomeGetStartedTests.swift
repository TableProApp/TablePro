//
//  WelcomeGetStartedTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

struct WelcomeGetStartedTests {
    @Test("Get Started offers the sample first, then a connection, a theme and sign-in")
    func itemsInOrder() {
        let kinds = WelcomeGetStartedItem.items(isSignedIn: false).map { $0.kind }
        #expect(kinds == [.sample, .connection, .theme, .signIn])
    }

    @Test("The sample row opens the sample, never marked done while the list is empty")
    func sampleRow() throws {
        let sample = try #require(WelcomeGetStartedItem.items(isSignedIn: true).first)
        #expect(sample.kind == .sample)
        #expect(!sample.isDone)
        #expect(sample.actionTitle == String(localized: "Open Sample"))
    }

    @Test("The sample row's button opens the sample and nothing else")
    @MainActor
    func sampleRowOpensTheSample() {
        var opened = 0
        WelcomeGetStartedItem.Kind.sample.perform(openSample: { opened += 1 })
        #expect(opened == 1)
    }

    @Test("The first-run pane leads with New Connection, then the sample, then another app's connections when found")
    func firstRunActions() {
        #expect(WelcomeFirstRunAction.primary == .newConnection)
        #expect(WelcomeFirstRunAction.secondary(hasImportableApp: false) == [.openSample])
        #expect(WelcomeFirstRunAction.secondary(hasImportableApp: true) == [.openSample, .importFromApp])
    }

    @Test("Each first-run action has its own identifier, apart from the buttons beside the list")
    func firstRunIdentifiers() {
        let all = [WelcomeFirstRunAction.primary] + WelcomeFirstRunAction.secondary(hasImportableApp: true)
        let identifiers = all.map(\.identifier)
        #expect(Set(identifiers).count == all.count)
        #expect(!identifiers.contains("welcome-open-sample"))
        #expect(!identifiers.contains("welcome-new-connection"))
        #expect(identifiers.contains("welcome-empty-import-app"))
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
