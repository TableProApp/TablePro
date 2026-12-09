import AppKit
import Foundation
@testable import TablePro
import TableProFFI
import Testing

struct LicensePresentationTests {
    private static let now = AccountSettingsContentTests.now
    private static let day = AccountSettingsContentTests.day

    private static func entitlement(
        features: Set<String> = Set(ProFeature.allCases.map(\.rawValue)),
        licenses: [EntitlementLicense] = [AccountSettingsContentTests.license()],
        expiresAt: Date = now.addingTimeInterval(14 * day),
        isOffline: Bool = false
    ) -> Entitlement {
        Entitlement(
            accountID: "acct_test", features: features, licenses: licenses, email: "ada@m16.example", name: "Ada",
            expiresAt: expiresAt, isOffline: isOffline
        )
    }

    private static func gate(_ feature: ProFeature, _ state: AccountState) -> LicenseNotice? {
        LicensePresentation.gate(for: feature, state: AccountSettingsContentTests.withCoreGate(state))
    }

    private static func paneNotices(_ state: AccountState) -> [AccountSettingsContent.Notice] {
        AccountSettingsContentTests.make(state).notices
    }

    private static func welcomeLine(_ state: AccountState) -> LicenseNotice? {
        LicensePresentation.welcomeLine(state: AccountSettingsContentTests.withCoreGate(state), now: now)
    }

    @Test("TablePro Sync under a license key's sign-in says so and offers the account's own sign-in, never a plan")
    func licenseKeySignInGate() throws {
        var state = AccountState(isSignedIn: true, entitlement: Self.entitlement())
        state.signInMethod = .licenseKey

        let gate = try #require(Self.gate(.serviceSync, state))

        #expect(gate.title == LicensePresentation.licenseKeySignInTitle)
        #expect(gate.title != ProFeature.serviceSync.planRequirement(plan: nil, hasPaid: false))
        #expect(gate.message.contains(ProFeature.serviceSync.displayName))
        #expect(gate.action == .renewSignIn)
        #expect(gate.alternative == nil)
        #expect(LicenseNoticeAction.renewSignIn.title == "Sign In…")
        #expect(LicenseNoticeAction.renewSignIn.purchaseOffer(from: .gate(feature: ProFeature.serviceSync.rawValue), state: state) == nil)
        #expect(Self.gate(.iCloudSync, state) == nil)
    }

    @Test("A license key's sign-in that the browser gave to another account says which account to use")
    func renewalFailures() {
        #expect(AccountSignInRenewal.failure(.canceled) == nil)
        #expect(AccountSignInRenewal.failure(.oauth("access_denied", description: nil)) == nil)
        let otherAccount = AccountSignInRenewal.failure(.server(status: 403, code: "step_up_other_account"))
        #expect(otherAccount?.contains("different account") == true)
        #expect(AccountSignInRenewal.failure(.network("offline")) == AccountError.network("offline").friendlyDescription)
    }

    @Test("An available feature has no gate")
    func availableHasNoGate() {
        let state = AccountState(isSignedIn: true, entitlement: Self.entitlement())
        #expect(Self.gate(.compareSync, state) == nil)
    }

    // GET /v2/pricing on 2026-12-01: Team alone has the team features.
    private static let catalog: [ProFeature: String] = Dictionary(uniqueKeysWithValues: ProFeature.allCases.map {
        ($0, [.teamLibrary, .teamCatalog].contains($0) ? "team" : "starter")
    })

    private static let proFeatures = Set(ProFeature.allCases.filter { catalog[$0] == "starter" }.map(\.rawValue))

    @Test("Signed out names a paid plan and offers sign-in, with the purchase beside it")
    func signedOutGate() {
        let gate = Self.gate(.linkedFolders, AccountState())
        #expect(gate?.title == "Linked Folders needs a paid plan")
        #expect(gate?.message == ProFeature.linkedFolders.featureDescription)
        #expect(gate?.action == .signIn)
        #expect(gate?.alternative == .purchase)
    }

