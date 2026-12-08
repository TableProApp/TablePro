import Foundation

enum AIProviderType: String, Codable, CaseIterable, Identifiable, Sendable {
    case copilot
    case chatgptCodex
    case claude
    case claudeAgent
    case openAI
    case openRouter
    case gemini
    case xai
    case ollama
    case llamaCpp
    case mlx
    case openCode
    case custom

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .copilot:      return "GitHub Copilot"
        case .chatgptCodex: return "ChatGPT"
        case .claude:       return "Claude"
        case .claudeAgent:  return "Claude Agent"
        case .openAI:       return "OpenAI"
        case .openRouter:   return "OpenRouter"
        case .gemini:       return "Gemini"
        case .xai:          return "xAI"
        case .ollama:       return "Ollama"
        case .llamaCpp:     return "llama.cpp"
        case .mlx:          return "MLX"
        case .openCode:     return "OpenCode Zen"
        case .custom:       return String(localized: "Custom")
        }
    }

    var defaultEndpoint: String {
        switch self {
        case .copilot:      return ""
        case .chatgptCodex: return ""
        case .claude:       return "https://api.anthropic.com"
        case .claudeAgent:  return ""
        case .openAI:       return "https://api.openai.com"
        case .openRouter:   return "https://openrouter.ai/api"
        case .gemini:       return "https://generativelanguage.googleapis.com"
        case .xai:          return "https://api.x.ai"
        case .ollama:       return "http://localhost:11434"
        case .llamaCpp:     return "http://localhost:8080"
        case .mlx:          return "http://localhost:8080"
        case .openCode:     return "https://opencode.ai/zen"
        case .custom:       return ""
        }
    }

    enum AuthStyle: Sendable {
        case apiKey, optionalApiKey, oauth, none

        var usesAPIKey: Bool { self == .apiKey || self == .optionalApiKey }
    }

    var authStyle: AuthStyle {
        switch self {
        case .copilot:      return .oauth
        case .chatgptCodex: return .oauth
        case .claude:       return .apiKey
        case .claudeAgent:  return .none
        case .openAI:       return .apiKey
        case .openRouter:   return .apiKey
        case .gemini:       return .apiKey
        case .xai:          return .apiKey
        case .ollama:       return .none
        case .llamaCpp:     return .none
        case .mlx:          return .none
        case .openCode:     return .optionalApiKey
        case .custom:       return .optionalApiKey
        }
    }

    // A provider that reaches a fixed host ignores it and answers with AIProviderFactory's fallback transport.
    var endpointStyle: AIEndpointStyle {
        switch self {
        case .claude:
            return .messages
        case .openAI, .xai:
            return .responses
        case .gemini:
            return .gemini
        case .ollama:
            return .ollama
        case .copilot, .chatgptCodex, .claudeAgent, .openRouter, .llamaCpp, .mlx, .openCode, .custom:
            return .chatCompletions
        }
    }

    static let openAICompatibleFamily: [AIProviderType] = [.openRouter, .openCode, .ollama, .llamaCpp, .mlx, .custom]

    var icon: BrandIcon {
        switch self {
        case .copilot:      return BrandIcon(slug: "githubcopilot", fallbackSystemImage: "chevron.left.forwardslash.chevron.right")
        case .chatgptCodex: return BrandIcon(slug: "openai", fallbackSystemImage: "bubble.left.and.bubble.right")
        case .claude:       return BrandIcon(slug: "claude", fallbackSystemImage: "brain")
        case .claudeAgent:  return BrandIcon(slug: "claudecode", fallbackSystemImage: "terminal")
        case .openAI:       return BrandIcon(slug: "openai", fallbackSystemImage: "cpu")
        case .openRouter:   return BrandIcon(slug: "openrouter", fallbackSystemImage: "globe")
        case .gemini:       return BrandIcon(slug: "googlegemini", fallbackSystemImage: "wand.and.stars")
        case .xai:          return BrandIcon(slug: "xai", fallbackSystemImage: "x.circle")
        case .ollama:       return BrandIcon(slug: "ollama", fallbackSystemImage: "desktopcomputer")
        case .llamaCpp:     return BrandIcon(slug: "llamacpp", fallbackSystemImage: "memorychip")
        case .mlx:          return BrandIcon(slug: "mlx", fallbackSystemImage: "m.square")
        case .openCode:     return BrandIcon(slug: "opencode", fallbackSystemImage: "sparkles")
        case .custom:       return BrandIcon(slug: nil, fallbackSystemImage: "server.rack")
        }
    }
}

