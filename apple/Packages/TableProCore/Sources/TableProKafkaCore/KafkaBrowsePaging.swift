import Foundation

// Only a run of page one's exact statement sets the ends later pages read back from, so a query tab cannot move them.
public final class KafkaBrowsePaging: @unchecked Sendable {
    private struct Key: Hashable {
        let topic: String
        let limit: Int
    }

    private struct Browse {
        let ends: [Int32: Int64]
        var unfinishedSkip: Int?
    }

    private let lock = NSLock()
    private var browses: [Key: Browse] = [:]

    public init() {}

    public static func firstPage(topic: String, limit: Int) -> String {
        "CONSUME \(KafkaQL.quote(topic)) FROM NEWEST LIMIT \(max(1, limit)) SKIP 0"
    }

    public func statement(topic: String, limit: Int, offset: Int) -> String {
        let page = max(1, limit)
        guard offset > 0 else { return Self.firstPage(topic: topic, limit: page) }
        let ends = lock.withLock { browses[Key(topic: topic, limit: page)]?.ends } ?? [:]
        guard !ends.isEmpty else {
            // No page one ran, so there is no window to continue; this one reads from the newest messages as they are now.
            return "CONSUME \(KafkaQL.quote(topic)) FROM NEWEST LIMIT \(page) SKIP \(offset)"
        }
        let pairs = ends.sorted { $0.key < $1.key }.map { "\($0.key):\($0.value)" }.joined(separator: ",")
        return "CONSUME \(KafkaQL.quote(topic)) FROM TAIL (\(pairs)) LIMIT \(page) SKIP \(offset)"
    }

    public func record(_ text: String, _ query: KafkaConsumeQuery, ends: [Int32: Int64], isIncomplete: Bool) {
        let key = Key(topic: query.topic, limit: query.limit)
        lock.withLock {
            if text.trimmingCharacters(in: .whitespacesAndNewlines) == Self.firstPage(topic: query.topic, limit: query.limit) {
                browses[key] = Browse(ends: ends, unfinishedSkip: isIncomplete ? 0 : nil)
                return
            }
            guard case .tail(let pageEnds) = query.start, var browse = browses[key], browse.ends == pageEnds else { return }
            if isIncomplete {
                browse.unfinishedSkip = min(browse.unfinishedSkip ?? query.skip, query.skip)
            } else if browse.unfinishedSkip == query.skip {
                browse.unfinishedSkip = nil
            }
            browses[key] = browse
        }
    }

    // A page past one the read limit cut short would skip messages that page never showed.
    public func requireReachable(_ query: KafkaConsumeQuery) throws {
        guard case .tail(let pageEnds) = query.start else { return }
        let isPastUnfinished = lock.withLock {
            guard let browse = browses[Key(topic: query.topic, limit: query.limit)], browse.ends == pageEnds,
                  let unfinished = browse.unfinishedSkip else { return false }
            return query.skip > unfinished
        }
        guard isPastUnfinished else { return }
        throw KafkaError.refused(String(
            localized: "An earlier page stopped at the read limit before it was complete. Refresh that page until it completes, then move past it."
        ))
    }

    public func forget(topic: String) {
        lock.withLock { browses = browses.filter { $0.key.topic != topic } }
    }

    public func clear() {
        lock.withLock { browses = [:] }
    }
}
