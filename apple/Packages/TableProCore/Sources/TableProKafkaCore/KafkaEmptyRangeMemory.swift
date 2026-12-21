import Foundation

// Which tail scan of a partition an interrupted one can stand in for: the same end, floor and number of records.
public struct KafkaTailScanKey: Hashable, Sendable {
    public let end: Int64
    public let floor: Int64
    public let wanted: Int

    public init(end: Int64, floor: Int64, wanted: Int) {
        self.end = end
        self.floor = floor
        self.wanted = wanted
    }
}

// A new leader may have lost the log's end and reused its offsets, so a partition is known at one leader epoch and only
// reads pinned to it teach it. Without a topic id a recreated topic looks like the old one, so none is kept.
public final class KafkaEmptyRangeMemory: @unchecked Sendable {
    public struct Visit: Sendable {
        fileprivate let generation: Int
        fileprivate let topic: String
        fileprivate let id: KafkaUUID
        fileprivate let epochs: [Int32: Int32]
        fileprivate let partitions: [Int32: Partition]

        public func ranges(in partition: Int32) -> KafkaEmptyRanges {
            partitions[partition]?.known ?? KafkaEmptyRanges()
        }

        public func interruptedScan(in partition: Int32, for key: KafkaTailScanKey) -> KafkaTailWalk<KafkaRecord>? {
            guard let scan = partitions[partition]?.scan, scan.key == key else { return nil }
            return scan.walk
        }
    }

    fileprivate struct Scan: Sendable {
        let key: KafkaTailScanKey
        let walk: KafkaTailWalk<KafkaRecord>
        let order: Int
    }

    fileprivate struct Partition: Sendable {
        let epoch: Int32
        var known = KafkaEmptyRanges()
        var scan: Scan?

        var isEmpty: Bool { known.ranges.isEmpty && scan == nil }
    }

    private struct Topic {
        let id: KafkaUUID
        var partitions: [Int32: Partition] = [:]
    }

    public let maximumRanges: Int
    public let maximumScans: Int
    private let lock = NSLock()
    private var topics: [String: Topic] = [:]
    private var generation = 0
    private var scanOrder = 0

    public init(maximumRanges: Int = 1_024, maximumScans: Int = 64) {
        self.maximumRanges = max(0, maximumRanges)
        self.maximumScans = max(0, maximumScans)
    }

    public var rangeCount: Int {
        lock.withLock { heldRanges }
    }

    public var scanCount: Int {
        lock.withLock { heldScans.count }
    }

    // `epochs` are the leader epochs the browse pins its reads to; a partition without one is not kept.
    public func visit(
        topic: String,
        id: KafkaUUID,
        epochs: [Int32: Int32],
        earliest: [Int32: Int64],
        latest: [Int32: Int64] = [:]
    ) -> Visit {
        lock.withLock {
            if id.isZero || topics[topic]?.id != id { topics[topic] = nil }
            for (partition, floor) in earliest {
                guard let held = topics[topic]?.partitions[partition] else { continue }
                guard held.epoch == epochs[partition] else {
                    topics[topic]?.partitions[partition] = nil
                    continue
                }
                if let scan = held.scan?.key, floor != scan.floor || (latest[partition].map { $0 < scan.end } ?? false) {
                    topics[topic]?.partitions[partition]?.scan = nil
                }
                topics[topic]?.partitions[partition]?.known.keep(from: floor, latest: latest[partition])
            }
            dropEmptyEntries()
            return Visit(
                generation: generation, topic: topic, id: id, epochs: epochs, partitions: topics[topic]?.partitions ?? [:]
            )
        }
    }

    // `epoch` is what the reads were pinned to, nil when the broker took no pin.
    public func remember(_ runs: [KafkaEmptyRange], in partition: Int32, during visit: Visit, readAt epoch: Int32?) {
        guard !runs.isEmpty else { return }
        update(partition, during: visit, readAt: epoch) { read in
            for run in runs {
                read.known.insert(run)
            }
        }
    }

    // Keeps the scan the read limit stopped for this window, or with nil lets go of it once a read finished the window.
    public func keep(
        interrupted walk: KafkaTailWalk<KafkaRecord>?,
        for key: KafkaTailScanKey,
        in partition: Int32,
        during visit: Visit,
        readAt epoch: Int32?
    ) {
        guard let walk else {
            lock.withLock {
                guard topics[visit.topic]?.partitions[partition]?.scan?.key == key else { return }
                topics[visit.topic]?.partitions[partition]?.scan = nil
                dropEmptyEntries()
            }
            return
        }
        update(partition, during: visit, readAt: epoch) { read in
            scanOrder += 1
            read.scan = Scan(key: key, walk: walk, order: scanOrder)
        }
    }

    public func forget(topic: String) {
        lock.withLock { topics[topic] = nil }
    }

    public func clear() {
        lock.withLock {
            topics = [:]
            generation += 1
        }
    }

    private func update(
        _ partition: Int32,
        during visit: Visit,
        readAt epoch: Int32?,
        _ change: (inout Partition) -> Void
    ) {
        guard !visit.id.isZero, let epoch, epoch == visit.epochs[partition] else { return }
        lock.withLock {
            guard visit.generation == generation else { return }
            var held = topics[visit.topic] ?? Topic(id: visit.id)
            guard held.id == visit.id else { return }
            var read = held.partitions[partition] ?? Partition(epoch: epoch)
            guard read.epoch == epoch else { return }
            change(&read)
            held.partitions[partition] = read
            topics[visit.topic] = held
            dropCheapest(heldRanges - maximumRanges)
            dropOldestScans(heldScans.count - maximumScans)
            dropEmptyEntries()
        }
    }

    private var heldRanges: Int {
        topics.values.reduce(0) { total, topic in
            topic.partitions.values.reduce(total) { $0 + $1.known.ranges.count }
        }
    }

    private var heldScans: [(topic: String, partition: Int32, order: Int)] {
        topics.flatMap { name, topic in
            topic.partitions.compactMap { partition, read in read.scan.map { (name, partition, $0.order) } }
        }
    }

    private func dropCheapest(_ count: Int) {
        guard count > 0 else { return }
        let held = topics.flatMap { name, topic in
            topic.partitions.flatMap { partition, read in read.known.ranges.map { (name, partition, $0) } }
        }
        for (name, partition, range) in held.sorted(by: { $0.2.bytes < $1.2.bytes }).prefix(count) {
            topics[name]?.partitions[partition]?.known.remove(range)
        }
    }

    private func dropOldestScans(_ count: Int) {
        guard count > 0 else { return }
        for held in heldScans.sorted(by: { $0.order < $1.order }).prefix(count) {
            topics[held.topic]?.partitions[held.partition]?.scan = nil
        }
    }

    private func dropEmptyEntries() {
        topics = topics.compactMapValues { topic in
            let partitions = topic.partitions.filter { !$0.value.isEmpty }
            return partitions.isEmpty ? nil : Topic(id: topic.id, partitions: partitions)
        }
    }
}
