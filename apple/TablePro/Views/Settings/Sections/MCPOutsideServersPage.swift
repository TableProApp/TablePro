import SwiftUI
import TableProMCP

// AI > Outside MCP Servers: what TablePro may ask of an outside server, the opposite direction from the MCP server, so
// it is reachable whether or not the server is on.
internal struct MCPOutsideServersPage: View {
    private struct SheetTarget: Identifiable {
        let id: UUID
        let server: MCPServerConfiguration?
    }

    @ObservedObject private var store = MCPServerStore.shared

    @State private var selection: UUID?
    @State private var sheet: SheetTarget?
    @State private var removal: SettingsRemoval?

    var body: some View {
        SettingsListPage(
            identifier: SettingsPage.mcpOutsideServers.pageIdentifier,
            // swiftlint:disable:next line_length
            note: String(localized: "A session can call tools on a server you add here once you allow it on a connection. Every call waits for you to approve it, and the arguments leave this Mac.")
        ) {
            List(selection: $selection) {
                ForEach(store.servers) { server in
                    HStack {
                        SettingsListRowLabel(title: server.name, detail: server.endpoint.absoluteString)
                        Spacer(minLength: 8)
                        Text(verbatim: Self.reach(of: server))
                            .foregroundStyle(.secondary)
                    }
                    .tag(server.id)
                    .accessibilityIdentifier("mcp-outside-server-\(server.id.uuidString)")
                }
            }
            .accessibilityLabel(String(localized: "Outside MCP Servers"))
            .accessibilityIdentifier("mcp-outside-servers-list")
            .settingsListCommands(
                selection: selection,
                onEdit: edit,
                removeTitle: String(localized: "Remove…"),
                onRemove: requestRemoval
            )
        } emptyState: {
            if store.servers.isEmpty {
                UnavailableStateView(
                    String(localized: "No Servers"),
                    systemImage: "server.rack",
                    description: Text("Add a server to let sessions call its tools.")
                )
            }
        } bar: {
            SettingsListBar(
                addLabel: String(localized: "Add Server…"),
                removeLabel: String(localized: "Remove…"),
                canRemove: selection != nil,
                addIdentifier: "mcp-outside-server-add",
                removeIdentifier: "mcp-outside-server-remove",
                onAdd: { sheet = SheetTarget(id: UUID(), server: nil) },
                onRemove: { if let selection { requestRemoval(selection) } },
                actionsIdentifier: "mcp-outside-server-actions",
                actions: {
                    Button(String(localized: "Edit…")) { if let selection { edit(selection) } }
                        .disabled(selection == nil)
                }
            )
        }
        .sheet(item: $sheet) { target in
            MCPOutsideServerSheet(server: target.server)
        }
        .settingsRemovalPrompt($removal)
        .onChange(of: store.servers.map(\.id)) { ids in
            if let selection, !ids.contains(selection) { self.selection = nil }
        }
    }

    private func edit(_ id: UUID) {
        guard let server = store.servers.first(where: { $0.id == id }) else { return }
        sheet = SheetTarget(id: server.id, server: server)
    }

    private func requestRemoval(_ id: UUID) {
        guard let server = store.servers.first(where: { $0.id == id }) else { return }
        let store = store
        removal = SettingsRemoval(
            title: String(format: String(localized: "Remove “%@”?"), server.name),
            message: String(localized: "The server and its token are removed from this Mac. Sessions lose its tools."),
            actionTitle: String(localized: "Remove")
        ) {
            store.remove(id: id)
        }
    }

    // How far a server reaches is the one thing worth reading at a glance: one allowed nowhere is inert.
    static func reach(of server: MCPServerConfiguration) -> String {
        let count = server.allowedConnectionIds.count
        guard count > 0 else { return String(localized: "No connections") }
        return String(AttributedString(localized: "^[\(count) connection](inflect: true)").characters)
    }
}
