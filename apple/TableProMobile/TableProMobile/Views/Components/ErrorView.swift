import SwiftUI

// What an error offers, the likeliest way out first.
nonisolated enum ErrorRecoveryAction: Hashable {
    case retry
    case editConnection
    case openSettings

    static func actions(for error: AppError, canRetry: Bool, canEdit: Bool) -> [ErrorRecoveryAction] {
        let ordered: [ErrorRecoveryAction]
        if error.opensEditor {
            ordered = [.editConnection, .retry, .openSettings]
        } else if error.localNetwork == .blocked {
            ordered = [.openSettings, .editConnection, .retry]
        } else {
            ordered = [.retry, .editConnection, .openSettings]
        }
        return ordered.filter { action in
            switch action {
            case .retry: canRetry
            case .editConnection: canEdit
            case .openSettings: error.localNetwork != nil
            }
        }
    }
}

struct ErrorView: View {
    let error: AppError
    // What failed, where the error's own title does not say.
    var title: String?
    var onRetry: (() async -> Void)?
    var onEditConnection: (() -> Void)?

    private var actions: [ErrorRecoveryAction] {
        ErrorRecoveryAction.actions(for: error, canRetry: onRetry != nil, canEdit: onEditConnection != nil)
    }

    var body: some View {
        ContentUnavailableView {
            Label(title ?? error.title, systemImage: iconName)
        } description: {
            VStack(spacing: 8) {
                Text(verbatim: error.message)
                if let recovery = error.recovery {
                    Text(verbatim: recovery)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        } actions: {
            ForEach(actions, id: \.self) { action in
                if action == actions.first {
                    button(for: action)
                        .buttonStyle(.borderedProminent)
                } else {
                    button(for: action)
                        .buttonStyle(.bordered)
                }
            }
        }
    }

    @ViewBuilder
    private func button(for action: ErrorRecoveryAction) -> some View {
        switch action {
        case .retry:
            Button("Try Again") {
                Task { await onRetry?() }
            }
        case .editConnection:
            Button("Edit Connection") { onEditConnection?() }
        case .openSettings:
            OpenSettingsButton()
        }
    }

    private var iconName: String {
        switch error.category {
        case .network: return "wifi.exclamationmark"
        case .auth: return "lock.trianglebadge.exclamationmark"
        case .permission: return "hand.raised"
        case .config: return "gear.badge.xmark"
        case .query: return "exclamationmark.triangle"
        case .ssh: return "terminal"
        case .system: return "xmark.circle"
        }
    }
}
