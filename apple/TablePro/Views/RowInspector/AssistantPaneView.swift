//
//  AssistantPaneView.swift
//  TablePro
//

import SwiftUI

// The connection's session, which the registry owns, so every window showing the connection shows one conversation.
internal struct AssistantPaneView: View {
    private let connection: DatabaseConnection
    @ObservedObject private var state: AssistantState

    internal init(connection: DatabaseConnection, paneState: TrailingPaneState) {
        self.connection = connection
        _state = ObservedObject(wrappedValue: paneState.assistant)
    }

    var body: some View {
        VStack(spacing: 0) {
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
}

// The Assistant's header, in the pane's top bar over the conversation.
internal struct AssistantPaneHeader: View {
    @ObservedObject private var state: AssistantState
    private let paneState: TrailingPaneState

    internal init(paneState: TrailingPaneState) {
        _state = ObservedObject(wrappedValue: paneState.assistant)
        self.paneState = paneState
    }

    var body: some View {
        TrailingPaneHeaderView(
            surface: .assistant,
            paneState: paneState
        ) { section in
            menuSection(section)
        }
    }

    // Sent through the responder chain like Query > Assistant, so one place decides each command and asks before deleting.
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
                NSApp.sendAction(#selector(MainSplitViewController.deleteAIConversation(_:)), to: nil, from: nil)
            } label: {
                Label(String(localized: "Delete Conversation…"), systemImage: "trash")
            }
            .disabled(state.viewModelIfActivated?.activeConversationID == nil)
            Button(role: .destructive) {
                NSApp.sendAction(#selector(MainSplitViewController.clearAIConversations(_:)), to: nil, from: nil)
            } label: {
                Label(String(localized: "Clear Recents…"), systemImage: "trash.slash")
            }
            .disabled(conversations.isEmpty)
        case .jsonReading, .queryPlanStep:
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
