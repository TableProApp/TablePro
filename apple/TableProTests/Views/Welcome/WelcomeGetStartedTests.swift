//
//  WelcomeGetStartedTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

struct WelcomeGetStartedTests {
    @Test("Get Started offers a theme and sign-in, and leaves New Connection and the sample to the window's buttons")
    func itemsInOrder() {
        let kinds = WelcomeGetStartedItem.items(isSignedIn: false).map { $0.kind }
        #expect(kinds == [.theme, .signIn])
    }

    @Test("Beside the panel, the first-run pane offers only another app's connections, when found")
    func firstRunActionsBesideThePanel() {
        #expect(WelcomeFirstRunAction.primary(isActionsPanelHidden: false) == nil)
        #expect(WelcomeFirstRunAction.secondary(isActionsPanelHidden: false, hasImportableApp: false).isEmpty)
        #expect(WelcomeFirstRunAction.secondary(isActionsPanelHidden: false, hasImportableApp: true) == [.importFromApp])
    }

    @Test("With the panel hidden, the pane leads with New Connection, then the sample, then another app's connections")
    func firstRunActionsWithoutThePanel() {
        #expect(WelcomeFirstRunAction.primary(isActionsPanelHidden: true) == .newConnection)
        #expect(WelcomeFirstRunAction.secondary(isActionsPanelHidden: true, hasImportableApp: false) == [.openSample])
        #expect(
            WelcomeFirstRunAction.secondary(isActionsPanelHidden: true, hasImportableApp: true)
                == [.openSample, .importFromApp]
        )
    }

    @Test("Each first-run action has its own identifier, apart from the buttons beside the list")
    func firstRunIdentifiers() {
        let all: [WelcomeFirstRunAction] = [.newConnection, .openSample, .importFromApp]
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
