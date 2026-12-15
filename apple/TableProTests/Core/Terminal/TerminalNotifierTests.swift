import Foundation
@testable import TablePro
import TableProTestSupport
import Testing
import UserNotifications

@MainActor
struct TerminalNotifierTests {
    private let presenter = RecordingNotificationPresenter()
    private let tab = UUID()

    private final class Window {
        var isKey = false
        var hasTab = true
        var broughtForward = 0
    }

    private func notifier(
        window: Window, enabled: Bool = true, authorization: NotificationAuthorization? = nil
    ) -> TerminalNotifier {
        TerminalNotifier(
            presenter: presenter,
            authorization: authorization ?? NotificationAuthorization(presenter: presenter),
            categories: NotificationCategoryRegistry(presenter: presenter),
            router: NotificationRouter(),
            settings: { NotificationSettings(isEnabled: enabled) },
            placement: { _ in
                guard window.hasTab else { return nil }
                return TerminalNotifier.Placement(windowIsKey: window.isKey) { window.broughtForward += 1 }
            }
        )
    }

    @Test("Nothing posts while the tab's window is key, and the first notification after asks for permission once")
    func postsOnlyWhileTheWindowIsNotKey() async {
        presenter.status = .notDetermined
        let window = Window()
        window.isKey = true
        let notifier = notifier(window: window)

        #expect(notifier.notify(tabId: tab, tabTitle: "zsh", title: "", body: "done") == nil)
        #expect(presenter.permissionRequests == 0)
        #expect(!notifier.isRegistered)

        window.isKey = false
        await notifier.notify(tabId: tab, tabTitle: "zsh", title: "", body: "done")?.value
        await notifier.notify(tabId: tab, tabTitle: "zsh", title: "", body: "again")?.value

        #expect(presenter.permissionRequests == 1)
        #expect(presenter.posted.map(\.content.body) == ["done", "again"])
    }

    @Test("The tab's title heads it, the program's title is its subtitle, and a tab keeps one in Notification Center")
    func contentAndIdentifier() async throws {
        let notifier = notifier(window: Window())

        await notifier.notify(tabId: tab, tabTitle: "zsh", title: "Tests", body: "all passed")?.value
        await notifier.notify(tabId: tab, tabTitle: "zsh", title: "Only a title", body: "")?.value

        let first = try #require(presenter.posted.first)
        #expect(first.content.title == "zsh")
        #expect(first.content.subtitle == "Tests")
        #expect(first.content.body == "all passed")
        #expect(first.content.categoryIdentifier == TerminalNotifier.categoryId)
        let second = try #require(presenter.posted.last)
        #expect(second.content.subtitle.isEmpty)
        #expect(second.content.body == "Only a title")
        #expect(Set(presenter.posted.map(\.identifier)) == [TerminalNotifier.identifier(for: tab)])
    }

    @Test("Notifications turned off in Settings, or a tab no window holds, post nothing")
    func offOrGonePostsNothing() async {
        let window = Window()
        #expect(notifier(window: window, enabled: false).notify(tabId: tab, tabTitle: "zsh", title: "", body: "x") == nil)
        window.hasTab = false
        #expect(notifier(window: window).notify(tabId: tab, tabTitle: "zsh", title: "", body: "x") == nil)
        #expect(presenter.posted.isEmpty)
    }

    @Test("A window that became key while the permission prompt was up posts nothing")
    func keyDuringThePromptPostsNothing() async {
        presenter.status = .notDetermined
        let window = Window()
        let notifier = notifier(window: window)
        presenter.onPermissionRequest = { window.isKey = true }

        await notifier.notify(tabId: tab, tabTitle: "zsh", title: "", body: "done")?.value

        #expect(presenter.permissionRequests == 1)
        #expect(presenter.posted.isEmpty)
    }

