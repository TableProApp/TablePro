//
//  AIChatTranscriptView.swift
//  TablePro
//

import SwiftUI

struct AIChatTranscriptView: View {
    @ObservedObject var viewModel: AIChatViewModel

    @State private var tracker = ChatScrollTracker()
    @State private var isPinned = true
    @State private var scrollToBottomRequest = 0
    @State private var viewportHeight: CGFloat = 0

    private static let bottomAnchorID = "chat.bottom.anchor"
    private static let viewportSpace = "chat.viewport"
    private static let contentSpace = "chat.content"
    private static let bottomTolerance: CGFloat = 24

    var body: some View {
        let rows = ChatTranscriptRow.rows(for: viewModel.messages)
        let toolCalls = ChatToolCallIndex(turns: viewModel.messages)
        ZStack(alignment: .bottom) {
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(spacing: 0) {
                        LazyVStack(spacing: 0) {
                            ForEach(rows) { row in
                                messageView(for: row)
                                    .opacity(viewModel.isReplacedByEdit(row.message) ? 0.4 : 1)
                                    .padding(.top, row.followsReply ? 20 : 4)
                                    .padding(.bottom, 4)
                                    .id(row.message.id)
                            }
                        }
                        if let failure {
                            AIChatFailureRow(failure: failure)
                                .padding(.top, 4)
                        }
                        bottomEdge(scrollToBottom: { proxy.scrollTo(Self.bottomAnchorID, anchor: .bottom) })
                    }
                    .coordinateSpace(name: Self.contentSpace)
                    .environment(\.chatToolCalls, toolCalls)
                    .frame(maxWidth: .infinity)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 8)
                }
                .coordinateSpace(name: Self.viewportSpace)
                .onGeometryChange(for: CGFloat.self) { geometry in
                    geometry.size.height
                } action: { height in
                    viewportHeight = height
                }
                .modifier(FollowsGrowthAtBottom {
                    proxy.scrollTo(Self.bottomAnchorID, anchor: .bottom)
                })
                .onChange(of: viewModel.activeConversationID) { _ in
                    pin()
                    proxy.scrollTo(Self.bottomAnchorID, anchor: .bottom)
                }
                .onChange(of: rows.last(where: { $0.message.role == .user })?.message.id) { _ in
                    pin()
                    proxy.scrollTo(Self.bottomAnchorID, anchor: .bottom)
                }
                .onChange(of: scrollToBottomRequest) { _ in
                    withMotion(.easeOut(duration: 0.2)) {
                        proxy.scrollTo(Self.bottomAnchorID, anchor: .bottom)
                    }
                }
            }

            ZStack {
                if !isPinned {
                    Button {
                        pin()
                        scrollToBottomRequest &+= 1
                    } label: {
                        Image(systemName: "arrow.down")
                            .fontWeight(.semibold)
                    }
                    .controlSize(.large)
                    .floatingControlStyle()
                    .help(String(localized: "Scroll to latest message"))
                    .padding(.bottom, 8)
                    .transition(.opacity)
                    .accessibilityLabel(String(localized: "Scroll to latest message"))
                }
            }
            .motionAnimation(.easeInOut(duration: 0.2), value: isPinned)
        }
        .environmentObject(viewModel)
        .task(id: viewModel.activeConversationID) {
            await MarkdownDocumentCache.shared.prewarm(Self.settledMarkdown(in: viewModel.messages))
        }
    }

    private static func settledMarkdown(in messages: [ChatTurn]) -> [String] {
        messages.reversed().flatMap { message -> [String] in
            if message.role == .user {
                return [message.plainText]
            }
            return message.blocks.compactMap { block in
                guard !block.isStreaming, case .text(let text) = block.kind, !text.isEmpty else { return nil }
                return text
            }
        }
    }

    private func bottomEdge(scrollToBottom: @escaping () -> Void) -> some View {
        let viewportHeight = viewportHeight
        return Color.clear
            .frame(height: 1)
            .id(Self.bottomAnchorID)
            .onGeometryChange(for: ChatScrollEdge.self) { geometry in
                ChatScrollEdge(
                    contentHeight: geometry.frame(in: .named(Self.contentSpace)).minY.rounded(),
                    isAtBottom: geometry.frame(in: .named(Self.viewportSpace)).minY
                        <= viewportHeight + Self.bottomTolerance
                )
            } action: { edge in
                let followsGrowth = tracker.pinning.update(with: edge)
                if isPinned != tracker.pinning.isPinned {
                    isPinned = tracker.pinning.isPinned
                }
                // The size-change anchor leaves a reply that started shorter than the pane where it was, so the pin
                // scrolls on every OS.
                guard followsGrowth else { return }
                scrollToBottom()
            }
    }

    private func pin() {
        tracker.pinning.pin()
        isPinned = true
    }

    // One failure, said once, where it happened: the bar over the composer said it a second time.
    private var failure: AIChatFailure? {
        AIChatFailure(viewModel: viewModel)
    }

    private func messageView(for row: ChatTranscriptRow) -> some View {
        let message = row.message
        let isPausedHere = shouldShowContinue(for: message)
        return AIChatMessageView(
            message: message,
            endsReply: row.endsReply,
            onRegenerate: shouldShowRegenerate(for: message) ? { viewModel.regenerate() } : nil,
            onEdit: message.role == .user && !viewModel.isStreaming ? { viewModel.editMessage(message) } : nil,
            onContinue: isPausedHere ? { viewModel.continueToolLoop() } : nil,
            onAdjustToolLimit: isPausedHere ? { WindowOpener.shared.openSettings(SettingsLocation(row: .toolCallLimit)) } : nil,
            pausedToolCallCount: isPausedHere ? viewModel.toolLimitPauseCount : nil
        )
        .equatable()
    }

    private func shouldShowContinue(for message: ChatTurn) -> Bool {
        message.role == .assistant
            && viewModel.isPausedAtToolLimit
            && message.id == viewModel.messages.last(where: { $0.role == .assistant })?.id
    }

    private func shouldShowRegenerate(for message: ChatTurn) -> Bool {
        message.role == .assistant
            && message.id == viewModel.messages.last?.id
            && !viewModel.isStreaming
            && !message.plainText.isEmpty
    }
}

