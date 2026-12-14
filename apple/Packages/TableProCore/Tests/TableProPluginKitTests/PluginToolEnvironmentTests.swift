//
//  PluginToolEnvironmentTests.swift
//  TableProPluginKitTests
//

import Foundation
import TableProPluginKit
import Testing

// One process-wide value, so the cases run one at a time and each puts it back.
@Suite(.serialized)
struct PluginToolEnvironmentTests {
    private let launched = ["PATH": "/usr/bin:/bin", "HOME": "/Users/alice", "LANG": "en_US.UTF-8"]

    @Test("Before the host resolves, the environment passes through unchanged")
    func unresolvedKeepsTheEnvironment() {
        let saved = PluginToolEnvironment.path
        defer { PluginToolEnvironment.update(path: saved) }
        PluginToolEnvironment.update(path: nil)

        #expect(PluginToolEnvironment.path == nil)
        #expect(PluginToolEnvironment.applying(to: launched) == launched)
    }

    @Test("A resolved PATH replaces PATH and nothing else")
    func resolvedReplacesOnlyPath() {
        let saved = PluginToolEnvironment.path
        defer { PluginToolEnvironment.update(path: saved) }
        let resolved = "/opt/homebrew/bin:/Users/alice/.local/bin:/usr/bin:/bin"
        PluginToolEnvironment.update(path: resolved)

        let applied = PluginToolEnvironment.applying(to: launched)
        #expect(applied["PATH"] == resolved)
        #expect(applied["HOME"] == "/Users/alice")
        #expect(applied["LANG"] == "en_US.UTF-8")
        #expect(applied.count == launched.count)
        #expect(PluginToolEnvironment.applying(to: [:]) == ["PATH": resolved])
    }

    @Test("Resolving runs the host's reading, and returns at once when no host installed one")
    func resolveAwaitsTheHost() async {
        let saved = PluginToolEnvironment.path
        defer {
            PluginToolEnvironment.install(resolver: nil)
            PluginToolEnvironment.update(path: saved)
        }
        PluginToolEnvironment.update(path: nil)
        await PluginToolEnvironment.resolve()
        #expect(PluginToolEnvironment.path == nil)

        let resolved = "/Users/alice/.local/bin:/usr/bin:/bin"
        PluginToolEnvironment.install {
            PluginToolEnvironment.update(path: resolved)
        }
        await PluginToolEnvironment.resolve()

        #expect(PluginToolEnvironment.path == resolved)
    }

    @Test("An empty PATH from the host counts as unresolved")
    func emptyPathIsUnresolved() {
        let saved = PluginToolEnvironment.path
        defer { PluginToolEnvironment.update(path: saved) }
        PluginToolEnvironment.update(path: "")

        #expect(PluginToolEnvironment.path == nil)
        #expect(PluginToolEnvironment.applying(to: launched) == launched)
    }
}
