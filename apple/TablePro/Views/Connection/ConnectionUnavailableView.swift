//
//  ConnectionUnavailableView.swift
//  TablePro
//

import SwiftUI

internal struct ConnectionUnavailableView: View {
    internal let connection: DatabaseConnection
    internal let reason: ConnectionUnavailableReason
    internal let canEditConnection: Bool
    @ObservedObject internal var activity: ConnectionPaneActivity
    internal let onPrimaryAction: () -> Void
    internal let onRetry: () -> Void
    internal let onShowConnections: () -> Void
    @ObservedObject internal var shell: ServerShell
    // Nil where the connection has no SSH server to open one on.
    internal var onOpenSSHShell: (() -> Void)?

    @ObservedObject private var modules = AppModuleSettings.shared
    @State private var showsDetails = false

    internal var body: some View {
        if let work = activity.work {
            ConnectionPaneActivityView(work: work, activity: activity)
        } else if shell.isShown {
            ServerShellPane(
                shell: shell,
                headline: headline,
                severity: Self.offersSSHShell(for: reason) ? .error : .info,
                recovery: recoveryActions
            )
        } else {
            reasonPane
                .task(id: reason) { loadDownloadSizeIfNeeded() }
        }
    }

    // The pane's own buttons, over the shell. What was wrong may be fixed on the server, so Try Again stays.
    private var recoveryActions: [PaneAction] {
        var actions = [PaneAction(
            Self.primaryActionTitle(for: reason, canEditConnection: canEditConnection),
            identifier: "connection-unavailable-primary"
        ) { onPrimaryAction() }]
        if Self.offersRetry(for: reason, canEditConnection: canEditConnection) {
            actions.append(PaneAction(
                Self.retryTitle(for: reason), identifier: "connection-unavailable-retry"
            ) { onRetry() })
        }
        return actions
    }

    private func loadDownloadSizeIfNeeded() {
        guard case .actionRequired(_, .installPlugin) = reason else { return }
        activity.loadDownloadSize(for: connection.type)
    }

