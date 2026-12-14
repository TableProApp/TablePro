import Foundation

// Every tool lookup and child PATH reads the login shell's environment through this, so a test hands in its own.
protocol ToolEnvironmentProviding: Sendable {
    func environment() async -> ToolEnvironment
    func locate(_ names: [String], family: ToolFamily, overridePath: String?) async -> ToolLocation
}

extension ShellEnvironmentService: ToolEnvironmentProviding {}

extension ToolEnvironmentProviding {
    // A lookup stats folders, so it never runs on the caller's actor, the main one included.
    @concurrent
    func executablePath(_ name: String, family: ToolFamily = .other) async -> String? {
        guard case .found(let path, _) = await locate([name], family: family, overridePath: nil) else { return nil }
        return path
    }
}
