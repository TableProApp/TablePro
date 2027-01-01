import Foundation
import os
import TableProFFI
@testable import TableProMobile
import TableProTestSupport
import Testing
import UIKit

// The core's account as AccountModel reaches it, with what each call did.
private final class ScriptedAccountBackend: AccountBackend, @unchecked Sendable {
    private struct State {
        var snapshot = AccountSnapshot()
        var server = AccountServer.production
        var chosen: [URL?] = []
        var signIns = 0
        var refreshesPastLimit = 0
        var signInError: AccountError?
        var policies: [ManagedPolicyArg] = []
        var removalError: AccountError?
    }

    let machineID = String(repeating: "5f", count: 32)
    private let state = OSAllocatedUnfairLock(initialState: State())
    private let (refreshes, refresher) = AsyncStream.makeStream(of: Bool.self)

    var isRestored: Bool { true }
    var isOpen: Bool { true }
    func waitUntilRestored() async {}

    var signIns: Int { state.withLock { $0.signIns } }
    var chosen: [URL?] { state.withLock { $0.chosen } }
    var refreshesPastLimit: Int { state.withLock { $0.refreshesPastLimit } }
    var policies: [ManagedPolicyArg] { state.withLock { $0.policies } }

    func set(_ snapshot: AccountSnapshot) {
        state.withLock { $0.snapshot = snapshot }
    }

    func failSignIn(with error: AccountError) {
        state.withLock { $0.signInError = error }
    }

    func failRemoval(with error: AccountError) {
        state.withLock { $0.removalError = error }
    }

    func status() -> AccountSnapshot { state.withLock { $0.snapshot } }
    func featureAccess(code: String) -> ProFeatureAccess { .signedOut }
    func answerStandsUntil() -> Date? { nil }
    func planFor(code: String) -> String? { nil }
    func server() -> AccountServer { state.withLock { $0.server } }
    func license() -> AccountServerLicense? { nil }

    func signIn(using authenticator: any WebAuthenticating) async throws(AccountError) {
        let failure = state.withLock { state -> AccountError? in
            state.signIns += 1
            guard state.signInError == nil else { return state.signInError }
            state.snapshot = AccountSnapshot(state: .signedIn, accountID: "acct", email: "ada@example.com")
            return nil
        }
        if let failure { throw failure }
    }

    func stepUp(acrValues: [String], maxAgeSecs: UInt64?, using authenticator: any WebAuthenticating) async throws(AccountError) {}

    func renewSignIn(using authenticator: any WebAuthenticating) async throws(AccountError) {}

    func signOut() async throws(AccountError) {
        state.withLock { $0.snapshot = AccountSnapshot() }
    }

    func refresh() async throws(AccountError) {}

    func refreshPastDeviceLimit() async throws(AccountError) -> Bool {
        state.withLock { $0.refreshesPastLimit += 1 }
        return true
    }

    func useLicenseKey(_ key: String) async throws(AccountError) {}
    func importOfflineFile(at url: URL) async throws(AccountError) {}

    func chooseServer(_ url: URL?) async throws(AccountError) {
        state.withLock { $0.chosen.append(url) }
    }

    func profile() async throws(AccountError) -> AccountProfile {
        AccountProfile(email: "ada@example.com", name: nil, memberships: [])
    }

    func devices() async throws(AccountError) -> [AccountDevice] { [] }
    func removeDevice(_ id: String) async throws(AccountError) {
        if let failure = state.withLock({ $0.removalError }) { throw failure }
    }

    func accessToken() async throws(AccountError) -> AccountAccessToken {
        throw .signedOut
    }

    func accessTokenRejected(_ token: String) async {}

    func finishRefresh() async {}

    func waitForRefresh(running: Bool) async -> Bool {
        for await refreshing in refreshes where refreshing == running {
            return true
        }
        return false
    }

    func refresh(running: Bool) {
        refresher.yield(running)
    }

    func stopTellingOfRefreshes() {
        refresher.finish()
    }

    func applyPolicy(_ policy: ManagedPolicyArg) async {
        state.withLock { $0.policies.append(policy) }
    }

    func allowsTableProRequests() async -> Bool { true }
}

