//
//  AIAccessPrompt.swift
//  TablePro
//

import Foundation

// The question before a connection's data first leaves the Mac: it names the connection and the provider and says
// what goes (HIG Generative AI). "Don't ask again" is the alert's own suppression box and writes the connection's AI
// Policy, which syncs and which MCP clients follow too, so the message says so.
enum AIAccessPrompt {
    static let requestId = "ai-access"

    static func content(connectionName: String, providerName: String?) -> AlertContent {
        let title = if let providerName, !providerName.isEmpty {
            String(format: String(localized: "Send Data from “%1$@” to “%2$@”?"), connectionName, providerName)
        } else {
            String(format: String(localized: "Send Data from “%@” to the AI Provider?"), connectionName)
        }
        return AlertContent(
            title: title,
            message: String(localized: """
                Each message can include this connection’s schema, the current query and its results, and the rows of \
                queries you approve. Not asking again sets the connection’s AI Policy, which syncs to your other Macs \
                and which MCP clients follow too.
                """),
            kind: .approval(allow: String(localized: "Allow"), decline: String(localized: "Don't Allow")),
            suppression: String(localized: "Don't ask again for this connection")
        )
    }

    enum Answer: Equatable {
        case allow(remember: Bool)
        case deny(remember: Bool)
    }

    // A withdrawn alert, as when the window closes under it, answers nothing for good.
    static func answer(to result: AlertResult) -> Answer {
        if result.answer == 0 { return .allow(remember: result.suppressed) }
        return .deny(remember: result.suppressed && !result.withdrawn)
    }
}
