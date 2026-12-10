//
//  AIChatMessageView.swift
//  TablePro
//

import AppKit
import SwiftUI

// A message is content with system controls on it: no accent bubble, its actions in a context menu and as small
// borderless buttons, and the model and token counts in help and Show Details rather than under every reply.
struct AIChatMessageView: View, Equatable {
    @ObservedObject var message: ChatTurn
    // The last turn of one reply, which a tool round trip splits over several turns, carries the reply's actions.
    var endsReply = true
    var onRegenerate: (() -> Void)?
    var onEdit: (() -> Void)?
    var onContinue: (() -> Void)?
    var onAdjustToolLimit: (() -> Void)?
    var pausedToolCallCount: Int?

    @State private var showsDetails = false

    static func == (lhs: AIChatMessageView, rhs: AIChatMessageView) -> Bool {
        lhs.message === rhs.message
            && lhs.endsReply == rhs.endsReply
            && (lhs.onRegenerate == nil) == (rhs.onRegenerate == nil)
            && (lhs.onEdit == nil) == (rhs.onEdit == nil)
            && (lhs.onContinue == nil) == (rhs.onContinue == nil)
            && (lhs.onAdjustToolLimit == nil) == (rhs.onAdjustToolLimit == nil)
            && lhs.pausedToolCallCount == rhs.pausedToolCallCount
    }

    private var attachedContextItems: [ContextItem] {
        message.blocks.compactMap { block in
            if case .attachment(let item) = block.kind { return item }
            return nil
        }
    }

    private var isStreaming: Bool {
        message.blocks.contains { $0.isStreaming }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if message.role == .user {
                userMessage
            } else {
                messageContent
                    .contextMenu { menuItems }
                if let limit = message.outputLimit {
                    Label(limit.note, systemImage: limit.systemImage)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 8)
                        .accessibilityIdentifier("chat-output-limit")
                }
                if showsActionRow {
                    actionRow
                }
            }
            toolLimitPauseRow
        }
    }

    private var userMessage: some View {
        VStack(alignment: .leading, spacing: 4) {
            VStack(alignment: .leading, spacing: 6) {
                if !attachedContextItems.isEmpty {
                    AIChatContextTokens(items: attachedContextItems)
                }
                MarkdownView(source: message.plainText)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(8)
            .background(.quaternary, in: ContentWell.shape)
            .help(Text(message.timestamp, style: .time))
            .contextMenu { menuItems }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(String(localized: "You"))

            actionRow
        }
    }

    // Small borderless buttons with help, the commands the context menu has.
    private var actionRow: some View {
        HStack(spacing: 2) {
            Button {
                copyMessage()
            } label: {
                Label(String(localized: "Copy"), systemImage: "doc.on.doc")
            }
            .help(String(localized: "Copy"))

            if let onEdit {
                Button(action: onEdit) {
                    Label(String(localized: "Edit"), systemImage: "pencil")
                }
                .help(String(localized: "Edit Message"))
            }

            if let onRegenerate {
                Button(action: onRegenerate) {
                    Label(String(localized: "Regenerate"), systemImage: "arrow.clockwise")
                }
                .help(String(localized: "Regenerate"))
            }

            if message.role == .assistant, hasDetails {
                Button {
                    showsDetails = true
                } label: {
                    Label(String(localized: "Show Details"), systemImage: "info.circle")
                }
                .help(detailsSummary)
                .popover(isPresented: $showsDetails, arrowEdge: .bottom) {
                    detailsPopover
                }
            }
        }
        .labelStyle(.iconOnly)
        .buttonStyle(.borderless)
        .controlSize(.small)
        .padding(.horizontal, message.role == .user ? 0 : 4)
    }

    @ViewBuilder
    private var menuItems: some View {
        Button(String(localized: "Copy")) { copyMessage() }
        if let onEdit {
            Button(String(localized: "Edit Message"), action: onEdit)
        }
        if let onRegenerate {
            Button(String(localized: "Regenerate"), action: onRegenerate)
        }
        // Only where the details button is drawn: the popover hangs from it. Every turn's help carries the same facts.
        if message.role == .assistant, hasDetails, showsActionRow {
            Divider()
            Button(String(localized: "Show Details")) { showsDetails = true }
        }
    }

    private var showsActionRow: Bool {
        message.role == .assistant && endsReply && !isStreaming && !message.plainText.isEmpty
    }

    private func copyMessage() {
        ClipboardService.shared.writeText(message.plainText)
        AccessibilityAnnouncement.post(String(localized: "Copied to clipboard"))
    }

    private var hasDetails: Bool {
        !(message.modelId ?? "").isEmpty || message.usage != nil
    }

    private struct DetailRow: Identifiable {
        let label: String
        let value: String
        var id: String { label }
    }

    private var detailRows: [DetailRow] {
        var rows: [DetailRow] = []
        if let modelId = message.modelId, !modelId.isEmpty {
            rows.append(DetailRow(label: String(localized: "Model"), value: modelId))
        }
        if let usage = message.usage {
            rows.append(DetailRow(label: String(localized: "Input Tokens"), value: usage.inputTokens.formatted()))
            rows.append(DetailRow(label: String(localized: "Output Tokens"), value: usage.outputTokens.formatted()))
        }
        rows.append(DetailRow(label: String(localized: "Time"), value: message.timestamp.formatted(date: .omitted, time: .shortened)))
        return rows
    }

    private var detailsSummary: String {
        detailRows.map { "\($0.label): \($0.value)" }.joined(separator: "\n")
    }

    private var detailsPopover: some View {
        Form {
            ForEach(detailRows) { row in
                LabeledContent(row.label) {
                    Text(row.value)
                        .monospacedDigit()
                        .textSelection(.enabled)
                }
            }
        }
        .formStyle(.grouped)
        .fixedSize()
    }

    @ViewBuilder
    private var toolLimitPauseRow: some View {
        if let onContinue, let onAdjustToolLimit, let pausedToolCallCount {
            VStack(alignment: .leading, spacing: 6) {
                Label(pausedDescription(count: pausedToolCallCount), systemImage: "pause.circle")
                    .foregroundStyle(.secondary)
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    Button(String(localized: "Adjust Limit…")) { onAdjustToolLimit() }
                        .secondaryActionStyle()
                        .help(String(localized: "Open AI settings to change the tool call limit."))
                    Button(String(localized: "Continue")) { onContinue() }
                        .primaryActionStyle()
                        .help(String(localized: "Resume with a fresh tool call budget."))
                }
                .controlSize(.small)
            }
            .font(.callout)
            .padding(.horizontal, 8)
            .padding(.top, 2)
        }
    }

    private func pausedDescription(count: Int) -> String {
        String(format: String(localized: "Paused after %d tool calls."), count)
    }

    @ViewBuilder
    private var messageContent: some View {
        let visibleBlocks = message.blocks.filter { block in
            switch block.kind {
            case .text(let text):
                return !text.isEmpty || block.isStreaming
            case .toolUse, .toolResult:
                return true
            case .attachment:
                return false
            case .reasoning(let reasoning):
                return block.isStreaming || (reasoning.text?.isEmpty == false)
            case .image:
                return true
            case .sqlWalkthrough:
                return true
            }
        }
        if visibleBlocks.isEmpty {
            ChatTypingIndicatorView()
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
        } else {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(visibleBlocks) { block in
                    AIChatBlockView(block: block)
                        .equatable()
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 4)
            .help(detailsSummary)
        }
    }
}

