import SwiftUI
import TableProMCP

// The MCP Server sections of the AI pane. Tokens show while the server is off too; Access and Server only while it is on.
struct MCPSection: View {
    @Binding var settings: MCPSettings
    @ObservedObject var model: MCPSettingsModel

    @State private var showsClientSetup = false

    var body: some View {
        Section {
            Toggle(isOn: $settings.enabled) {
                SettingsRowLabel(.mcpServer)
            }
            .accessibilityIdentifier("mcp-enable-server-toggle")
            .settingsRow(.mcpServer)

            if settings.enabled {
                MCPStatusRow(configuredPort: settings.port)

                LabeledContent {
                    Button(String(localized: "Connect a Client…")) {
                        showsClientSetup = true
                    }
                    .accessibilityIdentifier("mcp-connect-client")
                } label: {
                    SettingsRowLabel(.mcpClients)
                }
                .settingsRow(.mcpClients)

                LabeledContent {
                    Button(String(localized: "View Activity…")) {
                        WindowOpener.shared.openIntegrationsActivity()
                    }
                    .accessibilityIdentifier("mcp-view-activity")
                } label: {
                    SettingsRowLabel(.mcpActivity)
                }
                .settingsRow(.mcpActivity)
            }

            SettingsDrillRow(route: SettingsRoute.page(.mcpTokens), title: "Tokens", value: tokensValue)
                .settingsRow(.drill(.mcpTokens))
        } header: {
            Text("MCP Server")
        }
        .sheet(isPresented: $showsClientSetup) {
            MCPClientSetupSheet()
        }

        if settings.enabled {
            accessSection
            serverSection
        }
    }

    private var accessSection: some View {
        Section {
            Picker(selection: $settings.connectionApproval) {
                ForEach(MCPConnectionApproval.allCases) { approval in
                    Text(approval.displayName).tag(approval)
                }
            } label: {
                Text(verbatim: SettingsRow.mcpApproval.title)
                Text(settings.connectionApproval.explanation)
            }
            .pickerStyle(.menu)
            .accessibilityIdentifier("mcp-approval-picker")
            .settingsRow(.mcpApproval)

            SettingsDrillRow(
                route: SettingsRoute.page(.mcpApprovals),
                title: "Approved connections",
                value: approvalsValue,
                subtitle: settings.connectionApproval != .oncePerConnection
                    ? "Used only with Ask Once for Each Connection."
                    : nil
            )
            .settingsRow(.drill(.mcpApprovals))

            Toggle(isOn: $settings.allowsHiddenConnectionListing) {
                Text(verbatim: SettingsRow.mcpHiddenListing.title)
                // swiftlint:disable:next line_length
                Text("A paired app, such as a launcher, can ask when it pairs to show connections whose AI Policy is Never, with their user names. It still cannot query them. Turning this off stops every app at once.")
            }
            .accessibilityIdentifier("mcp-hidden-connection-listing-toggle")
            .settingsRow(.mcpHiddenListing)

            // swiftlint:disable:next line_length
            SettingsHelpRow("Approval is separate from what a client may reach. A connection blocked for external clients stays blocked, a read-only one stays read only, and Safe Mode still confirms destructive statements.")
        } header: {
            Text("Access")
        }
    }

    private var serverSection: some View {
        Section {
            SettingsNumberField(
                "Port",
                value: $settings.port,
                range: MCPSettings.portRange,
                width: 64,
                invalid: .reject(String(
                    format: String(localized: "Choose a port from %d to %d."),
                    MCPSettings.portRange.lowerBound,
                    MCPSettings.portRange.upperBound
                )),
                identifier: "mcp-port-field"
            )
            .settingsRow(.mcpPort)

            SettingsNumberField(
                "Default row limit",
                subtitle: "Rows a query returns when the client sets no limit.",
                value: $settings.defaultRowLimit,
                range: settings.requestableRowLimitRange,
                step: 100,
                unit: "rows",
                width: 72,
                identifier: "mcp-default-row-limit-field"
            )
            .settingsRow(.mcpDefaultRowLimit)

            SettingsNumberField(
                "Maximum row limit",
                subtitle: "The most rows a client can ask for.",
                value: maxRowLimit,
                range: SettingsValidationRules.mcpRowLimitRange,
                step: 1_000,
                unit: "rows",
                width: 72,
                identifier: "mcp-max-row-limit-field"
            )
            .settingsRow(.mcpMaxRowLimit)

            SettingsNumberField(
                "Query timeout",
                value: $settings.queryTimeoutSeconds,
                range: SettingsValidationRules.mcpQueryTimeoutRange,
                step: 5,
                unit: "seconds",
                width: 56,
                identifier: "mcp-query-timeout-field"
            )
            .settingsRow(.mcpQueryTimeout)

            Toggle(isOn: $settings.logQueriesInHistory) { SettingsRowLabel(.mcpLogQueries) }
                .accessibilityIdentifier("mcp-log-queries-toggle")
                .settingsRow(.mcpLogQueries)
        } header: {
            Text("Server")
        }
    }

    // A lower maximum pulls the default down with it in the same write.
    private var maxRowLimit: Binding<Int> {
        Binding(
            get: { settings.maxRowLimit },
            set: { settings = settings.withMaxRowLimit($0) }
        )
    }

    private var approvalsValue: String? {
        guard model.hasLoadedGrants else { return nil }
        return model.grants.isEmpty ? String(localized: "None") : SettingsFormat.count(model.grants.count)
    }

    private var tokensValue: String? {
        guard model.hasLoadedTokens else { return nil }
        if model.tokensUnreadable { return String(localized: "Unavailable") }
        if model.tokens.isEmpty { return String(localized: "None") }
        return String(format: String(localized: "%lld active"), model.activeTokenCount)
    }
}

private struct MCPStatusRow: View {
    @ObservedObject private var manager = MCPServerManager.shared
    let configuredPort: Int

    var body: some View {
        let presentation = MCPServerStatusPresentation(state: manager.state, configuredPort: configuredPort)
        LabeledContent {
            HStack(spacing: 8) {
                IntegrationStatusIndicator(status: presentation.status, label: presentation.title)
                if presentation.offersRetry {
                    Button(String(localized: "Try Again")) {
                        manager.retry()
                    }
                    .accessibilityIdentifier("mcp-status-try-again")
                }
            }
        } label: {
            Text("Status")
            if let detail = presentation.detail {
                Text(verbatim: detail)
                    .textSelection(.enabled)
            }
        }
    }
}