    @Test("Notifications raised while the permission prompt is up post once it is answered, each tab's newest, and a withdrawn one never")
    func promptKeepsTheNewest() async throws {
        presenter.status = .notDetermined
        presenter.holdsPermissionPrompt = true
        let notifier = notifier(window: Window())
        let other = UUID()
        let reopened = UUID()

        let sending = notifier.notify(tabId: tab, tabTitle: "zsh", title: "", body: "first")
        try await waitUntil { presenter.permissionRequests == 1 }
        notifier.notify(tabId: reopened, tabTitle: "zsh", title: "", body: "old program")
        notifier.notify(tabId: tab, tabTitle: "zsh", title: "", body: "second")
        notifier.notify(tabId: other, tabTitle: "zsh", title: "", body: "other")
        notifier.withdraw(tabId: reopened)
        presenter.answerPermission()
        await sending?.value

        #expect(presenter.permissionRequests == 1)
        #expect(Set(presenter.posted.map(\.content.body)) == ["second", "other"])
        #expect(presenter.posted.count == 2)
    }

    @Test("A notification raised while another feature's permission prompt is up waits for its answer")
    func anotherFeaturesPromptIsShared() async throws {
        presenter.status = .notDetermined
        presenter.holdsPermissionPrompt = true
        let authorization = NotificationAuthorization(presenter: presenter)
        let asking = Task { await authorization.ensureAuthorized() }
        try await waitUntil { presenter.permissionRequests == 1 }

        let notifier = notifier(window: Window(), authorization: authorization)
        let sending = notifier.notify(tabId: tab, tabTitle: "zsh", title: "", body: "done")
        try await waitUntil { presenter.statusReads == 2 }
        presenter.answerPermission()
        await sending?.value

        #expect(await asking.value)
        #expect(presenter.permissionRequests == 1)
        #expect(presenter.posted.map(\.content.body) == ["done"])
    }

    @Test("A module turned off before its notification is sent never asks for permission")
    func offBeforeTheSendAsksNothing() async {
        presenter.status = .notDetermined
        let notifier = notifier(window: Window())

        let sending = notifier.notify(tabId: tab, tabTitle: "zsh", title: "", body: "done")
        notifier.tearDown()
        await sending?.value

        #expect(presenter.permissionRequests == 0)
        #expect(presenter.posted.isEmpty)
    }

    @Test("A tab closed or come back to, or a module turned off, while the system takes a notification leaves none behind")
    func goneDuringThePostLeavesNothing() async {
        let window = Window()
        let closing = notifier(window: window)
        presenter.onPost = { window.hasTab = false }
        await closing.notify(tabId: tab, tabTitle: "zsh", title: "", body: "done")?.value
        #expect(presenter.removedIdentifiers == [TerminalNotifier.identifier(for: tab)])

        let returned = Window()
        let returning = notifier(window: returned)
        presenter.onPost = { returned.isKey = true }
        let front = UUID()
        await returning.notify(tabId: front, tabTitle: "zsh", title: "", body: "done")?.value
        #expect(presenter.removedIdentifiers.last == TerminalNotifier.identifier(for: front))

        let replaced = notifier(window: Window())
        let reopened = UUID()
        presenter.onPost = { replaced.withdraw(tabId: reopened) }
        await replaced.notify(tabId: reopened, tabTitle: "zsh", title: "", body: "done")?.value
        #expect(presenter.removedIdentifiers.last == TerminalNotifier.identifier(for: reopened))

        let tearing = notifier(window: Window())
        presenter.onPost = { tearing.tearDown() }
        let other = UUID()
        await tearing.notify(tabId: other, tabTitle: "zsh", title: "", body: "done")?.value
        #expect(presenter.removedIdentifiers.last == TerminalNotifier.identifier(for: other))
    }

    @Test("Opening a notification brings its tab forward, and a closed tab withdraws its notification")
    func openAndWithdraw() async throws {
        let window = Window()
        let notifier = notifier(window: window)
        await notifier.notify(tabId: tab, tabTitle: "zsh", title: "", body: "done")?.value
        let posted = try #require(presenter.posted.first)

        notifier.open(posted.content.userInfo)
        #expect(window.broughtForward == 1)

        await notifier.notify(tabId: tab, tabTitle: "zsh", title: "", body: "again")?.value
        notifier.withdraw(tabId: tab)
        notifier.withdraw(tabId: tab)
        #expect(presenter.removedIdentifiers == [TerminalNotifier.identifier(for: tab)])
    }
}
