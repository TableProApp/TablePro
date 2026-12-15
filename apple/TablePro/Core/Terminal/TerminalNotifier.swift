import AppKit
import Foundation
import os
import UserNotifications

// A program's OSC 9 or OSC 777 notification, shown by the system only while its tab's window is not key. The core
// rate-limits what a program sends (core ADR 0139); one notification per tab stays in Notification Center, the newest.
@MainActor
final class TerminalNotifier {
    static let shared = TerminalNotifier()

    static let categoryId = "com.TablePro.terminal"
    static let identifierPrefix = "com.TablePro.terminal."
    private static let tabIdKey = "terminalTabId"
    private static let owner = "terminal"
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "TerminalNotifications")

    // Where a tab is: whether its window is key, and the bringing of it forward. Nil when no window holds the tab.
    struct Placement {
        let windowIsKey: Bool
        let bringForward: @MainActor () -> Void
    }

    private let presenter: any UserNotificationPresenting
    private let authorization: NotificationAuthorization
    private let categories: NotificationCategoryRegistry
    private let router: NotificationRouter
    private let settings: () -> NotificationSettings
    private let placement: (UUID) -> Placement?
    private var registered = false
    private var delivered: Set<String> = []
    // Each tab's newest request the system has not taken. One task hands them over, since a second caller is refused
    // while the permission prompt is up and its message would be lost.
    private var pending: [UUID: UNNotificationRequest] = [:]
    private var delivery: Task<Void, Never>?
    // The tab whose request the system is taking now; a withdrawal meanwhile clears it.
    private var posting: UUID?

    init(
        presenter: any UserNotificationPresenting = SystemNotificationPresenter.shared,
        authorization: NotificationAuthorization = .shared,
        categories: NotificationCategoryRegistry = .shared,
        router: NotificationRouter = .shared,
        settings: (() -> NotificationSettings)? = nil,
        placement: ((UUID) -> Placement?)? = nil
    ) {
        self.presenter = presenter
        self.authorization = authorization
        self.categories = categories
        self.router = router
        self.settings = settings ?? { AppSettingsManager.shared.notifications }
        self.placement = placement ?? Self.placement(ofTab:)
    }

    var isRegistered: Bool {
        registered
    }

    static func identifier(for tabId: UUID) -> String {
        identifierPrefix + tabId.uuidString
    }

    @discardableResult
    func notify(tabId: UUID, tabTitle: String, title: String, body: String) -> Task<Void, Never>? {
        guard settings().isEnabled, let place = placement(tabId), !place.windowIsKey else { return nil }
        register()
        pending[tabId] = request(tabId: tabId, tabTitle: tabTitle, title: title, body: body)
        if let delivery {
            return delivery
        }
        let task = Task { [weak self] in
            guard let self else { return }
            await deliverPending()
        }
        delivery = task
        return task
    }

    func withdraw(tabId: UUID) {
        pending[tabId] = nil
        if posting == tabId {
            posting = nil
        }
        removeDelivered(tabId: tabId)
    }

    private func removeDelivered(tabId: UUID) {
        let identifier = Self.identifier(for: tabId)
        guard delivered.remove(identifier) != nil else { return }
        presenter.removeDelivered(identifiers: [identifier])
    }

    // The module went off: no notification of a terminal stays, and nothing of this one stays registered.
    func tearDown() {
        pending.removeAll()
        posting = nil
        if !delivered.isEmpty {
            presenter.removeDelivered(identifiers: Array(delivered))
            delivered.removeAll()
        }
        guard registered else { return }
        registered = false
        categories.register([], owner: Self.owner)
        router.unregister(forCategory: Self.categoryId)
    }

    // Registered with the first notification, so a module that never notifies leaves nothing behind.
    private func register() {
        guard !registered else { return }
        registered = true
        categories.register([UNNotificationCategory(
            identifier: Self.categoryId, actions: [], intentIdentifiers: [], options: []
        )], owner: Self.owner)
        router.register(self, forCategory: Self.categoryId)
    }

    private func request(tabId: UUID, tabTitle: String, title: String, body: String) -> UNNotificationRequest {
        let content = UNMutableNotificationContent()
        content.title = tabTitle
        if body.isEmpty {
            content.body = title
        } else {
            content.subtitle = title
            content.body = body
        }
        content.sound = .default
        content.categoryIdentifier = Self.categoryId
        content.threadIdentifier = tabId.uuidString
        content.userInfo = [Self.tabIdKey: tabId.uuidString]
        return UNNotificationRequest(identifier: Self.identifier(for: tabId), content: content, trigger: nil)
    }

    private func deliverPending() async {
        defer { delivery = nil }
        // The first notification asks for permission, and the prompt can stay up for minutes, so each tab is read again
        // before its request goes.
        guard await authorization.ensureAuthorized(while: { pending.keys.contains(where: isWanted) }) else {
            pending.removeAll()
            return
        }
        while let (tabId, request) = pending.popFirst() {
            guard isWanted(tabId) else { continue }
            posting = tabId
            do {
                try await presenter.post(request)
                delivered.insert(request.identifier)
                // Withdrawn, or no longer wanted, while the system took it. A newer one may be pending, and stays.
                if posting != tabId || !isWanted(tabId) {
                    removeDelivered(tabId: tabId)
                }
            } catch {
                Self.logger.error("Could not post the terminal notification: \(error.publicLogShape, privacy: .public)")
            }
            posting = nil
        }
    }

    private func isWanted(_ tabId: UUID) -> Bool {
        registered && settings().isEnabled && placement(tabId).map { !$0.windowIsKey } == true
    }

    private static func tabId(from userInfo: [AnyHashable: Any]) -> UUID? {
        (userInfo[tabIdKey] as? String).flatMap(UUID.init(uuidString:))
    }

    private static func placement(ofTab tabId: UUID) -> Placement? {
        guard TerminalSessions.shared.session(forTab: tabId) != nil,
              let coordinator = MainContentCoordinator.activeCoordinators.values.first(where: { coordinator in
                  coordinator.tabManager.tabs.contains { $0.id == tabId }
              })
        else { return nil }
        return Placement(windowIsKey: coordinator.contentWindow?.isKeyWindow == true) { [weak coordinator] in
            AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
            coordinator?.selectTabAndFocusWindow(tabId)
        }
    }
}

extension TerminalNotifier: NotificationHandling {
    // Only asked while the app is active: a key window showing the tab is already in front of the person.
    func presentationOptions(for notification: UNNotification) -> UNNotificationPresentationOptions {
        guard let tabId = Self.tabId(from: notification.request.content.userInfo),
              let place = placement(tabId), !place.windowIsKey else { return [] }
        return [.banner, .list, .sound]
    }

    func handle(_ response: UNNotificationResponse) {
        guard response.actionIdentifier == UNNotificationDefaultActionIdentifier else { return }
        open(response.notification.request.content.userInfo)
    }

    // A tab closed since is gone, and its notification opens nothing.
    func open(_ userInfo: [AnyHashable: Any]) {
        guard let tabId = Self.tabId(from: userInfo) else { return }
        delivered.remove(Self.identifier(for: tabId))
        placement(tabId)?.bringForward()
    }
}
