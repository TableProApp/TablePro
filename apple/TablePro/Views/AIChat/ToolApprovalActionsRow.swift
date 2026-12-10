//
//  ToolApprovalActionsRow.swift
//  TablePro
//

import SwiftUI

// Reject, not Cancel: the assistant proposed the call, the person did not start it. Only the first waiting card takes
// the keyboard, or with two proposals on screen it answered an arbitrary one.
struct ToolApprovalActionsRow: View {
    let toolUseId: String
    let toolName: String
    // A destructive statement, and any write under a Safe Mode floor, is confirmed every time.
    var allowsStandingGrant: Bool = true
    var standingGrantUnavailableReason: String?
    var isDestructive = false

    @Environment(\.chatPrimaryPendingToolUseId) private var primaryPendingToolUseId
    @Environment(\.chatApprovalConnectionName) private var connectionName
    @Environment(\.chatApprovalSessionId) private var sessionId

    private var keys: (run: DialogFooterKeys.Key, reject: DialogFooterKeys.Key) {
        Self.keys(takesKeyboard: primaryPendingToolUseId == toolUseId, isDestructive: isDestructive)
    }

    // A destructive statement is never one Return away (HIG Buttons; DialogFooterKeys), while Escape still rejects it.
    static func keys(
        takesKeyboard: Bool,
        isDestructive: Bool
    ) -> (run: DialogFooterKeys.Key, reject: DialogFooterKeys.Key) {
        guard takesKeyboard else { return (.none, .none) }
        let keys = DialogFooterKeys(primaryIsDestructive: isDestructive)
        return (keys.primary, keys.cancel)
    }

    var body: some View {
        HStack(spacing: 8) {
            runButton
                .controlSize(.small)
                .keyboardShortcut(for: keys.run)
                .accessibilityLabel(runLabel)

            if allowsStandingGrant {
                Button {
                    resolve(.alwaysAllow)
                } label: {
                    Text(String(localized: "Always Allow"))
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .help(alwaysAllowHelp)
                .accessibilityLabel(alwaysAllowHelp)
            }

            Button {
                resolve(.reject)
            } label: {
                Text(String(localized: "Reject"))
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .keyboardShortcut(for: keys.reject)
            .accessibilityLabel(rejectLabel)

            if !allowsStandingGrant, let standingGrantUnavailableReason {
                Text(standingGrantUnavailableReason)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Spacer()
        }
        .padding(.top, 2)
    }

    @ViewBuilder
    private var runButton: some View {
        if isDestructive {
            Button(role: .destructive) {
                resolve(.run)
            } label: {
                Text(String(localized: "Run"))
            }
            .buttonStyle(.bordered)
        } else {
            Button {
                resolve(.run)
            } label: {
                Text(String(localized: "Run"))
            }
            .buttonStyle(.borderedProminent)
        }
    }

    private func resolve(_ decision: ToolApprovalDecision) {
        guard let sessionId else { return }
        ToolApprovalCenter.shared.resolve(sessionId: sessionId, toolUseId: toolUseId, decision: decision)
    }

    // Three proposals would otherwise read as three identical Run buttons.
    private var runLabel: String {
        String(format: String(localized: "Run %@"), toolName)
    }

    private var rejectLabel: String {
        String(format: String(localized: "Reject %@"), toolName)
    }

    private var alwaysAllowHelp: String {
        guard let connectionName else {
            return String(format: String(localized: "Always allow %@ for this connection"), toolName)
        }
        return String(format: String(localized: "Always allow %1$@ on %2$@"), toolName, connectionName)
    }
}
