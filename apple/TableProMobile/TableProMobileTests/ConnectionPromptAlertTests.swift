import SwiftUI
import TableProDatabase
@testable import TableProMobile
import TableProTestSupport
import Testing
import UIKit

@MainActor
struct ConnectionPromptAlertTests {
    // An empty key is refused at once, so the next question comes in the same moment the last alert goes.
    @Test("A question that follows the last answer at once is shown, and waits for its own button")
    func questionsInARow() async throws {
        let scene = try #require(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let queue = ConnectionPromptQueue()
        window.rootViewController = UIHostingController(rootView: Color.clear.connectionPrompts(queue))
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }

        let keys = Task { () -> [String?] in
            var keys: [String?] = []
            for turn in 1...3 where !Task.isCancelled {
                keys.append(await queue.encryptionKey(forFile: "\(turn).db", reason: "Wrong key"))
            }
            return keys
        }
        defer { keys.cancel() }
        for turn in 1...3 {
            try await waitUntil(timeout: .seconds(20)) {
                await MainActor.run { Self.openAlert(in: window)?.title?.contains("\(turn).db") == true }
            }
            let alert = try #require(Self.openAlert(in: window))
            try tap(try #require(alert.actions.first { $0.style != .cancel }), of: alert)
        }
        #expect(await keys.value == ["", "", ""])
    }

    private static func openAlert(in window: UIWindow) -> UIAlertController? {
        guard let alert = window.rootViewController?.presentedViewController as? UIAlertController,
              !alert.isBeingPresented, !alert.isBeingDismissed else { return nil }
        return alert
    }

    // What a tap on the button calls. Answering the queue instead skips the closing of the alert, which is what the
    // next question has to survive.
    private func tap(_ action: UIAlertAction, of alert: UIAlertController) throws {
        let dismiss = Selector(("_dismissWithAction:"))
        try #require(alert.responds(to: dismiss))
        alert.perform(dismiss, with: action)
    }
}
