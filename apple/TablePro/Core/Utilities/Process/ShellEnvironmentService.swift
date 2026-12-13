//
//  ShellEnvironmentService.swift
//  TablePro
//

import Foundation
import os
import TableProFFI
import TableProPluginKit
import TableProProcess

enum ToolFamily: Sendable, Equatable {
    case postgres, mySQL, sqlite, mongo, node, dotnet, other
}

struct ToolEnvironment: Sendable, Equatable {
    let path: String
    let toolchain: [String: String]
    let generation: UInt64
    let isResolved: Bool

    // launchd's PATH plus the package managers' folders: what a child gets when the core cannot answer.
    static let fallback: ToolEnvironment = {
        let path = ProcessEnvironment.addingToolSearchPaths(to: ProcessInfo.processInfo.environment)["PATH"] ?? ""
        return ToolEnvironment(path: path, toolchain: [:], generation: 0, isResolved: false)
    }()

    func applying(to environment: [String: String]) -> [String: String] {
        guard !path.isEmpty else { return environment }
        var result = environment
        result["PATH"] = path
        return result
    }
}

enum ToolLocation: Sendable, Equatable {
    enum Source: Sendable, Equatable {
        case override, shellPath, fallback
    }

    case found(path: String, source: Source)
    case notFound(searched: [String])
    case overrideNotExecutable(path: String)
}

// The login shell's PATH and the tools it finds, read once by the core and shared by every lookup (core ADR 0131).
final class ShellEnvironmentService: Sendable {
    static let shared = ShellEnvironmentService()

    private static let logger = Logger(subsystem: "com.TablePro", category: "ShellEnvironment")

    private let published = OSAllocatedUnfairLock<ToolEnvironment?>(initialState: nil)

    var lastKnown: ToolEnvironment? {
        published.withLock { $0 }
    }

    // The shell's rc files can take seconds, so the first reading starts at launch, off the main thread.
    func start() {
        PluginToolEnvironment.install { [self] in
            _ = await environment()
        }
        Task.detached(priority: .utility) { [self] in
            _ = await environment()
        }
    }

    func environment() async -> ToolEnvironment {
        do {
            let info = try await TableProFFI.toolEnvironment()
            return publish(ToolEnvironment(info))
        } catch {
            Self.logger.error("The core could not read the tool environment: \(error.publicLogShape, privacy: .public)")
            return lastKnown ?? .fallback
        }
    }

    func refresh() async -> ToolEnvironment {
        do {
            let info = try await TableProFFI.refreshToolEnvironment()
            return publish(ToolEnvironment(info))
        } catch {
            Self.logger.error("The core could not refresh the tool environment: \(error.publicLogShape, privacy: .public)")
            return lastKnown ?? .fallback
        }
    }

    func locate(_ names: [String], family: ToolFamily = .other, overridePath: String? = nil) async -> ToolLocation {
        do {
            let lookup = try await TableProFFI.locateTool(names: names, family: family.kind, overridePath: overridePath)
            return ToolLocation(lookup)
        } catch {
            return await Self.locateWithoutCore(names, overridePath: overridePath, in: lastKnown ?? .fallback)
        }
    }

    func locateAll(_ names: [String], family: ToolFamily = .other) async -> [(path: String, source: ToolLocation.Source)] {
        do {
            let tools = try await TableProFFI.locateTools(names: names, family: family.kind)
            return tools.map { (path: $0.path, source: ToolLocation.Source($0.source)) }
        } catch {
            let location = await Self.locateWithoutCore(names, overridePath: nil, in: lastKnown ?? .fallback)
            guard case .found(let path, let source) = location else { return [] }
            return [(path: path, source: source)]
        }
    }

    // Plugins read PATH through PluginKit; a reading older than the one already kept never replaces it.
    private func publish(_ environment: ToolEnvironment) -> ToolEnvironment {
        published.withLock { current in
            if let current, current.generation >= environment.generation {
                return current
            }
            current = environment
            PluginToolEnvironment.update(path: environment.path)
            return environment
        }
    }

    // Stats folders, so it never runs on the caller's actor.
    @concurrent
    private static func locateWithoutCore(
        _ names: [String],
        overridePath: String?,
        in environment: ToolEnvironment
    ) async -> ToolLocation {
        if let overridePath, !overridePath.isEmpty {
            let expanded = (overridePath as NSString).expandingTildeInPath
            guard expanded.hasPrefix("/"), isExecutableFile(expanded) else {
                return .overrideNotExecutable(path: expanded)
            }
            return .found(path: expanded, source: .override)
        }
        let searched = environment.applying(to: [:])
        for name in names {
            if let path = ProcessEnvironment.executable(named: name, in: searched) {
                return .found(path: path, source: .shellPath)
            }
        }
        return .notFound(searched: environment.path.split(separator: ":").map(String.init))
    }

    private static func isExecutableFile(_ path: String) -> Bool {
        var isDirectory: ObjCBool = false
        let manager = FileManager.default
        return manager.fileExists(atPath: path, isDirectory: &isDirectory) && !isDirectory.boolValue
            && manager.isExecutableFile(atPath: path)
    }
}

extension ToolEnvironment {
    init(_ info: ToolEnvironmentInfo) {
        let resolved = switch info.state {
        case .resolved, .inherited: true
        case .sandboxed, .unsupported, .failed: false
        }
        let toolchain = Dictionary(info.toolchain.map { ($0.name, $0.value) }) { _, last in last }
        self.init(path: info.path, toolchain: toolchain, generation: info.generation, isResolved: resolved)
    }
}

extension ToolFamily {
    var kind: ToolFamilyKind {
        switch self {
        case .postgres: .postgres
        case .mySQL: .mySql
        case .sqlite: .sqlite
        case .mongo: .mongo
        case .node: .node
        case .dotnet: .dotnet
        case .other: .other
        }
    }
}

extension ToolLocation {
    init(_ lookup: ToolLookup) {
        switch lookup {
        case .found(let tool):
            self = .found(path: tool.path, source: Source(tool.source))
        case .notFound(let searched, _):
            self = .notFound(searched: searched)
        case .overrideNotExecutable(let path):
            self = .overrideNotExecutable(path: path)
        }
    }
}

extension ToolLocation.Source {
    init(_ source: ToolSource) {
        self = switch source {
        case .override: .override
        case .shellPath: .shellPath
        case .fallback: .fallback
        }
    }
}