private struct AIChatBlockView: View, Equatable {
    @ObservedObject var block: ChatContentBlock
    @Environment(\.chatToolCalls) private var toolCalls

    static func == (lhs: AIChatBlockView, rhs: AIChatBlockView) -> Bool {
        lhs.block === rhs.block
    }

    var body: some View {
        switch block.kind {
        case .text(let text):
            MarkdownView(source: text, isStreaming: block.isStreaming)
                .padding(.horizontal, 8)
        case .toolUse(let useBlock):
            AIChatToolUseBlockView(block: useBlock, result: toolCalls.result(answering: block.id))
        case .toolResult(let resultBlock):
            AIChatToolResultBlockView(block: resultBlock)
        case .attachment:
            EmptyView()
        case .reasoning(let reasoning):
            AIChatReasoningBlockView(block: reasoning, isStreaming: block.isStreaming)
                .padding(.horizontal, 8)
        case .image(let input):
            AIChatImageBlockView(input: input)
                .padding(.horizontal, 8)
        case .sqlWalkthrough:
            AIChatWalkthroughBlockView(block: block)
                .padding(.horizontal, 8)
        }
    }
}

struct ChatTypingIndicatorView: View {
    var body: some View {
        ProgressView()
            .controlSize(.small)
            .frame(height: 16)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(String(localized: "Responding"))
    }
}

extension ChatOutputLimit {
    var note: String {
        switch self {
        case .outputTokens:
            return String(localized: "The response stopped at the model's output token limit.")
        case .contextWindow:
            return String(localized: "The response stopped because the conversation filled the model's context window.")
        case .stopped:
            return String(localized: "Stopped")
        }
    }

    var systemImage: String {
        switch self {
        case .outputTokens, .contextWindow: "exclamationmark.triangle"
        case .stopped: "stop.circle"
        }
    }
}
