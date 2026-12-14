//
//  ClaudeAgentProviderTests.swift
//  TableProTests
//

import Foundation
import TableProTestSupport
@testable import TablePro
import Testing

struct ClaudeAgentProviderTests {
    @Test("Inference arguments constrain the CLI to a chat backend and end with the prompt")
    func inferenceArgumentsConstrainTheAgent() {
        let args = ClaudeAgentProvider.inferenceArguments(
            prompt: "count the users",
            model: "sonnet",
            systemPrompt: "be terse",
            mcpConfigPath: nil,
            allowedToolNames: nil
        )
        #expect(args.contains("-p"))
        #expect(args.contains("stream-json"))
        #expect(args.contains("--no-session-persistence"))
        #expect(args.contains("--strict-mcp-config"))
        #expect(args.contains("--disable-slash-commands"))
        #expect(args.contains("--model"))
        #expect(args.contains("sonnet"))
        #expect(args.contains("--system-prompt"))
        #expect(args.contains("be terse"))
        #expect(args.last == "count the users")
        #expect(args[args.count - 2] == "--")
    }

    @Test("Built-in tools are disabled so the CLI cannot touch the filesystem")
    func builtInToolsAreDisabled() {
        let args = ClaudeAgentProvider.inferenceArguments(
            prompt: "hi",
            model: "",
            systemPrompt: nil,
            mcpConfigPath: nil,
            allowedToolNames: nil
        )
        guard let index = args.firstIndex(of: "--tools") else {
            Issue.record("--tools flag missing")
            return
        }
        #expect(args[index + 1] == "")
        #expect(!args.contains("--mcp-config"))
        #expect(!args.contains("--allowedTools"))
    }

    @Test("A prompt that looks like a flag is not parsed as an option")
    func promptThatLooksLikeFlagIsNotParsedAsOption() {
        let args = ClaudeAgentProvider.inferenceArguments(
            prompt: "--dangerously-skip-permissions",
            model: "",
            systemPrompt: nil,
            mcpConfigPath: nil,
            allowedToolNames: nil
        )
        #expect(args[args.count - 2] == "--")
        #expect(args.last == "--dangerously-skip-permissions")
    }

    @Test("An MCP config path allows only TablePro's namespaced tools")
    func mcpConfigAllowsOnlyTableProTools() {
        let args = ClaudeAgentProvider.inferenceArguments(
            prompt: "hi",
            model: "",
            systemPrompt: nil,
            mcpConfigPath: "/tmp/config.json",
            allowedToolNames: nil
        )
        #expect(args.contains("--mcp-config"))
        #expect(args.contains("/tmp/config.json"))
        guard let index = args.firstIndex(of: "--allowedTools") else {
            Issue.record("--allowedTools flag missing")
            return
        }
        #expect(args[index + 1] == "mcp__tablepro__*")
    }