struct ChatTranscriptRow: Identifiable {
    let message: ChatTurn
    let followsReply: Bool
    // A tool round trip splits one reply over several assistant turns; only the last carries the reply's actions.
    var endsReply = true

    var id: UUID { message.id }

    @MainActor
    static func rows(for messages: [ChatTurn]) -> [ChatTranscriptRow] {
        var rows: [ChatTranscriptRow] = []
        rows.reserveCapacity(messages.count)
        for message in messages where isVisible(message) {
            let followsReply = message.role == .user && rows.last?.message.role == .assistant
            if message.role == .assistant, let last = rows.indices.last, rows[last].message.role == .assistant {
                rows[last].endsReply = false
            }
            rows.append(ChatTranscriptRow(message: message, followsReply: followsReply))
        }
        return rows
    }

    @MainActor
    private static func isVisible(_ message: ChatTurn) -> Bool {
        guard message.role != .system else { return false }
        guard message.role == .user else { return true }
        return message.blocks.contains { block in
            switch block.kind {
            case .text(let value): return !value.isEmpty
            case .attachment, .image: return true
            case .toolUse, .toolResult, .reasoning, .sqlWalkthrough: return false
            }
        }
    }
}

struct ChatScrollEdge: Equatable, Sendable {
    let contentHeight: CGFloat
    let isAtBottom: Bool
}

struct ChatScrollPinning: Equatable {
    private(set) var isPinned = true
    private var contentHeight: CGFloat?

    mutating func update(with edge: ChatScrollEdge) -> Bool {
        defer { contentHeight = edge.contentHeight }
        guard let contentHeight else { return false }
        if isPinned, edge.contentHeight > contentHeight {
            return true
        }
        isPinned = edge.isAtBottom
        return false
    }

    mutating func pin() {
        isPinned = true
    }
}

private final class ChatScrollTracker {
    var pinning = ChatScrollPinning()
}

private struct FollowsGrowthAtBottom: ViewModifier {
    let scrollToBottom: () -> Void

    @State private var hasScrolled = false

    func body(content: Content) -> some View {
        if #available(macOS 15, *) {
            content
                .defaultScrollAnchor(.bottom, for: .initialOffset)
                .defaultScrollAnchor(.bottom, for: .sizeChanges)
        } else if #available(macOS 14, *) {
            content.defaultScrollAnchor(.bottom)
        } else {
            content.onAppear {
                guard !hasScrolled else { return }
                hasScrolled = true
                scrollToBottom()
            }
        }
    }
}
