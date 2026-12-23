import SwiftUI
import TableProConnectionLibrary

extension View {
    // Of the status, only what is in progress or wrong shows: a redial, a database or schema switch, or a session that
    // is gone, which gets a banner with the way back. `location` shows the rest of the time, on a screen whose title
    // does not say where it is. Pass `onEditConnection` where the connection's form can open over the screen.
    @ViewBuilder
    func connectionStatusToolbar(
        for coordinator: ConnectionCoordinator?,
        isEnabled: Bool = true,
        location: String? = nil,
        onEditConnection: (() -> Void)? = nil
    ) -> some View {
        if let coordinator {
            modifier(ConnectionStatusToolbar(
                coordinator: coordinator,
                isEnabled: isEnabled,
                location: location,
                onEditConnection: onEditConnection
            ))
        } else {
            self
        }
    }
}

private struct ConnectionStatusToolbar: ViewModifier {
    let coordinator: ConnectionCoordinator
    let isEnabled: Bool
    let location: String?
    let onEditConnection: (() -> Void)?

    // The banner names a lost session's own redial.
    private var progressTitle: String? {
        guard isEnabled else { return nil }
        if let target = coordinator.switchTarget {
            return String(format: String(localized: "Switching to %@…"), target)
        }
        let presentation = ConnectionStatusPresentation(coordinator.displayStatus)
        return presentation.isBusy && !coordinator.isLost ? presentation.title : nil
    }

    // Failed is reached only under an unsaved edit, which keeps its screen up.
    private var outage: AppError? {
        guard isEnabled else { return nil }
        switch coordinator.phase {
        case .lost(let error), .failed(let error): return error
        case .notConnected, .connecting, .connected: return nil
        }
    }

    func body(content: Content) -> some View {
        progressItem(content)
            .topSafeAreaBar {
                if let outage {
                    ConnectionLostBanner(coordinator: coordinator, error: outage, onEditConnection: onEditConnection)
                }
            }
            // From iOS 26 the state goes under the title, as Mail's does; the bottom toolbar sits under the floating tab bar.
            .navigationLocation(location, status: progressTitle)
    }

    @ViewBuilder
    private func progressItem(_ content: Content) -> some View {
        if #available(iOS 26.0, *) {
            content
        } else {
            content.toolbar {
                if let progressTitle {
                    ToolbarItem(placement: .status) {
                        HStack(spacing: 6) {
                            ProgressView()
                                .controlSize(.small)
                            Text(progressTitle)
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel(Text(progressTitle))
                    }
                }
            }
        }
    }
}
