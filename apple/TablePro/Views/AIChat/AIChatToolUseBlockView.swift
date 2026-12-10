//
//  AIChatToolUseBlockView.swift
//  TablePro
//

import SwiftUI
import TableProMCP

struct AIChatToolUseBlockView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let block: ToolUseBlock
    // The reply that answered this call. Its turn is hidden from the transcript, so the call card shows it.
    var result: ToolResultBlock?

    @State private var isExpanded: Bool = false

    @Environment(\.chatApprovalConnectionName) private var connectionName
    @Environment(\.chatApprovalSessionId) private var sessionId

    internal static let inputFont = Font.system(.caption, design: .monospaced)

    private var isPending: Bool {
        if case .pending = block.approvalState { return true }
        return false
    }

    // A click on a card no turn waits on is dropped, so its buttons are not drawn.
    private var isAwaitingAnswer: Bool {
        guard isPending, let sessionId else { return false }
        return ToolApprovalCenter.shared.isAwaiting(sessionId: sessionId, toolUseId: block.id)
    }

    // A pending call with no statement shows its input whatever the toggle says, so the state follows what is drawn.
    private var disclosureState: String {
        guard hasInput else { return "" }
        return shouldShowInput ? String(localized: "Expanded") : String(localized: "Collapsed")
    }

    private var shouldShowInput: Bool {
        hasInput && (isExpanded || (isPending && proposedStatement == nil))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button {
                guard hasInput else { return }
                isExpanded.toggle()
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "wrench.adjustable")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    HStack(spacing: 4) {
                        Text(title)
                            .fontWeight(.semibold)
                            .foregroundStyle(.primary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        if let status = ChatToolTitle.status(for: block.approvalState, result: result) {
                            Text(status)
                                .foregroundStyle(.secondary)
                                .fixedSize()
                        }
                    }
                    .font(.caption)
                    if hasInput {
                        Image(systemName: "chevron.right")
                            .font(.caption2)
                            .foregroundStyle(.tertiary)
                            .rotationEffect(.degrees(shouldShowInput ? 90 : 0))
                    }
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(.quaternary, in: RoundedRectangle(cornerRadius: 6))
                .contentShape(RoundedRectangle(cornerRadius: 6))
            }
            .buttonStyle(.borderless)
            .help(block.name)
            // The chevron's turn is the only other sign of it, and VoiceOver reads no rotation.
            .accessibilityValue(disclosureState)

            if isPending, let proposedStatement {
                CodeWell(proposedStatement, font: themeEngine.valueFontSwiftUI)
                    .accessibilityLabel(String(localized: "Proposed statement"))
                    .accessibilityValue(proposedStatement)
            }

            if isPending {
                Text(targetDescription)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityLabel(String(localized: "Runs against"))
                    .accessibilityValue(targetDescription)
            }

            if let failure = ChatToolTitle.failure(for: block.approvalState, result: result) {
                Text(failure)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("chat-tool-failure")
            }

            if shouldShowInput {
                CodeWell(prettyInput, font: Self.inputFont)
            }

            if let queryResult {
                AIChatQueryResultView(result: queryResult, statement: proposedStatement)
                    .padding(.horizontal, -8)
            }

            if isAwaitingAnswer {
                ToolApprovalActionsRow(
                    toolUseId: block.id,
                    toolName: block.name,
                    allowsStandingGrant: allowsStandingGrant,
                    standingGrantUnavailableReason: standingGrantUnavailableReason,
                    isDestructive: isDestructive
                )
            }
        }
        .padding(.horizontal, 8)
    }

    private static let queryTools: Set<String> = ["execute_query", "confirm_destructive_operation"]

    private var queryResult: ChatQueryResult? {
        guard let result, !result.isError, Self.queryTools.contains(block.name) else { return nil }
        let decoded = ChatQueryResult.decode(result.content)
        return decoded == .unreadable ? nil : decoded
    }

    private var allowsStandingGrant: Bool {
        !isDestructive
    }

    // confirm_destructive_operation, the one path a DROP, a TRUNCATE or a DELETE with no WHERE takes.
    private var isDestructive: Bool {
        ChatToolRegistry.shared.tool(named: block.name)?.mode == .agentOnly
    }

    private var standingGrantUnavailableReason: String? {
        guard !allowsStandingGrant else { return nil }
        return String(localized: "Confirmed each time.")
    }

    // An explicit Run pre-clears the gate, whose dialog names only the connection, so the card names where the call
    // runs: the scope resolved when the card was drawn, which the call is bound to.
    private var targetDescription: String {
        var parts: [String] = []
        if let connectionName { parts.append(connectionName) }
        if let sessionId, let shown = ToolApprovalCenter.shared.shownScope(sessionId: sessionId, toolUseId: block.id) {
            if let database = shown.namedDatabase { parts.append(database) }
            if let schema = shown.schema, !schema.isEmpty { parts.append(schema) }
        } else if case .object(let fields) = block.input {
            if case .string(let database)? = fields["database"], !database.isEmpty {
                parts.append(database)
            }
            if case .string(let schema)? = fields["schema"], !schema.isEmpty {
                parts.append(schema)
            }
        }
        guard !parts.isEmpty else {
            return String(localized: "Runs against this connection's current database.")
        }
        return String(
            format: String(localized: "Runs against %@"),
            parts.joined(separator: " / ")
        )
    }

    private var proposedStatement: String? {
        guard case .object(let fields) = block.input,
              case .string(let query)? = fields["query"],
              !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return query
    }

    private var title: String {
        ChatToolTitle.title(forTool: block.name, input: block.input)
    }

    private var hasInput: Bool {
        switch block.input {
        case .object(let dict): return !dict.isEmpty
        case .array(let array): return !array.isEmpty
        case .null: return false
        default: return true
        }
    }

    private var prettyInput: String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        guard let data = try? encoder.encode(block.input),
              let string = String(data: data, encoding: .utf8) else {
            return ""
        }
        return string
    }
}