struct AIProviderConfig: Codable, Equatable, Identifiable, Sendable {
    let id: UUID
    var name: String
    var type: AIProviderType
    // An id this build does not know is kept, so a newer build's preset survives a round trip through this one.
    var presetID: String?
    var model: String
    var endpoint: String
    var maxOutputTokens: Int?
    var telemetryEnabled: Bool
    var reasoningEffort: ReasoningEffort?

    init(
        id: UUID = UUID(),
        name: String = "",
        type: AIProviderType = .claude,
        presetID: String? = nil,
        model: String = "",
        endpoint: String = "",
        maxOutputTokens: Int? = nil,
        telemetryEnabled: Bool = false,
        reasoningEffort: ReasoningEffort? = nil
    ) {
        self.id = id
        self.name = name
        self.type = type
        self.presetID = presetID
        self.model = model
        self.endpoint = endpoint.isEmpty ? Self.defaultEndpoint(type: type, presetID: presetID) : endpoint
        self.maxOutputTokens = maxOutputTokens
        self.telemetryEnabled = telemetryEnabled
        self.reasoningEffort = reasoningEffort
    }

    // The name is stored, so a build without this preset still lists the provider under the vendor's name.
    init(preset: AIProviderPreset) {
        self.init(name: preset.displayName, type: .custom, presetID: preset.id)
    }

    // A row missing its id or type fails as a whole and AISettings drops it; every other field falls back.
    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(UUID.self, forKey: .id)
        type = try container.decode(AIProviderType.self, forKey: .type)
        name = container.decodeSetting(.name, default: "")
        presetID = container.decodeSetting(.presetID)
        model = container.decodeSetting(.model, default: "")
        let rawEndpoint = container.decodeSetting(.endpoint, default: "")
        endpoint = rawEndpoint.isEmpty ? Self.defaultEndpoint(type: type, presetID: presetID) : rawEndpoint
        maxOutputTokens = container.decodeSetting(.maxOutputTokens)
        telemetryEnabled = container.decodeSetting(.telemetryEnabled, default: false)
        reasoningEffort = container.decodeSetting(.reasoningEffort)
    }

    var preset: AIProviderPreset? {
        guard type == .custom else { return nil }
        return AIProviderPreset.preset(withID: presetID)
    }

    var kindName: String { preset?.displayName ?? type.displayName }

    var displayName: String {
        name.isEmpty ? kindName : name
    }

    var icon: BrandIcon { preset?.icon ?? type.icon }

    var authStyle: AIProviderType.AuthStyle { preset?.authStyle ?? type.authStyle }

    var defaultEndpoint: String { Self.defaultEndpoint(type: type, presetID: presetID) }

    private static func defaultEndpoint(type: AIProviderType, presetID: String?) -> String {
        guard type == .custom, let preset = AIProviderPreset.preset(withID: presetID) else {
            return type.defaultEndpoint
        }
        return preset.endpoint
    }
}

enum AIConnectionPolicy: String, Codable, CaseIterable, Identifiable, Sendable {
    case alwaysAllow
    case askEachTime
    case never

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .alwaysAllow: return String(localized: "Always Allow")
        case .askEachTime: return String(localized: "Ask Each Time")
        case .never:       return String(localized: "Never")
        }
    }
}

