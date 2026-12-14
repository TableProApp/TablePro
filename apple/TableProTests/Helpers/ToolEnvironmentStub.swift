import Foundation
import TableProProcess
import TableProTestSupport
@testable import TablePro

// Answers from a PATH the test picks, so no test reads the real login shell.
struct ToolEnvironmentStub: ToolEnvironmentProviding {
    typealias Lookup = @Sendable (_ names: [String], _ family: ToolFamily, _ overridePath: String?) -> ToolLocation

    let path: String
    private let lookup: Lookup?

    init(path: String, lookup: Lookup? = nil) {
        self.path = path
        self.lookup = lookup
    }

    static let nothingInstalled = ToolEnvironmentStub(path: "/usr/bin:/bin") { _, _, _ in
        .notFound(searched: ["/usr/bin", "/bin"])
    }

    var toolEnvironment: ToolEnvironment {
        ToolEnvironment(path: path, toolchain: [:], generation: 1, isResolved: true)
    }

    func environment() async -> ToolEnvironment {
        toolEnvironment
    }

    func locate(_ names: [String], family: ToolFamily, overridePath: String?) async -> ToolLocation {
        if let lookup { return lookup(names, family, overridePath) }
        if let overridePath {
            guard FileManager.default.isExecutableFile(atPath: overridePath) else {
                return .overrideNotExecutable(path: overridePath)
            }
            return .found(path: overridePath, source: .override)
        }
        for name in names {
            if let found = ProcessEnvironment.executable(named: name, in: ["PATH": path]) {
                return .found(path: found, source: .shellPath)
            }
        }
        return .notFound(searched: path.split(separator: ":").map(String.init))
    }
}

// A login shell that has not answered yet: every call waits on the gate.
struct PendingToolEnvironment: ToolEnvironmentProviding {
    let gate = AsyncGate()
    let answer: ToolEnvironmentStub

    init(path: String = "/usr/bin:/bin") {
        answer = ToolEnvironmentStub(path: path)
    }

    init(answer: ToolEnvironmentStub) {
        self.answer = answer
    }

    func environment() async -> ToolEnvironment {
        await gate.wait()
        return await answer.environment()
    }

    func locate(_ names: [String], family: ToolFamily, overridePath: String?) async -> ToolLocation {
        await gate.wait()
        return await answer.locate(names, family: family, overridePath: overridePath)
    }
}

// A PATH that changes between reads, for checking that a caller reads it at use rather than once.
final class ChangingToolEnvironment: ToolEnvironmentProviding, @unchecked Sendable {
    private let lock = NSLock()
    private var current: String

    init(path: String) {
        current = path
    }

    var path: String {
        get { lock.withLock { current } }
        set { lock.withLock { current = newValue } }
    }

    func environment() async -> ToolEnvironment {
        await ToolEnvironmentStub(path: path).environment()
    }

    func locate(_ names: [String], family: ToolFamily, overridePath: String?) async -> ToolLocation {
        await ToolEnvironmentStub(path: path).locate(names, family: family, overridePath: overridePath)
    }
}
