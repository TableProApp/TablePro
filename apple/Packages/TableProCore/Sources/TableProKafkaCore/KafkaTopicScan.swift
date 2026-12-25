import Foundation

// A read of every message a topic holds, one partition after another. Each partition stops where it ended when the scan
// was planned, so a topic that keeps growing still ends, and a partition whose end cannot be reached is an error rather
// than a shorter answer.
public struct KafkaTopicScan: Sendable {
    public struct Target: Sendable, Equatable {
        public let partition: Int32
        public fileprivate(set) var offset: Int64
        // Exclusive.
        public let end: Int64
    }

    private let topic: String
    // The partition being read comes last.
    private var remaining: [Target]

    // Ask for `ends` before `starts`: a start resolved to the end of the log then never precedes the end it is read to.
    public init(topic: String, starts: [Int32: Int64], ends: [Int32: Int64]) throws(KafkaError) {
        let unanswered = starts.keys.filter { ends[$0] == nil }.sorted()
        guard unanswered.isEmpty else {
            throw KafkaError.partitionsUnanswered(topic: topic, partitions: unanswered, api: "ListOffsets")
        }
        self.topic = topic
        remaining = starts
            .compactMap { partition, start in ends[partition].map { Target(partition: partition, offset: start, end: $0) } }
            .filter { $0.offset < $0.end }
            .sorted { $0.partition > $1.partition }
    }

    // What to read next, nil once every partition reached its end.
    public var next: Target? { remaining.last }

    // `nextOffset` is where the reply says the log goes on, nil when nothing can follow it. Compaction can remove the last
    // messages before a partition's end; the broker then answers with no bytes at all from an offset below its high
    // watermark, and that partition is read. No progress for any other reason is not the end.
    public mutating func advance(to nextOffset: Int64?, bytesRead: Int, highWatermark: Int64) throws(KafkaError) {
        guard var target = remaining.last else { return }
        guard let nextOffset, nextOffset < target.end else {
            remaining.removeLast()
            return
        }
        if nextOffset > target.offset {
            target.offset = nextOffset
            remaining[remaining.count - 1] = target
            return
        }
        guard bytesRead == 0, highWatermark >= target.end else {
            throw KafkaError.refused(String(
                format: String(localized: "Partition %1$d of %2$@ stopped at offset %3$lld before its end at %4$lld, so the messages after it could not be read."),
                target.partition, topic, target.offset, target.end
            ))
        }
        remaining.removeLast()
    }

    // Retention removed the messages the scan was about to read. False when the partition still starts at or before them,
    // so something else is wrong.
    public mutating func skipExpired(to earliest: Int64) -> Bool {
        guard var target = remaining.last, earliest > target.offset else { return false }
        target.offset = earliest
        if earliest < target.end {
            remaining[remaining.count - 1] = target
        } else {
            remaining.removeLast()
        }
        return true
    }
}