    @Test("An Ask grant names the seven schema tools to the CLI instead of the whole server")
    func askGrantNamesItsTools() {
        let args = ClaudeAgentProvider.inferenceArguments(
            prompt: "hi",
            model: "",
            systemPrompt: nil,
            mcpConfigPath: "/tmp/config.json",
            allowedToolNames: MCPToolProfile.schemaLookup.toolNames.sorted()
        )
        guard let index = args.firstIndex(of: "--allowedTools") else {
            Issue.record("--allowedTools flag missing")
            return
        }
        #expect(args[index + 1] == [
            "mcp__tablepro__describe_table",
            "mcp__tablepro__get_connection_status",
            "mcp__tablepro__get_table_ddl",
            "mcp__tablepro__list_connections",
            "mcp__tablepro__list_databases",
            "mcp__tablepro__list_schemas",
            "mcp__tablepro__list_tables"
        ].joined(separator: ","))
        #expect(!args.contains("mcp__tablepro__*"))
    }

    @Test("Partial message deltas decode as incremental text")
    func partialMessageDeltasDecodeAsText() {
        let line = """
        {"type":"stream_event","event":{"delta":{"type":"text_delta","text":"SELECT"}}}
        """
        #expect(ClaudeAgentProvider.decodeEvent(line) == .text("SELECT"))
    }

    @Test("Non-text deltas and unknown event types are ignored")
    func unrelatedEventsAreIgnored() {
        let thinking = """
        {"type":"stream_event","event":{"delta":{"type":"thinking_delta","text":"hmm"}}}
        """
        #expect(ClaudeAgentProvider.decodeEvent(thinking) == nil)
        #expect(ClaudeAgentProvider.decodeEvent(#"{"type":"system","subtype":"init"}"#) == nil)
        #expect(ClaudeAgentProvider.decodeEvent("not json") == nil)
    }

    @Test("A failed result surfaces its message even when subtype claims success")
    func failedResultSurfacesMessage() {
        let line = """
        {"subtype":"success","is_error":true,"result":"Not logged in · Please run /login","type":"result"}
        """
        #expect(ClaudeAgentProvider.decodeEvent(line) == .failure("Not logged in · Please run /login"))
    }

    @Test("A successful result reports token usage")
    func successfulResultReportsUsage() {
        let line = """
        {"is_error":false,"type":"result","usage":{"input_tokens":120,"output_tokens":40}}
        """
        guard case .usage(let usage) = ClaudeAgentProvider.decodeEvent(line) else {
            Issue.record("expected usage event")
            return
        }
        #expect(usage.inputTokens == 120)
        #expect(usage.outputTokens == 40)
    }
}

struct ClaudeAgentCLITests {
    @Test("Auth status decodes a signed-in subscription account")
    func authStatusDecodesSubscription() {
        let output = """
        {"loggedIn":true,"authMethod":"claude.ai","email":"a@b.com","subscriptionType":"max"}
        """
        let status = ClaudeAgentCLI.decodeAuthStatus(output)
        #expect(status?.loggedIn == true)
        #expect(status?.accountDescription == "a@b.com")
        #expect(status?.planDescription == "Max")
    }

    @Test("Auth status tolerates leading banner noise from the shell")
    func authStatusTolerantOfNoise() {
        let output = "some banner\n{\"loggedIn\":false}\n"
        #expect(ClaudeAgentCLI.decodeAuthStatus(output)?.loggedIn == false)
        #expect(ClaudeAgentCLI.decodeAuthStatus("no json here") == nil)
    }

    @Test("Version parsing and the minimum version gate")
    func versionGate() {
        #expect(ClaudeAgentCLI.parseVersion("2.1.220 (Claude Code)") == "2.1.220")
        #expect(ClaudeAgentCLI.parseVersion("garbage") == nil)
        #expect(ClaudeAgentCLI.meetsMinimumVersion("2.1.220"))
        #expect(ClaudeAgentCLI.meetsMinimumVersion("2.2.0"))
        #expect(!ClaudeAgentCLI.meetsMinimumVersion("2.1.100"))
        #expect(!ClaudeAgentCLI.meetsMinimumVersion(nil))
    }

    @Test("Subscription auth is not silently overridden by an inherited API key")
    func subscriptionAuthIsNotOverriddenByInheritedKey() async {
        let cli = ClaudeAgentCLI(tools: ToolEnvironmentStub(path: "/usr/bin:/bin"))
        let environment = await cli.environment(for: URL(fileURLWithPath: "/usr/bin/claude"), additional: [:])
        #expect(environment["ANTHROPIC_API_KEY"] == nil)
        #expect(environment["ANTHROPIC_AUTH_TOKEN"] == nil)
    }
}

struct ClaudeAgentDisclosureTests {
    @Test("Every note carries text and a unique identifier")
    func notesAreWellFormed() {
        let notes = ClaudeAgentDisclosure.notes
        #expect(!notes.isEmpty)
        #expect(Set(notes.map(\.id)).count == notes.count)
        #expect(notes.allSatisfy { !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty })
        #expect(!ClaudeAgentDisclosure.supportedAlternative.isEmpty)
    }

    @Test("The unsupported path and the subscription terms are called out as cautions")
    func termsAndSupportAreCautions() {
        let cautions = ClaudeAgentDisclosure.notes.filter { $0.severity == .caution }.map(\.id)
        #expect(cautions.contains("terms"))
        #expect(cautions.contains("unsupported-path"))
    }

