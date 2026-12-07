import Foundation

// A step that fixes or works around a failure. Each app words and performs it.
public enum RecoveryAction: Hashable, Sendable {
    case retry
    case editConnection
    case installPlugin
    case openPluginSettings(pluginId: String?)
    case openLocalNetworkSettings
    case showInFinder(URL)
}

// A failure as people read it: what went wrong, what to do next, and the raw codes kept apart under Details.
public struct ErrorPresentation: Equatable, Sendable {
    public let title: String
    public let message: String
    public let recoverySuggestion: String?
    public let details: String?
    public let actions: [RecoveryAction]

    public init(
        title: String,
        message: String,
        recoverySuggestion: String? = nil,
        details: String? = nil,
        actions: [RecoveryAction] = []
    ) {
        self.title = title
        self.message = message
        self.recoverySuggestion = Self.meaningful(recoverySuggestion, besides: [message])
        self.details = Self.meaningful(details, besides: [message, recoverySuggestion])
        var seen = Set<RecoveryAction>()
        self.actions = actions.filter { seen.insert($0).inserted }
    }

    public var primaryAction: RecoveryAction? {
        actions.first
    }

    public var secondaryActions: [RecoveryAction] {
        Array(actions.dropFirst())
    }

    public var offersDetails: Bool {
        details != nil
    }

    // The error's own fix stays first, since retrying before it fails the same way.
    public func offeringRetry() -> ErrorPresentation {
        ErrorPresentation(
            title: title,
            message: message,
            recoverySuggestion: recoverySuggestion,
            details: details,
            actions: actions + [.retry]
        )
    }

    public func retitled(_ title: String) -> ErrorPresentation {
        ErrorPresentation(
            title: title,
            message: message,
            recoverySuggestion: recoverySuggestion,
            details: details,
            actions: actions
        )
    }

    private static func meaningful(_ text: String?, besides shown: [String?]) -> String? {
        guard let trimmed = text?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        let repeated = shown.contains { $0?.trimmingCharacters(in: .whitespacesAndNewlines) == trimmed }
        return repeated ? nil : text
    }
}