    @Test("Signed out, the catalog's plan is named")
    func signedOutGateNamesThePlan() {
        let state = AccountState(plans: Self.catalog)
        #expect(Self.gate(.linkedFolders, state)?.title == "Linked Folders needs a Pro plan")
        #expect(Self.gate(.teamLibrary, state)?.title == "Team Library needs a Team plan")
        #expect(Self.gate(.teamLibrary, state)?.alternative == .purchase)
    }

    @Test("An account without the feature is offered the purchase")
    func upgradeGate() {
        let free = AccountState(isSignedIn: true, entitlement: Self.entitlement(features: [], licenses: []))
        let gate = Self.gate(.teamLibrary, free)
        #expect(gate?.title == "Team Library needs a paid plan")
        #expect(gate?.action == .purchase)
        #expect(gate?.alternative == nil)
    }

    // E2E 0.89.0-beta.4: a Pro account read "Team Library needs a paid plan".
    @Test("A Pro account without Team Library is told in the title it needs Team, and offered the purchase")
    func proAccountNeedsTeam() throws {
        let pro = AccountState(
            isSignedIn: true, entitlement: Self.entitlement(features: Self.proFeatures), plans: Self.catalog, hasPaid: true
        )

        for feature in [ProFeature.teamLibrary, .teamCatalog] {
            let gate = try #require(Self.gate(feature, pro))
            #expect(gate.title == String(format: "%@ needs a Team plan", feature.displayName))
            #expect(gate.action == .purchase)
            #expect(gate.action?.title == "Buy a License")
            let referrer = SupportReferrerArg.gate(feature: feature.rawValue)
            #expect(gate.action?.purchaseOffer(from: referrer, state: pro)?.url == LicensePurchase.url(referrer, state: pro))
        }
        #expect(Self.gate(.compareSync, pro) == nil)
    }

    @Test("Without the catalog, an account that has paid is told the feature is not in its plan, never that it needs a paid one")
    func paidAccountWithoutTheCatalog() throws {
        let pro = AccountState(isSignedIn: true, entitlement: Self.entitlement(features: Self.proFeatures), hasPaid: true)

        let gate = try #require(Self.gate(.teamLibrary, pro))

        #expect(gate.title == "Team Library isn't included in your plan")
        #expect(gate.action == .purchase)
        #expect(gate.action?.title == "Buy a License")
    }

    @Test("A plan this build has no name for is named by neither the gate nor its button")
    func unknownPlanIsNotNamed() throws {
        var plans = Self.catalog
        plans[.teamLibrary] = "enterprise"
        let pro = AccountState(
            isSignedIn: true, entitlement: Self.entitlement(features: Self.proFeatures), plans: plans, hasPaid: true
        )

        let gate = try #require(Self.gate(.teamLibrary, pro))

        #expect(gate.title == "Team Library isn't included in your plan")
        #expect(gate.action?.title == "Buy a License")
    }

    @Test("Past the device limit the gate opens the Devices page instead of selling the plan this account holds")
    func deviceLimitGate() {
        let gate = Self.gate(.compareSync, AccountState(isSignedIn: true, refresh: .deviceLimitReached([])))
        #expect(gate?.action == .openAccountSettings(page: .accountDevices))
        #expect(gate?.title != ProFeature.compareSync.planRequirement(plan: nil, hasPaid: false))
    }

    @Test("A lapsed check reads as Settings > Account says it and offers the check")
    func lapsedEntitlementMatchesThePane() throws {
        let state = AccountState(
            isSignedIn: true,
            entitlement: Self.entitlement(expiresAt: Self.now.addingTimeInterval(-Self.day)),
            refresh: .failed(.network("offline"))
        )
        let pane = try #require(Self.paneNotices(state).first)

        #expect(Self.gate(.dataRewind, state) == LicensePresentation.notice(pane))
        #expect(Self.gate(.dataRewind, state)?.action == .retryValidation)
    }

    @Test("A lapsed offline file opens the Offline File and License Key page, where the file is imported")
    func lapsedOfflineFileOpensSettings() {
        let state = AccountState(entitlement: Self.entitlement(expiresAt: Self.now.addingTimeInterval(-Self.day), isOffline: true))
        let gate = Self.gate(.iCloudSync, state)
        #expect(gate?.title == AccountSettingsContent.Notice.expired(at: .now, isOfflineFile: true).title)
        #expect(gate?.action == .openAccountSettings(page: .accountOffline))
    }

