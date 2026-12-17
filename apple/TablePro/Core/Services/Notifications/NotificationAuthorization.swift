import Foundation
import os
import UserNotifications

// Asks for notification permission the first time a notification would actually be shown, as Apple's guidance asks. One
// requester for the whole app, since the first grant freezes the options.
@MainActor
internal final class NotificationAuthorization {
    internal static let shared = NotificationAuthorization()

    internal static let options: UNAuthorizationOptions = [.alert, .sound]

    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "Notifications")

    private let presenter: any UserNotificationPresenting
    private var request: Task<Void, Never>?
    private(set) var status: UNAuthorizationStatus = .notDetermined

    internal init(presenter: any UserNotificationPresenting = SystemNotificationPresenter.shared) {
        self.presenter = presenter
    }

    @discardableResult
    internal func refresh() async -> UNAuthorizationStatus {
        status = await presenter.authorizationStatus()
        return status
    }

    // Whether a notification may be posted right now. The prompt stays up as long as the person likes, and every caller
    // meanwhile waits on the same one, so read anything time-sensitive again after this returns. `isWanted` is read
    // just before the prompt would show, so a feature turned off since asks for nothing.
    internal func ensureAuthorized(while isWanted: @MainActor () -> Bool = { true }) async -> Bool {
        await refresh()
        guard status == .notDetermined else { return status == .authorized }
        if request == nil {
            guard isWanted() else { return false }
            request = Task { [presenter] in
                let granted = await presenter.requestAuthorization(options: Self.options)
                Self.logger.info("Notification permission \(granted ? "granted" : "denied")")
            }
        }
        await request?.value
        return await refresh() == .authorized
    }
}
