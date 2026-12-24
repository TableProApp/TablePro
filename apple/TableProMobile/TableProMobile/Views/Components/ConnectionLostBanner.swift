import SwiftUI
import TableProConnectionLibrary

// Sits over a screen whose session is gone: what happened, and the way back. The screen keeps what it showed.
struct ConnectionLostBanner: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    let coordinator: ConnectionCoordinator
    let error: AppError
    let onEditConnection: (() -> Void)?

    private var presentation: ConnectionStatusPresentation {
        ConnectionStatusPresentation(coordinator.displayStatus)
    }

    private var reason: String {
        [error.message, error.recovery].compactMap { $0 }.joined(separator: " ")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            summary
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { actions }
                VStack(alignment: .leading, spacing: 8) { actions }
            }
            .buttonStyle(.bordered)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        // Twice the usual size, as far as text has to grow: larger, the banner leaves a phone no row to read.
        .dynamicTypeSize(...DynamicTypeSize.accessibility3)
    }

    private var summary: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                if presentation.isBusy {
                    ProgressView()
                        .controlSize(.small)
                } else if let symbol = presentation.symbol?.systemName {
                    Image(systemName: symbol)
                        .foregroundStyle(presentation.tint.color)
                }
                Text(verbatim: presentation.label)
                    .font(.subheadline.weight(.semibold))
            }
            // Bounded, so the largest text leaves room for the rows under it; VoiceOver reads all of it.
            Text(verbatim: reason)
                .font(.footnote)
                .foregroundStyle(.secondary)
                .lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 4)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: presentation.label))
        .accessibilityValue(Text(verbatim: reason))
    }

    @ViewBuilder
    private var actions: some View {
        if presentation.isBusy {
            Button(String(localized: "Cancel"), role: .cancel) { coordinator.cancelConnect() }
        } else {
            Button(String(localized: "Reconnect")) {
                Task { await coordinator.reconnect() }
            }
            if let onEditConnection {
                Button("Edit Connection…", action: onEditConnection)
            }
            if error.localNetwork != nil {
                OpenSettingsButton()
            }
        }
    }
}
