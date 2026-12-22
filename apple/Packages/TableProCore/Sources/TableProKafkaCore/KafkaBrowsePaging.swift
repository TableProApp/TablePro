import Foundation

// Page one of a grid tab measures where each partition ends, and every later page of that tab reads back from there.
// Each tab keeps its own window, named in its statements by `BROWSE`, so another tab or a query tab never moves it.
public final class KafkaBrowsePaging: @unchecked Sendable {
    private struct Window {
        let topic: String
        let topicId: KafkaUUID
        let limit: Int
        let ends: [Int32: Int64]
        var unfinishedSkip: Int?
        var used: Int
    }

    // Where each partition of a topic starts and ends now, and the topic's id, zero from a broker before 2.8.
    public struct Tail: Sendable {
        public let topicId: KafkaUUID
        public let earliest: [Int32: Int64]
        public let latest: [Int32: Int64]

        public init(topicId: KafkaUUID, earliest: [Int32: Int64], latest: [Int32: Int64]) {
            self.topicId = topicId
            self.earliest = earliest
            self.latest = latest
        }
    }

    public let maximumBrowses: Int
    private let lock = NSLock()
    private var windows: [String: Window] = [:]
    private var uses = 0

    public init(maximumBrowses: Int = 256) {
        self.maximumBrowses = max(1, maximumBrowses)
    }

    public static func name(of browse: UUID) -> String {
        browse.uuidString.lowercased()
    }

    // Whether a read moves the window its statement names: only the read of the grid that browse belongs to does. The
    // same text run from History, a query tab or an export carries the browse too, and would move that grid's pages.
    public static func fills(_ query: KafkaConsumeQuery, gridBrowse: UUID?) -> Bool {
        query.browse == gridBrowse.map(name(of:))
    }

    public static func firstPage(topic: String, limit: Int, browse: String? = nil) -> String {
        "CONSUME \(KafkaQL.quote(topic)) FROM NEWEST LIMIT \(max(1, limit)) SKIP 0" + clause(browse)
    }

    public func statement(topic: String, limit: Int, offset: Int, browse: String?) -> String {
        let page = max(1, limit)
        guard offset > 0 else { return Self.firstPage(topic: topic, limit: page, browse: browse) }
        let ends = browse.flatMap { name in
            lock.withLock { windows[name].flatMap { $0.topic == topic && $0.limit == page ? $0.ends : nil } }
        } ?? [:]
        guard !ends.isEmpty else {
            // No page one of this browse ran, so there is no window to continue; this one reads from the newest messages as they are now.
            return "CONSUME \(KafkaQL.quote(topic)) FROM NEWEST LIMIT \(page) SKIP \(offset)"
        }
        let pairs = ends.sorted { $0.key < $1.key }.map { "\($0.key):\($0.value)" }.joined(separator: ",")
        return "CONSUME \(KafkaQL.quote(topic)) FROM TAIL (\(pairs)) LIMIT \(page) SKIP \(offset)" + Self.clause(browse)
    }

    // Whether `query` is page one of a browse whose last page one stopped at the read limit, so `resolved` needs the
    // topic's tail to read that window again.
    public func resumes(_ query: KafkaConsumeQuery) -> Bool {
        guard Self.isPageOne(query), let name = query.browse else { return false }
        return lock.withLock { windows[name].map { Self.resumes($0, query) } ?? false }
    }

    // Page one of a browse whose last page one stopped at the read limit reads that window again, so its scan goes on
    // where it stopped instead of starting over at ends a busy topic moved. New ends come once a page one completes.
    // A window the topic no longer holds, recreated under another id, with other partitions, ending below it or with
    // retention past its ends, is read as page one measuring new ends; the window stays until that read records them.
    public func resolved(_ query: KafkaConsumeQuery, tail: Tail) -> KafkaConsumeQuery {
        guard Self.isPageOne(query), let name = query.browse else { return query }
        return lock.withLock {
            guard let window = windows[name], Self.resumes(window, query) else { return query }
            let sameTopic = window.topicId.isZero || tail.topicId.isZero || window.topicId == tail.topicId
            // A partition empty below its end holds nothing to read, which is only stale once every partition does.
            let stillHeld = Set(window.ends.keys) == Set(tail.latest.keys)
                && window.ends.allSatisfy { partition, end in
                    guard let earliest = tail.earliest[partition], let latest = tail.latest[partition] else { return false }
                    return end <= latest && earliest <= end
                }
                && window.ends.contains { partition, end in tail.earliest[partition].map { $0 < end } ?? false }
            guard sameTopic, stillHeld else { return query }
            var resumed = query
            resumed.start = .tail(window.ends)
            return resumed
        }
    }

    // `query` is the statement as the host sent it, and `ends` the window the read measured or read back from.
    public func record(_ query: KafkaConsumeQuery, ends: [Int32: Int64], isIncomplete: Bool, topicId: KafkaUUID = .zero) {
        guard let name = query.browse else { return }
        lock.withLock {
            uses += 1
            if Self.isPageOne(query) {
                windows[name] = Window(
                    topic: query.topic, topicId: topicId, limit: query.limit, ends: ends,
                    unfinishedSkip: isIncomplete ? 0 : nil, used: uses
                )
                if windows.count > maximumBrowses, let oldest = windows.min(by: { $0.value.used < $1.value.used }) {
                    windows[oldest.key] = nil
                }
                return
            }
            guard case .tail(let pageEnds) = query.start, var window = windows[name], window.topic == query.topic,
                  window.limit == query.limit, window.ends == pageEnds else { return }
            if isIncomplete {
                window.unfinishedSkip = min(window.unfinishedSkip ?? query.skip, query.skip)
            } else if window.unfinishedSkip == query.skip {
                window.unfinishedSkip = nil
            }
            window.used = uses
            windows[name] = window
        }
    }

    // A page past one the read limit cut short would skip messages that page never showed.
    public func requireReachable(_ query: KafkaConsumeQuery) throws {
        guard case .tail(let pageEnds) = query.start, let name = query.browse else { return }
        let isPastUnfinished = lock.withLock {
            guard let window = windows[name], window.topic == query.topic, window.limit == query.limit,
                  window.ends == pageEnds, let unfinished = window.unfinishedSkip else { return false }
            return query.skip > unfinished
        }
        guard isPastUnfinished else { return }
        throw KafkaError.refused(String(
            localized: "An earlier page stopped at the read limit before it was complete. Refresh that page until it completes, then move past it."
        ))
    }

    public func forget(topic: String) {
        lock.withLock { windows = windows.filter { $0.value.topic != topic } }
    }

    public func clear() {
        lock.withLock { windows = [:] }
    }

    private static func resumes(_ window: Window, _ query: KafkaConsumeQuery) -> Bool {
        window.topic == query.topic && window.limit == query.limit && window.unfinishedSkip == 0 && !window.ends.isEmpty
    }

    private static func isPageOne(_ query: KafkaConsumeQuery) -> Bool {
        query.start == .newest && query.skip == 0 && query.partitions == nil
    }

    private static func clause(_ browse: String?) -> String {
        browse.map { " BROWSE \($0)" } ?? ""
    }
}
