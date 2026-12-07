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
    internal let onManageConnections: () -> Void

    internal var body: some View {
        UnavailableStateView {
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
            // The system unavailable view gives its actions a column about 360pt wide on macOS 27, narrower than four buttons.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) { actionButtons }
                VStack(spacing: 8) { actionButtons }
            }
            .controlSize(.large)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder
    private var actionButtons: some View {
        Button(action: onPrimaryAction) {
            Text(Self.primaryActionTitle(for: reason))
                .frame(minWidth: 80)
        }
        .keyboardShortcut(.defaultAction)

        if Self.offersRetry(for: reason) {
            Button(action: onRetry) {
                Text(String(localized: "Try Again"))
            }
        }

        Button(action: onManageConnections) {
            Text(String(localized: "Manage Connections…"))
        }

        if let copyableDetails {
            Button {
                ClipboardService.shared.writeText(copyableDetails)
            } label: {
                Text(String(localized: "Copy Details"))
            }
            .help(String(localized: "Copy the full error to the clipboard"))
        }
    }

    @ViewBuilder
    private var icon: some View {
        if let symbol = Self.symbolName(for: reason) {
            Image(systemName: symbol)
                .symbolRenderingMode(.hierarchical)
        } else {
            ConnectionTypeIcon(type: connection.type, iconName: connection.iconName)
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
        guard let failureInfo else {
            if case .disconnected = reason { return [String(localized: "The connection was closed.")] }
            return []
        }
        return failureInfo.lines
    }

    private var failureInfo: ConnectionFailureInfo? {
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
    private var copyableDetails: String? {
        guard let failureInfo else { return nil }
        return ([headline, connection.connectionSubtitle] + failureInfo.lines + [failureInfo.details ?? ""])
            .filter { !$0.isEmpty }
            .joined(separator: "\n")
    }

    internal static func headline(for reason: ConnectionUnavailableReason, connectionName: String) -> String {
        switch reason {
        case .notConnected, .cancelled:
            return String(format: String(localized: "Not connected to %@"), connectionName)
        case .disconnected, .disconnectedByUser:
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
