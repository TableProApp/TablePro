import AppKit
import Foundation

/// How long an Allow lasts, so the prompt can say so rather than guess.
enum MCPApprovalMemory: Sendable, Equatable {
    case thisRequestOnly
    case untilRevoked
}

struct MCPApprovalRequest: Sendable {
    let connectionName: String
    let databaseType: String
    let clientLabel: String?
    let memory: MCPApprovalMemory
}

protocol MCPApprovalPresenting: Sendable {
    func requestApproval(_ request: MCPApprovalRequest) async -> Bool
}

// The native prompt, and the only one: a client that could answer this question in its own interface could also answer
// it without asking anyone. An approval: Return allows nothing and Don't Allow takes Escape (HIG Alerts: no default
// button for an alert people must read). It carries no deadline: whoever sent the request owns its timeout, as the MCP
// lifecycle says, and an answer is recorded whenever it arrives.
struct MCPApprovalAlertPresenter: MCPApprovalPresenting {
    func requestApproval(_ request: MCPApprovalRequest) async -> Bool {
        await Self.ask(request)
    }

    @MainActor
    private static func ask(_ request: MCPApprovalRequest) async -> Bool {
        let alert = makeAlert(for: request)
        let response = await AlertHelper.presentRequest(alert)
        return kind.role(for: response) == .answer(0)
    }

    static let kind = AlertKind.approval(allow: String(localized: "Allow"), decline: String(localized: "Don’t Allow"))

    @MainActor
    static func makeAlert(for request: MCPApprovalRequest) -> NSAlert {
        AlertHelper.makeAlert(AlertContent(title: title(for: request), message: message(for: request), kind: kind))
    }

    static let maximumClientLabelLength = 80

    // A paired client names itself, at any length, and the connection it wants comes after that name, so the name is
    // cut short enough for the connection to stay on screen.
    static func title(for request: MCPApprovalRequest) -> String {
        let connection = LoadableExtensionPrompt.singleLine(request.connectionName)
        guard let label = request.clientLabel.map(Self.bounded) else {
            return String(format: String(localized: "Allow an MCP Client to Access “%@”?"), connection)
        }
        return String(format: String(localized: "Allow “%1$@” to Access “%2$@”?"), label, connection)
    }

    static func message(for request: MCPApprovalRequest) -> String {
        let database = String(format: String(localized: "“%1$@” is a %2$@ database."), LoadableExtensionPrompt.singleLine(request.connectionName), request.databaseType)
        return database + " " + consequence(of: request.memory)
    }

    private static func bounded(_ label: String) -> String {
        let line = LoadableExtensionPrompt.singleLine(label)
        guard line.count > maximumClientLabelLength else { return line }
        return String(line.prefix(maximumClientLabelLength)) + "…"
    }

    private static func consequence(of memory: MCPApprovalMemory) -> String {
        switch memory {
        case .thisRequestOnly:
            return String(localized: "Allowing covers this request only.")
        case .untilRevoked:
            return String(localized: "Allowing is remembered for this client until you revoke it in Settings.")
        }
    }
}
