import Foundation
@testable import TablePro
import TableProProcess
import Testing

struct ShellEnvironmentServiceTests {
    @Test("Applying replaces PATH and keeps every other variable")
    func applyingReplacesPath() {
        let environment = ToolEnvironment(
            path: "/opt/homebrew/bin:/usr/bin",
            toolchain: ["DOTNET_ROOT": "/usr/local/share/dotnet"],
            generation: 2,
            isResolved: true
        )

        let applied = environment.applying(to: ["PATH": "/usr/bin:/bin", "HOME": "/Users/me", "LANG": "en_US.UTF-8"])

        #expect(applied == ["PATH": "/opt/homebrew/bin:/usr/bin", "HOME": "/Users/me", "LANG": "en_US.UTF-8"])
    }

    @Test("Applying adds PATH where there was none")
    func applyingAddsPath() {
        let environment = ToolEnvironment(path: "/usr/local/bin:/usr/bin", toolchain: [:], generation: 1, isResolved: true)

        #expect(environment.applying(to: ["HOME": "/Users/me"]) == ["HOME": "/Users/me", "PATH": "/usr/local/bin:/usr/bin"])
    }

    @Test("An empty PATH leaves the environment as it was")
    func emptyPathChangesNothing() {
        let environment = ToolEnvironment(path: "", toolchain: [:], generation: 1, isResolved: false)

        #expect(environment.applying(to: ["PATH": "/usr/bin"]) == ["PATH": "/usr/bin"])
    }

    @Test("The fallback is unresolved and searches every tool folder")
    func fallbackSearchesToolFolders() {
        let fallback = ToolEnvironment.fallback
        let folders = fallback.path.split(separator: ":").map(String.init)

        #expect(!fallback.isResolved)
        #expect(fallback.generation == 0)
        #expect(fallback.toolchain.isEmpty)
        #expect(ProcessEnvironment.toolSearchPaths.allSatisfy { folders.contains($0) })
        #expect(folders.allSatisfy { $0.hasPrefix("/") })
    }
}
