//
//  PreConnectScriptPrompt.swift
//  TablePro
//

import AppKit
import Foundation

@MainActor
internal struct PreConnectScriptPrompt: PreConnectScriptAsking {
    internal func ask(connectionName: String, script: String, postDisconnectScript: String?) async -> ConsentAnswer {
        await AlertHelper.askConsent(
            title: String(
                format: String(localized: "Run a Script Before Connecting to “%@”?"),
                LoadableExtensionPrompt.singleLine(connectionName)
            ),
            message: Self.message(connectionName: connectionName, hasPostDisconnectScript: postDisconnectScript != nil),
            confirmButton: String(localized: "Run Script"),
            code: Self.code(script: script, postDisconnectScript: postDisconnectScript),
            window: NSApp.keyWindow
        )
    }

    // The name arrived with the connection, so it may not add lines of its own to the prompt.
    internal static func message(connectionName: String, hasPostDisconnectScript: Bool) -> String {
        let name = LoadableExtensionPrompt.singleLine(connectionName)
        let intro = hasPostDisconnectScript
            ? String(
                format: String(localized: "Connection “%@” runs the first script below before connecting, and the second after this session ends."),
                name
            )
            : String(format: String(localized: "Connection “%@” runs the script below before connecting."), name)
        let warning = String(localized: "A script runs on this Mac with your permissions. Run it only if you trust it.")
        return [intro, warning].joined(separator: "\n\n")
    }

    internal static func code(script: String, postDisconnectScript: String?) -> [ConsentCode] {
        guard let postDisconnectScript else { return [ConsentCode(caption: nil, code: script)] }
        return [
            ConsentCode(caption: String(localized: "Before connecting"), code: script),
            ConsentCode(caption: String(localized: "After this session ends"), code: postDisconnectScript),
        ]
    }
}
