public struct KafkaEmptyRange: Equatable, Sendable {
    public let start: Int64
    // Exclusive.
    public let end: Int64
    // What reading it cost.
    public let bytes: Int

    public init(start: Int64, end: Int64, bytes: Int) {
        self.start = start
        self.end = end
        self.bytes = bytes
    }
}

// Stretches of one partition that were read and hold no record, in offset order, none touching the next.
public struct KafkaEmptyRanges: Equatable, Sendable {
    public private(set) var ranges: [KafkaEmptyRange] = []

    public init() {}

    public mutating func insert(_ range: KafkaEmptyRange) {
        guard range.start < range.end else { return }
        let touching = ranges.filter { $0.start <= range.end && range.start <= $0.end }
        guard !touching.contains(where: { $0.start <= range.start && range.end <= $0.end }) else { return }
        let merged = touching.reduce(range) { merged, next in
            let (bytes, overflows) = merged.bytes.addingReportingOverflow(next.bytes)
            return KafkaEmptyRange(
                start: min(merged.start, next.start),
                end: max(merged.end, next.end),
                bytes: overflows ? .max : bytes
            )
        }
        ranges.removeAll { touching.contains($0) }
        ranges.insert(merged, at: ranges.firstIndex { $0.start > merged.start } ?? ranges.endIndex)
    }

    public mutating func remove(_ range: KafkaEmptyRange) {
        ranges.removeAll { $0 == range }
    }

    // Offsets below `earliest` are gone. A log that ends below a range lost what was read there, so its offsets may
    // hold other records now.
    public mutating func keep(from earliest: Int64, latest: Int64? = nil) {
        if let latest, let last = ranges.last, last.end > latest {
            ranges = []
            return
        }
        ranges = ranges.compactMap { range in
            guard range.end > earliest else { return nil }
            return KafkaEmptyRange(start: max(range.start, earliest), end: range.end, bytes: range.bytes)
        }
    }

    // Where a read that ends at `end` can end instead.
    public func skipping(below end: Int64) -> Int64 {
        ranges.first { $0.start < end && end <= $0.end }?.start ?? end
    }

    // Where a read from `start` to `end` can start instead.
    public func raising(_ start: Int64, below end: Int64) -> Int64 {
        max(start, ranges.last { $0.end < end }?.end ?? start)
    }
}

// Follows one forward read and keeps the runs of replies that held no record. Above the last stable offset an open
// transaction can still commit, so nothing there is empty yet.
public struct KafkaEmptyRunTracker {
    public private(set) var runs: [KafkaEmptyRange] = []
    private var start: Int64?
    private var end: Int64 = 0
    private var bytes = 0

    public init() {}

    // `records` is the first and last record offset of the reply to a read from `offset`, nil when it held none.
    public mutating func follow(
        from offset: Int64,
        records: (first: Int64, last: Int64)?,
        next: Int64?,
        bytes replyBytes: Int,
        lastStableOffset: Int64?
    ) {
        let stable = lastStableOffset ?? .min
        guard let records else {
            extend(from: offset, to: min(next ?? offset, stable), bytes: replyBytes)
            return
        }
        extend(from: offset, to: min(records.first, stable), bytes: 0)
        close()
        guard let next, let after = KafkaOffsetMath.offset(after: records.last) else { return }
        extend(from: after, to: min(next, stable), bytes: 0)
    }

    // An edge beside a record cost nothing to read, so a run needs a reply that held no record.
    public mutating func close() {
        if let start, bytes > 0 {
            runs.append(KafkaEmptyRange(start: start, end: end, bytes: bytes))
        }
        start = nil
        bytes = 0
    }

    private mutating func extend(from offset: Int64, to target: Int64, bytes replyBytes: Int) {
        if start != nil, end != offset { close() }
        guard target > offset else { return }
        if start == nil { start = offset }
        end = target
        bytes = bytes.addingReportingOverflow(replyBytes).partialValue
    }
}
