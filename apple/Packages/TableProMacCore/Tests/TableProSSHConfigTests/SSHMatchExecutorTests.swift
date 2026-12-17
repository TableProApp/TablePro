import Foundation
import Testing

@testable import TableProSSHConfig

struct SSHMatchExecutorTests {
    @Test("Exit 0 matches")
    func exitZeroMatches() {
        #expect(SSHMatchExecutor.evaluate(command: "true"))
    }

    @Test("Non-zero exit does not match")
    func nonZeroDoesNotMatch() {
        #expect(!SSHMatchExecutor.evaluate(command: "false"))
    }

    @Test("The command runs with the environment its caller hands in")
    func runsWithGivenEnvironment() {
        let environment = ["PATH": "/opt/shell/bin:/usr/bin:/bin"]
        #expect(SSHMatchExecutor.evaluate(
            command: #"[ "$PATH" = "/opt/shell/bin:/usr/bin:/bin" ]"#,
            timeout: SSHMatchExecutor.timeoutSeconds,
            environment: environment
        ))
        #expect(!SSHMatchExecutor.evaluate(
            command: #"[ "$PATH" = "/elsewhere" ]"#,
            timeout: SSHMatchExecutor.timeoutSeconds,
            environment: environment
        ))
    }

    @Test("The live resolver reads the Match exec environment at each run")
    func liveResolverReadsEnvironmentAtRun() {
        let reads = ReadCounter()
        let resolver = ResolverEnvironment.live(matchExecEnvironment: {
            reads.increment()
            return ["PATH": "/usr/bin:/bin"]
        })
        #expect(resolver.runShell("true"))
        #expect(resolver.runShell("true"))
        #expect(reads.count == 2)
    }

    @Test("Empty command does not match")
    func emptyDoesNotMatch() {
        #expect(!SSHMatchExecutor.evaluate(command: ""))
        #expect(!SSHMatchExecutor.evaluate(command: "   "))
    }

    // Process hands U+037E over as `;`, so the shell would have run the touch.
    @Test("A command the launcher refuses never runs and does not match")
    func refusedCommandDoesNotRun() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("match-exec-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let marker = folder.appendingPathComponent("ran")

        #expect(!SSHMatchExecutor.evaluate(command: "true\u{37E}touch \(marker.path)"))
        #expect(!FileManager.default.fileExists(atPath: marker.path))
        #expect(!SSHMatchExecutor.evaluate(command: "true\u{0}"))
    }

    @Test("Slow command times out and does not match")
    func timeoutDoesNotMatch() {
        #expect(SSHMatchExecutor.timeoutSeconds > 0)
        #expect(SSHMatchExecutor.timeoutSeconds < 6, "The connect path must stop a 6 second command")
        #expect(!SSHMatchExecutor.evaluate(command: "sleep 6", timeout: 0.1))
    }
}

private final class ReadCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var value = 0

    var count: Int { lock.withLock { value } }

    func increment() {
        lock.withLock { value += 1 }
    }
}