    @Test("Cautions are listed before the supporting details")
    func cautionsComeFirst() {
        let severities = ClaudeAgentDisclosure.notes.map(\.severity)
        let firstDetail = severities.firstIndex(of: .detail) ?? severities.count
        #expect(!severities[firstDetail...].contains(.caution))
    }

    @Test("The note about ignored API keys matches what the CLI environment does")
    func ignoredAPIKeyNoteMatchesBehaviour() async {
        #expect(ClaudeAgentDisclosure.notes.contains { $0.id == "api-key-ignored" })
        let cli = ClaudeAgentCLI(tools: ToolEnvironmentStub(path: "/usr/bin:/bin"))
        let environment = await cli.environment(for: URL(fileURLWithPath: "/usr/bin/claude"))
        #expect(environment["ANTHROPIC_API_KEY"] == nil)
        #expect(environment["ANTHROPIC_AUTH_TOKEN"] == nil)
    }
}

struct AgentCLIDiscoveryTests {
    // The login shell's PATH has none of these folders: a Dock launch sees what launchd gives it.
    private static let shellPath = "/usr/bin:/bin"

    @Test("A node-installed CLI is found through the node family and brings its folder's node", arguments: [
        ".volta/bin",
        ".bun/bin",
        ".nvm/versions/node/v20.11.1/bin",
    ])
    func findsNodeInstalledCLI(layout: String) async throws {
        let folder = "/Users/tester/\(layout)"
        let tools = ToolEnvironmentStub(path: Self.shellPath) { names, family, _ in
            guard family == .node, names == ["claude"] else { return .notFound(searched: [Self.shellPath]) }
            return .found(path: folder + "/claude", source: .fallback)
        }
        let discovery = AgentCLIDiscovery(toolNames: ["claude"], tools: tools)

        let executable = try #require(await discovery.resolveExecutable(override: nil))
        #expect(executable.path == folder + "/claude")

        let environment = await discovery.makeEnvironment(for: executable, base: ["PATH": "/usr/bin:/bin:/usr/sbin:/sbin"])
        #expect(environment["PATH"] == folder + ":" + Self.shellPath)
    }

    @Test("A CLI outside node's folder also gets the folder the lookup found node in")
    func cliOutsideNodeFolderGetsNode() async throws {
        let cliFolder = "/Users/tester/.npm-global/bin"
        let nodeFolder = "/Users/tester/.nvm/versions/node/v20.11.1/bin"
        let tools = ToolEnvironmentStub(path: Self.shellPath) { names, _, _ in
            switch names {
            case ["claude"]: .found(path: cliFolder + "/claude", source: .fallback)
            case ["node"]: .found(path: nodeFolder + "/node", source: .fallback)
            default: .notFound(searched: [Self.shellPath])
            }
        }
        let discovery = AgentCLIDiscovery(toolNames: ["claude"], tools: tools)
        let executable = try #require(await discovery.resolveExecutable(override: nil))

        let environment = await discovery.makeEnvironment(for: executable, base: [:])

        #expect(environment["PATH"] == [cliFolder, nodeFolder, Self.shellPath].joined(separator: ":"))
    }

    @Test("A CLI on the login shell's PATH keeps that PATH as it is")
    func cliOnShellPathKeepsPath() async {
        let environment = AgentCLIDiscovery.environment(
            ToolEnvironmentStub(path: "/opt/homebrew/bin:/usr/bin").toolEnvironment,
            for: URL(fileURLWithPath: "/opt/homebrew/bin/claude"),
            base: ["PATH": "/usr/bin", "HOME": "/Users/tester"]
        )
        #expect(environment["PATH"] == "/opt/homebrew/bin:/usr/bin")
        #expect(environment["HOME"] == "/Users/tester")
    }

