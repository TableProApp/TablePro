import Foundation
import TableProKafkaCore

/// Where a scan reads from, and which end of the merged run is the page.
struct KafkaScanWindow: Sendable {
    /// The first offset to read in each partition.
    let start: [Int32: Int64]
    /// The exclusive end each partition was measured back from. Empty for a forward scan.
    let tail: [Int32: Int64]
    /// True when the page is the newest rows of the window rather than the oldest.
    let readsBackward: Bool
    // The earliest offset of each partition a tail scan may walk back to. Empty for a forward scan.
    var floor: [Int32: Int64] = [:]
}

struct KafkaBrowsePage: Sendable {
    let records: [KafkaRecord]
    let window: KafkaScanWindow
    let truncated: Bool
    // The read limit stopped a partition before it held its share of the page.
    var isIncomplete = false
    var topicId = KafkaUUID.zero
}

// Kafka has no cross-partition order, server-side sort or skip, so a page is read per partition, merged and sliced here.
enum KafkaBrowseEngine {
    // Each partition reads `skip + limit` records, so a deep page would otherwise pull the log into memory.
    private static let maximumOverFetch = 50_000
    // A tail of aborted transactions would otherwise be read without bound; the page is cut short and says so instead.
    private static let tailWalkByteBudget = 256 * 1_024 * 1_024

    // With `byteLimit` a partition holds only the records a page cut there reaches, and a page read back from the end
    // comes newest first, the order it was read in.
    static func consume(
        _ query: KafkaConsumeQuery,
        cluster: KafkaCluster,
        memory: KafkaEmptyRangeMemory,
        byteLimit: Int? = nil
    ) async throws -> KafkaBrowsePage {
        let reach = byteLimit.map { KafkaPageReach(skip: query.skip, byteLimit: $0) }
        do {
            let metadata = try await cluster.metadata(topics: [query.topic])
            return try await consume(query, metadata: metadata, cluster: cluster, memory: memory, reach: reach)
        } catch let error as KafkaError where error.reportsStaleLeaderEpoch {
            // The reads are pinned to the leader epochs the metadata named, and a leader moved on since it was read.
            let fresh = try await cluster.metadata(topics: [query.topic], refresh: true)
            return try await consume(query, metadata: fresh, cluster: cluster, memory: memory, reach: reach)
        }
    }