// The Assistant's three permission levels. The raw values are the names earlier builds stored.
enum AIChatMode: String, Codable, CaseIterable, Identifiable, Sendable {
    case ask
    case edit
    case agent

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .ask:   return String(localized: "Schema Only")
        case .edit:  return String(localized: "Read & Write")
        case .agent: return String(localized: "Full Access")
        }
    }

    var symbolName: String {
        switch self {
        case .ask:   return "list.bullet.rectangle"
        case .edit:  return "square.and.pencil"
        case .agent: return "lock.open"
        }
    }

    var helpText: String {
        switch self {
        case .ask:
            return String(localized: "Looks up tables and columns. Runs no queries.")
        case .edit:
            return String(localized: "Runs queries and data changes, each after you approve it. No schema, privilege or session commands.")
        case .agent:
            return String(localized: "Also runs schema, privilege and session commands. A destructive statement waits for you every time.")
        }
    }

    var runsQueries: Bool {
        self != .ask
    }

    private var rank: Int {
        switch self {
        case .ask: 0
        case .edit: 1
        case .agent: 2
        }
    }

    func isBelow(_ other: AIChatMode) -> Bool {
        rank < other.rank
    }

    // A conversation reopened from history never runs above the level chosen now: its own level may be one the
    // user has since stepped down from.
    static func reopened(stored: AIChatMode?, current: AIChatMode) -> AIChatMode {
        guard let stored else { return current }
        return stored.rank <= current.rank ? stored : current
    }

    // Safe Mode still decides what runs; only Read-Only takes away something a level offers.
    func safeModeCap(_ level: SafeModeLevel) -> String? {
        guard runsQueries, level.blocksAllWrites else { return nil }
        return String(localized: "Safe Mode is Read-Only on this connection, so the Assistant can read but not change data.")
    }

    var systemPromptNote: String {
        switch self {
        case .ask:
            return """
                Your permission level is Schema Only. Tools are read-only: schema lookups only. You cannot run \
                queries or modify data.
                """
        case .edit:
            return """
                Your permission level is Read & Write. You can read schema and run queries and data changes, such as \
                SELECT, INSERT, UPDATE, DELETE and MERGE, via execute_query. execute_query refuses schema, privilege, \
                session and transaction commands, such as CREATE, ALTER, GRANT, SET or BEGIN, and their counterparts in \
                a database's own language, such as Redis ACL or MongoDB createIndex: they need the Full Access level. \
                Destructive statements, such as DROP, TRUNCATE or a DELETE with no WHERE, are blocked.
                """
        case .agent:
            return """
                Your permission level is Full Access. All tools are available, including destructive statements, such \
                as DROP, TRUNCATE or a DELETE with no WHERE, via confirm_destructive_operation. Safe mode policy still \
                gates execution.
                """
        }
    }
}

struct AISettings: Codable, Equatable, Sendable {
    var enabled: Bool
    var providers: [AIProviderConfig]
    var activeProviderID: UUID?
    var inlineSuggestionsEnabled: Bool
    var inlineSuggestionDebounceMs: Int
    var useAppleIntelligence: Bool
    var includeSchema: Bool
    var includeCurrentQuery: Bool
    var includeQueryResults: Bool
    var maxSchemaTables: Int
    var maxToolRoundtrips: Int
    var maxToolRoundtripsEnabled: Bool
    var defaultConnectionPolicy: AIConnectionPolicy
    // The level a new conversation starts at: the one chosen last.
    var chatMode: AIChatMode

    static let defaultInlineSuggestionDebounceMs: Int = 500
    static let inlineSuggestionDebounceRange: ClosedRange<Int> = 100...3_000
    static let defaultMaxToolRoundtrips: Int = 25
    static let maxToolRoundtripsRange: ClosedRange<Int> = 5...200
    static let maxSchemaTablesRange: ClosedRange<Int> = 1...100

    static let `default` = AISettings(
        enabled: true,
        providers: [],
        activeProviderID: nil,
        inlineSuggestionsEnabled: false,
        inlineSuggestionDebounceMs: AISettings.defaultInlineSuggestionDebounceMs,
        useAppleIntelligence: false,
        includeSchema: true,
        includeCurrentQuery: true,
        includeQueryResults: false,
        maxSchemaTables: 20,
        maxToolRoundtrips: AISettings.defaultMaxToolRoundtrips,
        maxToolRoundtripsEnabled: true,
        defaultConnectionPolicy: .askEachTime,
        chatMode: .ask
    )

    // A reset keeps the providers, whose keys can be iCloud Keychain items other Macs still use, and the switch that
    // keeps them from being used.
    var resetKeepingProviders: AISettings {
        var reset = AISettings.default
        reset.enabled = enabled
        reset.providers = providers
        reset.activeProviderID = activeProviderID
        return reset
    }

