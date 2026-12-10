import Foundation

// The iOS test bundle links this target too, and Foundation has no Process there.
#if os(macOS)
// A child spawned by Process copies every descriptor open at that moment: one Foundation's Pipe made, for its whole
// life, and even a close-on-exec one until its exec. A test that needs a pipe end nobody else holds makes and drops it
// in `exclusively`, which no spawn through `run` overlaps.
public enum ChildSpawn {
    private static let lock = NSLock()

    public static func run(_ process: Process) throws {
        try lock.withLock { try process.run() }
    }

    public static func exclusively<Value>(_ body: () throws -> Value) rethrows -> Value {
        try lock.withLock(body)
    }
}
#endif
