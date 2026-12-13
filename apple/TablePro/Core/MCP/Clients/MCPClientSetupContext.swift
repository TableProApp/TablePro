import Foundation
import TableProMCPClients

struct MCPClientSetupContext: Sendable {
    let home: String
    let environment: [String: String]
    let bridgePath: String
    let workspace: any MCPClientWorkspace
    let tools: any ToolEnvironmentProviding
    let isExecutable: @Sendable (String) -> Bool

    init(
        home: String,
        environment: [String: String],
        bridgePath: String,
        workspace: any MCPClientWorkspace = SystemMCPClientWorkspace(),
        tools: any ToolEnvironmentProviding = ShellEnvironmentService.shared,
        isExecutable: @escaping @Sendable (String) -> Bool = { FileManager.default.isExecutableFile(atPath: $0) }
    ) {
        self.home = home
        self.environment = environment
        self.bridgePath = bridgePath
        self.workspace = workspace
        self.tools = tools
        self.isExecutable = isExecutable
    }

    // A sandboxed run or a device profile reads and writes client settings in a home of its own, never the real one.
    static func live(storage: AppStorageEnvironment = .shared, bundle: Bundle = .main) -> MCPClientSetupContext {
        let bridgePath = bundle.bundleURL.appendingPathComponent("Contents/MacOS/tablepro-mcp").path
        guard !storage.isProductionStore else {
            return MCPClientSetupContext(
                home: NSHomeDirectory(),
                environment: ProcessInfo.processInfo.environment,
                bridgePath: bridgePath
            )
        }
        return MCPClientSetupContext(
            home: storage.supportDirectory.appendingPathComponent("ClientHome", isDirectory: true).path,
            environment: [:],
            bridgePath: bridgePath
        )
    }

    func expand(_ path: String) -> String {
        MCPPathExpander.expand(path, home: home, environment: environment)
    }

    func displayPath(_ path: String) -> String {
        guard path.hasPrefix(home + "/") else { return path }
        return "~" + path.dropFirst(home.count)
    }

    // Read at each run, never kept from when this context was made, so a refreshed login shell PATH reaches the command.
    func processEnvironment(for executable: URL) async -> [String: String] {
        await AgentCLIDiscovery.launchEnvironment(
            tools: tools,
            for: executable,
            base: environment,
            adding: ["HOME": home]
        )
    }

    // The copy the login shell would run comes first; the catalog's install folders are the fallback.
    @concurrent
    func executable(named name: String, catalogPaths: [String]) async -> URL? {
        if case .found(let path, _) = await tools.locate([name], family: .node, overridePath: nil) {
            return URL(fileURLWithPath: path)
        }
        return catalogPaths.map(expand).first(where: isExecutable).map { URL(fileURLWithPath: $0) }
    }
}
