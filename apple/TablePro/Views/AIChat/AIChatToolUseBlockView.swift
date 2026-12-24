//
//  AIChatToolUseBlockView.swift
//  TablePro
//

import SwiftUI
import TableProMCP

// A system disclosure with the triangle on the leading edge (HIG Disclosure controls). The label says what the call
// does and its status in words; inside are the statement, where it runs, why it failed and the rows it read.
struct AIChatToolUseBlockView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let block: ToolUseBlock
    // The reply that answered this call. Its turn is hidden from the transcript, so the call card shows it.
    var result: ToolResultBlock?

    @State private var isExpanded: Bool

    @Environment(\.chatApprovalConnectionName) private var connectionName
    @Environment(\.chatApprovalSessionId) private var sessionId

    internal static let inputFont = Font.system(.caption, design: .monospaced)
    internal static let inputTextStyle: NSFont.TextStyle = .caption1

    init(block: ToolUseBlock, result: ToolResultBlock? = nil) {
        self.block = block
        self.result = result
        // A card still waiting opens on its statement; a settled one reloaded from history starts closed.
        if case .pending = block.approvalState {
            _isExpanded = State(initialValue: true)
        } else {
            _isExpanded = State(initialValue: false)
        }
    }

    private var isPending: Bool {
        if case .pending = block.approvalState { return true }
        return false
    }

    // A click on a card no turn waits on is dropped, so its buttons are not drawn.
    private var isAwaitingAnswer: Bool {
        guard isPending, let sessionId else { return false }
        return ToolApprovalCenter.shared.isAwaiting(sessionId: sessionId, toolUseId: block.id)
    }

    // A card waiting on an answer cannot be closed over the statement it asks about.
    private var expansion: Binding<Bool> {
        Binding(
            get: { isExpanded || isAwaitingAnswer },
            set: { isExpanded = $0 }
        )
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            DisclosureGroup(isExpanded: expansion) {
                details
                    .padding(.top, 4)
            } label: {
                label
            }
            .help(block.name)

            if isAwaitingAnswer {
                ToolApprovalActionsRow(
                    toolUseId: block.id,
                    toolName: block.name,
                    callTitle: title,
                    allowsStandingGrant: allowsStandingGrant,
                    standingGrantUnavailableReason: standingGrantUnavailableReason,
                    isDestructive: isDestructive
                )
            }
        }
        .padding(.horizontal, 8)
    }

    private var label: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .fontWeight(.medium)
                .lineLimit(2)
                .truncationMode(.middle)
            if let status {
                Label(status.title, systemImage: status.systemImage)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .accessibilityIdentifier("chat-tool-status")
            }
            if !expansion.wrappedValue, let proposedStatement {
                Text(verbatim: Self.firstLine(of: proposedStatement))
                    .font(Self.inputFont)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private var details: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let proposedStatement {
                AIChatCodeBlockView(code: proposedStatement, language: "sql", offersInsert: false)
                    .accessibilityLabel(String(localized: "Proposed statement"))
                    .accessibilityValue(proposedStatement)
            } else if hasInput {
                CodeWell(prettyInput, textStyle: Self.inputTextStyle)
            }

            // Where the call runs and what else it asked for (row limit, timeout), kept after the answer for review.
            let rows = targetRows + (proposedStatement == nil ? [] : ChatToolTargetRow.argumentRows(block.input))
            if !rows.isEmpty {
                Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 2) {
                    ForEach(rows, id: \.label) { row in
                        GridRow {
                            Text(row.label)
                                .foregroundStyle(.secondary)
                                .gridColumnAlignment(.trailing)
                            Text(row.value)
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .help(row.help ?? row.value)
                        }
                    }
                }
                .font(.caption)
                .accessibilityElement(children: .combine)
                .accessibilityLabel(String(localized: "Runs against"))
            }

            if let failure = ChatToolTitle.failure(for: block.approvalState, result: result) {
                Text(failure)
                    .font(.callout)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("chat-tool-failure")
            }

            if let queryResult {
                AIChatQueryResultView(result: queryResult, statement: proposedStatement)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var status: ChatToolStatus? {
        ChatToolTitle.status(for: block.approvalState, result: result)
    }

    private static func firstLine(of statement: String) -> String {
        let trimmed = statement.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.split(whereSeparator: \.isNewline).first.map(String.init) ?? trimmed
    }

    private static let queryTools: Set<String> = ["execute_query", "confirm_destructive_operation"]

    private var queryResult: ChatQueryResult? {
        guard let result, !result.isError, Self.queryTools.contains(block.name) else { return nil }
        let decoded = ChatQueryResult.decode(result.content)
        return decoded == .unreadable ? nil : decoded
    }

    private var allowsStandingGrant: Bool {
        Self.allowsStandingGrant(toolNamed: block.name, in: .shared)
    }

    // A tool on an outside server asks every time whatever is granted (`computeInitialApprovalState`), so its card
    // offers no Always Allow.
    static func allowsStandingGrant(toolNamed name: String, in registry: ChatToolRegistry) -> Bool {
        !isDestructive(toolNamed: name, in: registry) && !registry.isRemoteTool(named: name)
    }

    private var isDestructive: Bool {
        Self.isDestructive(toolNamed: block.name, in: .shared)
    }

    // confirm_destructive_operation, the one path a DROP, a TRUNCATE or a DELETE with no WHERE takes.
    private static func isDestructive(toolNamed name: String, in registry: ChatToolRegistry) -> Bool {
        registry.tool(named: name)?.mode == .agentOnly
    }

    private var standingGrantUnavailableReason: String? {
        guard !allowsStandingGrant else { return nil }
        return String(localized: "Confirmed each time.")
    }

    // An explicit Run pre-clears the gate, whose dialog names only the connection, so the card names where the call
    // runs: the scope resolved when the card was drawn, which the call is bound to.
    private var targetRows: [ChatToolTargetRow] {
        // The resolved scope is held only while the call waits; after the answer the card shows what the call named.
        if isPending, let sessionId, let shown = ToolApprovalCenter.shared.shownScope(sessionId: sessionId, toolUseId: block.id) {
            return ChatToolTargetRow.rows(connection: connectionName, database: shown.namedDatabase, schema: shown.schema)
        }
        var database: String?
        var schema: String?
        if case .object(let fields) = block.input {
            if case .string(let value)? = fields["database"] { database = value }
            if case .string(let value)? = fields["schema"] { schema = value }
        }
        return ChatToolTargetRow.rows(connection: connectionName, database: database, schema: schema)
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