    init(
        enabled: Bool = true,
        providers: [AIProviderConfig] = [],
        activeProviderID: UUID? = nil,
        inlineSuggestionsEnabled: Bool = false,
        inlineSuggestionDebounceMs: Int = AISettings.defaultInlineSuggestionDebounceMs,
        useAppleIntelligence: Bool = false,
        includeSchema: Bool = true,
        includeCurrentQuery: Bool = true,
        includeQueryResults: Bool = false,
        maxSchemaTables: Int = 20,
        maxToolRoundtrips: Int = AISettings.defaultMaxToolRoundtrips,
        maxToolRoundtripsEnabled: Bool = true,
        defaultConnectionPolicy: AIConnectionPolicy = .askEachTime,
        chatMode: AIChatMode = .ask
    ) {
        self.enabled = enabled
        self.providers = providers
        self.activeProviderID = activeProviderID
        self.inlineSuggestionsEnabled = inlineSuggestionsEnabled
        self.inlineSuggestionDebounceMs = inlineSuggestionDebounceMs
        self.useAppleIntelligence = useAppleIntelligence
        self.includeSchema = includeSchema
        self.includeCurrentQuery = includeCurrentQuery
        self.includeQueryResults = includeQueryResults
        self.maxSchemaTables = maxSchemaTables
        self.maxToolRoundtrips = maxToolRoundtrips
        self.maxToolRoundtripsEnabled = maxToolRoundtripsEnabled
        self.defaultConnectionPolicy = defaultConnectionPolicy
        self.chatMode = chatMode
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let fallback = Self.default
        enabled = container.decodeSetting(.enabled, default: fallback.enabled)
        providers = container.decodeSettingElements(.providers)
        activeProviderID = container.decodeSetting(.activeProviderID)
        inlineSuggestionsEnabled = container.decodeSetting(.inlineSuggestionsEnabled, default: fallback.inlineSuggestionsEnabled)
        inlineSuggestionDebounceMs = container.decodeSetting(
            .inlineSuggestionDebounceMs, default: fallback.inlineSuggestionDebounceMs
        )
        useAppleIntelligence = container.decodeSetting(.useAppleIntelligence, default: fallback.useAppleIntelligence)
        includeSchema = container.decodeSetting(.includeSchema, default: fallback.includeSchema)
        includeCurrentQuery = container.decodeSetting(.includeCurrentQuery, default: fallback.includeCurrentQuery)
        includeQueryResults = container.decodeSetting(.includeQueryResults, default: fallback.includeQueryResults)
        maxSchemaTables = container.decodeSetting(.maxSchemaTables, default: fallback.maxSchemaTables)
        maxToolRoundtrips = container.decodeSetting(.maxToolRoundtrips, default: fallback.maxToolRoundtrips)
        maxToolRoundtripsEnabled = container.decodeSetting(.maxToolRoundtripsEnabled, default: fallback.maxToolRoundtripsEnabled)
        defaultConnectionPolicy = container.decodeSetting(.defaultConnectionPolicy, default: fallback.defaultConnectionPolicy)
        chatMode = container.decodeSetting(.chatMode, default: fallback.chatMode)
    }

    var activeProvider: AIProviderConfig? {
        guard let activeProviderID else { return nil }
        return providers.first(where: { $0.id == activeProviderID })
    }

    var hasActiveProvider: Bool { activeProvider != nil }

    var hasCopilotConfigured: Bool {
        providers.contains(where: { $0.type == .copilot })
    }

    var clampedInlineSuggestionDebounceMs: Int {
        min(
            max(inlineSuggestionDebounceMs, AISettings.inlineSuggestionDebounceRange.lowerBound),
            AISettings.inlineSuggestionDebounceRange.upperBound
        )
    }

    var clampedMaxToolRoundtrips: Int {
        min(
            max(maxToolRoundtrips, AISettings.maxToolRoundtripsRange.lowerBound),
            AISettings.maxToolRoundtripsRange.upperBound
        )
    }

    var effectiveMaxToolRoundtrips: Int? {
        guard maxToolRoundtripsEnabled else { return nil }
        return clampedMaxToolRoundtrips
    }

    // A synced or hand-edited value can be negative, and prefix(_:) traps on one.
    var clampedMaxSchemaTables: Int {
        min(
            max(maxSchemaTables, AISettings.maxSchemaTablesRange.lowerBound),
            AISettings.maxSchemaTablesRange.upperBound
        )
    }

    func provider(withID id: UUID) -> AIProviderConfig? {
        providers.first { $0.id == id }
    }

    func upserting(_ provider: AIProviderConfig, makeActiveIfNone: Bool) -> AISettings {
        var next = self
        if let index = next.providers.firstIndex(where: { $0.id == provider.id }) {
            next.providers[index] = provider
        } else {
            next.providers.append(provider)
        }
        if makeActiveIfNone, next.activeProvider == nil {
            next.activeProviderID = provider.id
        }
        return next
    }

    func removingProvider(_ id: UUID) -> AISettings {
        var next = self
        next.providers.removeAll { $0.id == id }
        if next.activeProviderID == id {
            next.activeProviderID = nil
        }
        return next
    }

    // A provider another Mac removed stays removed: replacing never adds one back.
    func replacingProvider(_ provider: AIProviderConfig) -> AISettings {
        guard let index = providers.firstIndex(where: { $0.id == provider.id }) else { return self }
        var next = self
        next.providers[index] = provider
        return next
    }
}

struct AITokenUsage: Codable, Equatable, Sendable {
    var inputTokens: Int
    var outputTokens: Int
    var totalTokens: Int { inputTokens + outputTokens }
}
