import Foundation

extension SettingsRow {
    static let aiEnabled = SettingsRow(
        "ai.enabled",
        .root(.ai),
        String(localized: "Enable AI features"),
        detail: String(localized: "Chat, Agent mode, inline suggestions and query actions such as Explain and Optimize."),
        aliases: ["assistant", "chat", "copilot", "llm"]
    )
    static let activeProvider = SettingsRow(
        "ai.active-provider", .root(.ai), String(localized: "Active provider"), keywords: [String(localized: "Providers")],
        aliases: ["provider", "model", "claude", "openai", "anthropic", "ollama", "gemini", "codex", "api key"]
    )
    static let appleIntelligence = SettingsRow(
        "ai.apple-intelligence",
        .root(.ai),
        String(localized: "Use for inline suggestions and query actions"),
        keywords: [AppleIntelligenceAvailability.displayName],
        aliases: ["on-device", "apple intelligence"]
    )
    static let inlineSuggestions = SettingsRow(
        "ai.inline-suggestions", .root(.ai), String(localized: "Suggest SQL while typing"),
        keywords: [String(localized: "Inline Suggestions")], aliases: ["completion", "suggestion"]
    )
    static let toolCallLimit = SettingsRow(
        "ai.tool-call-limit",
        .root(.ai),
        String(localized: "Limit tool calls per reply"),
        detail: String(localized: "Agent mode pauses at the limit so you can continue. A higher limit uses more tokens per reply."),
        keywords: [String(localized: "Agent"), String(localized: "Tool call limit")],
        aliases: ["agent"]
    )
    static let includeSchema = SettingsRow(
        "ai.include-schema", .root(.ai), String(localized: "Include database schema"), keywords: [String(localized: "Context")],
        aliases: ["context"]
    )
    static let maxSchemaTables = SettingsRow(
        "ai.max-tables",
        .root(.ai),
        String(localized: "Maximum tables"),
        detail: String(localized: "Used for chat context, {{schema}} commands and Copilot suggestions.")
    )
    static let includeCurrentQuery = SettingsRow("ai.include-query", .root(.ai), String(localized: "Include current query"))
    static let includeQueryResults = SettingsRow("ai.include-results", .root(.ai), String(localized: "Include query results"))
    static let defaultAIPolicy = SettingsRow(
        "ai.default-policy",
        .root(.ai),
        String(localized: "Default AI policy"),
        detail: String(localized: "Applies to connections set to Use Default, in AI features and for MCP clients."),
        keywords: [String(localized: "Policy")],
        aliases: ["ai policy", "privacy"]
    )

    static let mcpServer = SettingsRow(
        "ai.mcp.server",
        .root(.ai),
        String(localized: "MCP server"),
        detail: String(localized: "Lets AI apps such as Claude and Cursor work with your connections through TablePro."),
        keywords: [String(localized: "Status")],
        aliases: ["mcp", "model context protocol", "claude desktop", "cursor", "integration"]
    )
    static let mcpClients = SettingsRow(
        "ai.mcp.clients",
        .root(.ai),
        String(localized: "Clients"),
        detail: String(localized: "Add TablePro to Claude, Cursor and other apps on this Mac."),
        keywords: [String(localized: "Connect a Client…")],
        aliases: ["mcp", "client", "pairing"]
    )
    static let mcpActivity = SettingsRow(
        "ai.mcp.activity",
        .root(.ai),
        String(localized: "Activity"),
        detail: String(localized: "Requests, approvals and connected clients."),
        aliases: ["mcp"]
    )
    static let mcpApproval = SettingsRow(
        "ai.mcp.approval", .root(.ai), String(localized: "Approval"), keywords: [String(localized: "Access")],
        aliases: ["mcp", "approval"]
    )
    static let mcpHiddenListing = SettingsRow(
        "ai.mcp.hidden-listing",
        .root(.ai),
        String(localized: "Allow apps to list connections hidden from AI"),
        aliases: ["mcp", "launcher"]
    )
    static let mcpPort = SettingsRow(
        "ai.mcp.port", .root(.ai), String(localized: "Port"), keywords: [String(localized: "Server")], aliases: ["mcp"]
    )
    static let mcpDefaultRowLimit = SettingsRow(
        "ai.mcp.default-row-limit",
        .root(.ai),
        String(localized: "Default row limit"),
        detail: String(localized: "Rows a query returns when the client sets no limit."),
        aliases: ["mcp", "row limit"]
    )
    static let mcpMaxRowLimit = SettingsRow(
        "ai.mcp.max-row-limit",
        .root(.ai),
        String(localized: "Maximum row limit"),
        detail: String(localized: "The most rows a client can ask for."),
        aliases: ["mcp", "row limit"]
    )
    static let mcpQueryTimeout = SettingsRow(
        "ai.mcp.query-timeout", .root(.ai), String(localized: "Query timeout"), aliases: ["mcp", "timeout"]
    )
    static let mcpLogQueries = SettingsRow(
        "ai.mcp.log-queries", .root(.ai), String(localized: "Log MCP queries in history"), aliases: ["mcp", "history"]
    )

    static let aiRows: [SettingsRow] = [
        aiEnabled, activeProvider, appleIntelligence, inlineSuggestions, toolCallLimit, includeSchema, maxSchemaTables, includeCurrentQuery,
        includeQueryResults, defaultAIPolicy, mcpServer, mcpClients, mcpActivity, mcpApproval, mcpHiddenListing, mcpPort,
        mcpDefaultRowLimit, mcpMaxRowLimit, mcpQueryTimeout, mcpLogQueries,
    ]

    // Rows the AI pane hides while Enable AI features is off. Policy and the MCP rows stay, since MCP clients use them.
    static let aiGated: Set<SettingsRowID> = Set(
        [activeProvider, appleIntelligence, inlineSuggestions, toolCallLimit, includeSchema, maxSchemaTables,
         includeCurrentQuery, includeQueryResults].map(\.id)
    )

    // Rows the AI pane hides while the MCP server is off.
    static let mcpGated: Set<SettingsRowID> = Set(
        [mcpClients, mcpActivity, mcpApproval, mcpHiddenListing, mcpPort, mcpDefaultRowLimit, mcpMaxRowLimit,
         mcpQueryTimeout, mcpLogQueries].map(\.id)
    )
}

extension SettingsPage {
    // The switch whose pane shows this page only while it is on.
    var gateRow: SettingsRow? {
        switch self {
        case .slashCommands: .aiEnabled
        case .mcpApprovals, .mcpTokens: .mcpServer
        default: nil
        }
    }
}
