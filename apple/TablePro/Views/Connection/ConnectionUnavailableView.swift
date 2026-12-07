//
//  ConnectionUnavailableView.swift
//  TablePro
//

import SwiftUI

internal struct ConnectionUnavailableView: View {
    internal let connection: DatabaseConnection
    internal let reason: ConnectionUnavailableReason
    internal let onPrimaryAction: () -> Void
    internal let onRetry: () -> Void
    internal let onShowConnections: () -> Void

    @State private var showsDetails = false

    internal var body: some View {
        StatePaneLayout {
            Label {
                Text(headline)
            } icon: {
                icon
            }
        } description: {
            VStack(spacing: 8) {
                ConnectionEndpointLabel(connection: connection)
                ForEach(Array(detailLines.enumerated()), id: \.offset) { _, line in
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

    private var primaryButton: some View {
        Button(action: onPrimaryAction) {
            Text(Self.primaryActionTitle(for: reason))
                .frame(minWidth: 80)
        }
        .primaryActionStyle()
        .keyboardShortcut(.defaultAction)
        .accessibilityIdentifier("connection-unavailable-primary")
    }

    // A Settings fix leaves the connect to the user, so Try Again stays beside it.
    @ViewBuilder
    private var secondaryButtons: some View {
        if Self.offersRetry(for: reason) {
            Button(action: onRetry) {
                Text(String(localized: "Try Again"))
            }
            .secondaryActionStyle()
            .accessibilityIdentifier("connection-unavailable-retry")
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
            return []
        }
        return failureInfo.lines
    }

    private var copyableDetails: String? {
        Self.copyableDetails(for: reason, connection: connection)
    }

    private static func failureInfo(for reason: ConnectionUnavailableReason) -> ConnectionFailureInfo? {
        switch reason {
        case .notConnected, .cancelled, .disconnectedByUser:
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
        case .failed(let info), .actionRequired(let info, _):
            return info.title ?? String(format: String(localized: "Could not connect to %@"), connectionName)
        }
    }

    internal static func primaryActionTitle(for reason: ConnectionUnavailableReason) -> String {
        switch reason {
        case .notConnected, .cancelled:
            return String(localized: "Connect")
        case .disconnected, .disconnectedByUser:
            return String(localized: "Reconnect")
        case .failed:
            return String(localized: "Try Again")
        case .actionRequired(_, let action):
            return action.title
        }
    }

    internal static func offersRetry(for reason: ConnectionUnavailableReason) -> Bool {
        guard case .actionRequired(_, let action) = reason else { return false }
        return action.offersRetry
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
