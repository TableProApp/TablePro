//
//  SSHPromptSheetTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProSSHTransport
import Testing

// The SSH worker asks on its own thread and waits there while the question runs on the main actor, so a sheet on the
// connection window can answer it. A synchronous hop to the main thread held it while the sheet needed its run loop.
@MainActor
struct SSHPromptSheetTests {
    private func onWorker<T: Sendable>(_ body: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { continuation in
            DispatchQueue.global().async { continuation.resume(returning: body()) }
        }
    }

    @Test("A passphrase asked from the SSH worker is answered on the main actor while the worker waits")
    func passphraseFromTheWorker() async throws {
        let provider = PromptPassphraseProvider(keyPath: "/Users/me/.ssh/id_ed25519") { request, _ in
            // The main actor keeps running while the worker waits: this await would never resume under a main-thread sync.
            await Task.yield()
            #expect(request.title == "Enter the Passphrase for “id_ed25519”")
            #expect(request.rememberTitle != nil)
            #expect(request.remembersByDefault)
            return SecretPromptAnswer(values: ["s3cret"], remember: false)
        }
        let result = await onWorker { Result { try provider.providePassphrase() } }
        let answer = try #require(try result.get())
        #expect(answer.passphrase == "s3cret")
        #expect(answer.saveToKeychain == false)
    }

    @Test("Cancel on the passphrase sheet reads as no passphrase")
    func passphraseCancelled() async throws {
        let provider = PromptPassphraseProvider(keyPath: "/Users/me/.ssh/id_rsa") { _, _ in nil }
        let result = await onWorker { Result { try provider.providePassphrase() } }
        #expect(try result.get() == nil)
    }

    @Test("A prompt the connect gave up on before it showed never shows")
    func withdrawnBeforeShowing() async {
        let prompt = SecretPromptAlert(SecretPromptRequest(title: "Title", message: "Message", fields: []))
        prompt.withdraw()
        #expect(await prompt.ask(in: nil) == nil)
        #expect(prompt.askModally() == nil)
    }

    @Test("Keyboard-interactive answers come back in the server's prompt order, masked per echo")
    func keyboardInteractiveFromTheWorker() async throws {
        let challenge = KeyboardInteractiveChallenge(
            name: "",
            instruction: "Two-factor",
            prompts: [
                KeyboardInteractivePrompt(text: "Password:", echo: false),
                KeyboardInteractivePrompt(text: "Code:", echo: true),
            ]
        )
        let provider = PromptKeyboardInteractiveProvider { request, _ in
            await Task.yield()
            #expect(request.fields.map(\.isSecure) == [true, false])
            #expect(request.fields.map(\.caption) == ["Password:", "Code:"])
            return SecretPromptAnswer(values: ["pw", "123456"], remember: false)
        }
        let responses = await onWorker { try? provider.provideResponses(for: challenge, attempt: 0) }
        #expect(responses == ["pw", "123456"])
    }

    @Test("A refused keyboard-interactive answer asks again with the retry title")
    func retryTitle() {
        let challenge = KeyboardInteractiveChallenge(name: "", instruction: "", prompts: [KeyboardInteractivePrompt(text: "", echo: false)])
        #expect(PromptKeyboardInteractiveProvider.request(for: challenge, attempt: 0).title == "SSH Verification Required")
        let retry = PromptKeyboardInteractiveProvider.request(for: challenge, attempt: 1)
        #expect(retry.title == "SSH Verification Rejected")
        #expect(retry.message == "The previous response wasn't accepted. Try again.")
    }

    @Test("The connect-time password prompt offers Remember only where it can store it, and says a refusal in place")
    func passwordPromptShape() {
        let first = PasswordPromptHelper.request(connectionName: "Shop", user: "shop_owner", host: "127.0.0.1", isAPIToken: false, offersRemember: true)
        #expect(first.title == "Enter the Password for “Shop”")
        #expect(first.message == "Signing in as “shop_owner” on “127.0.0.1”.")
        #expect(first.rememberTitle == "Remember in Keychain")
        #expect(first.fields.map(\.isSecure) == [true])

        let refused = PasswordPromptHelper.request(connectionName: "Shop", isAPIToken: false, refused: true)
        #expect(refused.message == "The password wasn’t accepted. Try again.")
        #expect(refused.rememberTitle == nil)
    }
}
