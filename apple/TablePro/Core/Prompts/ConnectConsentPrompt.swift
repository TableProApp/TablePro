//
//  ConnectConsentPrompt.swift
//  TablePro
//

import Foundation

internal struct ConnectConsentItem: Equatable, Identifiable {
    let kind: ConnectConsentKind
    let title: String
    // The words the item's own question uses, warning included.
    let message: String
    let code: [ConsentCode]

    var id: ConnectConsentKind { kind }
}

// What the one consent sheet says. Text that arrived with the connection is on one line, with hidden characters shown.
@MainActor
internal enum ConnectConsentPrompt {
    internal static let maximumNameLength = 60

    internal static func title(for request: ConnectConsentRequest) -> String {
        let whole = request.connection.name
        // A cut name says so, or it could pass for another connection's.
        let shown = whole.count > maximumNameLength ? String(whole.prefix(maximumNameLength)) + "…" : whole
        let name = LoadableExtensionPrompt.singleLine(shown)
        return String(format: String(localized: "Allow “%@” to Connect?"), RevealedText(name).plainText)
    }

    // The count stays above the list, so an item scrolled out of sight is still announced.
    internal static func lead(for request: ConnectConsentRequest) -> String {
        String(
            format: String(localized: "This connection asks for %lld permissions before it connects. Allow them only if you trust it."),
            request.kinds.count
        )
    }

    internal static func items(for request: ConnectConsentRequest) -> [ConnectConsentItem] {
        var items: [ConnectConsentItem] = []
        if let question = request.localCredential?.question {
            items.append(item(
                .localCredential,
                title: question.signsIn
                    ? String(localized: "Sign In with Credentials from This Mac")
                    : String(localized: "Open a Database File on This Mac"),
                message: LocalCredentialPrompt.message(for: question)
            ))
        }
        if let question = request.envVars {
            items.append(item(
                .envVarReferences,
                title: String(localized: "Send Environment Variables"),
                message: EnvVarReferencePrompt.message(for: question)
            ))
        }
        if let script = request.script {
            items.append(item(
                .preConnectScript,
                title: script.postDisconnectScript == nil ? String(localized: "Run a Script") : String(localized: "Run Two Scripts"),
                message: PreConnectScriptPrompt.message(
                    connectionName: request.connection.name,
                    hasPostDisconnectScript: script.postDisconnectScript != nil
                ),
                code: PreConnectScriptPrompt.code(script: script.script, postDisconnectScript: script.postDisconnectScript)
            ))
        }
        if !request.extensions.isEmpty {
            items.append(item(
                .extensions,
                title: String(localized: "Load SQLite Extensions"),
                message: LoadableExtensionPrompt.message(for: request.connection, pending: request.extensions),
                code: [ConsentCode(caption: nil, code: LoadableExtensionPrompt.files(request.extensions).joined(separator: "\n"))]
            ))
        }
        return items
    }

    private static func item(
        _ kind: ConnectConsentKind,
        title: String,
        message: String,
        code: [ConsentCode] = []
    ) -> ConnectConsentItem {
        ConnectConsentItem(kind: kind, title: title, message: RevealedText(message).plainText, code: code)
    }
}
