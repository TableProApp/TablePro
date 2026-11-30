import Foundation

// The requests running on a Snowflake session that the user's driver and the pooled metadata drivers share, so a Stop
// aborts its own owner's work and nothing else. It never aborts the host's cleanup: a ROLLBACK or COMMIT that a late
// Stop reached would leave the transaction open with its locks held. A request a Stop covered is never sent again,
// which a session renewal would otherwise do.
public final class SnowflakeRequestStops: @unchecked Sendable {
    public enum Kind: Sendable {
        // A statement the user wrote.
        case user
        // The app's own work, such as Database Search, which a Stop still aborts.
        case app
        // What the host sends to end what a Stop left open.
        case cleanup

        // From what the host marked on a statement: cleanup over the user's, and an unmarked one is the app's.
        public init(isUserStatement: Bool, isHostCleanup: Bool) {
            self = isHostCleanup ? .cleanup : isUserStatement ? .user : .app
        }
    }

    private struct Running {
        let owner: String
        let kind: Kind
    }

    private let lock = NSLock()
    private var running: [String: Running] = [:]
    private var stopped: Set<String> = []

    public init() {}

    public func register(_ requestID: String, owner: String, kind: Kind) {
        lock.withLock { running[requestID] = Running(owner: owner, kind: kind) }
    }

    public func finish(_ requestID: String) {
        lock.withLock {
            running[requestID] = nil
            stopped.remove(requestID)
        }
    }

    // Marks every running request of the owner but its cleanup, and answers them for the abort.
    public func stop(owner: String) -> Set<String> {
        lock.withLock {
            let covered = Set(running.filter { $0.value.owner == owner && $0.value.kind != .cleanup }.keys)
            stopped.formUnion(covered)
            return covered
        }
    }

    public func refusesSend(of requestID: String) -> Bool {
        lock.withLock { stopped.contains(requestID) }
    }

    public func removeAll() {
        lock.withLock {
            running.removeAll()
            stopped.removeAll()
        }
    }
}
