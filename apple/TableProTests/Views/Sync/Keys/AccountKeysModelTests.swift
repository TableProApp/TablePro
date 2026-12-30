//
//  AccountKeysModelTests.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct AccountKeysModelTests {
    private static let challenge = FakeAccountKeyFlows.failure(
        "sync.step_up_required",
        sync: .stepUp(acrValues: ["urn:tablepro:acr:passkey"], maxAgeSecs: 300)
    )

    private static func approved(_ fixture: AccountKeysFixture) {
        fixture.flows.state = .approved(av: 3, keyDevice: "key-this")
        fixture.flows.devices = [
            FakeAccountKeyFlows.device("key-mini", row: "row-mini", name: "Mac mini", compared: true, addedAtUs: 1),
            FakeAccountKeyFlows.device("key-this", row: "row-this", name: "MacBook Air", thisDevice: true, addedAtUs: 5),
        ]
        fixture.flows.requests = [FakeAccountKeyFlows.request("request-1")]
    }

    @Test("A Mac whose account has no keys offers setup and reads no devices")
    func noKeysReadsNoDevices() async {
        let fixture = AccountKeysFixture()
        let model = fixture.model()

        await model.reload()

        #expect(model.state.value == .noKeys)
        #expect(model.devices.value == nil)
        #expect(fixture.flows.calls(named: "accountDevices").isEmpty)
        model.setUpRecoveryKey()
        guard case .recoveryKey(let flow)? = model.sheet else {
            Issue.record("Set Up must open the recovery key sheet")
            return
        }
        #expect(flow.purpose == .setUp)
    }

    @Test("An approved Mac lists itself first, then its devices by when they joined, and the requests waiting")
    func approvedReadsDevicesAndRequests() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let model = fixture.model()

        await model.reload()

        #expect(model.isApproved)
        #expect(model.sortedDevices.map(\.keyDevice) == ["key-this", "key-mini"])
        #expect(model.requests.map(\.request) == ["request-1"])
    }

    @Test("A notice's Approve… opens that request's approval once the page lists it")
    func reviewFromNoticeOpensApproval() async throws {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let model = fixture.model()

        model.review(request: "request-1")

        try await waitUntil { model.sheet != nil }
        guard case .approval(let flow)? = model.sheet else {
            Issue.record("Approve… must open the approval sheet")
            return
        }
        #expect(flow.role == .approver(FakeAccountKeyFlows.request("request-1")))
        #expect(model.pendingReview == nil)
    }

    @Test("A notice's Approve… for a request that ended opens nothing and leaves the list")
    func reviewOfEndedRequestOpensNothing() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let model = fixture.model()
        await model.reload()

        model.review(request: "request-gone")
        await model.reload()

        #expect(model.sheet == nil)
        #expect(model.pendingReview == nil)
        #expect(model.requests.map(\.request) == ["request-1"])
    }

    @Test("A read that fails keeps what the page showed and says why")
    func failedReadKeepsState() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let model = fixture.model()
        await model.reload()
        fixture.flows.fail("keyState", with: FakeAccountKeyFlows.failure("sync.network"))

        await model.reload()

        #expect(model.isApproved)
        #expect(model.state.failure != nil)
        #expect(model.devices.value?.count == 2)
    }

    @Test("The core saying the keys changed reads the page again")
    func keyChangeReadsAgain() async throws {
        let fixture = AccountKeysFixture()
        let model = fixture.model()
        await model.reload()
        fixture.flows.state = .needsApproval(request: nil)

        fixture.keyChanges.send()

        try await waitUntil { model.state.value == .needsApproval(request: nil) }
        #expect(fixture.flows.calls(named: "keyState").count == 2)
    }

    @Test("The page shows the account's own alerts as the core raises them and leaves a team's to its team")
    func showsTheAccountsOwnAlerts() async throws {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let model = fixture.model()
        await model.reload()
        let before = model.notices
        fixture.flows.notices = [
            KeyNoticeInfo(id: "own-replace", kind: .ownRecoveryKeyReplaced),
            KeyNoticeInfo(id: "teammate-replace", kind: .recoveryKeyReplaced(account: "ACCOUNT-ANA")),
            KeyNoticeInfo(id: "personal-conflict", kind: .conflict(scope: "personal")),
            KeyNoticeInfo(id: "team-conflict", kind: .conflict(scope: "team_01jd")),
            KeyNoticeInfo(id: "history-conflict", kind: .conflict(scope: "history")),
        ]

        fixture.keyChanges.send()

        try await waitUntil { !model.notices.isEmpty }
        #expect(before.isEmpty)
        #expect(model.notices.map(\.id) == ["own-replace", "personal-conflict", "history-conflict"])
        #expect(model.notices.map(\.severity) == [.info, .error, .error])
    }

    @Test("A Mac that waits for approval still shows the account's alerts")
    func alertsShowBeforeApproval() async {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .needsApproval(request: nil)
        fixture.flows.notices = [KeyNoticeInfo(id: "personal-conflict", kind: .conflict(scope: "personal"))]
        let model = fixture.model()

        await model.reload()

        #expect(model.notices.map(\.id) == ["personal-conflict"])
    }

    @Test("Dismiss drops the alert and reads the page again")
    func dismissDropsTheAlert() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        fixture.flows.notices = [
            KeyNoticeInfo(id: "own-replace", kind: .ownRecoveryKeyReplaced),
            KeyNoticeInfo(id: "personal-conflict", kind: .conflict(scope: "personal")),
        ]
        let model = fixture.model()
        await model.reload()

        await model.dismiss(model.notices[0])

        #expect(fixture.flows.calls(named: "dismissKeyNotice") == [.init("dismissKeyNotice", ["own-replace"])])
        #expect(model.notices.map(\.id) == ["personal-conflict"])
        #expect(model.dismissing == nil)
    }

    @Test("A dismiss that fails keeps the alert and says why")
    func failedDismissKeepsTheAlert() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        fixture.flows.notices = [KeyNoticeInfo(id: "own-replace", kind: .ownRecoveryKeyReplaced)]
        fixture.flows.fail("dismissKeyNotice", with: FakeAccountKeyFlows.failure("sync.network"))
        let model = fixture.model()
        await model.reload()

        await model.dismiss(model.notices[0])

        #expect(model.notices.map(\.id) == ["own-replace"])
        #expect(model.actionFailure?.title == "Couldn't Dismiss the Notice")
    }

    @Test("A notice read that fails keeps the alerts the page showed")
    func failedNoticeReadKeepsAlerts() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        fixture.flows.notices = [KeyNoticeInfo(id: "own-replace", kind: .ownRecoveryKeyReplaced)]
        let model = fixture.model()
        await model.reload()
        fixture.flows.fail("keyNotices", with: FakeAccountKeyFlows.failure("sync.network"))

        await model.reload()

        #expect(model.notices.map(\.id) == ["own-replace"])
    }

    // E2E F21: a device approved on another Mac stayed off this list until this Mac's next pass, reopening included.
    @Test("Opening the page runs a key pass and lists a device another Mac approved since this one's last pass")
    func openingRunsAKeyPass() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let approvedElsewhere = FakeAccountKeyFlows.device("key-air", row: "row-air", name: "MacBook Air 2", addedAtUs: 9)
        fixture.flows.onSyncKeys = { [flows = fixture.flows] in flows.devices.append(approvedElsewhere) }
        let model = fixture.model()

        await model.refresh()

        #expect(fixture.flows.calls(named: "syncKeysNow").count == 1)
        #expect(model.sortedDevices.map(\.keyDevice) == ["key-this", "key-mini", "key-air"])
    }

    @Test("Opening the page offline lists what this Mac holds and keeps it when the pass fails")
    func openingOfflineKeepsTheList() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        fixture.flows.fail("syncKeysNow", with: FakeAccountKeyFlows.failure("sync.network"))
        let model = fixture.model()

        await model.refresh()

        #expect(model.sortedDevices.map(\.keyDevice) == ["key-this", "key-mini"])
        #expect(model.devices.failure == nil)
        #expect(fixture.flows.calls(named: "accountDevices").count == 1)
    }

    // F39: a Mac on iCloud whose account's key records no pass had read showed "Checking your keys" for good.
    @Test("A key state the page's pass reads ends the wait")
    func unknownResolvedByThePass() async {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .unknown
        fixture.flows.onSyncKeys = { [flows = fixture.flows] in flows.state = .notIncluded }
        let model = fixture.model()

        await model.refresh()

        #expect(model.state.value == .notIncluded)
        #expect(model.keysPass == .done)
        #expect(fixture.flows.calls(named: "syncKeysNow").count == 1)
    }

    @Test("A key state still unknown after the pass ends in Try Again, with no other pass or read")
    func unknownAfterThePassStops() async {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .unknown
        let model = fixture.model()

        await model.refresh()

        #expect(model.state.value == .unknown)
        #expect(model.keysPass == .done)
        #expect(fixture.flows.calls(named: "syncKeysNow").count == 1)
        #expect(fixture.flows.calls(named: "keyState").count == 2)
    }

    @Test("A pass that fails on an unknown key state ends in its failure")
    func unknownWithAFailedPass() async {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .unknown
        fixture.flows.fail("syncKeysNow", with: FakeAccountKeyFlows.failure("sync.network"))
        let model = fixture.model()

        await model.refresh()

        #expect(model.state.value == .unknown)
        #expect(model.keysPass == .failed(AccountKeysText.message(for: FakeAccountKeyFlows.failure("sync.network"))))
        #expect(fixture.flows.calls(named: "syncKeysNow").count == 1)
    }

    @Test("Try Again after a failed pass runs one more pass and reads the state it brings")
    func tryAgainAfterAFailedPass() async {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .unknown
        fixture.flows.fail("syncKeysNow", with: FakeAccountKeyFlows.failure("sync.network"))
        let model = fixture.model()
        await model.refresh()
        fixture.flows.onSyncKeys = { [flows = fixture.flows] in flows.state = .noKeys }

        await model.refresh()

        #expect(model.state.value == .noKeys)
        #expect(model.keysPass == .done)
        #expect(fixture.flows.calls(named: "syncKeysNow").count == 2)
    }

    @Test("Check Again that ends no lock says it checked, and opening the page or a failed check does not")
    func checkAgainSaysItChecked() async {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .locked(cause: .updateNeeded)
        let model = fixture.model()
        await model.refresh()
        #expect(!model.checkedJustNow)

        await model.checkAgain()
        #expect(model.checkedJustNow)

        fixture.flows.fail("syncKeysNow", with: FakeAccountKeyFlows.failure("sync.network"))
        await model.checkAgain()
        #expect(!model.checkedJustNow)
    }

    @Test("A second open while the pass runs starts no other pass")
    func twoOpensRunOnePass() async {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .unknown
        let gate = AsyncGate()
        fixture.flows.syncKeysGate = gate
        let model = fixture.model()

        let first = Task { await model.refresh() }
        await gate.arrived(1)
        await model.refresh()
        await gate.open()
        await first.value

        #expect(fixture.flows.calls(named: "syncKeysNow").count == 1)
        #expect(model.keysPass == .done)
    }

    @Test("A sign-in change clears the pass's ending and moves the generation the page runs its pass on")
    func accountChangeStartsOver() async throws {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .unknown
        let model = fixture.model()
        await model.refresh()
        let before = model.generation

        fixture.accountChanges.send()

        try await waitUntil { model.generation == before + 1 }
        #expect(model.keysPass == .notRun)
        await model.refresh()
        #expect(model.keysPass == .done)
        #expect(fixture.flows.calls(named: "syncKeysNow").count == 2)
    }

    @Test("A plan with no keys offers no removal of its own")
    func notIncludedLeavesRemovalToTheAccount() async {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .notIncluded
        let model = fixture.model()

        let offered = await model.offerRemoval(row: "row-mini", name: "Mac mini")

        #expect(offered == false)
        #expect(fixture.flows.calls(named: "syncKeysNow").isEmpty)
    }

    @Test("A device another Mac approves while the page is open joins the list when the core says the keys changed")
    func rosterChangeWhileOpen() async throws {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let model = fixture.model()
        await model.refresh()
        fixture.flows.devices.append(FakeAccountKeyFlows.device("key-air", row: "row-air", name: "MacBook Air 2", addedAtUs: 9))

        fixture.keyChanges.send()

        try await waitUntil { model.sortedDevices.count == 3 }
        #expect(model.sortedDevices.last?.keyDevice == "key-air")
        #expect(fixture.flows.calls(named: "syncKeysNow").count == 1)
    }

    @Test("The reset rows read the page's service, and again when the keys or the account change")
    func resetRowsFollowThePage() async throws {
        let fixture = AccountKeysFixture()
        let model = fixture.model()
        fixture.resets.update { $0.pending = ResetKeysFixtures.pending(mine: false) }

        await model.resets.load()
        #expect(model.resets.pending?.reset == "reset-1")

        fixture.resets.update { $0.pending = nil }
        fixture.keyChanges.send()
        try await waitUntil { model.resets.pending == nil }

        fixture.resets.update { $0.keyState = .locked(cause: .leftOutOfRotation) }
        fixture.accountChanges.send()
        try await waitUntil { model.resets.offeredKind == .startEmpty }
    }

    @Test("A sign-in or sign-out forgets the account's keys, devices, requests and alerts and closes its sheet")
    func accountChangeForgetsState() async throws {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        fixture.flows.notices = [KeyNoticeInfo(id: "own-replace", kind: .ownRecoveryKeyReplaced)]
        let model = fixture.model()
        await model.reload()
        let alerts = model.notices.count
        model.replaceRecoveryKey()
        for _ in 0 ..< 3 {
            fixture.flows.fail("keyState", with: FakeAccountKeyFlows.failure("sync.network"))
        }

        fixture.accountChanges.send()

        // The reads after the change fail, so only the change itself can have dropped the old account's keys.
        try await waitUntil { model.state.failure != nil && fixture.flows.calls(named: "keyState").count >= 2 }
        #expect(model.sheet == nil)
        #expect(model.state.value == nil)
        #expect(model.devices.value == nil)
        #expect(model.requests.isEmpty)
        #expect(alerts == 1)
        #expect(model.notices.isEmpty)
    }

    @Test("Removing a device steps up once on the server's challenge, removes its row, then asks for the recovery key")
    func removeStepsUpThenRemovesTheRow() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        fixture.flows.fail("removeDeviceRow", with: Self.challenge)
        let model = fixture.model()
        await model.reload()
        let mini = fixture.flows.devices[0]

        await model.remove(mini)

        #expect(fixture.stepUps == [StepUpChallenge(acrValues: ["urn:tablepro:acr:passkey"], maxAgeSecs: 300)])
        let removal = FakeAccountKeyFlows.Call("removeDeviceRow", ["row-mini"])
        #expect(fixture.flows.calls(named: "removeDeviceRow") == [removal, removal])
        guard case .removal(let flow)? = model.sheet else {
            Issue.record("A removed row must ask for the recovery key")
            return
        }
        #expect(flow.lost.keyDevice == "key-mini")
        #expect(model.removing == nil)
    }

    @Test("A step-up the person closed removes nothing and says nothing")
    func canceledStepUpStops() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        fixture.flows.fail("removeDeviceRow", with: Self.challenge)
        fixture.stepUpFailure = AccountError.canceled
        let model = fixture.model()
        await model.reload()

        await model.remove(fixture.flows.devices[0])

        #expect(fixture.flows.calls(named: "removeDeviceRow").count == 1)
        #expect(model.sheet == nil)
        #expect(model.actionFailure == nil)
    }

    // E2E F41: the confirmation timed out in the browser and the alert read "Could not reach the license server".
    @Test("A removal whose confirmation timed out says so, and Try Again confirms again and removes the row")
    func timedOutStepUpOffersTryAgain() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        fixture.flows.fail("removeDeviceRow", with: Self.challenge)
        fixture.stepUpFailure = AccountError.stepUpTimedOut
        let model = fixture.model()
        await model.reload()
        let mini = fixture.flows.devices[0]

        await model.remove(.keyDevice(mini))

        #expect(model.sheet == nil)
        #expect(model.actionFailure?.title.contains("Mac mini") == true)
        #expect(model.actionFailure?.message == AccountKeysText.confirmationTimedOut)
        #expect(model.actionFailure?.offersRetry == true)
        #expect(fixture.flows.calls(named: "removeDeviceRow").count == 1)

        fixture.stepUpFailure = nil
        fixture.flows.fail("removeDeviceRow", with: Self.challenge)
        await model.retryRemoval()

        #expect(fixture.stepUps.count == 2)
        #expect(fixture.flows.calls(named: "removeDeviceRow").count == 3)
        #expect(model.actionFailure == nil)
        guard case .removal(let flow)? = model.sheet else {
            Issue.record("The row removed on Try Again must ask for the recovery key")
            return
        }
        #expect(flow.lost.keyDevice == "key-mini")
    }

    @Test("A refused removal says why, opens no sheet and offers no Try Again")
    func refusedRemovalSaysWhy() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        fixture.flows.fail("removeDeviceRow", with: FakeAccountKeyFlows.failure("sync.device_not_approved"))
        let model = fixture.model()
        await model.reload()

        await model.remove(fixture.flows.devices[0])

        #expect(model.sheet == nil)
        #expect(model.actionFailure?.title.contains("Mac mini") == true)
        #expect(model.actionFailure?.offersRetry == false)
        #expect(fixture.stepUps.isEmpty)
    }

    @Test("A removal that ends after the account changed shows nothing of the old account")
    func removalAfterAccountChangeLandsNowhere() async throws {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let gate = AsyncGate()
        fixture.flows.removeRowGate = gate
        let model = fixture.model()
        await model.reload()

        let removal = Task { await model.remove(fixture.flows.devices[0]) }
        await gate.arrived(1)
        fixture.accountChanges.send()
        try await waitUntil { fixture.flows.calls(named: "keyState").count >= 2 }
        await gate.open()
        await removal.value

        #expect(model.sheet == nil)
        #expect(model.actionFailure == nil)
    }

    @Test("A device whose row is already gone goes straight to the recovery key")
    func rowlessDeviceSkipsTheRow() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let removed = FakeAccountKeyFlows.device("key-old", name: "Old Mac")
        let model = fixture.model()

        await model.remove(removed)

        #expect(fixture.flows.calls(named: "removeDeviceRow").isEmpty)
        guard case .removal(let flow)? = model.sheet else {
            Issue.record("A rowless device must ask for the recovery key")
            return
        }
        #expect(flow.lost.keyDevice == "key-old")
    }

    // E2E F38: Account > Devices removed a row of an account with keys through the account, and the server refused it.
    @Test("A row of an account with keys whose device holds them asks to remove it as this page does")
    func offeredKeyDeviceRowGoesToTheKeyRemoval() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let model = fixture.model()

        let taken = await model.offerRemoval(row: "row-mini", name: "Mac mini")

        #expect(taken)
        #expect(model.pendingRemoval == .keyDevice(fixture.flows.devices[0]))
        #expect(model.removingRow == nil)
        #expect(fixture.flows.calls(named: "removeDeviceRow").isEmpty)
    }

    @Test("A row of an account with keys that holds none goes behind a step-up, with no recovery key or key change")
    func offeredKeylessRowSkipsTheKeyChange() async throws {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        fixture.flows.fail("removeDeviceRow", with: Self.challenge)
        let model = fixture.model()
        var removed: [String] = []
        let watch = model.rowRemoved.sink { removed.append($0) }
        defer { watch.cancel() }

        #expect(await model.offerRemoval(row: "row-phone", name: "iPhone"))
        let pending = try #require(model.pendingRemoval)
        #expect(pending == .row(id: "row-phone", name: "iPhone"))
        await model.remove(pending)

        #expect(fixture.stepUps.count == 1)
        #expect(fixture.flows.calls(named: "removeDeviceRow").map { $0.arguments } == [["row-phone"], ["row-phone"]])
        #expect(model.sheet == nil)
        #expect(model.actionFailure == nil)
        #expect(removed == ["row-phone"])
    }

    @Test("A row whose key device can't be read removes nothing and says why, never taking it for keyless")
    func unreadRowKeyDeviceRemovesNothing() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        fixture.flows.fail("rowKeyDevice", with: FakeAccountKeyFlows.failure("sync.network"))
        let model = fixture.model()

        #expect(await model.offerRemoval(row: "row-mini", name: "Mac mini"))

        #expect(model.pendingRemoval == nil)
        #expect(model.actionFailure?.title.contains("Mac mini") == true)
        #expect(fixture.flows.calls(named: "removeDeviceRow").isEmpty)
    }

    @Test("A key device the server puts on a row before this Mac pulled it still goes with the key change")
    func rowKeyDeviceFromTheServerWins() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let fresh = FakeAccountKeyFlows.device("key-new", row: "row-new", name: "New Mac")
        fixture.flows.rowKeys = ["row-new": fresh]
        let model = fixture.model()

        #expect(await model.offerRemoval(row: "row-new", name: "New Mac"))

        #expect(model.pendingRemoval == .keyDevice(fresh))
    }

    @Test("A row approved while the person confirmed it as keyless still goes with the key change")
    func rowApprovedBeforeItWentAsksForTheKeyChange() async throws {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let model = fixture.model()
        #expect(await model.offerRemoval(row: "row-phone", name: "iPhone"))
        let pending = try #require(model.pendingRemoval)
        fixture.flows.rowKeys["row-phone"] = FakeAccountKeyFlows.device("key-phone", row: "row-phone", name: "iPhone")

        await model.remove(pending)

        #expect(pending == .row(id: "row-phone", name: "iPhone"))
        guard case .removal(let flow)? = model.sheet else {
            Issue.record("A row that held keys as it went must ask for the recovery key")
            return
        }
        #expect(flow.lost.keyDevice == "key-phone")
    }

    @Test("A Mac not approved for an account with keys removes nothing and says where a device is removed")
    func offeredWithoutTheKeysSaysWhere() async {
        for state in [KeyStateInfo.needsApproval(request: nil), .locked(cause: .leftOutOfRotation)] {
            let fixture = AccountKeysFixture()
            fixture.flows.state = state
            let model = fixture.model()

            #expect(await model.offerRemoval(row: "row-mini", name: "Mac mini"))

            #expect(model.pendingRemoval == nil)
            #expect(model.actionFailure?.message == AccountKeysText.removalNeedsKeys)
            #expect(model.actionFailure?.title.contains("Mac mini") == true)
            #expect(fixture.flows.calls(named: "removeDeviceRow").isEmpty)
        }
    }

    @Test("An account without keys, a Mac that can't keep them or no key engine leaves the row to the account")
    func offeredWithoutKeysIsTheAccounts() async {
        for state in [KeyStateInfo.noKeys, .noDeviceStore] {
            let fixture = AccountKeysFixture()
            fixture.flows.state = state
            let model = fixture.model()

            #expect(await !model.offerRemoval(row: "row-mini", name: "Mac mini"))
            #expect(model.pendingRemoval == nil)
            #expect(model.actionFailure == nil)
        }
        let fixture = AccountKeysFixture()
        fixture.flows.fail("keyState", with: FakeAccountKeyFlows.failure("sync.unimplemented"))
        let model = fixture.model()
        #expect(await !model.offerRemoval(row: "row-mini", name: "Mac mini"))
        #expect(model.actionFailure == nil)
    }

    @Test("An account has keys while this Mac is approved for them, waits for approval or is locked, and not otherwise")
    func accountHasKeysByState() async {
        let keyed: [KeyStateInfo] = [.approved(av: 3, keyDevice: "key-this"), .needsApproval(request: nil), .locked(cause: .unanchored)]
        for state in keyed {
            let fixture = AccountKeysFixture()
            fixture.flows.state = state
            #expect(await fixture.model().accountHasKeys(), "\(state)")
        }
        for state in [KeyStateInfo.noKeys, .noDeviceStore, .notIncluded] {
            let fixture = AccountKeysFixture()
            fixture.flows.state = state
            #expect(await !fixture.model().accountHasKeys(), "\(state)")
        }
        let unreadable = AccountKeysFixture()
        unreadable.flows.fail("keyState", with: FakeAccountKeyFlows.failure("sync.unimplemented"))
        #expect(await !unreadable.model().accountHasKeys())
    }

    @Test("A key state not read yet takes one pass before the removal picks its way")
    func offeredBeforeTheFirstReadRunsAPass() async {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .unknown
        fixture.flows.onSyncKeys = { [flows = fixture.flows] in
            flows.state = .approved(av: 3, keyDevice: "key-this")
            flows.devices = [FakeAccountKeyFlows.device("key-mini", row: "row-mini", name: "Mac mini")]
        }
        let model = fixture.model()

        #expect(await model.offerRemoval(row: "row-mini", name: "Mac mini"))

        #expect(fixture.flows.calls(named: "syncKeysNow").count == 1)
        #expect(model.pendingRemoval == .keyDevice(fixture.flows.devices[0]))
    }

    @Test("A key device's removal from another page tells it the row went, then asks for the recovery key")
    func keyDeviceRemovalReportsTheRow() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let model = fixture.model()
        var removed: [String] = []
        let watch = model.rowRemoved.sink { removed.append($0) }
        defer { watch.cancel() }

        await model.remove(.keyDevice(fixture.flows.devices[0]))

        #expect(removed == ["row-mini"])
        guard case .removal(let flow)? = model.sheet else {
            Issue.record("A removed key device must ask for the recovery key")
            return
        }
        #expect(flow.lost.keyDevice == "key-mini")
    }

    @Test("Asking for approval picks up the request this Mac already has open")
    func askPicksUpTheOpenRequest() async {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .needsApproval(request: "request-open")
        let model = fixture.model()
        await model.reload()

        model.askForApproval()

        guard case .approval(let flow)? = model.sheet else {
            Issue.record("Ask must open the approval sheet")
            return
        }
        #expect(flow.request == "request-open")
        model.askAgain()
        guard case .approval(let again)? = model.sheet else {
            Issue.record("Ask Again must open a new approval sheet")
            return
        }
        #expect(again.request == nil)
        #expect(again.id != flow.id)
    }

    @Test("Closing a running approval cancels its session and reads the page again")
    func closingCancelsTheSession() async throws {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .needsApproval(request: nil)
        let model = fixture.model()
        await model.reload()
        model.askForApproval()
        guard case .approval(let flow)? = model.sheet else {
            Issue.record("Ask must open the approval sheet")
            return
        }
        await flow.start()

        model.closeSheet()

        #expect(model.sheet == nil)
        try await waitUntil { !fixture.flows.calls(named: "cancelApprovalSession").isEmpty }
        #expect(fixture.flows.calls(named: "cancelApprovalSession") == [FakeAccountKeyFlows.Call("cancelApprovalSession", ["request-new"])])
        try await waitUntil { fixture.flows.calls(named: "keyState").count == 2 }
    }

    @Test("Each lock names its cause and offers only the ways back it leaves")
    func lockedStatesOfferTheirWayBack() {
        let causes: [LockCauseTag] = [.deviceRemoved, .leftOutOfRotation, .ownAccountReset, .accountEnded, .unanchored, .personalStopped, .updateNeeded]

        #expect(Set(causes.map(AccountKeysText.lockTitle)).count == causes.count)
        #expect(!AccountKeysText.canAskForApproval(.deviceRemoved))
        #expect(!AccountKeysText.canRecover(.deviceRemoved))
        #expect(!AccountKeysText.canAskForApproval(.accountEnded))
        #expect(AccountKeysText.canAskForApproval(.ownAccountReset))
        #expect(!AccountKeysText.canRecover(.ownAccountReset))
        #expect(AccountKeysText.canRecover(.leftOutOfRotation))
        #expect(!AccountKeysText.canAskForApproval(.updateNeeded))
        #expect(!AccountKeysText.canRecover(.updateNeeded))
    }

    @Test("A refusal reads by its code, and the server's change code where it gave one")
    func errorsReadByCode() {
        #expect(AccountKeysText.message(for: FakeAccountKeyFlows.failure("sync.typed_back_wrong")).contains("groups"))
        #expect(AccountKeysText.message(for: FakeAccountKeyFlows.failure("keys.recovery_key")).contains("recovery key"))
        let taken = FakeAccountKeyFlows.failure("sync.rejected", sync: .rejected(code: "create_only"))
        #expect(AccountKeysText.message(for: taken) != AccountKeysText.message(for: FakeAccountKeyFlows.failure("sync.rejected")))
        #expect(AccountKeysText.message(for: FakeAccountKeyFlows.failure("sync.surprise")).contains("sync.surprise"))
        #expect(AccountKeysText.message(for: FakeAccountKeyFlows.failure("keys.suite")) == AccountKeysText.lockMessage(.updateNeeded))
        #expect(!AccountKeysText.message(for: FakeAccountKeyFlows.failure("sync.key_device_changed")).contains("sync.key_device_changed"))
    }

    // A device list that did not load showed every other device as removed (0102).
    @Test("A device list that fails over one read before says so and keeps the rows it read")
    func failedDeviceReadSaysSo() async {
        let fixture = AccountKeysFixture()
        Self.approved(fixture)
        let model = fixture.model()
        await model.reload()
        fixture.flows.fail("accountDevices", with: FakeAccountKeyFlows.failure("sync.network"))

        await model.reload()

        #expect(model.devices.failure == AccountKeysText.message(for: FakeAccountKeyFlows.failure("sync.network")))
        #expect(model.devices.value?.map(\.device) == ["row-mini", "row-this"])
    }

    // A cancel that landed after the other device's approval applied took nothing back (0102).
    @Test("Closing an approval whose cancel landed after the approval applied says it was taken back")
    func closingAfterTheApprovalAppliedSaysSo() async throws {
        let fixture = AccountKeysFixture()
        fixture.flows.state = .needsApproval(request: nil)
        fixture.flows.sessionPhases = [.open, .withdrawn(reason: .user)]
        let model = fixture.model()
        await model.reload()
        model.askForApproval()
        guard case .approval(let flow)? = model.sheet else {
            Issue.record("Ask must open the approval sheet")
            return
        }
        await flow.start()

        model.closeSheet()

        try await waitUntil { model.actionFailure != nil }
        #expect(model.actionFailure?.title == String(localized: "Approval Taken Back"))
    }

    @Test("A wrong recovery key, keys a restore lost, a device still on its row and an earlier change each read by their own words")
    func keyFlowRefusalsReadByCode() {
        let generic = AccountKeysText.message(for: FakeAccountKeyFlows.failure("sync.surprise"))
        for code in ["sync.wrong_recovery_key", "sync.keys_not_restored", "sync.key_device_held", "sync.earlier_change_applied"] {
            let words = AccountKeysText.message(for: FakeAccountKeyFlows.failure(code))
            #expect(!words.contains(code))
            #expect(words != generic)
        }
        #expect(TeamKeysFailureText.message(code: "sync.wrong_recovery_key").contains("recovery key"))
    }
}
