//
//  AccountRemovalFlowTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct AccountRemovalFlowTests {
    private final class Opened {
        var urls: [URL] = []
    }

    private static let lost = FakeAccountKeyFlows.device("key-lost", row: nil, name: "Old MacBook")

    private static func review() -> RemovalReviewInfo {
        RemovalReviewInfo(
            review: "review-1",
            devices: [
                ReviewedDeviceInfo(device: FakeAccountKeyFlows.device("key-this", thisDevice: true), keepByDefault: false, canKeep: false),
                ReviewedDeviceInfo(device: lost, keepByDefault: false, canKeep: false),
                ReviewedDeviceInfo(device: FakeAccountKeyFlows.device("key-phone", compared: true), keepByDefault: true, canKeep: true),
                ReviewedDeviceInfo(device: FakeAccountKeyFlows.device("key-tablet"), keepByDefault: false, canKeep: false),
            ],
            members: [
                FakeAccountKeyFlows.member("team_a", "ACCT-1", teamName: "Acme", name: "Ana"),
                FakeAccountKeyFlows.member("team_b", "ACCT-2", teamName: "Beta", name: "Bao"),
                FakeAccountKeyFlows.member("team_a", "ACCT-3", teamName: "Acme", name: "Chi"),
            ]
        )
    }

    private static func flow(_ flows: FakeAccountKeyFlows, opened: Opened) -> AccountRemovalFlow {
        AccountRemovalFlow(
            lost: lost,
            flows: { flows },
            portal: { AccountPortal(server: .production) },
            openURL: { opened.urls.append($0) }
        )
    }

    @Test("The recovery key opens the review for the lost device, and the key is dropped once read")
    func keyOpensTheReview() async {
        let flows = FakeAccountKeyFlows()
        flows.review = Self.review()
        let flow = Self.flow(flows, opened: Opened())
        #expect(!flow.canContinue)
        flow.recoveryKey = FakeAccountKeyFlows.recoveryKey

        await flow.advance()

        #expect(flow.step == .review)
        #expect(flow.recoveryKey.isEmpty)
        #expect(flows.calls(named: "beginDeviceRemoval") == [
            FakeAccountKeyFlows.Call("beginDeviceRemoval", [FakeAccountKeyFlows.recoveryKey, "key-lost"])
        ])
        #expect(flow.keep == ["key-phone"])
        #expect(flow.memberGroups.map(\.team.name) == ["Acme", "Beta"])
        #expect(flow.memberGroups.first?.members.map(\.name) == ["Ana", "Chi"])
    }

    @Test("This account's own row is listed but never marked for removal")
    func ownRowStays() async {
        let flows = FakeAccountKeyFlows()
        let me = FakeAccountKeyFlows.member("team_a", "ACCT-ME", teamName: "Acme", name: "Dat", isSelf: true)
        flows.review = RemovalReviewInfo(review: "review-1", devices: [], members: [me])
        let flow = Self.flow(flows, opened: Opened())
        flow.recoveryKey = "key"
        await flow.advance()

        flow.setRemoving(AccountRemovalReview.Member(record: me), true)

        #expect(flow.removing.isEmpty)
        #expect(flow.memberGroups.first?.members.first?.isSelf == true)
    }

    @Test("Only compared devices can be kept, never the lost one or this Mac")
    func keepRules() async {
        let flows = FakeAccountKeyFlows()
        let review = Self.review()
        flows.review = review
        let flow = Self.flow(flows, opened: Opened())
        flow.recoveryKey = "key"
        await flow.advance()

        flow.setKeep(review.devices[1], true)
        flow.setKeep(review.devices[3], true)
        flow.setKeep(review.devices[0], true)

        #expect(flow.keep == ["key-phone"])
        #expect(!flow.canKeep(review.devices[0]))
        #expect(!flow.canKeep(review.devices[1]))
        #expect(flow.canKeep(review.devices[2]))
    }

    // E2E F32: a device that signed out keeps its compared key device on no row. The review takes the core's word that
    // it can't be kept, leaves it off, reads it as removed under the name the Devices list showed, and never sends it.
    @Test("A compared device no row holds is never kept and reads as removed")
    func removedDeviceIsNeverKept() async throws {
        let flows = FakeAccountKeyFlows()
        let signedOut = FakeAccountKeyFlows.device("key-signed-out", row: nil, name: "Mac mini (h)", compared: true)
        let phone = FakeAccountKeyFlows.device("key-phone", row: "row-phone", name: "iPhone", compared: true)
        flows.review = RemovalReviewInfo(
            review: "review-1",
            devices: [
                ReviewedDeviceInfo(
                    device: FakeAccountKeyFlows.device("key-this", row: "row-this", thisDevice: true),
                    keepByDefault: false,
                    canKeep: false
                ),
                ReviewedDeviceInfo(device: Self.lost, keepByDefault: false, canKeep: false),
                ReviewedDeviceInfo(device: signedOut, keepByDefault: true, canKeep: false),
                ReviewedDeviceInfo(device: phone, keepByDefault: true, canKeep: true),
            ],
            members: []
        )
        let flow = Self.flow(flows, opened: Opened())
        flow.recoveryKey = "key"
        await flow.advance()
        let review = try #require(flow.review)

        let byDefault = flow.keep
        flow.setKeep(review.devices[2], true)
        await flow.advance()

        #expect(byDefault == ["key-phone"])
        #expect(!flow.canKeep(review.devices[2]))
        #expect(review.devices[2].device.name == "Mac mini (h)")
        #expect(AccountKeepDeviceToggle.subtitle(review.devices[2]) == String(localized: "Removed"))
        #expect(AccountKeepDeviceToggle.subtitle(review.devices[1]) == String(localized: "Removed"))
        #expect(AccountKeepDeviceToggle.subtitle(review.devices[3]) == String(localized: "You compared words with it"))
        #expect(flows.calls(named: "finishDeviceRemoval") == [
            FakeAccountKeyFlows.Call("finishDeviceRemoval", ["review-1", "key-phone"])
        ])
    }

    @Test("Marked teammates send the person to their teams first, then Change Keys removes them and keeps the ticked devices")
    func seatsBeforeTheRotation() async throws {
        let flows = FakeAccountKeyFlows()
        let review = Self.review()
        flows.review = review
        let opened = Opened()
        let flow = Self.flow(flows, opened: opened)
        flow.recoveryKey = "key"
        await flow.advance()
        flow.setRemoving(AccountRemovalReview.Member(record: review.members[1]), true)

        await flow.advance()

        #expect(flow.step == .seats)
        #expect(flows.calls(named: "finishDeviceRemoval").isEmpty)
        #expect(flow.teamsToVisit.map(\.name) == ["Beta"])
        flow.openTeam(try #require(flow.teamsToVisit.first))
        #expect(opened.urls == [AccountPortal(server: .production).portalTeam("team_b")])
        flow.setRemoving(AccountRemovalReview.Member(record: review.members[0]), true)
        #expect(flow.removing.count == 1)

        await flow.advance()

        #expect(flows.calls(named: "finishDeviceRemoval") == [
            FakeAccountKeyFlows.Call("finishDeviceRemoval", ["review-1", "key-phone", "team_b/ACCT-2"])
        ])
        #expect(flow.step == .done)
    }

    @Test("Back from the seats step changes the choice before anything rotates")
    func backFromSeats() async {
        let flows = FakeAccountKeyFlows()
        let review = Self.review()
        flows.review = review
        let flow = Self.flow(flows, opened: Opened())
        flow.recoveryKey = "key"
        await flow.advance()
        flow.setRemoving(AccountRemovalReview.Member(record: review.members[1]), true)
        await flow.advance()

        flow.backToReview()
        flow.setRemoving(AccountRemovalReview.Member(record: review.members[1]), false)
        await flow.advance()

        #expect(flow.step == .done)
        #expect(flows.calls(named: "finishDeviceRemoval").first?.arguments == ["review-1", "key-phone"])
    }

    @Test("A rotation that failed asks for the recovery key again and keeps the choices made")
    func failedRotationStartsAgainFromTheKey() async {
        let flows = FakeAccountKeyFlows()
        let review = Self.review()
        flows.review = review
        flows.fail("finishDeviceRemoval", with: FakeAccountKeyFlows.failure("sync.network"))
        let flow = Self.flow(flows, opened: Opened())
        flow.recoveryKey = "key"
        await flow.advance()
        flow.setKeep(review.devices[2], false)
        flow.setRemoving(AccountRemovalReview.Member(record: review.members[1]), true)
        await flow.advance()

        await flow.advance()

        #expect(flow.step == .enterKey)
        #expect(flow.failure != nil)
        flow.recoveryKey = "key"
        await flow.advance()
        #expect(flow.step == .review)
        #expect(flow.keep.isEmpty)
        #expect(flow.removing == ["team_b/ACCT-2"])
        await flow.advance()
        await flow.advance()
        #expect(flow.step == .done)
        #expect(flows.calls(named: "finishDeviceRemoval").last?.arguments == ["review-1", "team_b/ACCT-2"])
    }

    @Test("With every teammate kept, the removal ends without the portal")
    func noSeatsToRemove() async {
        let flows = FakeAccountKeyFlows()
        flows.review = Self.review()
        let flow = Self.flow(flows, opened: Opened())
        flow.recoveryKey = "key"
        await flow.advance()

        await flow.advance()

        #expect(flow.step == .done)
        #expect(flows.calls(named: "finishDeviceRemoval").first?.arguments == ["review-1", "key-phone"])
    }

    @Test("A wrong recovery key stays on its field with the reason")
    func wrongKey() async {
        let flows = FakeAccountKeyFlows()
        flows.fail("beginDeviceRemoval", with: FakeAccountKeyFlows.failure("keys.recovery_key"))
        let flow = Self.flow(flows, opened: Opened())
        flow.recoveryKey = "WRONG"

        await flow.advance()

        #expect(flow.step == .enterKey)
        #expect(flow.failure != nil)
    }

    @Test("Closing the review before the rotation drops the core's review")
    func closingDropsTheReview() async throws {
        let flows = FakeAccountKeyFlows()
        flows.review = Self.review()
        let flow = Self.flow(flows, opened: Opened())
        flow.recoveryKey = "key"
        await flow.advance()

        flow.discard()

        try await waitUntil { !flows.calls(named: "discardKeyDraft").isEmpty }
        #expect(flows.calls(named: "discardKeyDraft") == [FakeAccountKeyFlows.Call("discardKeyDraft", ["review-1"])])
    }

    @Test("Recovery with the key approves this Mac and drops the key")
    func recover() async {
        let flows = FakeAccountKeyFlows()
        let flow = AccountRecoverFlow { flows }
        flow.recoveryKey = FakeAccountKeyFlows.recoveryKey

        await flow.recover()

        #expect(flow.isDone)
        #expect(flow.recoveryKey.isEmpty)
        #expect(flows.calls(named: "recover") == [FakeAccountKeyFlows.Call("recover", [FakeAccountKeyFlows.recoveryKey])])
    }

    @Test("A recovery the core refused keeps the key typed and says why")
    func refusedRecovery() async {
        let flows = FakeAccountKeyFlows()
        flows.fail("recover", with: FakeAccountKeyFlows.failure("keys.recovery_key"))
        let flow = AccountRecoverFlow { flows }
        flow.recoveryKey = "WRONG"

        await flow.recover()

        #expect(!flow.isDone)
        #expect(flow.failure != nil)
        #expect(flow.recoveryKey == "WRONG")
    }
}
