//
//  SetupGuideAccountStepsTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct SetupGuideAccountStepsTests {
    private struct NoRead: Error {}

    private final class Account {
        var signedIn = false
        var usageAllowed = true
        var shares = true
        var writes: [Bool] = []
        var endings: [SetupGuideEnding] = []
    }

    private static func model(_ account: Account) -> SetupGuideModel {
        let model = SetupGuideModel(dependencies: SetupGuideModel.Dependencies(
            probe: { [] },
            scan: { [] },
            read: { _, _ in throw NoRead() },
            announce: { _ in },
            keyboard: { .default },
            presetCatalog: nil,
            clock: ContinuousClock(),
            probeLimit: .seconds(2),
            isSignedIn: { account.signedIn },
            offersUsageData: { account.usageAllowed },
            sharesUsageData: { account.shares },
            setSharesUsageData: { account.writes.append($0) }
        ))
        model.onEnd = { account.endings.append($0) }
        model.choose(.newConnection)
        model.primary()
        return model
    }

    @Test("Signed out, options goes on to Sign In and then usage data, which opens on the setting in force")
    func signedOutWalksBothPages() {
        let account = Account()
        let model = Self.model(account)
        #expect(model.step == .options)
        #expect(model.primaryTitle == String(localized: "Continue"))

        model.primary()
        #expect(model.step == .signIn)
        #expect(!model.presentsSignIn)

        model.primary()
        #expect(model.step == .usageData)
        #expect(model.sharesUsageData)
        #expect(model.primaryTitle == String(localized: "Add Connection"))

        model.sharesUsageData = false
        model.primary()
        #expect(account.writes == [false])
        #expect(account.endings == [.newConnection])
    }

    @Test("Signed in and with usage data managed off, options finishes the guide as before")
    func neitherPageShows() {
        let account = Account()
        account.signedIn = true
        account.usageAllowed = false
        let model = Self.model(account)

        #expect(model.primaryTitle == String(localized: "Add Connection"))
        model.primary()

        #expect(account.endings == [.newConnection])
        #expect(account.writes.isEmpty)
    }

    @Test("Sign In opens the sign-in sheet over the guide and leaves the guide where it is")
    func signInStays() {
        let account = Account()
        let model = Self.model(account)
        model.primary()

        model.signIn()

        #expect(model.presentsSignIn)
        #expect(model.step == .signIn)
        #expect(account.endings.isEmpty)
    }

    @Test("Sign In opens nothing off its page or once the Mac is signed in")
    func signInOpensNothingElsewhere() {
        let account = Account()
        let model = Self.model(account)
        #expect(model.step == .options)

        model.signIn()
        #expect(!model.presentsSignIn)

        model.primary()
        account.signedIn = true
        model.signIn()
        #expect(!model.presentsSignIn)
    }

    @Test("Skip on Sign In or on usage data changes neither", arguments: [1, 2])
    func skipChangesNothing(pagesIn: Int) {
        let account = Account()
        let model = Self.model(account)
        for _ in 0 ..< pagesIn { model.primary() }
        if model.step == .usageData { model.sharesUsageData = false }

        model.skip()

        #expect(account.writes.isEmpty)
        #expect(!model.presentsSignIn)
        #expect(account.endings == [.newConnection])
    }

    @Test("Back and Continue keep the usage choice made on the page")
    func backKeepsTheChoice() {
        let account = Account()
        account.signedIn = true
        let model = Self.model(account)
        model.primary()
        model.sharesUsageData = false

        model.back()
        model.primary()

        #expect(model.step == .usageData)
        #expect(!model.sharesUsageData)
        model.primary()
        #expect(account.writes == [false])
    }

    @Test("Back from usage data goes past Sign In once the Mac signed in there")
    func backSkipsARetiredSignIn() {
        let account = Account()
        let model = Self.model(account)
        model.primary()
        model.signIn()
        account.signedIn = true
        model.primary()
        #expect(model.step == .usageData)

        model.back()

        #expect(model.step == .options)
    }

    @Test("A policy that turns usage data off while the page is open keeps the choice from being written")
    func policyOffWritesNothing() {
        let account = Account()
        account.signedIn = true
        let model = Self.model(account)
        model.primary()
        model.sharesUsageData = false

        account.usageAllowed = false
        model.primary()

        #expect(account.writes.isEmpty)
        #expect(account.endings == [.newConnection])
    }

    @Test("Finishing usage data on the setting already in force writes nothing")
    func unchangedChoiceWritesNothing() {
        let account = Account()
        account.signedIn = true
        let model = Self.model(account)
        model.primary()
        #expect(model.step == .usageData)

        model.primary()

        #expect(account.writes.isEmpty)
        #expect(account.endings == [.newConnection])
    }

    @Test("The new pages count on from options, so no step is renumbered")
    func stepNumbers() {
        #expect(SetupGuideHero.index(of: .options) == 4)
        #expect(SetupGuideHero.index(of: .signIn) == 5)
        #expect(SetupGuideHero.index(of: .usageData) == 6)
    }

    @Test("The total is the last page this Mac can reach", arguments: [
        (false, true, 6), (true, true, 6), (false, false, 5), (true, false, 4),
    ])
    func stepCountEndsOnTheLastReachablePage(signedIn: Bool, usageAllowed: Bool, count: Int) {
        let account = Account()
        account.signedIn = signedIn
        account.usageAllowed = usageAllowed

        #expect(Self.model(account).stepCount == count)
    }
}
