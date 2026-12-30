//
//  PasswordPromptHelper.swift
//  TablePro
//

import AppKit

internal struct PasswordPromptAnswer: Equatable, Sendable {
    let password: String
    let remember: Bool
}

// The connect-time password or token: an alert sheet with a secure field and, for a connection in the library,
// macOS's own Remember in Keychain. A refused password comes back to the same prompt.
internal enum PasswordPromptHelper {
    static func request(
        connectionName: String,
        user: String? = nil,
        host: String? = nil,
        kind: ConnectionPasswordKind,
        refused: Bool = false,
        offersRemember: Bool = false
    ) -> SecretPromptRequest {
        var message = ""
        if refused {
            message = kind.refusedMessage
        } else if kind == .password, let user, !user.isEmpty, let host, !host.isEmpty {
            message = String(format: String(localized: "Signing in as “%1$@” on “%2$@”."), user, host)
        }
        return SecretPromptRequest(
            title: kind.promptTitle(connectionName: connectionName),
            message: message,
            fields: [SecretPromptField(
                caption: nil,
                placeholder: kind.title,
                isSecure: true
            )],
            rememberTitle: offersRemember ? String(localized: "Remember in Keychain") : nil
        )
    }

    static func fileKeyRequest(connectionName: String, refusal: String, offersRemember: Bool) -> SecretPromptRequest {
        SecretPromptRequest(
            title: String(format: String(localized: "Enter the Encryption Key for “%@”"), connectionName),
            message: refusal,
            fields: [SecretPromptField(caption: nil, placeholder: String(localized: "Encryption Key"), isSecure: true)],
            rememberTitle: offersRemember ? String(localized: "Remember in Keychain") : nil
        )
    }

    @MainActor
    static func ask(_ request: SecretPromptRequest, window: NSWindow?) async -> PasswordPromptAnswer? {
        guard let answer = await SecretPromptAlert(request).ask(in: window) else { return nil }
        return PasswordPromptAnswer(password: answer.values.first ?? "", remember: answer.remember)
    }

    @MainActor
    static func prompt(
        connectionName: String,
        kind: ConnectionPasswordKind = .password,
        window: NSWindow? = nil
    ) async -> String? {
        await ask(request(connectionName: connectionName, kind: kind), window: window)?.password
    }
}