    @Test("A notice the pane fixes on a page opens that page; a payment problem opens the Account pane")
    func noticeOpensItsPage() {
        let plan = AccountSettingsContent.PlanRow(
            id: "lic_1", title: "Pro", owner: "Ada", status: .paymentProblem, billing: nil
        )
        let expected: [(AccountSettingsContent.Notice, SettingsPage?)] = [
            (.deviceLimit, .accountDevices),
            (.expiringSoon(expiresAt: Self.now, isOfflineFile: true), .accountOffline),
            (.expired(at: Self.now, isOfflineFile: true), .accountOffline),
            (.paymentProblem(plan), nil),
        ]
        for (notice, page) in expected {
            #expect(LicensePresentation.action(for: notice) == .openAccountSettings(page: page))
        }
    }

    @Test("A notice this Mac can check again offers the check, not a trip to Settings")
    func checkableNoticesRetry() {
        let notices: [AccountSettingsContent.Notice] = [
            .expiringSoon(expiresAt: Self.now, isOfflineFile: false),
            .expired(at: Self.now, isOfflineFile: false),
            .verificationFailed(message: nil),
        ]
        for notice in notices {
            #expect(LicensePresentation.action(for: notice) == .retryValidation)
        }
    }

    @Test("Signed in with no entitlement after a failed refresh reads as the pane's failed check")
    func refreshFailedGate() {
        let gate = Self.gate(.queryInsights, AccountState(isSignedIn: true, refresh: .failed(.network("offline"))))
        #expect(gate?.title == AccountSettingsContent.Notice.verificationFailed(message: nil).title)
        #expect(gate?.action == .retryValidation)
    }

    @Test("A paying customer this Mac could not check is never sent to the pricing page", arguments: ProFeature.allCases)
    func payingCustomerIsNeverAskedToBuy(_ feature: ProFeature) {
        let states = [
            AccountState(isSignedIn: true, entitlement: Self.entitlement(expiresAt: Self.now.addingTimeInterval(-1))),
            AccountState(isSignedIn: true, refresh: .failed(.network("offline"))),
            AccountState(isSignedIn: true, refresh: .deviceLimitReached([])),
        ]
        for state in states {
            let gate = Self.gate(feature, state)
            #expect(gate != nil)
            #expect(gate?.action?.purchaseOffer(from: .gate(feature: feature.rawValue), state: state) == nil)
            #expect(gate?.alternative == nil)
        }
    }

    @Test("Welcome says nothing about a working plan or a free account")
    func welcomeQuietWhenNothingIsNeeded() {
        #expect(Self.welcomeLine(AccountState(isSignedIn: true, entitlement: Self.entitlement())) == nil)
        #expect(Self.welcomeLine(AccountState(isSignedIn: true, entitlement: Self.entitlement(features: [], licenses: []))) == nil)
    }

    @Test("On a company server no gate sells a plan: signing in has no purchase beside it, and a missing feature names the organization")
    func companyServerSellsNothing() {
        let company = AccountSettingsContentTests.companyServer
        let signedOut = Self.gate(.teamLibrary, AccountState(server: company))
        #expect(signedOut?.action == .signIn)
        #expect(signedOut?.alternative == nil)

        let without = Self.gate(.teamLibrary, AccountState(
            isSignedIn: true, entitlement: Self.entitlement(features: [], licenses: []), server: company
        ))
        #expect(without?.action == nil)
        #expect(without?.title != ProFeature.teamLibrary.planRequirement(plan: nil, hasPaid: true))
    }

    private static let companyWithoutFeatures = AccountState(
        isSignedIn: true, entitlement: Self.entitlement(features: [], licenses: []), server: AccountSettingsContentTests.companyServer
    )
    private static let personalFree = AccountState(isSignedIn: true, entitlement: Self.entitlement(features: [], licenses: []))

    @Test("A company license without a feature names the organization, and the Features page says who to ask")
    func companyLicenseWithoutTheFeature() throws {
        let state = AccountSettingsContentTests.withCoreGate(Self.companyWithoutFeatures)
        let gate = try #require(LicensePresentation.gate(for: .iCloudSync, state: state))

        #expect(gate.title == String(format: String(localized: "%@ is not part of your organization's license"), ProFeature.iCloudSync.displayName))
        #expect(gate.message == String(localized: "Ask your administrator about it."))
        #expect(LicensePresentation.featuresFootnote(state: state) != nil)
    }

