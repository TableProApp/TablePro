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
    // What the card calls the call, so three proposals do not read as three identical Run buttons.
    var callTitle: String?
    // A destructive statement, and any write under a Safe Mode floor, is confirmed every time.
    var allowsStandingGrant: Bool = true
    // False for a tool on an outside server: Always Allow is there, but the next call asks again.
    var standingGrantCoversLaterCalls: Bool = true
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

    // Run trailing, as a dialog's primary sits (HIG Alerts); the decision the person makes reads left to right.
    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            if let note {
                Text(note)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
            HStack(spacing: 8) {
                Spacer(minLength: 0)
                Button(String(localized: "Reject")) {
                    resolve(.reject)
                }
                .secondaryActionStyle()
                .keyboardShortcut(for: keys.reject)
                .accessibilityLabel(rejectLabel)

                if allowsStandingGrant {
                    Button(String(localized: "Always Allow")) {
                        resolve(.alwaysAllow)
                    }
                    .secondaryActionStyle()
                    .help(texts.help)
                    .accessibilityLabel(texts.label)
                }

                runButton
                    .keyboardShortcut(for: keys.run)
                    .accessibilityLabel(runLabel)
            }
            .controlSize(.small)
        }
        .padding(.top, 2)
    }

    @ViewBuilder
    private var runButton: some View {
        if isDestructive {
            Button(String(localized: "Run"), role: .destructive) {
                resolve(.run)
            }
            .secondaryActionStyle()
        } else {
            Button(String(localized: "Run")) {
                resolve(.run)
            }
            .primaryActionStyle()
        }
    }

    private func resolve(_ decision: ToolApprovalDecision) {
        guard let sessionId else { return }
        ToolApprovalCenter.shared.resolve(sessionId: sessionId, toolUseId: toolUseId, decision: decision)
    }

    private var runLabel: String {
        String(format: String(localized: "Run %@"), callTitle ?? toolName)
    }

    private var rejectLabel: String {
        String(format: String(localized: "Reject %@"), callTitle ?? toolName)
    }

    private var note: String? {
        allowsStandingGrant ? texts.scope : standingGrantUnavailableReason
    }

    private var texts: AlwaysAllowTexts {
        Self.alwaysAllowTexts(
            toolName: toolName,
            connectionName: connectionName,
            coversLaterCalls: standingGrantCoversLaterCalls
        )
    }

    // `scope` is the line over the buttons, nil where it would promise what the grant doesn't do.
    struct AlwaysAllowTexts: Equatable {
        let scope: String?
        let help: String
        let label: String
    }

    static func alwaysAllowTexts(
        toolName: String,
        connectionName: String?,
        coversLaterCalls: Bool
    ) -> AlwaysAllowTexts {
        guard coversLaterCalls else {
            let help = alwaysAllowHelp(toolName: toolName, connectionName: connectionName)
            return AlwaysAllowTexts(scope: nil, help: help, label: help)
        }
        let scope = standingGrantScope(toolName: toolName, connectionName: connectionName)
        return AlwaysAllowTexts(
            scope: scope,
            help: scope,
            label: alwaysAllowLabel(toolName: toolName, connectionName: connectionName)
        )
    }

    private static func alwaysAllowHelp(toolName: String, connectionName: String?) -> String {
        guard let connectionName else {
            return String(format: String(localized: "Always allow %@ for this connection"), toolName)
        }
        return String(format: String(localized: "Always allow %1$@ on %2$@"), toolName, connectionName)
    }

    // The grant covers the tool, not this call, so it is named by the tool's own title: this call's would promise less
    // than it allows.
    static func standingGrantScope(toolName: String, connectionName: String?) -> String {
        let tool = ChatToolTitle.title(forTool: toolName)
        guard let connectionName else {
            return String(format: String(localized: "Always Allow applies to every “%@” request on this connection."), tool)
        }
        return String(format: String(localized: "Always Allow applies to every “%1$@” request on “%2$@”."), tool, connectionName)
    }

    static func alwaysAllowLabel(toolName: String, connectionName: String?) -> String {
        let tool = ChatToolTitle.title(forTool: toolName)
        guard let connectionName else {
            return String(format: String(localized: "Always Allow “%@” on This Connection"), tool)
        }
        return String(format: String(localized: "Always Allow “%1$@” on “%2$@”"), tool, connectionName)
    }
}