@MainActor
private struct NoPage: WebAuthenticating {
    func authenticate(url: URL, callbackScheme: String) async throws(AccountError) -> URL {
        throw .canceled
    }
}

@MainActor
private final class SpyAsserter: BackgroundTaskAsserting {
    private(set) var held: Set<UIBackgroundTaskIdentifier> = []
    private(set) var begun = 0
    private var expire: (() -> Void)?

    func beginBackgroundTask(name: String, expirationHandler: @escaping () -> Void) -> UIBackgroundTaskIdentifier {
        begun += 1
        expire = expirationHandler
        let identifier = UIBackgroundTaskIdentifier(rawValue: begun)
        held.insert(identifier)
        return identifier
    }

    func endBackgroundTask(_ identifier: UIBackgroundTaskIdentifier) {
        held.remove(identifier)
    }

    func runOutOfTime() {
        expire?()
    }
}

@MainActor
struct AccountModelTests {
    @Test("Background time is held while a refresh runs, and given back when it ends, runs out or cannot be told")
    func refreshHoldsBackgroundTime() async throws {
        let backend = ScriptedAccountBackend()
        let asserter = SpyAsserter()
        let account = AccountModel(asserter: asserter) { _, _ in backend }
        account.openIfNeeded()
        #expect(asserter.begun == 0)

        backend.refresh(running: true)
        try await waitUntil { asserter.held.count == 1 }
        backend.refresh(running: false)
        try await waitUntil { asserter.held.isEmpty }

        backend.refresh(running: true)
        try await waitUntil { asserter.begun == 2 }
        asserter.runOutOfTime()
        #expect(asserter.held.isEmpty)
        backend.refresh(running: false)

        backend.refresh(running: true)
        try await waitUntil { asserter.begun == 3 }
        backend.stopTellingOfRefreshes()
        try await waitUntil { asserter.held.isEmpty }
    }

    private func opened(_ backend: ScriptedAccountBackend) -> AccountModel {
        let account = AccountModel { _, _ in backend }
        account.openIfNeeded()
        return account
    }

    @Test("Opening reads what the core restored")
    func opensAndPublishes() {
        let backend = ScriptedAccountBackend()
        backend.set(AccountSnapshot(state: .signedIn, accountID: "acct", email: "ada@example.com"))

        let account = opened(backend)

        #expect(account.availability == .open)
        #expect(account.isRestored)
        #expect(account.isSignedIn)
        #expect(account.snapshot.email == "ada@example.com")
    }

    @Test("A Keychain locked before the first unlock leaves the account to the next activation")
    func lockedWaitsForUnlock() {
        let backend = ScriptedAccountBackend()
        var locked = true
        let account = AccountModel { _, _ throws(AccountKeychainFailure) in
            if locked { throw .locked }
            return backend
        }

        account.openIfNeeded()
        #expect(account.availability == .waitingForUnlock)

        locked = false
        account.sceneBecameActive()
        #expect(account.availability == .open)
    }

    @Test("A Keychain that refuses for good leaves the account unavailable, and it is not asked again")
    func failedStaysUnavailable() {
        var opens = 0
        let account = AccountModel { _, _ throws(AccountKeychainFailure) in
            opens += 1
            throw .failed("Keychain error -34018")
        }

        account.openIfNeeded()
        account.sceneBecameActive()

        #expect(account.availability == .unavailable)
        #expect(opens == 1)
    }

    @Test("Sign in goes through the authenticator it is given and publishes the account")
    func signIn() async throws {
        let backend = ScriptedAccountBackend()
        let account = opened(backend)

        try await account.signIn(using: NoPage())

        #expect(backend.signIns == 1)
        #expect(account.isSignedIn)
        #expect(!account.isBusy)
    }

