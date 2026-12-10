//
//  PromptKeyboardInteractiveProvider.swift
//  TablePro
//

import AppKit
import Foundation
import TableProSSHConfig
import TableProSSHTransport

// The SSH server's own prompt text is shown verbatim, one field per prompt, masked or visible per its echo flag. The
// SSH worker waits on its own thread while the sheet is up, so the connection window stays the only thing blocked.
internal final class PromptKeyboardInteractiveProvider: KeyboardInteractivePromptProvider, @unchecked Sendable {
    private let attempt: SSHConnectionAttempt?
    private let timeoutEndpoint: ConnectionTimeoutEndpoint?
    private let present: @MainActor @Sendable (SecretPromptRequest, @escaping @MainActor (SecretPromptAlert) -> Void) async -> SecretPromptAnswer?

    internal init(
        attempt: SSHConnectionAttempt? = nil,
        timeoutEndpoint: ConnectionTimeoutEndpoint? = nil,
        present: @escaping @MainActor @Sendable (SecretPromptRequest, @escaping @MainActor (SecretPromptAlert) -> Void) async -> SecretPromptAnswer?
            = PromptPassphraseProvider.askOnConnectionWindow
    ) {
        self.attempt = attempt
        self.timeoutEndpoint = timeoutEndpoint
        self.present = present
    }

    func provideResponses(for challenge: KeyboardInteractiveChallenge, attempt promptAttempt: Int) throws -> [String] {
        let request = Self.request(for: challenge, attempt: promptAttempt)
        let present = present
        let attempt = attempt
        let timeoutEndpoint = timeoutEndpoint
        let registration = PromptRegistration()
        // No worker to wait on: a caller already on the main thread gets the app-modal form.
        let answer = Thread.isMainThread
            ? MainActor.assumeIsolated { SecretPromptAlert(request).askModally() }
            : MainActorQuestion.ask {
                await present(request) { prompt in
                    guard let timeoutEndpoint, let attempt else { return }
                    registration.id = try? attempt.registerPrompt(for: timeoutEndpoint) { prompt.withdraw() }
                }
            }
        if let id = registration.id {
            attempt?.unregisterPrompt(id)
        }
        if let timeoutEndpoint {
            try attempt?.check(for: timeoutEndpoint)
        }
        guard let answer else {
            throw SSHTunnelError.authenticationFailed(reason: .cancelled)
        }
        return answer.values
    }

    static func request(for challenge: KeyboardInteractiveChallenge, attempt: Int) -> SecretPromptRequest {
        SecretPromptRequest(
            title: attempt == 0
                ? String(localized: "SSH Verification Required")
                : String(localized: "SSH Verification Rejected"),
            message: message(for: challenge, attempt: attempt),
            fields: challenge.prompts.map { prompt in
                SecretPromptField(
                    caption: prompt.text.isEmpty ? String(localized: "Response") : prompt.text,
                    placeholder: "",
                    isSecure: prompt.isSecure
                )
            }
        )
    }

    private static func message(for challenge: KeyboardInteractiveChallenge, attempt: Int) -> String {
        if attempt > 0 {
            return String(localized: "The previous response wasn't accepted. Try again.")
        }
        if !challenge.instruction.isEmpty {
            return challenge.instruction
        }
        if !challenge.name.isEmpty {
            return challenge.name
        }
        return String(localized: "The SSH server is asking for additional verification.")
    }
}
