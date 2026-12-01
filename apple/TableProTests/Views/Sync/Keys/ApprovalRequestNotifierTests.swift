//
//  ApprovalRequestNotifierTests.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing
import UserNotifications

@MainActor
private final class RecordingPrompter: ApprovalRequestPrompting {
    private(set) var prompted: [String] = []
    private(set) var dismissed: [String] = []
    // The one prompt up, as the alert shows one at a time.
    private var showing: (request: String, answered: @MainActor (Bool) -> Void)?

    func prompt(_ request: ApprovalRequestInfo, answered: @escaping @MainActor (Bool) -> Void) -> Bool {
        guard showing == nil else { return false }
        prompted.append(request.request)
        showing = (request.request, answered)
        return true
    }

    func dismiss(_ request: String) {
        dismissed.append(request)
        if showing?.request == request {
            showing = nil
        }
    }

    func answer(approve: Bool) {
        guard let showing else { return }
        self.showing = nil
        showing.answered(approve)
    }
}

@MainActor
private final class NotifierFixture {
    static let start: TimeInterval = 1_700_000_000

    let keys = AccountKeysFixture()
    let presenter = RecordingNotificationPresenter()
    let prompter = RecordingPrompter()
    let activations = PassthroughSubject<Void, Never>()
    var now = Date(timeIntervalSince1970: start)
    var frontmost = false
    var pageShown = false
    var notificationsOn = true
    var reviewed: [String] = []

    var flows: FakeAccountKeyFlows { keys.flows }

    func approved(_ requests: [ApprovalRequestInfo]) {
        flows.state = .approved(av: 3, keyDevice: "key-this")
        flows.requests = requests
    }

    func notifier() -> ApprovalRequestNotifier {
        var environment = keys.environment
        environment.now = { self.now }
        let fixed = environment
        return ApprovalRequestNotifier(
            environment: { fixed },
            presenter: presenter,
            authorization: NotificationAuthorization(presenter: presenter),
            categories: NotificationCategoryRegistry(presenter: presenter),
            settings: { NotificationSettings(isEnabled: self.notificationsOn) },
            isFrontmost: { self.frontmost },
            showsRequests: { self.pageShown },
            prompter: prompter,
            review: { self.reviewed.append($0) },
            activations: activations.eraseToAnyPublisher()
        )
    }
}

@MainActor
struct ApprovalRequestNotifierTests {
    private static func request(_ id: String) -> ApprovalRequestInfo {
        FakeAccountKeyFlows.request(
            id,
            name: "Windows PC",
            platform: "windows",
            requestedAtUs: Int64(NotifierFixture.start) * 1_000_000
        )
    }

    @Test("A request the core signals posts one notification naming the device and when it asked")
    func newRequestPostsOnce() async throws {
        let fixture = NotifierFixture()
        fixture.approved([Self.request("request-1")])
        let notifier = fixture.notifier()
        notifier.start()

        fixture.keys.keyChanges.send()
        try await waitUntil { fixture.presenter.posted.count == 1 }
        await notifier.read()
        fixture.keys.keyChanges.send()
        await notifier.read()

        #expect(fixture.presenter.posted.count == 1)
        let posted = try #require(fixture.presenter.posted.first)
        #expect(posted.identifier == ApprovalRequestNotifier.identifier(for: "request-1"))
        #expect(posted.content.title == "Approve “Windows PC”?")
        #expect(posted.content.subtitle == "Windows")
        let asked = Date(timeIntervalSince1970: NotifierFixture.start).formatted(date: .omitted, time: .shortened)
        #expect(posted.content.body.contains(asked))
        #expect(posted.content.categoryIdentifier == ApprovalRequestNotifier.categoryId)
        #expect(posted.content.userInfo[ApprovalRequestNotifier.requestKey] as? String == "request-1")
        #expect(fixture.prompter.prompted.isEmpty)
    }

