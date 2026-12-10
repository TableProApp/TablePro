//
//  AIChatFailureRow.swift
//  TablePro
//

import SwiftUI

enum AIChatErrorFix: Equatable {
    case openSettings
    case editConnectionPolicy
}

// What went wrong, in the provider's words, under the message it happened to, with the next step as a button (HIG
// Generative AI: "describe what happened in plain language and offer a clear next step").
struct AIChatFailure {
    enum Action: Equatable {
        case tryAgain
        case sendToProvider(String)
        case openSettings
        case editConnection
    }

    let message: String
    let actions: [Action]

    @MainActor
    init?(viewModel: AIChatViewModel) {
        guard let message = viewModel.errorMessage else { return nil }
        self.init(
            message: message,
            canRetry: viewModel.lastMessageFailed && viewModel.canRetryLastFailure,
            refusedOnDeviceFallback: viewModel.onDeviceRefusal != nil ? viewModel.fallbackProviderName : nil,
            fix: viewModel.errorFix
        )
    }

    init(message: String, canRetry: Bool, refusedOnDeviceFallback: String?, fix: AIChatErrorFix?) {
        self.message = message
        var actions: [Action] = []
        if let provider = refusedOnDeviceFallback {
            actions.append(.sendToProvider(provider))
        }
        switch fix {
        case .openSettings: actions.append(.openSettings)
        case .editConnectionPolicy: actions.append(.editConnection)
        case nil: break
        }
        if canRetry {
            actions.append(.tryAgain)
        }
        self.actions = actions
    }
}

struct AIChatFailureRow: View {
    let failure: AIChatFailure

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Label {
                VStack(alignment: .leading, spacing: 2) {
                    Text(String(localized: "The Assistant Couldn’t Answer"))
                        .fontWeight(.medium)
                    Text(failure.message)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("chat-failure-message")
                }
            } icon: {
                Image(systemName: "exclamationmark.triangle")
                    .symbolRenderingMode(.hierarchical)
            }
            HStack(spacing: 8) {
                Spacer(minLength: 0)
                Actions(failure: failure)
            }
            .controlSize(.small)
        }
        .font(.callout)
        .padding(.horizontal, 8)
        .accessibilityElement(children: .contain)
    }

    // Dismiss, then the fixes, the last one prominent and trailing.
    struct Actions: View {
        let failure: AIChatFailure

        @EnvironmentObject private var viewModel: AIChatViewModel

        var body: some View {
            Button(String(localized: "Dismiss")) { viewModel.clearError() }
                .secondaryActionStyle()
            ForEach(Array(failure.actions.enumerated()), id: \.offset) { index, action in
                button(for: action, isLast: index == failure.actions.count - 1)
            }
        }

        @ViewBuilder
        private func button(for action: AIChatFailure.Action, isLast: Bool) -> some View {
            let button = Button(title(for: action)) { perform(action) }
            if isLast {
                button.primaryActionStyle()
            } else {
                button.secondaryActionStyle()
            }
        }

        private func title(for action: AIChatFailure.Action) -> String {
            switch action {
            case .tryAgain: String(localized: "Try Again")
            case .sendToProvider(let provider): String(format: String(localized: "Send to %@"), provider)
            case .openSettings: String(localized: "Open Settings")
            case .editConnection: String(localized: "Edit Connection…")
            }
        }

        private func perform(_ action: AIChatFailure.Action) {
            switch action {
            case .tryAgain:
                viewModel.retry()
            case .sendToProvider:
                viewModel.sendRefusedTurnToProvider()
            case .openSettings:
                WindowOpener.shared.openSettings(tab: .ai)
            case .editConnection:
                guard let connectionId = viewModel.connection?.id else { return }
                WindowOpener.shared.openConnectionForm(editing: connectionId, facet: .named(.aiAndMCP))
            }
        }
    }
}
