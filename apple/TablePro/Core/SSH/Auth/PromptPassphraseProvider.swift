//
//  PromptPassphraseProvider.swift
//  TablePro
//

import AppKit
import Foundation

internal struct PassphrasePromptResult: Sendable {
    let passphrase: String
    let saveToKeychain: Bool
}

// Remember in Keychain starts on, matching `ssh-add --apple-use-keychain`.
internal final class PromptPassphraseProvider: @unchecked Sendable {
    private let keyPath: String
    private let attempt: SSHConnectionAttempt?
    private let timeoutEndpoint: ConnectionTimeoutEndpoint?
    private let present: @MainActor @Sendable (SecretPromptRequest, @escaping @MainActor (SecretPromptAlert) -> Void) async -> SecretPromptAnswer?

    init(
        keyPath: String,
        attempt: SSHConnectionAttempt? = nil,
        timeoutEndpoint: ConnectionTimeoutEndpoint? = nil,
        present: @escaping @MainActor @Sendable (SecretPromptRequest, @escaping @MainActor (SecretPromptAlert) -> Void) async -> SecretPromptAnswer?
            = PromptPassphraseProvider.askOnConnectionWindow
    ) {
        self.keyPath = keyPath
        self.attempt = attempt
        self.timeoutEndpoint = timeoutEndpoint
        self.present = present
    }

    var request: SecretPromptRequest {
        SecretPromptRequest(
            title: String(
                format: String(localized: "Enter the Passphrase for “%@”"),
                (keyPath as NSString).lastPathComponent
            ),
            message: String(localized: "This SSH key is locked with a passphrase."),
            fields: [SecretPromptField(caption: nil, placeholder: String(localized: "Passphrase"), isSecure: true)],
            rememberTitle: String(localized: "Remember in Keychain"),
            remembersByDefault: true
        )
    }

    // Called on the SSH worker; never hops to the main thread synchronously.
    func providePassphrase() throws -> PassphrasePromptResult? {
        let answer = try SSHSecretQuestion.ask(request, attempt: attempt, timeoutEndpoint: timeoutEndpoint, present: present)
        guard let answer, let passphrase = answer.values.first, !passphrase.isEmpty else { return nil }
        return PassphrasePromptResult(passphrase: passphrase, saveToKeychain: answer.remember)
    }

    @MainActor
    static func askOnConnectionWindow(
        _ request: SecretPromptRequest,
        onShow: @escaping @MainActor (SecretPromptAlert) -> Void
    ) async -> SecretPromptAnswer? {
        let prompt = SecretPromptAlert(request)
        onShow(prompt)
        return await prompt.ask(in: nil)
    }
}

// One SSH secret asked from the worker or the main thread. The prompt is registered with the connect timeout before it
// can be answered, and one the attempt already gave up on goes away as a Cancel, so no prompt outlives its connect.
internal enum SSHSecretQuestion {
    static func ask(
        _ request: SecretPromptRequest,
        attempt: SSHConnectionAttempt?,
        timeoutEndpoint: ConnectionTimeoutEndpoint?,
        present: @escaping @MainActor @Sendable (SecretPromptRequest, @escaping @MainActor (SecretPromptAlert) -> Void) async -> SecretPromptAnswer?
    ) throws -> SecretPromptAnswer? {
        let registration = PromptRegistration()
        let register: @MainActor @Sendable (SecretPromptAlert) -> Void = { prompt in
            guard let timeoutEndpoint, let attempt else { return }
            do {
                registration.id = try attempt.registerPrompt(for: timeoutEndpoint) { prompt.withdraw() }
            } catch {
                prompt.withdraw()
            }
        }
        // No worker to wait on: a caller already on the main thread gets the app-modal form.
        let answer = Thread.isMainThread
            ? MainActor.assumeIsolated {
                let prompt = SecretPromptAlert(request)
                register(prompt)
                return prompt.askModally()
            }
            : MainActorQuestion.ask { await present(request, register) }
        if let id = registration.id {
            attempt?.unregisterPrompt(id)
        }
        if let timeoutEndpoint {
            try attempt?.check(for: timeoutEndpoint)
        }
        return answer
    }
}

// The id of a prompt registered for the connect timeout, set on the main actor and read on the worker after it.
internal final class PromptRegistration: @unchecked Sendable {
    private let lock = NSLock()
    private var storedId: UUID?

    var id: UUID? {
        get { lock.withLock { storedId } }
        set { lock.withLock { storedId = newValue } }
    }
}