    private var reasonPane: some View {
        StatePaneLayout {
            Label {
                Text(headline)
            } icon: {
                icon
            }
        } description: {
            VStack(spacing: 8) {
                ConnectionEndpointLabel(connection: connection)
                ForEach(Array((detailLines + extraLines).enumerated()), id: \.offset) { _, line in
                    RevealedTextView(line)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .textSelection(.enabled)
                }
            }
            .frame(maxWidth: 420)
        } actions: {
            VStack(spacing: 14) {
                // The system view's action column is about 360pt wide on macOS 27, narrower than three buttons.
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 12) {
                        secondaryButtons
                        primaryButton
                    }
                    VStack(spacing: 8) {
                        primaryButton
                        secondaryButtons
                    }
                }
                .heroControlSize()

                if let copyableDetails {
                    ConnectionFailureDetails(text: copyableDetails, isExpanded: $showsDetails)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // The download size, once the download's headers give it.
    private var extraLines: [String] {
        guard case .actionRequired(_, .installPlugin) = reason,
              let line = ConnectionPaneActivity.sizeLine(activity.downloadSize) else { return [] }
        return [line]
    }

    private var primaryButton: some View {
        Button(action: onPrimaryAction) {
            Text(Self.primaryActionTitle(for: reason, canEditConnection: canEditConnection))
                .frame(minWidth: 80)
        }
        .primaryActionStyle()
        .keyboardShortcut(.defaultAction)
        .accessibilityIdentifier("connection-unavailable-primary")
    }

    // A Settings fix leaves the connect to the user, so Try Again stays beside it.
    @ViewBuilder
    private var secondaryButtons: some View {
        if Self.offersRetry(for: reason, canEditConnection: canEditConnection) {
            Button(action: onRetry) {
                Text(Self.retryTitle(for: reason))
            }
            .secondaryActionStyle()
            .accessibilityIdentifier("connection-unavailable-retry")
        }

        if Self.offersSSHShell(for: reason), modules.isEnabled(.terminal), let onOpenSSHShell {
            Button(action: onOpenSSHShell) {
                Text(TerminalSSHShellLauncher.title)
            }
            .secondaryActionStyle()
            .help(String(localized: "Open a shell on the connection's SSH server, whatever its database does"))
            .accessibilityIdentifier("connection-unavailable-ssh-shell")
        }

        Button(action: onShowConnections) {
            Text(String(localized: "Show Connections"))
        }
        .secondaryActionStyle()
        .help(String(localized: "Open the Welcome window with every saved connection"))
        .accessibilityIdentifier("connection-unavailable-show-connections")
    }

    // An engine's own artwork is a bitmap that fills whatever the system view offers it, so it gets the symbol's size.
    @ViewBuilder
    private var icon: some View {
        if let symbol = Self.symbolName(for: reason) {
            Image(systemName: symbol)
                .symbolRenderingMode(.hierarchical)
        } else {
            ConnectionTypeIcon(type: connection.type, iconName: connection.iconName)
                .frame(width: 44, height: 44)
        }
    }

    // The outline forms of the marks the rail, Welcome and the switcher draw for the same state.
    internal static func symbolName(for reason: ConnectionUnavailableReason) -> String? {
        switch reason {
        case .notConnected, .cancelled:
            return nil
        case .disconnected:
            return "bolt.slash"
        case .disconnectedByUser:
            if #available(macOS 14.0, *) { return "cable.connector.slash" }
            return "bolt.horizontal.circle"
        case .declined(let kind):
            return kind.symbolName
        case .failed:
            return "exclamationmark.triangle"
        case .actionRequired(_, let action):
            return action.symbolName
        }
    }

    private var headline: String {
        Self.headline(for: reason, connectionName: connection.name)
    }

    private var detailLines: [String] {
        guard let failureInfo = Self.failureInfo(for: reason) else {
            if case .disconnected = reason { return [String(localized: "The connection was closed.")] }
            if case .declined(let kind) = reason { return [kind.explanation] }
            return []
        }
        return failureInfo.lines
    }

    private var copyableDetails: String? {
        Self.copyableDetails(for: reason, connection: connection)
    }

    private static func failureInfo(for reason: ConnectionUnavailableReason) -> ConnectionFailureInfo? {
        switch reason {
        case .notConnected, .cancelled, .declined, .disconnectedByUser:
            return nil
        case .disconnected(let info):
            return info
        case .failed(let info), .actionRequired(let info, _):
            return info
        }
    }

    // The driver's words go verbatim, with enough context to name the connection in a bug report.
    internal static func copyableDetails(for reason: ConnectionUnavailableReason, connection: DatabaseConnection) -> String? {
        guard let failureInfo = failureInfo(for: reason) else { return nil }
        let headline = headline(for: reason, connectionName: connection.name)
        return ([headline, connection.connectionSubtitle] + failureInfo.lines + [failureInfo.details ?? ""])
            .filter { !$0.isEmpty }
            .joined(separator: "\n")
    }

    internal static func headline(for reason: ConnectionUnavailableReason, connectionName: String) -> String {
        switch reason {
        case .notConnected, .cancelled:
            return String(format: String(localized: "Not connected to %@"), connectionName)
        case .disconnected:
            return String(format: String(localized: "Lost connection to %@"), connectionName)
        case .disconnectedByUser:
            return String(format: String(localized: "Disconnected from %@"), connectionName)
        case .declined(let kind):
            return kind.headline
        case .failed(let info), .actionRequired(let info, _):
            return info.title ?? String(format: String(localized: "Could not connect to %@"), connectionName)
        }
    }

    internal static func primaryActionTitle(for reason: ConnectionUnavailableReason, canEditConnection: Bool = true) -> String {
        switch reason {
        case .notConnected, .cancelled:
            return String(localized: "Connect")
        case .declined:
            return canEditConnection ? String(localized: "Review in Connection Settings…") : String(localized: "Connect")
        case .disconnected, .disconnectedByUser:
            return String(localized: "Reconnect")
        case .failed:
            return String(localized: "Try Again")
        case .actionRequired(_, let action):
            return action.title
        }
    }

    internal static func offersRetry(for reason: ConnectionUnavailableReason, canEditConnection: Bool = true) -> Bool {
        switch reason {
        case .declined:
            return canEditConnection
        case .actionRequired(_, let action):
            return action.offersRetry
        default:
            return false
        }
    }

    // Where the database or its server is what failed. A connection that was never dialed, or that the user ended, offers
    // the shell from the menu alone.
    internal static func offersSSHShell(for reason: ConnectionUnavailableReason) -> Bool {
        switch reason {
        case .failed, .disconnected:
            return true
        case .actionRequired(_, let action):
            switch action {
            case .installPlugin, .openPluginSettings: return false
            case .editConnection, .editSignIn, .openLocalNetworkSettings, .signIn: return true
            }
        case .notConnected, .cancelled, .declined, .disconnectedByUser:
            return false
        }
    }

    // A declined question is asked again by connecting again.
    internal static func retryTitle(for reason: ConnectionUnavailableReason) -> String {
        if case .declined = reason { return String(localized: "Connect") }
        return String(localized: "Try Again")
    }
}

// Install progress or the wait for a browser sign-in, in the pane that asked, with Cancel.
private struct ConnectionPaneActivityView: View {
    let work: ConnectionPaneActivity.Work
    @ObservedObject var activity: ConnectionPaneActivity

    var body: some View {
        StatePaneLayout {
            Label {
                Text(headline)
            } icon: {
                Image(systemName: symbolName)
                    .symbolRenderingMode(.hierarchical)
            }
        } description: {
            VStack(spacing: 8) {
                progress
                    .frame(maxWidth: 320)
                Text(statusText)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .accessibilityIdentifier("connection-pane-activity-status")
            }
            .frame(maxWidth: 420)
        } actions: {
            Button(String(localized: "Cancel")) { activity.cancel() }
                .secondaryActionStyle()
                .keyboardShortcut(.cancelAction)
                .disabled(!activity.canCancel)
                .heroControlSize()
                .accessibilityIdentifier("connection-pane-activity-cancel")
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder
    private var progress: some View {
        switch work {
        case .installingDriver(_, let display):
            if let fraction = display.fraction {
                ProgressView(value: fraction)
            } else {
                ProgressView()
                    .progressViewStyle(.linear)
            }
        case .signingIn:
            ProgressView()
                .progressViewStyle(.linear)
        }
    }

    private var headline: String {
        switch work {
        case .installingDriver(let driverName, _):
            return String(format: String(localized: "Installing the %@ Driver"), driverName)
        case .signingIn:
            return String(localized: "Signing In")
        }
    }

    private var symbolName: String {
        switch work {
        case .installingDriver: return "arrow.down.circle"
        case .signingIn: return "person.badge.key"
        }
    }

    private var statusText: String {
        switch work {
        case .installingDriver(let driverName, let display):
            return ConnectionPaneActivity.progressText(
                driverName: driverName,
                display: display,
                downloadSize: activity.downloadSize
            )
        case .signingIn:
            return String(localized: "Waiting for you to sign in with your browser…")
        }
    }
}

extension ConnectConsentKind {
    var headline: String {
        switch self {
        case .localCredential: String(localized: "Local Credentials Not Used")
        case .envVarReferences: String(localized: "Environment Variables Not Read")
        case .preConnectScript: String(localized: "Pre-Connect Script Not Run")
        case .extensions: String(localized: "Extensions Not Loaded")
        case .several: String(localized: "Connection Not Allowed")
        }
    }

    var explanation: String {
        switch self {
        case .localCredential:
            String(localized: "You chose not to let this connection use credentials stored on this Mac, so TablePro did not connect.")
        case .envVarReferences:
            String(localized: "You chose not to let this connection read environment variables, so TablePro did not connect.")
        case .preConnectScript:
            String(localized: "You chose not to run this connection’s pre-connect script, so TablePro did not connect.")
        case .extensions:
            String(localized: "You chose not to load this connection’s extensions, so TablePro did not connect.")
        case .several:
            String(localized: "You chose not to allow what this connection asks for, so TablePro did not connect.")
        }
    }

    var symbolName: String {
        switch self {
        case .localCredential: "key"
        case .envVarReferences: "terminal"
        case .preConnectScript: "applescript"
        case .extensions: "puzzlepiece.extension"
        case .several: "hand.raised"
        }
    }

    // The editor page that holds what the person declined.
    var settingsFacet: ConnectionFacet {
        switch self {
        case .localCredential, .envVarReferences, .several: .general
        case .preConnectScript: .startup
        case .extensions: .advanced
        }
    }
}

// The full text a report needs, folded away under the summary the pane already shows.
private struct ConnectionFailureDetails: View {
    let text: String
    @Binding var isExpanded: Bool

    var body: some View {
        DisclosureGroup(isExpanded: $isExpanded) {
            VStack(alignment: .trailing, spacing: 8) {
                GroupBox {
                    ScrollView {
                        Text(text)
                            .font(.callout.monospaced())
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(maxHeight: 120)
                }

                Button {
                    ClipboardService.shared.writeText(text)
                } label: {
                    Text(String(localized: "Copy"))
                }
                .controlSize(.small)
                .help(String(localized: "Copy the full error to the clipboard"))
                .accessibilityIdentifier("connection-unavailable-copy-details")
            }
            .padding(.top, 6)
        } label: {
            Text(String(localized: "Details"))
        }
        .frame(maxWidth: 420)
    }
}