    private static func consume(
        _ query: KafkaConsumeQuery,
        metadata: KafkaClusterMetadata,
        cluster: KafkaCluster,
        memory: KafkaEmptyRangeMemory,
        reach: KafkaPageReach?
    ) async throws -> KafkaBrowsePage {
        let topic: KafkaTopic
        do {
            topic = try metadata.requireTopic(named: query.topic)
        } catch {
            memory.forget(topic: query.topic)
            throw error
        }

        let available = topic.partitions.map(\.index).sorted()
        let selected = try resolvePartitions(query.partitions, available: available, topic: query.topic)
        guard !selected.isEmpty else {
            return KafkaBrowsePage(
                records: [],
                window: KafkaScanWindow(start: [:], tail: [:], readsBackward: false),
                truncated: false
            )
        }

        let epochs = Dictionary(topic.partitions.compactMap { partition in
            partition.leaderEpoch.map { (partition.index, $0) }
        }) { first, _ in first }
        let wanted = min(query.skip + query.limit, maximumOverFetch)
        let window = try await resolveWindow(query, partitions: selected, leaderEpochs: epochs, cluster: cluster)
        // Only FROM NEWEST just asked where each partition ends; a later page's end is the anchor of page one.
        let visit = memory.visit(
            topic: query.topic,
            id: topic.topicId,
            epochs: epochs,
            earliest: window.floor,
            latest: query.start == .newest ? window.tail : [:],
            browse: query.browse,
            opensWindow: query.start == .newest
        )
        // A scan cut to a byte limit let go of records an uncut page needs, so it is neither kept nor taken up.
        let resumes = reach == nil
        var walks = tailWalks(of: window, wanted: wanted, visit: visit, resumes: resumes)
        // Every first reply is held until its partition's turn, past what a page cut at a byte limit keeps.
        var firstPages: [Int32: KafkaFetchFirstPage] = [:]
        if reach == nil {
            firstPages = await KafkaFetchRequest.firstPages(
                topic: query.topic,
                targets: KafkaFetchWire.firstReads(
                    start: window.readsBackward ? walks.compactMapValues { $0.walk.nextRange?.start } : window.start,
                    tail: window.tail,
                    wanted: wanted,
                    partitionBytes: KafkaFetchRequest.defaultPartitionBudget,
                    leaderEpochs: epochs
                ),
                budget: KafkaFetchByteBudget(limit: KafkaFetchWire.firstPagesByteBudget),
                cluster: cluster
            )
        }

        // Each partition contributes at most `wanted` records, because the merge cannot know
        // in advance how the messages are distributed: one partition may hold the whole page.
        var collected: [KafkaRecord] = []
        var truncated = query.skip + query.limit > maximumOverFetch
        var isIncomplete = false
        for partition in selected {
            try Task.checkCancellation()
            guard let start = window.start[partition] else { continue }
            // A tail scan must not read past the end it was anchored to, or page two would show
            // messages produced after page one and the window would not be a window at all.
            if var tail = walks.removeValue(forKey: partition) {
                // The page's own range is read in full; every range past it, and all of a scan taken up again, shares the budget.
                var walkBytesLeft = tail.isResumed ? tailWalkByteBudget : nil
                var pinned = true
                while let range = tail.walk.nextRange {
                    try Task.checkCancellation()
                    var rangeReach: KafkaPageReach?
                    if let reach {
                        guard let left = reach.after(tail.walk.records.reversed().lazy.map(\.leastRowBytes)) else {
                            tail.walk.finish(keepingNewest: tail.walk.records.count)
                            break
                        }
                        rangeReach = left
                    }
                    let result = try await KafkaFetchRequest.fetch(
                        topic: query.topic,
                        partition: partition,
                        startOffset: range.start,
                        maximumRecords: tail.walk.needed,
                        endOffset: range.end,
                        keepingNewest: tail.walk.needed,
                        byteBudget: walkBytesLeft,
                        leaderEpoch: epochs[partition],
                        firstPage: firstPages.removeValue(forKey: partition),
                        reach: rangeReach,
                        cluster: cluster
                    )
                    if result.leaderEpoch == nil { pinned = false }
                    memory.remember(result.emptyRuns, in: partition, during: visit, readAt: result.leaderEpoch)
                    if result.stoppedAtByteBudget {
                        tail.walk.interrupt(continuingAt: result.nextOffset, holding: result.records)
                        break
                    }
                    walkBytesLeft = walkBytesLeft.map { $0 - result.bytesRead } ?? tailWalkByteBudget
                    if result.truncated { truncated = true }
                    tail.walk.absorb(result.records)
                    if let reach, let reached = reach.reach(tail.walk.records.reversed().lazy.map(\.leastRowBytes)) {
                        tail.walk.finish(keepingNewest: reached)
                    }
                }
                let isStopped = tail.walk.nextRange != nil
                if resumes {
                    memory.keep(
                        interrupted: isStopped ? tail.walk : nil,
                        for: tail.key,
                        in: partition,
                        during: visit,
                        readAt: pinned ? epochs[partition] : nil
                    )
                }
                if isStopped { isIncomplete = true }
                collected.append(contentsOf: tail.walk.records)
                continue
            }
            let result = try await KafkaFetchRequest.fetch(
                topic: query.topic,
                partition: partition,
                startOffset: start,
                maximumRecords: wanted,
                leaderEpoch: epochs[partition],
                firstPage: firstPages.removeValue(forKey: partition),
                reach: reach,
                cluster: cluster
            )
            collected.append(contentsOf: result.records)
            if result.truncated { truncated = true }
        }

        let page = KafkaRecordOrdering.page(
            collected,
            skip: query.skip,
            limit: query.limit,
            readsBackward: window.readsBackward,
            isIncomplete: isIncomplete,
            inReadOrder: reach != nil
        )
        // A full page of LIMIT ALL may have more behind it, which only a stream reads.
        let isFull = collected.count >= query.skip + query.limit
        if isIncomplete || collected.count > query.skip + query.limit || (query.takesEveryMessage && isFull) { truncated = true }
        return KafkaBrowsePage(
            records: page, window: window, truncated: truncated, isIncomplete: isIncomplete, topicId: topic.topicId
        )
    }

