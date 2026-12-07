//
//  MainSplitViewController+AIConversations.swift
//  TablePro
//

import AppKit

// The Assistant's conversation commands. The pane header sends the same selectors as the menu bar, so one place decides
// each and asks before anything is deleted.
internal extension MainSplitViewController {
    @objc func newAIConversation(_ sender: Any?) {
        assistantConversationModel?.startNewConversation()
    }

    @objc func switchAIConversation(_ sender: Any?) {
        guard let id = (sender as? NSMenuItem)?.representedObject as? UUID else { return }
        if let workspace = workspaces.selected, let current = assistantConversationModel,
           let owner = workspace.agentSessions.otherSession(holding: id, on: workspace.connectionId),
           let assistant = workspace.trailingPaneState?.assistant {
            assistant.present(sessionId: owner.id, connection: current.connection)
            followDisplayedAssistantSession(hosting: workspace.connectionId)
            return
        }
        assistantConversationModel?.switchConversation(to: id)
    }

    @objc func deleteAIConversation(_ sender: Any?) {
        guard let model = assistantConversationModel, model.activeConversationID != nil else { return }
        Task { await requestDeleteAIConversation() }
    }

    // Read again after the answer: the connection on screen can change while the sheet is up.
    func requestDeleteAIConversation() async {
        guard let model = assistantConversationModel, let id = model.activeConversationID else { return }
        let title = model.conversations.first { $0.id == id }?.title ?? ""
        guard await confirmDeleteConversation(title, view.window),
              let current = assistantConversationModel, current.activeConversationID == id else { return }
        current.deleteConversation(id)
    }

    @objc func clearAIConversations(_ sender: Any?) {
        guard assistantConversationModel != nil else { return }
        Task { await requestClearAIConversations() }
    }

    func requestClearAIConversations() async {
        guard await confirmClearConversations(view.window) else { return }
        assistantConversationModel?.clearConversation()
    }

    // Nil until the Assistant is opened and while AI is off: a session restored from disk outlives the setting.
    var assistantConversationModel: AIChatViewModel? {
        guard AppSettingsManager.shared.ai.enabled, let workspace = workspaces.selected else { return nil }
        return workspace.agentSessions.currentSession(for: workspace.connectionId)?.viewModel
    }
}