    @Test("An override is passed to the lookup, and one that is not executable fails closed")
    func overrideFailsClosed() async {
        let tools = ToolEnvironmentStub(path: Self.shellPath) { _, _, overridePath in
            guard let overridePath else { return .found(path: "/usr/bin/claude", source: .shellPath) }
            return overridePath == "/custom/claude"
                ? .found(path: overridePath, source: .override)
                : .overrideNotExecutable(path: overridePath)
        }
        let discovery = AgentCLIDiscovery(toolNames: ["claude"], tools: tools)
        #expect(await discovery.resolveExecutable(override: "/custom/claude")?.path == "/custom/claude")
        #expect(await discovery.resolveExecutable(override: "/missing/claude") == nil)
        #expect(await discovery.resolveExecutable(override: "  ")?.path == "/usr/bin/claude")
    }

    @Test("A CLI the lookup does not find is not installed")
    func missingCLIIsNotInstalled() async {
        let cli = ClaudeAgentCLI(tools: ToolEnvironmentStub(path: "/nonexistent-\(UUID().uuidString)"))
        #expect(await cli.isInstalled() == false)
    }
}

struct ClaudeAgentServiceTests {
    @Test("A status check waiting on the login shell leaves the main actor free")
    func pendingLookupLeavesMainActorFree() async throws {
        let tools = PendingToolEnvironment(path: "/nonexistent-\(UUID().uuidString)")
        let service = await ClaudeAgentService(cli: ClaudeAgentCLI(tools: tools))
        await service.refreshStatus()
        await tools.gate.arrived(1)

        let answered = await BoundedCall.result(within: .seconds(2)) { await MainActor.run { true } }
        #expect(answered == true)
        #expect(await service.state == .unknown)
        #expect(await service.isRefreshing)

        await tools.gate.open()
        try await waitUntil { await service.state == .notInstalled }
        #expect(await service.isRefreshing == false)
    }
}

struct ClaudeAgentMCPBridgeTests {
    @Test("The MCP config carries the bearer token and TablePro's server name")
    func configCarriesScopedToken() throws {
        let endpoint = try #require(URL(string: "http://127.0.0.1:23508/mcp"))
        let payload = try #require(
            ClaudeAgentMCPBridge.configPayload(endpoint: endpoint, token: "tp_secret")
        )
        let json = try JSONSerialization.jsonObject(with: try #require(payload.data(using: .utf8)))
        let servers = try #require((json as? [String: Any])?["mcpServers"] as? [String: Any])
        let server = try #require(servers["tablepro"] as? [String: Any])
        #expect(server["type"] as? String == "http")
        #expect(server["url"] as? String == "http://127.0.0.1:23508/mcp")
        let headers = try #require(server["headers"] as? [String: String])
        #expect(headers["Authorization"] == "Bearer tp_secret")
    }
}

struct ClaudeAgentRegistrationTests {
    @Test("Claude Agent needs no API key, so the settings sheet shows no key field")
    func claudeAgentUsesNoAPIKey() {
        #expect(AIProviderType.claudeAgent.authStyle == .none)
        #expect(!AIProviderType.claudeAgent.authStyle.usesAPIKey)
    }

    @Test("Claude Agent is registered and builds the CLI-backed transport")
    func claudeAgentIsRegistered() throws {
        AIProviderRegistration.registerAll()
        let descriptor = try #require(
            AIProviderRegistry.shared.descriptor(for: AIProviderType.claudeAgent.rawValue)
        )
        #expect(AIProviderType.claudeAgent.displayName == "Claude Agent")
        #expect(!descriptor.allowsEndpointConfiguration)
        #expect(descriptor.fetchesModelList)

        let config = AIProviderConfig(type: .claudeAgent, model: "sonnet")
        #expect(descriptor.makeProvider(config, nil) is ClaudeAgentProvider)
    }

    // The aliases follow each line's newest model; `default` is the account's own and sends no --model.
    @Test("Claude Agent lists the CLI's aliases with the account default first")
    func claudeAgentModels() async throws {
        let models = try await ClaudeAgentProvider(model: "").fetchAvailableModels()
        #expect(models.map(\.id) == ["default", "opus", "sonnet", "haiku"])
        #expect(models.first?.isProviderDefault == true)
        let arguments = ClaudeAgentProvider.inferenceArguments(
            prompt: "hi", model: "default", systemPrompt: nil, mcpConfigPath: nil, allowedToolNames: nil
        )
        #expect(!arguments.contains("--model"))
    }
}
