import SwiftUI

internal struct AISettingsEntry: View {
    internal let context: SettingsPaneContext
    @ObservedObject private var ai: SettingsSlice<AISettings>
    @ObservedObject private var mcp: SettingsSlice<MCPSettings>
    @EnvironmentObject private var mcpModel: MCPSettingsModel

    internal init(context: SettingsPaneContext) {
        self.context = context
        self._ai = ObservedObject(wrappedValue: context.settings.aiSlice)
        self._mcp = ObservedObject(wrappedValue: context.settings.mcpSlice)
    }

    internal var body: some View {
        AISettingsView(settings: $ai.value, mcp: $mcp.value, mcpModel: mcpModel, visit: context.visit)
    }
}

internal struct AISettingsPageEntry: View {
    internal let route: SettingsRoute
    internal let context: SettingsPaneContext
    @EnvironmentObject private var mcpModel: MCPSettingsModel

    internal init(route: SettingsRoute, context: SettingsPaneContext) {
        self.route = route
        self.context = context
    }

    // A route of another pane never reaches this stack.
    internal var body: some View {
        switch route {
        case .page(.slashCommands):
            SlashCommandsPage(storage: CustomSlashCommandStorage.shared)
        case .page(.mcpApprovals):
            MCPApprovalsPage(context: context, model: mcpModel)
        case .page(.mcpTokens):
            MCPTokenListView(
                model: mcpModel,
                configuredPort: { context.settings.mcpSlice.value.port },
                turnOnServer: { context.settings.mcpSlice.value.enabled = true }
            )
        case .page(.mcpOutsideServers):
            MCPOutsideServersPage()
        case .aiProvider(let id):
            AIProviderPage(providerID: id, slice: context.settings.aiSlice)
        default:
            EmptyView()
        }
    }
}

// The approval mode lives in the MCP slice, so only this page observes it.
private struct MCPApprovalsPage: View {
    @ObservedObject private var mcp: SettingsSlice<MCPSettings>
    @ObservedObject var model: MCPSettingsModel

    init(context: SettingsPaneContext, model: MCPSettingsModel) {
        self._mcp = ObservedObject(wrappedValue: context.settings.mcpSlice)
        self.model = model
    }

    var body: some View {
        MCPGrantListView(model: model, approval: mcp.value.connectionApproval)
    }
}

// Root and pages share the provider removal alert, the pane model and one MCP load, so they live on the stack.
internal struct AIStackPresentations: ViewModifier {
    internal let context: SettingsPaneContext
    @StateObject private var paneModel = AISettingsPaneModel()
    @StateObject private var mcpModel = MCPSettingsModel()

    internal init(context: SettingsPaneContext) {
        self.context = context
    }

    internal func body(content: Content) -> some View {
        content
            .environmentObject(paneModel)
            .environmentObject(mcpModel)
            .modifier(MCPVisitRefresh(visit: context.visit, model: mcpModel))
            .aiProviderRemovalAlert(pending: $paneModel.pendingRemoval) { provider in
                paneModel.remove(provider, from: context.settings.aiSlice, navigation: context.navigation)
            }
    }
}

private struct MCPVisitRefresh: ViewModifier {
    @ObservedObject var visit: SettingsPaneVisit
    let model: MCPSettingsModel

    func body(content: Content) -> some View {
        content
            .task(id: visit.count) {
                model.activate()
                await model.refresh()
            }
    }
}
