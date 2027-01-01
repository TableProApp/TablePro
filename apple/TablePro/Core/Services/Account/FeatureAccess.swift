//
//  FeatureAccess.swift
//  TablePro
//

import Combine
import Foundation

internal enum EntitlementRefreshState: Equatable, Sendable {
    case idle
    case succeeded(Date)
    case failed(AccountError)
    case deviceLimitReached([AccountDevice])
}

internal struct AccountState: Equatable, Sendable {
    var isSignedIn = false
    var entitlement: Entitlement?
    var refresh: EntitlementRefreshState = .idle
    var server: AccountServer = .production
    var serverLicense: AccountServerLicense?
    // The core's gate for each feature, as it answered at the last change.
    var features: [ProFeature: ProFeatureAccess] = [:]
    // The server's last answer still stands, so what a plan that ended left here shows. False says nothing about the plan.
    var answerStands = false
    // The plan code the server's catalog says unlocks each feature, which a gate names.
    var plans: [ProFeature: String] = [:]
    // When this Mac last heard from the server that the entitlement holds.
    var verifiedAt: Date?
    // False until the core has read the last run's sign-in: a change before then is no sign-in or server change.
    var isRestored = false
    // False until the account opened; a failed open reads as signed out without the core having said so.
    var isOpen = false
    // The core's id of the sign-in; what the app keeps for a sign-in goes with it.
    var sessionID: String?
    // Nil signed out, and after a launch until the first refresh says it.
    var signInMethod: AccountSignInMethod?
    // Why the last sign-in ended when the person did not end it; nil once signed in again.
    var signedOutBy: AccountSignOutCause?
    // The core's answer, which losing the network, a lapsed plan or the device limit cannot undo.
    var hasPaid = false

    var isPastDeviceLimit: Bool {
        if case .deviceLimitReached = refresh {
            return true
        }
        return false
    }
}

// Whether the person in front of the app has paid, which losing the network cannot undo.
internal enum SupportAudience: Equatable {
    case supporter
    case prospect
}

// What each gate shows, from the core's answer for the feature's code.
@MainActor
internal final class FeatureAccess: ObservableObject {
    static let shared = FeatureAccess()

    @Published private(set) var state: AccountState
    private let now: () -> Date

    init(state: AccountState = AccountState(), now: @escaping () -> Date = { Date() }) {
        self.state = state
        self.now = now
    }

    func update(_ newState: AccountState) {
        guard newState != state else { return }
        state = newState
        AppEvents.shared.licenseStatusDidChange.send(())
    }

    func isAvailable(_ feature: ProFeature) -> Bool {
        check(feature) == .available
    }

    func check(_ feature: ProFeature) -> ProFeatureAccess {
        Self.resolve(feature, state: state)
    }

    var supportAudience: SupportAudience {
        Self.resolveSupportAudience(state: state)
    }

    var showsSupportPrompt: Bool {
        Self.resolveShowsSupportPrompt(state: state)
    }

    // A licensed account whose 3 slots other devices hold: the gates point at Settings, not at a purchase.
    var isPastDeviceLimit: Bool {
        state.isPastDeviceLimit
    }

    var currentEntitlement: Entitlement? {
        state.entitlement.flatMap { $0.isValid(at: now()) ? $0 : nil }
    }

    // TablePro Sync's server lists a license key's sign-in no personal scope and takes no key from it, whatever the plan
    // includes (core/docs/decisions/0112-a-license-key-s-sign-in-says-so-and-the-account-sign-in-replaces-it.md).
    nonisolated static func resolve(_ feature: ProFeature, state: AccountState) -> ProFeatureAccess {
        let access = state.features[feature] ?? (state.isSignedIn ? .refreshFailed : .signedOut)
        if feature == .serviceSync, access == .available, state.signInMethod == .licenseKey {
            return .interactiveSignInRequired
        }
        return access
    }

    nonisolated static func resolveSupportAudience(state: AccountState) -> SupportAudience {
        state.hasPaid ? .supporter : .prospect
    }

    // A standing link waits for the core's answer: before the restore, or without an account, a customer reads as
    // signed out.
    nonisolated static func resolveShowsSupportPrompt(state: AccountState) -> Bool {
        state.isRestored && state.isOpen && resolveSupportAudience(state: state) == .prospect
    }
}