    @Test("Signed in, another sign-in or another server goes through Sign Out first")
    func signedInRefusesASwitch() async {
        let backend = ScriptedAccountBackend()
        backend.set(AccountSnapshot(state: .signedIn, accountID: "acct"))
        let account = opened(backend)

        await #expect(throws: AccountError.signOutFirst) { try await account.signIn(using: NoPage()) }
        await #expect(throws: AccountError.signOutFirst) {
            try await account.chooseServer(URL(string: "https://tablepro.example.com"))
        }
        #expect(backend.signIns == 0)
        #expect(backend.chosen.isEmpty)
    }

    @Test("A canceled sign-in leaves the account signed out")
    func canceledSignIn() async {
        let backend = ScriptedAccountBackend()
        backend.failSignIn(with: .canceled)
        let account = opened(backend)

        await #expect(throws: AccountError.canceled) { try await account.signIn(using: NoPage()) }
        #expect(!account.isSignedIn)
        #expect(!account.isBusy)
    }

    @Test("A sign-out the person did not ask for is kept to show, and a sign-in clears it")
    func involuntarySignOut() async throws {
        let backend = ScriptedAccountBackend()
        backend.set(AccountSnapshot(state: .signedIn, accountID: "acct"))
        let account = opened(backend)

        backend.set(AccountSnapshot())
        account.accountStatusChanged(signedOutBy: .deviceRevoked)
        #expect(account.involuntarySignOut == .deviceRevoked)

        try await account.signIn(using: NoPage())
        #expect(account.involuntarySignOut == nil)
    }

    @Test("Back in the foreground past the device limit, it asks again whether a slot was freed")
    func pastDeviceLimitRefreshesOnActivation() async throws {
        let backend = ScriptedAccountBackend()
        backend.set(AccountSnapshot(state: .signedIn, accountID: "acct", problem: .deviceLimitReached([])))
        let account = opened(backend)

        account.sceneBecameActive()

        try await waitUntil { backend.refreshesPastLimit == 1 }
        #expect(account.isPastDeviceLimit)
    }

    @Test("New values from the organization reach the core in order, and the same values do not again")
    func valuesReachTheCore() async throws {
        let backend = ScriptedAccountBackend()
        var opened: [ManagedAppConfiguration] = []
        let account = AccountModel { _, managed in
            opened.append(managed)
            return backend
        }
        account.openIfNeeded()
        let held = ManagedAppConfiguration(accountServerURL: "https://tablepro.example.com", allowOtherAccountServers: false)
        let released = ManagedAppConfiguration(usageDataAllowed: false)

        account.apply(held)
        account.apply(held)
        account.apply(released)

        try await waitUntil { backend.policies.count == 2 }
        #expect(backend.policies == [held.coreArgument, released.coreArgument])
        #expect(opened == [.unmanaged])
    }

    // E2E F38: a removal refused because the account has end-to-end keys said to try again in a moment.
    @Test("A removal refused because the account has end-to-end keys says where devices are removed, not to try again")
    func keyedRemovalRefusalSaysWhere() async {
        let backend = ScriptedAccountBackend()
        backend.set(AccountSnapshot(state: .signedIn, accountID: "acct", email: "ada@example.com"))
        backend.failRemoval(with: .server(status: 0, code: "device_not_approved"))
        let account = opened(backend)

        do throws(AccountError) {
            try await account.removeDevice("dev_mini")
            Issue.record("The refusal must reach the page")
        } catch {
            let message = error.mobileDescription
            #expect(message != nil)
            #expect(message != AccountError.server(status: 0, code: nil).mobileDescription)
            #expect(message?.contains("Try again") == false)
        }
    }

    // E2E F41: a page left unfinished in the browser read as the network.
    @Test("A sign-in or a confirmation left unfinished in the browser says it timed out, not that the server is out of reach")
    func browserTimeoutsAreWorded() {
        let offline = AccountError.network("").mobileDescription
        #expect(AccountError.signInTimedOut.mobileDescription != offline)
        #expect(AccountError.stepUpTimedOut.mobileDescription != offline)
        #expect(AccountError.signInTimedOut.mobileDescription != AccountError.stepUpTimedOut.mobileDescription)
    }

    @Test("An account opened after new values came opens with them")
    func laterOpenTakesTheValues() {
        var opened: [ManagedAppConfiguration] = []
        let account = AccountModel { _, managed throws(AccountKeychainFailure) in
            opened.append(managed)
            throw .locked
        }
        let held = ManagedAppConfiguration(accountServerURL: "https://tablepro.example.com", allowOtherAccountServers: false)

        account.apply(held)
        account.openIfNeeded()

        #expect(opened == [held])
    }
}