    @Test("A request approved, refused or taken by another device clears its notification")
    func decidedRequestClears() async {
        let fixture = NotifierFixture()
        fixture.approved([Self.request("request-1")])
        let notifier = fixture.notifier()
        await notifier.read()

        fixture.flows.requests = []
        await notifier.read()

        #expect(fixture.presenter.removedIdentifiers == [ApprovalRequestNotifier.identifier(for: "request-1")])
        #expect(fixture.prompter.dismissed == ["request-1"])
        #expect(notifier.open.isEmpty)
    }

    @Test("A request past its expiry clears then, though the last read still listed it")
    func expiredRequestClears() async throws {
        let fixture = NotifierFixture()
        fixture.approved([Self.request("request-1")])
        let notifier = fixture.notifier()
        await notifier.read()
        await fixture.keys.clock.waitUntilSleeping()

        fixture.now = fixture.now.addingTimeInterval(600)
        fixture.keys.clock.advance(by: .seconds(600))

        try await waitUntil { !fixture.presenter.removedIdentifiers.isEmpty }
        #expect(fixture.presenter.removedIdentifiers == [ApprovalRequestNotifier.identifier(for: "request-1")])
        #expect(fixture.presenter.posted.count == 1)
    }

    @Test("A Mac waiting for its own approval tells nothing and reads no requests")
    func ownRequestIgnored() async {
        let fixture = NotifierFixture()
        fixture.flows.state = .needsApproval(request: "request-own")
        fixture.flows.requests = [Self.request("request-own")]
        let notifier = fixture.notifier()

        await notifier.read()

        #expect(fixture.presenter.posted.isEmpty)
        #expect(fixture.prompter.prompted.isEmpty)
        #expect(fixture.flows.calls(named: "approvalRequests").isEmpty)
    }

    @Test("With TablePro in front a request prompts once, and its Approve… opens the request's review")
    func frontmostPrompts() async {
        let fixture = NotifierFixture()
        fixture.frontmost = true
        fixture.approved([Self.request("request-1")])
        let notifier = fixture.notifier()

        await notifier.read()
        await notifier.read()
        fixture.prompter.answer(approve: true)

        #expect(fixture.prompter.prompted == ["request-1"])
        #expect(fixture.presenter.posted.isEmpty)
        #expect(fixture.reviewed == ["request-1"])
    }

    @Test("Two requests in front prompt one at a time, the second once the first is answered")
    func twoRequestsPromptInTurn() async throws {
        let fixture = NotifierFixture()
        fixture.frontmost = true
        let older = FakeAccountKeyFlows.request(
            "request-old", name: "Mac mini", requestedAtUs: Int64(NotifierFixture.start - 60) * 1_000_000
        )
        fixture.approved([older, Self.request("request-new")])
        let notifier = fixture.notifier()
        await notifier.read()
        let first = fixture.prompter.prompted

        fixture.prompter.answer(approve: false)

        try await waitUntil { fixture.prompter.prompted.count == 2 }
        #expect(first == ["request-new"])
        #expect(fixture.prompter.prompted == ["request-new", "request-old"])
        #expect(fixture.reviewed.isEmpty)
    }

    @Test("A notification an earlier run left is withdrawn once its request ended, and never posted twice")
    func earlierRunsNotificationsFollowTheList() async {
        let fixture = NotifierFixture()
        fixture.presenter.delivered = [
            ApprovalRequestNotifier.identifier(for: "request-1"),
            ApprovalRequestNotifier.identifier(for: "request-gone"),
            "com.TablePro.agent.other",
        ]
        fixture.approved([Self.request("request-1")])
        let notifier = fixture.notifier()

        await notifier.read()

        #expect(fixture.presenter.posted.isEmpty)
        #expect(fixture.presenter.removedIdentifiers == [ApprovalRequestNotifier.identifier(for: "request-gone")])
    }

