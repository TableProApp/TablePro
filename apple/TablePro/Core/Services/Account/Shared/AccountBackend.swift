//
//  AccountBackend.swift
//  TablePro
//

import Foundation
import TableProFFI

// The server the account signs in to, as the core resolved it: a managed value, else the person's choice, else
// tablepro.app (core/docs/decisions/0044-sync-through-one-service-run-by-us-or-on-premises.md, App configuration).
nonisolated internal struct AccountServer: Equatable, Sendable {
    let apiOrigin: URL
    let accountOrigin: URL
    let host: String
    let isProduction: Bool
    let isManaged: Bool
    let othersAllowed: Bool

    static let production = AccountServer(
        apiOrigin: URL(string: "https://api.tablepro.app")!,
        accountOrigin: URL(string: "https://account.tablepro.app")!,
        host: "tablepro.app",
        isProduction: true,
        isManaged: false,
        othersAllowed: true
    )

    var apiBaseURL: URL {
        apiOrigin.appendingPathComponent("v2")
    }
}

// How the sign-in was made, from its last access token (core/docs/decisions/0112-a-license-key-s-sign-in-says-so-and-the-account-sign-in-replaces-it.md).
nonisolated internal enum AccountSignInMethod: Equatable, Sendable {
    case interactive
    // No personal sync, end-to-end keys or team calls: the account sign-in replaces it.
    case licenseKey
    case deviceCode
}

nonisolated internal enum AccountSignOutCause: Equatable, Sendable {
    case user
    case refreshRefused
    case deviceRevoked
    case serverChanged
    // Another copy of the app signed out, or signed in to another account.
    case otherCopy
}

// What the core holds about the account, read on its listener's thread and published on the main actor.
nonisolated internal struct AccountSnapshot: Equatable, Sendable {
    enum State: Equatable, Sendable {
        case signedOut
        case signedIn
        // An imported offline file on a Mac that is not signed in.
        case offline
    }

    enum Problem: Equatable, Sendable {
        case expired
        case refreshFailed(AccountError)
        case deviceLimitReached([AccountDevice])
    }

    var state: State = .signedOut
    var accountID: String?
    var email: String?
    var name: String?
    var features: Set<String> = []
    var licenses: [EntitlementLicense] = []
    var expiresAt: Date?
    // From an offline file, which a signed-in Mac can import too.
    var isOfflineFile = false
    // The core's id of this sign-in, across launches; another sign-in, even of the same account, has another.
    var sessionID: String?
    // Nil signed out, and after a launch until the first refresh.
    var signInMethod: AccountSignInMethod?
    var problem: Problem?
    // False when the Keychain refused the refresh token: the next launch starts signed out.
    var remembered = false
    // The core decides it, so every app asks the same people to buy: a license held, even lapsed or past the device
    // limit, or a company server.
    var hasPaid = false
}

// The license a company server installed, as the core verified it.
nonisolated internal struct AccountServerLicense: Equatable, Sendable {
    enum State: Equatable, Sendable {
        case active
        // Past its end and inside the grace: everything still works.
        case grace
        // Past the grace: Team Library pulls, and the server takes no pushes.
        case lapsed
    }

    let seats: Int
    let isTrial: Bool
    // Nil for a perpetual license.
    let expiresAt: Date?
    let graceEndsAt: Date?
    let state: State
}

// The core's gate for one feature code, and the Mac's for a feature a license key's sign-in cannot use.
nonisolated internal enum ProFeatureAccess: Equatable, Sendable {
    case available
    case signedOut
    case notIncluded
    case expired
    case refreshFailed
    case interactiveSignInRequired
}

// A bearer with the /v2 base of the server that issued it, read together so neither is another server's.
nonisolated internal struct AccountAccessToken: Equatable, Sendable {
    let token: String
    let apiBaseURL: URL
    // The core's sign-in the token is of.
    var sessionID: String?
}

@MainActor
internal protocol AccountBackendListener: AnyObject {
    func accountStatusChanged(signedOutBy cause: AccountSignOutCause?)
}

// The core's AccountService seen from Swift, so both apps and their tests share one adapter: TableProFFI in the
// apps, a fake in the tests.
nonisolated internal protocol AccountBackend: AnyObject, Sendable {
    var machineID: String { get }
    // False until the account has read what the last run kept; until then it reads as signed out.
    var isRestored: Bool { get }
    // False when the account could not open, so nothing it reports is the core's answer.
    var isOpen: Bool { get }
    func waitUntilRestored() async

    func status() -> AccountSnapshot
    // By the entitlement's feature code, ProFeature's raw value on the Mac.
    func featureAccess(code: String) -> ProFeatureAccess
    // How long the server's last answer stands without another one. Nil isn't an ended plan: no answer came yet, or the
    // clock is behind it.
    func answerStandsUntil() -> Date?
    // The plan code the server's catalog says unlocks the feature, for a gate to name; nil on a company server, before
    // the catalog is read, or for a code no plan unlocks.
    func planFor(code: String) -> String?
    func server() -> AccountServer
    func license() -> AccountServerLicense?

    func signIn(using authenticator: any WebAuthenticating) async throws(AccountError)
    // RFC 9470: the sign-in page again, for the methods and age a call's challenge named. The caller then retries it.
    func stepUp(acrValues: [String], maxAgeSecs: UInt64?, using authenticator: any WebAuthenticating) async throws(AccountError)
    // The sign-in page for the account signed in, whose sign-in replaces this one's for the same account: a license
    // key's becomes the account's own, keeping the session, the device and its data.
    func renewSignIn(using authenticator: any WebAuthenticating) async throws(AccountError)
    func signOut() async throws(AccountError)
    func refresh() async throws(AccountError)
    func refreshPastDeviceLimit() async throws(AccountError) -> Bool
    func useLicenseKey(_ key: String) async throws(AccountError)
    func importOfflineFile(at url: URL) async throws(AccountError)
    // Nil drops the choice, for a configuration profile's default or else tablepro.app. Discovery runs first, and the
    // old server's sign-in ends.
    func chooseServer(_ url: URL?) async throws(AccountError)

    func profile() async throws(AccountError) -> AccountProfile
    func devices() async throws(AccountError) -> [AccountDevice]
    func removeDevice(_ id: String) async throws(AccountError)

    // The bearer the Swift Team Library and share clients send, and where to.
    func accessToken() async throws(AccountError) -> AccountAccessToken
    func accessTokenRejected(_ token: String) async

    // For the quit: no refresh of the sign-in starts from now on, and the one in flight gets up to two seconds to
    // reach the Keychain, or the next launch would start signed out.
    func finishRefresh() async
    // Returns once a refresh of the sign-in runs, or once none does; false when that cannot be told.
    func waitForRefresh(running: Bool) async -> Bool

    // The managed values read again. When they no longer allow the server signed in to, the core calls it no more
    // until the next launch (core/docs/decisions/0055-managed-policies-for-the-sync-provider-and-tablepro-app-traffic.md).
    func applyPolicy(_ policy: ManagedPolicyArg) async
    // False while the organization holds the app to its own server: the share-link read and the AI catalog refresh
    // ask before any request to tablepro.app.
    func allowsTableProRequests() async -> Bool
}
