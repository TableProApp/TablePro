import Foundation

internal enum LicenseNoticeAction: Equatable {
    case signIn
    // The account's own sign-in over a license key's, for the same account.
    case renewSignIn
    case purchase
    // The plan code the gate names, nil when it names none.
    case upgrade(plan: String?)
    case retryValidation
    // nil opens the Account pane itself.
    case openAccountSettings(page: SettingsPage?)

    var title: String {
        switch self {
        case .signIn: String(localized: "Sign In")
        case .renewSignIn: String(localized: "Sign In…")
        case .purchase: String(localized: "Purchase License")
        case .upgrade(let plan):
            plan.flatMap(AccountCodes.knownPlanName).map { String(format: String(localized: "Upgrade to %@"), $0) }
                ?? String(localized: "Upgrade Plan")
        case .retryValidation: String(localized: "Try Again")
        case .openAccountSettings: String(localized: "Open Account Settings…")
        }
    }

    var opensPricing: Bool {
        switch self {
        case .purchase, .upgrade: true
        case .signIn, .renewSignIn, .retryValidation, .openAccountSettings: false
        }
    }
}

internal struct LicenseNotice: Equatable {
    let title: String
    let message: String
    let action: LicenseNoticeAction?
    // Only signed out has two ways out: signing in to a plan this account holds, or buying one.
    var alternative: LicenseNoticeAction?
}

// Every surface that shows account state renders this, so a state reads the same everywhere.
internal enum LicensePresentation {
    // A plan this Mac could not check reads as Settings > Account says it, so a paying customer is never asked to
    // buy; only an account without the feature names the plan that has it. A company server's license is its
    // administrator's, so no gate offers a purchase there.
    static func gate(for feature: ProFeature, state: AccountState) -> LicenseNotice? {
        let sellsPlans = state.server.isProduction
        switch FeatureAccess.resolve(feature, state: state) {
        case .available:
            return nil
        case .signedOut:
            return LicenseNotice(
                title: feature.planRequirement(plan: state.plans[feature], hasPaid: state.hasPaid),
                message: feature.featureDescription,
                action: .signIn,
                alternative: sellsPlans ? .purchase : nil
            )
        case .notIncluded:
            if case .deviceLimitReached(let holders) = state.refresh {
                return LicenseNotice(
                    title: AccountDeviceText.inUseElsewhere(count: holders.count),
                    message: String(localized: "Remove one in Settings to use your plan on this Mac."),
                    action: .openAccountSettings(page: .accountDevices)
                )
            }
            return notIncluded(feature, state: state)
        // The core reads a failed refresh first; an entitlement that carried the feature has lapsed either way.
        case .expired, .refreshFailed:
            if let entitlement = state.entitlement, entitlement.features.contains(feature.rawValue) {
                return notice(.expired(at: entitlement.expiresAt, isOfflineFile: entitlement.isOffline))
            }
            return notice(.verificationFailed(message: nil))
        case .interactiveSignInRequired:
            return LicenseNotice(
                title: licenseKeySignInTitle,
                message: String(
                    format: String(localized: "Sign in to your TablePro account to use %@. This Mac keeps its data and stays one of your devices."),
                    feature.displayName
                ),
                action: .renewSignIn
            )
        }
    }

    // Every surface a license key's sign-in stops says why in the same words (core ADR 0112).
    static var licenseKeySignInTitle: String {
        String(localized: "This Mac signed in with a license key")
    }

    static func notIncluded(_ feature: ProFeature, state: AccountState) -> LicenseNotice {
        guard state.server.isProduction else { return organizationLeavesOut(feature) }
        let plan = state.plans[feature]
        return LicenseNotice(
            title: feature.planRequirement(plan: plan, hasPaid: state.hasPaid),
            message: feature.featureDescription,
            action: .upgrade(plan: plan)
        )
    }

    static func organizationLeavesOut(_ feature: ProFeature) -> LicenseNotice {
        LicenseNotice(
            title: String(format: String(localized: "%@ is not part of your organization's license"), feature.displayName),
            message: String(localized: "Ask your administrator about it."),
            action: nil
        )
    }

    // The Features page names the reason per row; who to ask is the same for every row a company's license leaves out.
    static func featuresFootnote(state: AccountState) -> String? {
        guard !state.server.isProduction,
              ProFeature.allCases.contains(where: { gate(for: $0, state: state) == organizationLeavesOut($0) })
        else { return nil }
        return String(localized: "Ask your administrator about a feature your organization's license does not include.")
    }

    // The pane's first notice, then Sign In for a Mac with no account. A canceling plan stays in the pane: the person
    // chose it, and the pane shows the date it ends.
    static func welcomeLine(state: AccountState, now: Date) -> LicenseNotice? {
        let notices = AccountSettingsContent.notices(state: state, now: now)
        if let first = notices.first(where: { !$0.isInformational }) {
            return notice(first)
        }
        guard !state.isSignedIn else { return nil }
        return LicenseNotice(
            title: String(localized: "Sign In"),
            message: String(
                localized: "Your account unlocks the features your plan includes, on up to 3 devices. Everything else works without an account."
            ),
            action: .signIn
        )
    }

    static func notice(_ notice: AccountSettingsContent.Notice) -> LicenseNotice {
        LicenseNotice(title: notice.title, message: notice.message, action: action(for: notice))
    }

    // Where the pane offers a way out in place, a surface without the pane's room opens it.
    static func action(for notice: AccountSettingsContent.Notice) -> LicenseNoticeAction? {
        switch notice {
        case .expiringSoon(_, false), .expired(_, false), .verificationFailed:
            return .retryValidation
        case .deviceLimit:
            return .openAccountSettings(page: .accountDevices)
        case .expiringSoon(_, true), .expired(_, true):
            return .openAccountSettings(page: .accountOffline)
        case .paymentProblem:
            return .openAccountSettings(page: nil)
        case .canceling:
            return nil
        }
    }

    static func checkFailureMessage(_ refresh: EntitlementRefreshState) -> String? {
        guard case .failed(let error) = refresh else { return nil }
        return error.friendlyDescription
    }
}