    @Test("Notifications turned off while macOS asked for permission leave the request for the prompt")
    func switchedOffDuringPermissionPostsNothing() async {
        let fixture = NotifierFixture()
        fixture.presenter.status = .notDetermined
        fixture.approved([Self.request("request-1")])
        let notifier = fixture.notifier()
        fixture.presenter.onPermissionRequest = { fixture.notificationsOn = false }

        await notifier.read()
        fixture.frontmost = true
        await notifier.read()

        #expect(fixture.presenter.posted.isEmpty)
        #expect(fixture.prompter.prompted == ["request-1"])
    }

    @Test("With notifications off a request waits, and prompts once TablePro comes to the front")
    func notificationsOffWaitsForTheFront() async throws {
        let fixture = NotifierFixture()
        fixture.notificationsOn = false
        fixture.approved([Self.request("request-1")])
        let notifier = fixture.notifier()
        notifier.start()
        await notifier.read()
        let whileAway = fixture.prompter.prompted

        fixture.frontmost = true
        fixture.activations.send()
        try await waitUntil { fixture.prompter.prompted == ["request-1"] }
        await notifier.read()

        #expect(whileAway.isEmpty)
        #expect(fixture.presenter.posted.isEmpty)
        #expect(fixture.presenter.permissionRequests == 0)
        #expect(fixture.prompter.prompted == ["request-1"])
    }

    @Test("A request waiting on macOS's unanswered permission prompt prompts once TablePro comes to the front")
    func unansweredPermissionLeavesTheRequestForTheFront() async throws {
        let fixture = NotifierFixture()
        fixture.presenter.status = .notDetermined
        fixture.presenter.holdsPermissionPrompt = true
        fixture.approved([Self.request("request-1")])
        let notifier = fixture.notifier()
        notifier.start()
        fixture.keys.keyChanges.send()
        try await waitUntil { fixture.presenter.permissionRequests == 1 }

        fixture.frontmost = true
        fixture.activations.send()
        try await waitUntil(timeout: .seconds(3)) { fixture.prompter.prompted == ["request-1"] }
        fixture.presenter.answerPermission()
        await notifier.read()

        #expect(fixture.presenter.posted.isEmpty)
        #expect(fixture.presenter.permissionRequests == 1)
    }

    @Test("Notifications allowed on the permission prompt post the request that waited, while TablePro stays away")
    func allowedPermissionPostsWhatWaited() async throws {
        let fixture = NotifierFixture()
        fixture.presenter.status = .notDetermined
        fixture.presenter.holdsPermissionPrompt = true
        fixture.approved([Self.request("request-1")])
        let notifier = fixture.notifier()
        notifier.start()
        fixture.keys.keyChanges.send()
        try await waitUntil { fixture.presenter.permissionRequests == 1 }

        fixture.presenter.answerPermission()

        try await waitUntil { fixture.presenter.posted.count == 1 }
        await notifier.read()
        #expect(fixture.presenter.posted.map { $0.identifier } == [ApprovalRequestNotifier.identifier(for: "request-1")])
        #expect(fixture.prompter.prompted.isEmpty)
    }

    @Test("A request the End-to-End Encryption page shows is seen there and told nowhere else")
    func pageOnScreenTellsNothing() async {
        let fixture = NotifierFixture()
        fixture.frontmost = true
        fixture.pageShown = true
        fixture.approved([Self.request("request-1")])
        let notifier = fixture.notifier()
        await notifier.read()

        fixture.pageShown = false
        fixture.frontmost = false
        await notifier.read()

        #expect(fixture.prompter.prompted.isEmpty)
        #expect(fixture.presenter.posted.isEmpty)
    }

    @Test("A sign-out withdraws what another account's requests posted")
    func signOutWithdraws() async throws {
        let fixture = NotifierFixture()
        fixture.approved([Self.request("request-1")])
        let notifier = fixture.notifier()
        notifier.start()
        await notifier.read()

        fixture.flows.state = .noKeys
        fixture.keys.accountChanges.send()

        try await waitUntil { !fixture.presenter.removedIdentifiers.isEmpty }
        #expect(fixture.presenter.removedIdentifiers == [ApprovalRequestNotifier.identifier(for: "request-1")])
        #expect(notifier.open.isEmpty)
    }
}
