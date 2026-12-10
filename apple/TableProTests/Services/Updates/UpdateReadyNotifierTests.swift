import Combine
import Foundation
@testable import TablePro
import Testing
import UserNotifications

@MainActor
private final class RecordingPresenter: UserNotificationPresenting {
    private(set) var posted: [UNNotificationRequest] = []
    private(set) var removed: [String] = []
    private(set) var categories: Set<UNNotificationCategory> = []
    var onPost: (@MainActor () -> Void)?

    func authorizationStatus() async -> UNAuthorizationStatus { .authorized }

    func requestAuthorization(options: UNAuthorizationOptions) async -> Bool { true }

    func setCategories(_ categories: Set<UNNotificationCategory>) { self.categories = categories }

    func post(_ request: UNNotificationRequest) async throws {
        posted.append(request)
        onPost?()
    }

    func removeDelivered(identifiers: [String]) { removed.append(contentsOf: identifiers) }

    func deliveredIdentifiers() async -> [String] { [] }
}

@MainActor
struct UpdateReadyNotifierTests {
    private let presenter = RecordingPresenter()
    private let fixture = UpdateCenterFixture()
    private static let newer = UpdateRelease(version: "0.86.0", releaseNotesURL: nil)

    @MainActor
    private final class Counter {
        var count = 0
    }

    private func makeNotifier(enabled: Bool = true, opened: Counter = Counter()) -> UpdateReadyNotifier {
        UpdateReadyNotifier(
            presenter: presenter,
            authorization: NotificationAuthorization(presenter: presenter),
            categories: NotificationCategoryRegistry(presenter: presenter),
            router: NotificationRouter(),
            settings: { NotificationSettings(isEnabled: enabled) },
            center: fixture.center,
            openSoftwareUpdate: { opened.count += 1 }
        )
    }

    @Test("An update that becomes ready posts one notification naming the version")
    func readyUpdatePostsOnce() async throws {
        let notifier = makeNotifier()
        fixture.phase.send(.readyToInstall(UpdateCenterFixture.release))

        await notifier.readyReleaseChanged(UpdateCenterFixture.release)?.value
        #expect(notifier.readyReleaseChanged(UpdateCenterFixture.release) == nil)

        let request = try #require(presenter.posted.first)
        #expect(presenter.posted.count == 1)
        #expect(request.identifier == UpdateReadyNotifier.identifier)
        #expect(request.content.categoryIdentifier == UpdateReadyNotifier.categoryId)
        #expect(request.content.title == "TablePro 0.85.0 is ready to install")
        #expect(request.content.body == "TablePro relaunches to install it and reopens your connections.")
    }

    @Test("With notifications off nothing posts")
    func notificationsOffPostNothing() {
        let notifier = makeNotifier(enabled: false)
        fixture.phase.send(.readyToInstall(UpdateCenterFixture.release))

        #expect(notifier.readyReleaseChanged(UpdateCenterFixture.release) == nil)
        #expect(notifier.notifiedVersions.isEmpty)
    }

    @Test("An update already ready at launch is not news; a newer one that arrives later is")
    func launchStateNeverPosts() {
        fixture.phase.send(.readyToInstall(UpdateCenterFixture.release))
        let notifier = makeNotifier()
        notifier.setUp()
        #expect(notifier.notifiedVersions.isEmpty)

        fixture.phase.send(.readyToInstall(Self.newer))
        #expect(notifier.notifiedVersions == ["0.86.0"])
    }

    @Test("An update Sparkle gives up takes its notification with it")
    func abandonedUpdateRemovesTheNotification() {
        let notifier = makeNotifier()
        notifier.readyReleaseChanged(nil)

        #expect(presenter.removed == [UpdateReadyNotifier.identifier])
        #expect(presenter.posted.isEmpty)
    }

    @Test("An update Sparkle gives up while its notification is posting takes the notification with it")
    func abandonedDuringPostRemovesTheNotification() async {
        let notifier = makeNotifier()
        let phase = fixture.phase
        phase.send(.readyToInstall(UpdateCenterFixture.release))
        presenter.onPost = { phase.send(.idle) }

        await notifier.readyReleaseChanged(UpdateCenterFixture.release)?.value

        #expect(presenter.posted.count == 1)
        #expect(presenter.removed == [UpdateReadyNotifier.identifier])
    }

    @Test("Install Update on a notification whose update went away opens Software Update instead of relaunching")
    func staleInstallActionNeverRelaunches() {
        let opened = Counter()
        let notifier = makeNotifier(opened: opened)

        notifier.respond(to: UpdateReadyNotifier.installActionId)

        #expect(fixture.relaunches == 0)
        #expect(opened.count == 1)
    }

    @Test("A launch with nothing ready clears the last run's notification; one with an update ready keeps it")
    func launchReconcilesDeliveredNotification() {
        makeNotifier().setUp()
        #expect(presenter.removed == [UpdateReadyNotifier.identifier])

        let kept = RecordingPresenter()
        fixture.phase.send(.readyToInstall(UpdateCenterFixture.release))
        UpdateReadyNotifier(
            presenter: kept,
            authorization: NotificationAuthorization(presenter: kept),
            categories: NotificationCategoryRegistry(presenter: kept),
            router: NotificationRouter(),
            settings: { NotificationSettings(isEnabled: true) },
            center: fixture.center,
            openSoftwareUpdate: {}
        ).setUp()
        #expect(kept.removed.isEmpty)
    }

    @Test("The notification's button says Install Update, as the app menu and Settings do")
    func actionTitleMatchesTheMenu() throws {
        makeNotifier().setUp()

        let category = try #require(presenter.categories.first { $0.identifier == UpdateReadyNotifier.categoryId })
        #expect(category.actions.map(\.title) == [UpdateStatus.installActionTitle])
    }

    @Test("Install Update relaunches; clicking the notification opens Software Update")
    func responsesRoute() {
        let opened = Counter()
        let notifier = makeNotifier(opened: opened)
        fixture.phase.send(.readyToInstall(UpdateCenterFixture.release))

        notifier.respond(to: UNNotificationDefaultActionIdentifier)
        #expect(opened.count == 1)
        #expect(fixture.relaunches == 0)

        notifier.respond(to: UpdateReadyNotifier.installActionId)
        #expect(fixture.relaunches == 1)

        notifier.respond(to: UNNotificationDismissActionIdentifier)
        #expect(opened.count == 1)
        #expect(fixture.relaunches == 1)
    }
}
