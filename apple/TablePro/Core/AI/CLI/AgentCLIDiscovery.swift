//
//  AgentCLIDiscovery.swift
//  TablePro
//

import Foundation

struct AgentCLIDiscovery: Sendable {
    let toolNames: [String]
    let tools: any ToolEnvironmentProviding

    init(toolNames: [String], tools: any ToolEnvironmentProviding = ShellEnvironmentService.shared) {
        self.toolNames = toolNames
        self.tools = tools
    }

    // An override that is not an executable file fails closed rather than fall back to another copy.
    @concurrent func resolveExecutable(override: String?) async -> URL? {
        var overridePath: String?
        if let override, !override.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            overridePath = (override as NSString).expandingTildeInPath
        }
        guard case .found(let path, _) = await tools.locate(toolNames, family: .node, overridePath: overridePath) else {
            return nil
        }
        return URL(fileURLWithPath: path)
    }

    func makeEnvironment(
        for executable: URL,
        base: [String: String] = ProcessInfo.processInfo.environment,
        removingKeys: Set<String> = [],
        adding overrides: [String: String] = [:]
    ) async -> [String: String] {
        await Self.launchEnvironment(
            tools: tools,
            for: executable,
            base: base,
            removingKeys: removingKeys,
            adding: overrides
        )
    }

    static func launchEnvironment(
        tools: any ToolEnvironmentProviding,
        for executable: URL,
        base: [String: String],
        removingKeys: Set<String> = [],
        adding overrides: [String: String] = [:]
    ) async -> [String: String] {
        let toolEnvironment = await tools.environment()
        var runtimeFolder: String?
        if case .found(let node, _) = await tools.locate(["node"], family: .node, overridePath: nil) {
            runtimeFolder = URL(fileURLWithPath: node).deletingLastPathComponent().path
        }
        return environment(
            toolEnvironment,
            for: executable,
            runtimeFolder: runtimeFolder,
            base: base,
            removingKeys: removingKeys,
            adding: overrides
        )
    }

    // An npm-installed CLI starts with `#!/usr/bin/env node`: its own folder comes first, then the folder the lookup
    // found node in, which a CLI in ~/.npm-global/bin or ~/.bun/bin needs when node lives under a version manager.
    static func environment(
        _ toolEnvironment: ToolEnvironment,
        for executable: URL,
        runtimeFolder: String? = nil,
        base: [String: String],
        removingKeys: Set<String> = [],
        adding overrides: [String: String] = [:]
    ) -> [String: String] {
        var environment = toolEnvironment.applying(to: base.filter { !removingKeys.contains($0.key) })
        var entries = (environment["PATH"] ?? "").split(separator: ":").map(String.init)
        let folders = [executable.deletingLastPathComponent().path] + [runtimeFolder].compactMap { $0 }
        for folder in folders.reversed() where !entries.contains(folder) {
            entries.insert(folder, at: 0)
        }
        environment["PATH"] = entries.joined(separator: ":")
        environment.merge(overrides) { _, override in override }
        return environment
    }

    static func compareVersions(_ lhs: String, _ rhs: String) -> ComparisonResult {
        let left = versionComponents(lhs)
        let right = versionComponents(rhs)
        for index in 0 ..< max(left.count, right.count) {
            let leftValue = index < left.count ? left[index] : 0
            let rightValue = index < right.count ? right[index] : 0
            if leftValue != rightValue {
                return leftValue < rightValue ? .orderedAscending : .orderedDescending
            }
        }
        return .orderedSame
    }

    private static func versionComponents(_ value: String) -> [Int] {
        value
            .trimmingCharacters(in: CharacterSet(charactersIn: "v"))
            .split(separator: ".")
            .map { Int($0) ?? 0 }
    }
}