    // Where every partition of `topic` starts and ends now, for a page one about to read a window it recorded before again.
    static func tail(of topic: String, cluster: KafkaCluster) async throws -> KafkaBrowsePaging.Tail {
        let metadata = try await cluster.metadata(topics: [topic], refresh: true)
        let found = try metadata.requireTopic(named: topic)
        let epochs = Dictionary(found.partitions.compactMap { partition in
            partition.leaderEpoch.map { (partition.index, $0) }
        }) { first, _ in first }
        let partitions = found.partitions.map(\.index)
        let earliest = try await KafkaOffsetsRequest.listOffsets(
            topic: topic, partitions: partitions, timestamp: KafkaOffsetsRequest.earliestTimestamp,
            leaderEpochs: epochs, cluster: cluster
        )
        let latest = try await KafkaOffsetsRequest.listOffsets(
            topic: topic, partitions: partitions, timestamp: KafkaOffsetsRequest.latestTimestamp,
            leaderEpochs: epochs, cluster: cluster
        )
        return KafkaBrowsePaging.Tail(topicId: found.topicId, earliest: earliest, latest: latest)
    }

    private struct TailScan {
        var walk: KafkaTailWalk<KafkaRecord>
        let key: KafkaTailScanKey
        let isResumed: Bool
    }

    private static func tailWalks(
        of window: KafkaScanWindow,
        wanted: Int,
        visit: KafkaEmptyRangeMemory.Visit,
        resumes: Bool
    ) -> [Int32: TailScan] {
        guard window.readsBackward else { return [:] }
        var walks: [Int32: TailScan] = [:]
        for (partition, start) in window.start {
            guard let end = window.tail[partition] else { continue }
            let floor = window.floor[partition] ?? start
            let key = KafkaTailScanKey(end: end, floor: floor, wanted: wanted)
            if resumes, let resumed = visit.interruptedScan(in: partition, for: key) {
                walks[partition] = TailScan(walk: resumed, key: key, isResumed: true)
                continue
            }
            let walk = KafkaTailWalk<KafkaRecord>(
                wanted: wanted,
                end: end,
                firstStart: start,
                floor: floor,
                knownEmpty: visit.ranges(in: partition)
            )
            walks[partition] = TailScan(walk: walk, key: key, isResumed: false)
        }
        return walks
    }

    /// The partitions to read, or an error naming the ones the topic does not have.
    ///
    /// A filter that quietly drops what it cannot match returns an empty page indistinguishable
    /// from an empty topic. The topic name already refuses to work that way
    /// (`KafkaClusterMetadata.requireTopic`) and a partition number is no different.
    static func resolvePartitions(_ requested: [Int32]?, available: [Int32], topic: String) throws -> [Int32] {
        guard let requested else { return available }
        let missing = requested.filter { !available.contains($0) }
        guard missing.isEmpty else {
            throw KafkaError.unknownPartitions(topic: topic, partitions: missing, available: available)
        }
        return Set(requested).sorted()
    }

