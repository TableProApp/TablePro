import AppKit
import Combine
import Foundation
import os
import UserNotifications

// A downloaded update installs only on quit, and no window shows it any more, so a person who keeps TablePro open
// learns of it here: one notification per release, with the menu's Install Update on it.
@MainActor
internal final class UpdateReadyNotifier {
    internal static let shared = UpdateReadyNotifier()

    internal static let categoryId = "com.TablePro.updateReady"
    internal static let installActionId = "com.TablePro.updateReady.install"
    internal static let identifier = "com.TablePro.update.ready"
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "UpdateNotifications")

    private let presenter: any UserNotificationPresenting
    private let authorization: NotificationAuthorization
    private let categories: NotificationCategoryRegistry
    private let router: NotificationRouter
    private let settings: () -> NotificationSettings
    private let center: UpdateCenter
    private let openSoftwareUpdate: @MainActor () -> Void
    private var cancellable: AnyCancellable?
    private(set) var notifiedVersions: Set<String> = []

    internal init(
        presenter: any UserNotificationPresenting = SystemNotificationPresenter.shared,
        authorization: NotificationAuthorization = .shared,
        categories: NotificationCategoryRegistry = .shared,
        router: NotificationRouter = .shared,
        settings: (() -> NotificationSettings)? = nil,
        center: UpdateCenter? = nil,
        openSoftwareUpdate: (@MainActor () -> Void)? = nil
    ) {
        self.presenter = presenter
        self.authorization = authorization
        self.categories = categories
        self.router = router
        self.settings = settings ?? { AppSettingsManager.shared.notifications }
        self.center = center ?? .shared
        self.openSoftwareUpdate = openSoftwareUpdate ?? {
            AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
            WindowOpener.shared.openSettings(SettingsLocation(pane: .general, routes: [.page(.softwareUpdate)]))
        }
    }

    // The state at launch is not news: a seeded or restored one never posts, only one that arrives while running.
    internal func setUp() {
        let install = UNNotificationAction(
            identifier: Self.installActionId,
            title: UpdateStatus.installActionTitle,
            options: [.foreground]
        )
        categories.register([UNNotificationCategory(
            identifier: Self.categoryId, actions: [install], intentIdentifiers: [], options: []
        )], owner: "updates")
        router.register(self, forCategory: Self.categoryId)
        cancellable = center.$status
            .map(\.readyAppRelease)
            .removeDuplicates()
            .dropFirst()
            .sink { [weak self] release in
                self?.readyReleaseChanged(release)
            }
        // A notification from the last run outlives the update it named once a quit installed it.
        if center.status.readyAppRelease == nil {
            presenter.removeDelivered(identifiers: [Self.identifier])
        }
    }

    @discardableResult
    internal func readyReleaseChanged(_ release: UpdateRelease?) -> Task<Void, Never>? {
        guard let release else {
            presenter.removeDelivered(identifiers: [Self.identifier])
            return nil
        }
        guard settings().isEnabled, notifiedVersions.insert(release.version).inserted else { return nil }
        let status = center.status
        return Task { [weak self] in
            await self?.deliver(status)
        }
    }

    internal static func request(for status: UpdateStatus) -> UNNotificationRequest {
        let content = UNMutableNotificationContent()
        content.title = status.readyTitle
        content.body = status.readyMessage
        content.categoryIdentifier = categoryId
        return UNNotificationRequest(identifier: identifier, content: content, trigger: nil)
    }

    private func deliver(_ status: UpdateStatus) async {
        guard await authorization.ensureAuthorized() else { return }
        // The permission prompt can take minutes; Sparkle may have given the update up meanwhile.
        guard center.status.readyAppRelease != nil else { return }
        do {
            try await presenter.post(Self.request(for: center.status))
            // Sparkle can give the update up while the post is in flight, after its removal already ran.
            if center.status.readyAppRelease == nil {
                presenter.removeDelivered(identifiers: [Self.identifier])
            }
        } catch {
            Self.logger.error("Could not post the update notification: \(error.publicLogShape, privacy: .public)")
        }
    }
}

extension UpdateReadyNotifier: NotificationHandling {
    internal func presentationOptions(for notification: UNNotification) -> UNNotificationPresentationOptions {
        [.banner, .list]
    }

    internal func handle(_ response: UNNotificationResponse) {
        respond(to: response.actionIdentifier)
    }

    internal func respond(to actionIdentifier: String) {
        switch actionIdentifier {
        // An install action left in Notification Center after the update went away shows where things stand instead.
        case Self.installActionId where center.status.readyAppRelease != nil:
            center.relaunch()
        case Self.installActionId, UNNotificationDefaultActionIdentifier:
            openSoftwareUpdate()
        default:
            break
        }
    }
}
