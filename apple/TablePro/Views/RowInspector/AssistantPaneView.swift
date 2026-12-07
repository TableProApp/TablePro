//
//  AssistantPaneView.swift
//  TablePro
//

import SwiftUI

// The connection's session, which the registry owns; Agent mode shows the same conversation in the middle column.
internal struct AssistantPaneView: View {
    private let connection: DatabaseConnection
    @ObservedObject private var state: AssistantState
    private let paneState: TrailingPaneState
    private let contentMode: ConnectionWorkspaceContentMode

    internal init(
        connection: DatabaseConnection,
        paneState: TrailingPaneState,
        contentMode: ConnectionWorkspaceContentMode
    ) {
        self.connection = connection
        _state = ObservedObject(wrappedValue: paneState.assistant)
        self.paneState = paneState
        self.contentMode = contentMode
    }

    var body: some View {
        VStack(spacing: 0) {
            TrailingPaneHeaderView(
                surface: .assistant,
                contentMode: contentMode,
                paneState: paneState
            ) { section in
                menuSection(section)
            }
            // Activated in `.task`, never in `body`: reading it here published mid-update and cost a second layout pass.
            if let viewModel = state.viewModelIfActivated {
                AIChatPanelView(
                    connection: connection,
                    currentQuery: state.context.currentQuery,
                    queryResults: state.context.queryResults,
                    editorTarget: state.context.editorTarget,
                    editorSnapshot: state.editorSnapshot,
                    viewModel: viewModel
                )
            } else {
                Color.clear
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task(id: connection.id) {
            state.activate(connection: connection)
        }
    }

    // Sent through the responder chain like File > Session, so one place decides each command and asks before Clear Recents.
    @ViewBuilder
    private func menuSection(_ section: TrailingPaneMenuSection) -> some View {
        switch section {
        case .conversations:
            Button {
                NSApp.sendAction(#selector(MainSplitViewController.newAIConversation(_:)), to: nil, from: nil)
            } label: {
                Label(String(localized: "New Conversation"), systemImage: "square.and.pencil")
            }
            .disabled(state.viewModelIfActivated == nil)
            conversationHistory
        case .clearRecents:
            Button(role: .destructive) {
                NSApp.sendAction(#selector(MainSplitViewController.clearAIConversations(_:)), to: nil, from: nil)
            } label: {
                Label(String(localized: "Clear Recents"), systemImage: "trash")
            }
            .disabled(conversations.isEmpty)
        case .jsonReading, .resultView:
            EmptyView()
        }
    }

    // A submenu, since the list grows; the menu's own checkmark marks the current one for VoiceOver.
    private var conversationHistory: some View {
        Menu {
            Picker(String(localized: "Recent Conversations"), selection: activeConversation) {
                ForEach(conversations) { conversation in
                    Text(conversation.title.isEmpty ? String(localized: "Untitled") : conversation.title)
                        .tag(Optional(conversation.id))
                }
            }
            .pickerStyle(.inline)
            .labelsHidden()
        } label: {
            Label(String(localized: "Conversation History"), systemImage: "text.bubble")
        }
        .disabled(conversations.isEmpty)
    }

    private var conversations: [AIConversation] {
        state.viewModelIfActivated?.conversations ?? []
    }

    // On an `NSMenuItem`: `switchAIConversation(_:)` reads `representedObject`, as the menu bar's rows do.
    private var activeConversation: Binding<UUID?> {
        Binding(
            get: { state.viewModelIfActivated?.activeConversationID },
            set: { id in
                guard let id, let conversation = conversations.first(where: { $0.id == id }) else { return }
                let sender = ConversationHistoryMenuDelegate.item(for: conversation, isActive: false)
                NSApp.sendAction(ConversationHistoryMenuDelegate.action, to: nil, from: sender)
            }
        )
    }
}
