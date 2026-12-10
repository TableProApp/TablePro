import Combine
import SwiftUI

struct AIProviderAddSession: Identifiable {
    let provider: AIProviderConfig

    var id: UUID { provider.id }
}

struct AIProviderAddSheet: View {
    @StateObject private var model: AIProviderEditorModel
    private let onAdd: (AIProviderConfig, Bool) -> Void

    init(session: AIProviderAddSession, onAdd: @escaping (_ provider: AIProviderConfig, _ hasKey: Bool) -> Void) {
        self._model = StateObject(wrappedValue: AIProviderEditorModel(provider: session.provider, isNew: true))
        self.onAdd = onAdd
    }

    var body: some View {
        AIProviderAddSheetContent(model: model, loader: model.loader, onAdd: onAdd)
    }
}

private struct AIProviderAddSheetContent: View {
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var model: AIProviderEditorModel
    @ObservedObject var loader: AIModelListLoader
    let onAdd: (AIProviderConfig, Bool) -> Void

    var body: some View {
        DialogScaffold(
            String(format: String(localized: "Add %@"), model.draft.kindName),
            lead: subtitle
        ) {
            Form {
                AIProviderEditorSections(model: model, parts: .all)
            }
            .formStyle(.grouped)
        } auxiliary: {
            if let error = model.saveError {
                NoticeLabel(error, severity: .error)
            }
        } actions: {
            DialogButtons(
                primary: DialogAction(
                    String(localized: "Add"),
                    isEnabled: model.canAdd,
                    identifier: "ai-provider-save",
                    perform: add
                ),
                cancel: DialogAction(String(localized: "Cancel"), identifier: "ai-provider-cancel") {
                    model.cancelTasks()
                    dismiss()
                }
            )
        }
        .fittedSheet(minWidth: 520, idealWidth: 560, minHeight: 480)
        .task {
            model.prepare()
            switch model.draft.type {
            case .copilot:
                await CopilotService.shared.start()
            case .chatgptCodex:
                await ChatGPTCodexService.shared.refreshAuthState()
            case .claudeAgent:
                await ClaudeAgentService.shared.performRefresh()
            default:
                break
            }
            await model.fetchModels()
        }
        .onDisappear {
            model.cancelTasks()
            CopilotService.shared.stopIfDisallowed(by: AppSettingsManager.shared.aiSlice.value)
        }
    }

    private var subtitle: String? {
        if let host = URL(string: model.draft.endpoint.trimmingCharacters(in: .whitespacesAndNewlines))?.host,
           !host.isEmpty {
            return host
        }
        switch model.draft.type {
        case .copilot, .chatgptCodex, .claudeAgent:
            return String(localized: "Signs in with your account")
        default:
            return nil
        }
    }

    private func add() {
        guard model.canAdd, let provider = model.providerToAdd() else { return }
        onAdd(provider, provider.authStyle.usesAPIKey && !model.apiKey.isEmpty)
        AIProviderFactory.invalidateCache(for: provider.id)
        AppEvents.shared.aiProviderSaved.send(provider.id)
        dismiss()
    }
}