    // `.resolved` and `.tail` come from the window baked into page one's query, so page two reads that window, not a moved tail.
    static func resolveWindow(
        _ query: KafkaConsumeQuery,
        partitions: [Int32],
        leaderEpochs: [Int32: Int32],
        cluster: KafkaCluster
    ) async throws -> KafkaScanWindow {
        let step = Int64(min(query.skip + query.limit, maximumOverFetch))

        switch query.start {
        case .resolved(let anchors):
            return KafkaScanWindow(
                start: anchors.filter { partitions.contains($0.key) },
                tail: [:],
                readsBackward: false
            )

        case .tail(let ends):
            // The window is fixed by the ends page one recorded, so a later page steps back
            // from the same place. Re-deriving "newest" here would walk the window forward and
            // page two would show page one's rows again, or none at all.
            let kept = ends.filter { partitions.contains($0.key) }
            let earliest = try await KafkaOffsetsRequest.listOffsets(
                topic: query.topic,
                partitions: Array(kept.keys),
                timestamp: KafkaOffsetsRequest.earliestTimestamp,
                leaderEpochs: leaderEpochs,
                cluster: cluster
            )
            var starts: [Int32: Int64] = [:]
            var floors: [Int32: Int64] = [:]
            for (partition, end) in kept {
                // No fallback offset. A partition whose earliest offset did not come back has
                // an unknown floor, and anchoring it at zero would send the page to the start of
                // a log whose first surviving message may be far past it.
                guard let floor = earliest[partition] else { continue }
                starts[partition] = KafkaOffsetMath.stepBack(from: end, by: step, floor: floor)
                floors[partition] = floor
            }
            return KafkaScanWindow(start: starts, tail: kept, readsBackward: true, floor: floors)

        case .oldest:
            let starts = try await KafkaOffsetsRequest.listOffsets(
                topic: query.topic,
                partitions: partitions,
                timestamp: KafkaOffsetsRequest.earliestTimestamp,
                leaderEpochs: leaderEpochs,
                cluster: cluster
            )
            return KafkaScanWindow(start: starts, tail: [:], readsBackward: false)

        case .offset(let offset):
            let bounds = try await KafkaOffsetsRequest.bounds(
                topic: query.topic,
                partitions: partitions,
                leaderEpochs: leaderEpochs,
                cluster: cluster
            )
            // Clamping keeps a hand-typed offset from becoming OFFSET_OUT_OF_RANGE, which
            // reads as a driver failure rather than as "that offset is not in the log".
            var starts: [Int32: Int64] = [:]
            for bound in bounds {
                starts[bound.partition] = min(max(offset, bound.earliest), bound.latest)
            }
            return KafkaScanWindow(start: starts, tail: [:], readsBackward: false)

        case .timestamp(let milliseconds):
            let resolved = try await KafkaOffsetsRequest.listOffsets(
                topic: query.topic,
                partitions: partitions,
                timestamp: milliseconds,
                leaderEpochs: leaderEpochs,
                cluster: cluster
            )
            // A partition with nothing at or after that time answers -1, and the honest
            // reading of that is "start at the end", meaning it contributes nothing.
            let latest = try await KafkaOffsetsRequest.listOffsets(
                topic: query.topic,
                partitions: partitions,
                timestamp: KafkaOffsetsRequest.latestTimestamp,
                leaderEpochs: leaderEpochs,
                cluster: cluster
            )
            var starts: [Int32: Int64] = [:]
            for partition in partitions {
                let candidate = resolved[partition] ?? -1
                starts[partition] = candidate >= 0 ? candidate : (latest[partition] ?? 0)
            }
            return KafkaScanWindow(start: starts, tail: [:], readsBackward: false)

        case .newest:
            let bounds = try await KafkaOffsetsRequest.bounds(
                topic: query.topic,
                partitions: partitions,
                leaderEpochs: leaderEpochs,
                cluster: cluster
            )
            // "Newest" means the last N messages, so each partition steps back by its share of
            // the page and then reads forward. Sharing the budget evenly is a guess about how
            // messages are distributed, so it is deliberately generous: taking the whole page
            // size from every partition costs one extra read and never misses a recent message.
            // The merged run is then read from its newest end, which is what `readsBackward`
            // says and what the partition count would otherwise hide.
            var starts: [Int32: Int64] = [:]
            var ends: [Int32: Int64] = [:]
            var floors: [Int32: Int64] = [:]
            for bound in bounds {
                starts[bound.partition] = KafkaOffsetMath.stepBack(from: bound.latest, by: step, floor: bound.earliest)
                ends[bound.partition] = bound.latest
                floors[bound.partition] = bound.earliest
            }
            return KafkaScanWindow(start: starts, tail: ends, readsBackward: true, floor: floors)
        }
    }
}
