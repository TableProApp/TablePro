import Foundation

// How far into one partition a page cut at a byte limit reaches. The page passes over `skip` records, then keeps rows until
// their bytes pass the limit, the row that crossed it included. A partition gives the page a run in its own order and
// gives the skipped part at most `skip` records, so it needs its records up to the first one past its own `skip` whose
// bytes, counted from there, pass the limit. Sizes are a floor of each row's bytes, so the run is never short.
public struct KafkaPageReach: Sendable, Equatable {
    public let skip: Int
    public let byteLimit: Int

    public init(skip: Int, byteLimit: Int) {
        self.skip = max(0, skip)
        self.byteLimit = byteLimit
    }

    // How many of `sizes`, in the order the page reads them, it can reach; nil while it can reach all of them.
    public func reach<Sizes: Sequence>(_ sizes: Sizes) -> Int? where Sizes.Element == Int {
        var tally = Tally(self)
        for size in sizes {
            if tally.add(size) { return tally.count }
        }
        return nil
    }

    // The reach left for records the page reads after `earlier`, nil when `earlier` already holds all it reaches.
    public func after<Sizes: Sequence>(_ earlier: Sizes) -> KafkaPageReach? where Sizes.Element == Int {
        var tally = Tally(self)
        for size in earlier {
            if tally.add(size) { return nil }
        }
        return KafkaPageReach(skip: skip - tally.count, byteLimit: byteLimit - tally.bytes)
    }

    // Records counted one at a time in read order, for a read that stops at the first record the page cannot reach.
    public struct Tally: Sendable {
        private let reach: KafkaPageReach
        public private(set) var count = 0
        public private(set) var bytes = 0

        public init(_ reach: KafkaPageReach) {
            self.reach = reach
        }

        // True once the records counted hold all the page reaches.
        public mutating func add(_ size: Int) -> Bool {
            count += 1
            guard count > reach.skip else { return false }
            bytes = bytes.addingReportingOverflow(max(0, size)).partialValue
            return bytes > reach.byteLimit
        }
    }
}

extension KafkaRecord {
    // Every byte of the key, the value and the headers reaches the row the grid shows, as text or as bytes.
    public var leastRowBytes: Int {
        headers.reduce((key?.count ?? 0) + (value?.count ?? 0)) { total, header in
            total + header.key.utf8.count + (header.value?.count ?? 0)
        }
    }
}
