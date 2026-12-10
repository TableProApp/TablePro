//
//  SupportAskSheetPresenterTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProFFI
import Testing

@MainActor
struct SupportAskSheetPresenterTests {
    @Test("Signed out, the ask offers Buy a License on Return, then Sign In, and Not Now on Escape ends the stack")
    func signedOutButtons() {
        let alert = SupportAskSheetPresenter.makeAlert(usageDays: 30, offersSignIn: true)

        #expect(alert.buttons.map { $0.title } == [
            String(localized: "Buy a License"), String(localized: "Sign In"), String(localized: "Not Now")
        ])
        #expect(alert.buttons.map { $0.keyEquivalent } == ["\r", "", "\u{1B}"])
        #expect(alert.informativeText.hasSuffix(String(localized: "Already bought one? Sign in to stop these requests.")))
    }

    @Test("Signed in, the ask has no Sign In and does not mention signing in")
    func signedInButtons() {
        let alert = SupportAskSheetPresenter.makeAlert(usageDays: 45, offersSignIn: false)

        #expect(alert.buttons.map { $0.title } == [String(localized: "Buy a License"), String(localized: "Not Now")])
        #expect(!alert.informativeText.contains(String(localized: "Already bought one? Sign in to stop these requests.")))
        #expect(alert.messageText == String(format: String(localized: "You've used TablePro on %lld different days."), 45))
    }

    @Test("Each button answers as the core names it, and any other ending is Not Now")
    func responses() {
        #expect(SupportAskSheetPresenter.answer(for: .alertFirstButtonReturn, offersSignIn: true) == .buy)
        #expect(SupportAskSheetPresenter.answer(for: .alertSecondButtonReturn, offersSignIn: true) == .signIn)
        #expect(SupportAskSheetPresenter.answer(for: .alertThirdButtonReturn, offersSignIn: true) == .notNow)
        #expect(SupportAskSheetPresenter.answer(for: .alertSecondButtonReturn, offersSignIn: false) == .notNow)
        #expect(SupportAskSheetPresenter.answer(for: .cancel, offersSignIn: true) == .notNow)
        #expect(SupportAskSheetPresenter.answer(for: .abort, offersSignIn: false) == .notNow)
    }
}
