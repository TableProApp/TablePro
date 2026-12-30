import os
import UIKit

// The server spends the refresh token as it answers, so a suspension between the answer and the Keychain would end the
// sign-in. Background time is held from the start of each refresh, since a scene can leave at any point of one.
@MainActor
final class AccountRefreshAssertion {
    private static let logger = Logger(subsystem: "com.TablePro", category: "AccountRefreshAssertion")
    private static let taskName = "Refresh account sign-in"

    private let asserter: BackgroundTaskAsserting
    private var taskIdentifier: UIBackgroundTaskIdentifier = .invalid

    init(asserter: BackgroundTaskAsserting = UIApplication.shared) {
        self.asserter = asserter
    }

    // Returns only when the account cannot tell of its refreshes.
    func follow(_ backend: any AccountBackend) async {
        while await backend.waitForRefresh(running: true) {
            begin()
            let ended = await backend.waitForRefresh(running: false)
            end(expired: false)
            guard ended else { return }
        }
    }

    private func begin() {
        guard taskIdentifier == .invalid else { return }
        taskIdentifier = asserter.beginBackgroundTask(name: Self.taskName) { [weak self] in
            self?.end(expired: true)
        }
    }

    private func end(expired: Bool) {
        guard taskIdentifier != .invalid else { return }
        if expired {
            Self.logger.warning("Background time expired before the account's sign-in was refreshed")
        }
        asserter.endBackgroundTask(taskIdentifier)
        taskIdentifier = .invalid
    }
}