    @Test("A personal free plan keeps the paid-plan wording, with no footnote about an administrator")
    func personalFreePlan() throws {
        let state = AccountSettingsContentTests.withCoreGate(Self.personalFree)
        let gate = try #require(LicensePresentation.gate(for: .iCloudSync, state: state))

        #expect(gate.title == "iCloud Sync needs a paid plan")
        #expect(LicensePresentation.featuresFootnote(state: state) == nil)
    }

    @Test("A company license that includes every feature has nothing to explain on the Features page")
    func companyLicenseWithEveryFeature() {
        let state = AccountSettingsContentTests.withCoreGate(AccountState(
            isSignedIn: true, entitlement: Self.entitlement(), server: AccountSettingsContentTests.companyServer
        ))
        #expect(LicensePresentation.featuresFootnote(state: state) == nil)
    }

    @MainActor
    @Test("A gate with no way out still shows its reason, with OK alone")
    func gateAlertWithoutAction() throws {
        let gate = try #require(Self.gate(.iCloudSync, Self.companyWithoutFeatures))
        let alert = LicenseGateAlert.makeAlert(for: gate)

        let buttons = alert.buttons.map { $0.title }

        #expect(LicenseGateAlert.actions(for: gate).isEmpty)
        #expect(alert.messageText == gate.title)
        #expect(alert.informativeText == gate.message)
        #expect(buttons == [String(localized: "OK")])
    }

    @MainActor
    @Test("A gate with a way out offers it, with Cancel beside it")
    func gateAlertWithAction() throws {
        let gate = try #require(Self.gate(.iCloudSync, Self.personalFree))
        let alert = LicenseGateAlert.makeAlert(for: gate)

        let buttons = alert.buttons.map { $0.title }

        #expect(LicenseGateAlert.actions(for: gate) == [.purchase])
        #expect(buttons == [LicensePurchase.title, String(localized: "Cancel")])
    }

    @Test("Welcome offers sign-in to a Mac with no account")
    func welcomeOffersSignIn() {
        #expect(Self.welcomeLine(AccountState())?.action == .signIn)
    }

    @Test("Welcome carries the pane's notice, the expiry warning and a failed check included")
    func welcomeCarriesThePaneNotice() throws {
        let states = [
            AccountState(isSignedIn: true, entitlement: Self.entitlement(expiresAt: Self.now.addingTimeInterval(Self.day))),
            AccountState(isSignedIn: true, entitlement: Self.entitlement(expiresAt: Self.now.addingTimeInterval(-Self.day))),
            AccountState(isSignedIn: true, refresh: .failed(.network("offline"))),
            AccountState(isSignedIn: true, refresh: .deviceLimitReached([])),
            AccountState(isSignedIn: true, entitlement: Self.entitlement(licenses: [AccountSettingsContentTests.license(status: "past_due")])),
        ]
        for state in states {
            let pane = try #require(Self.paneNotices(state).first)
            #expect(Self.welcomeLine(state) == LicensePresentation.notice(pane))
        }
    }

    @Test("A plan the person is canceling stays in Settings")
    func welcomeSkipsCanceling() {
        let canceling = AccountSettingsContentTests.license(status: "canceling", endsAt: Self.now.addingTimeInterval(30 * Self.day))
        let state = AccountState(isSignedIn: true, entitlement: Self.entitlement(licenses: [canceling]), refresh: .succeeded(Self.now))
        #expect(!Self.paneNotices(state).isEmpty)
        #expect(Self.welcomeLine(state) == nil)
    }

    @Test("Only a failed check has a reason to show")
    func checkFailureMessage() {
        #expect(LicensePresentation.checkFailureMessage(.failed(.network("offline"))) == AccountError.network("offline").friendlyDescription)
        #expect(LicensePresentation.checkFailureMessage(.succeeded(Self.now)) == nil)
        #expect(LicensePresentation.checkFailureMessage(.idle) == nil)
    }
}
