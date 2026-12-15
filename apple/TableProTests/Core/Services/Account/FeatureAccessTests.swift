//
//  FeatureAccessTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct FeatureAccessTests {
    private static let now = Date(timeIntervalSince1970: 1_800_000_000)

    private static func entitlement(licensed: Bool = true) -> Entitlement {
        Entitlement(
            accountID: "acct_test",
            features: ["icloud_sync"],
            licenses: licensed
                ? [EntitlementLicense(id: "lic", plan: "starter", cycle: "lifetime", source: "order",
                                      status: "active", renewsAt: nil, endsAt: nil, team: nil)]
                : [],
            email: "ada@m16.example",
            name: nil,
            expiresAt: now.addingTimeInterval(3_600),
            isOffline: false
        )
    }

    @Test("The raw values are the server's feature codes")
    func rawValuesAreFeatureCodes() {
        #expect(ProFeature.allCases.map { $0.rawValue }.sorted() == [
            "compare_sync", "data_rewind", "encrypted_export", "env_var_references", "icloud_sync",
            "linked_folders", "query_insights", "result_charts", "service_sync", "team_catalog", "team_library"
        ])
    }

    @Test("Each gate is the core's answer for the feature")
    func gateIsTheCoresAnswer() {
        let state = AccountState(
            isSignedIn: true,
            entitlement: Self.entitlement(),
            features: [.iCloudSync: .available, .teamLibrary: .notIncluded, .dataRewind: .expired]
        )
        #expect(FeatureAccess.resolve(.iCloudSync, state: state) == .available)
        #expect(FeatureAccess.resolve(.teamLibrary, state: state) == .notIncluded)
        #expect(FeatureAccess.resolve(.dataRewind, state: state) == .expired)
    }

    // E2E 0.89.0-beta.4: a license key's sign-in was told its plan doesn't include TablePro Sync.
    @Test("TablePro Sync under a license key's sign-in needs the account's own sign-in, whatever else the plan gives")
    func licenseKeySignInGatesTableProSyncAlone() {
        let state = AccountState(
            isSignedIn: true,
            entitlement: Self.entitlement(),
            features: [.serviceSync: .available, .iCloudSync: .available, .teamLibrary: .available],
            signInMethod: .licenseKey
        )
        #expect(FeatureAccess.resolve(.serviceSync, state: state) == .interactiveSignInRequired)
        #expect(FeatureAccess.resolve(.iCloudSync, state: state) == .available)
        #expect(FeatureAccess.resolve(.teamLibrary, state: state) == .available)

        var interactive = state
        interactive.signInMethod = .interactive
        #expect(FeatureAccess.resolve(.serviceSync, state: interactive) == .available)
        // Unread until the first refresh of a launch: the core's answer stands.
        interactive.signInMethod = nil
        #expect(FeatureAccess.resolve(.serviceSync, state: interactive) == .available)
    }

    @Test("A plan without TablePro Sync still says so under a license key's sign-in")
    func licenseKeySignInKeepsThePlansAnswer() {
        let state = AccountState(
            isSignedIn: true,
            entitlement: Self.entitlement(),
            features: [.serviceSync: .notIncluded],
            signInMethod: .licenseKey
        )
        #expect(FeatureAccess.resolve(.serviceSync, state: state) == .notIncluded)
    }

    @Test("A feature the core gave no answer for reads as signed out, or as a failed check when signed in")
    func missingAnswer() {
        #expect(FeatureAccess.resolve(.iCloudSync, state: AccountState()) == .signedOut)
        #expect(FeatureAccess.resolve(.iCloudSync, state: AccountState(isSignedIn: true)) == .refreshFailed)
    }

    @Test("The audience is the core's word on who has paid, not a reading of the licenses")
    func supporters() {
        #expect(FeatureAccess.resolveSupportAudience(state: AccountState(hasPaid: true)) == .supporter)
        #expect(FeatureAccess.resolveSupportAudience(state: AccountState(entitlement: Self.entitlement())) == .prospect)
        #expect(FeatureAccess.resolveSupportAudience(state: AccountState()) == .prospect)
    }

    @Test("A standing support link shows only once the account opened and restored, and only to someone who has not paid")
    func supportPromptWaitsForTheRestore() {
        #expect(!FeatureAccess.resolveShowsSupportPrompt(state: AccountState(isOpen: true)))
        #expect(!FeatureAccess.resolveShowsSupportPrompt(state: AccountState(isOpen: true, hasPaid: true)))
        #expect(FeatureAccess.resolveShowsSupportPrompt(state: AccountState(isRestored: true, isOpen: true)))
        #expect(!FeatureAccess.resolveShowsSupportPrompt(
            state: AccountState(isRestored: true, isOpen: true, hasPaid: true)
        ))
        // An account that could not open is restored at once and reads as signed out.
        #expect(!FeatureAccess.resolveShowsSupportPrompt(state: AccountState(isRestored: true)))
    }

    @Test("Someone on a company server the core says has paid is never asked to buy")
    func companyServerIsCovered() {
        let state = AccountState(server: AccountSettingsContentTests.companyServer, hasPaid: true)
        #expect(FeatureAccess.resolveSupportAudience(state: state) == .supporter)
    }

    @Test("A customer refused at the device limit, with no entitlement on this Mac, reads as a supporter")
    func pastTheDeviceLimitIsASupporter() {
        let state = AccountState(
            isSignedIn: true,
            entitlement: nil,
            refresh: .deviceLimitReached([]),
            features: [.iCloudSync: .notIncluded],
            hasPaid: true
        )
        #expect(FeatureAccess.resolveSupportAudience(state: state) == .supporter)
    }

    @Test("Past the device limit the gates point at Settings instead of a purchase")
    @MainActor
    func deviceLimit() {
        let access = FeatureAccess(state: AccountState(
            isSignedIn: true,
            refresh: .deviceLimitReached([]),
            features: [.iCloudSync: .notIncluded]
        ))
        #expect(access.isPastDeviceLimit)
        #expect(LicensePresentation.gate(for: .iCloudSync, state: access.state)?.action == .openAccountSettings(page: .accountDevices))
    }
}
