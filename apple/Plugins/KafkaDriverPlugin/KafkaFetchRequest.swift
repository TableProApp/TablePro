import Foundation
import TableProKafkaCore
import TableProWireIO

struct KafkaFetchResult: Sendable {
    let records: [KafkaRecord]
    let highWatermark: Int64
    /// True when the broker's byte budget cut the reply short, so reading forward would
    /// return more. Distinguishing this from "the partition ended" is what keeps a page from
    /// silently stopping early.
    let truncated: Bool
    // Where the next read starts, past control, aborted and compacted batches too. For one reply, nil when no batch
    // came back whole; for a whole fetch, nil only when nothing can follow Int64.max.
    let nextOffset: Int64?
    // The replies passed `byteBudget` before the read reached its end: `records` are the newest it kept so far and
    // `nextOffset` is where the rest of the read starts.
    var stoppedAtByteBudget = false
    // Record batch bytes the replies carried, aborted and control batches included.
    var bytesRead = 0
    var lastStableOffset: Int64?
    // The leader epoch every request of the read was pinned to and the broker took, nil when one went without it.
    var leaderEpoch: Int32?
    // What a whole fetch read and found empty, when it gave up at `byteBudget` too.
    var emptyRuns: [KafkaEmptyRange] = []
}

// A partition's first reply, read together with the other partitions of its leader. It stays encoded until the
// partition's turn, so a topic of many partitions never holds every decoded page at once.
struct KafkaFetchFirstPage: Sendable {
    let startOffset: Int64
    let reply: KafkaFetchedPartition
    let leaderEpoch: Int32?
}

enum KafkaFetchRequest {
    static let defaultPartitionBudget: Int32 = 1 * 1_024 * 1_024
    private static let maximumPartitionBudget: Int32 = 64 * 1_024 * 1_024

    // Kafka guarantees progress only for the first message in range (KIP-74), so the byte budget grows on a reply
    // that held no whole batch. `endOffset` stops the read there, so a tail window never reads past its anchor.
    // With `keepingNewest` the read runs to `endOffset` and holds only that many of the newest records it passed.
    // It gives up once the replies carried more than `byteBudget` bytes. With `leaderEpoch` every request is pinned to it.
    // With `reach` it holds no record a page cut at a byte limit cannot reach: reading forward it stops at the first
    // such record, and keeping the newest it lets go of the oldest.
    static func fetch(
        topic: String,
        partition: Int32,
        startOffset: Int64,
        maximumRecords: Int,
        endOffset: Int64? = nil,
        keepingNewest: Int? = nil,
        byteBudget: Int? = nil,
        leaderEpoch: Int32? = nil,
        firstPage: KafkaFetchFirstPage? = nil,
        reach: KafkaPageReach? = nil,
        cluster: KafkaCluster
    ) async throws -> KafkaFetchResult {
        var firstPage = firstPage
        var budget = defaultPartitionBudget
        var collected: [KafkaRecord] = []
        var highWatermark: Int64 = startOffset
        var offset: Int64? = startOffset
        var sawTruncation = false
        var decompression: DecompressionBudget?
        var bytesRead = 0
        var empty = KafkaEmptyRunTracker()
        var pinned = true
        var tally = reach.map(KafkaPageReach.Tally.init)
        var isReached = false

        while keepingNewest != nil || (collected.count < maximumRecords && !isReached), let from = offset {
            if let endOffset, from >= endOffset { break }
            try Task.checkCancellation()
            let allowance = try KafkaCompression.fetchBudget(requesting: budget, after: decompression)
            var page: KafkaFetchResult
            if let first = firstPage, first.startOffset == from {
                var spent = allowance
                page = try decode(first.reply, from: from, budget: &spent)
                page.leaderEpoch = first.leaderEpoch
                decompression = spent
            } else {
                let (fetched, spent) = try await fetchOnce(
                    topic: topic,
                    partition: partition,
                    startOffset: from,
                    budget: budget,
                    leaderEpoch: leaderEpoch,
                    decompression: allowance,
                    cluster: cluster
                )
                page = fetched
                decompression = spent
            }
            firstPage = nil
            highWatermark = page.highWatermark
            bytesRead += page.bytesRead
            if page.leaderEpoch == nil || page.leaderEpoch != leaderEpoch { pinned = false }
            empty.follow(
                from: from,
                records: page.records.first.flatMap { first in page.records.last.map { (first.offset, $0.offset) } },
                next: page.nextOffset,
                bytes: page.bytesRead,
                lastStableOffset: page.lastStableOffset
            )
            // A reply with no whole batch in it is asked for again with more room below, so it is not where the read stops.
            let hasProgressed = !page.records.isEmpty || page.nextOffset.map { $0 > from } == true
            if let byteBudget, bytesRead > byteBudget, hasProgressed || budget >= maximumPartitionBudget {
                empty.close()
                collected.append(contentsOf: endOffset.map { end in page.records.filter { $0.offset < end } } ?? page.records)
                if let keepingNewest {
                    keepNewest(&collected, count: keepingNewest, reach: reach)
                }
                let afterRecords = page.records.last.flatMap { KafkaOffsetMath.offset(after: $0.offset) }
                return KafkaFetchResult(
                    records: collected,
                    highWatermark: page.highWatermark,
                    truncated: true,
                    nextOffset: afterRecords.map { max($0, page.nextOffset ?? $0) } ?? max(from, page.nextOffset ?? from),
                    stoppedAtByteBudget: true,
                    bytesRead: bytesRead,
                    leaderEpoch: pinned ? leaderEpoch : nil,
                    emptyRuns: empty.runs
                )
            }

            if page.records.isEmpty {
                // Commit and abort markers, aborted runs and batches compaction emptied hold offsets but no
                // records, so a reply of only those is progress, not a message too big for the budget.
                if let next = page.nextOffset, next > from {
                    offset = next
                    budget = defaultPartitionBudget
                    if next >= page.highWatermark { break }
                    continue
                }
                // No whole batch came back but the log says there is more: the next message does not
                // fit the budget. Grow it and try once more before giving up on the partition.
                let hasMore = from < page.highWatermark
                if hasMore, budget < maximumPartitionBudget {
                    budget = min(budget * 4, maximumPartitionBudget)
                    continue
                }
                if hasMore { sawTruncation = true }
                break
            }

            let kept = endOffset.map { end in page.records.filter { $0.offset < end } } ?? page.records
            var taken = kept.count
            if keepingNewest == nil, var counting = tally {
                for (index, record) in kept.enumerated() {
                    guard counting.add(record.leastRowBytes) else { continue }
                    taken = index + 1
                    isReached = true
                    break
                }
                tally = counting
            }
            collected.append(contentsOf: kept.prefix(taken))
            if let keepingNewest {
                keepNewest(&collected, count: keepingNewest, reach: reach)
            }
            if isReached {
                sawTruncation = true
                offset = collected.last.flatMap { KafkaOffsetMath.offset(after: $0.offset) }
                break
            }
            let afterRecords = page.records.last.flatMap { KafkaOffsetMath.offset(after: $0.offset) }
            offset = afterRecords.map { max($0, page.nextOffset ?? $0) }
            budget = defaultPartitionBudget
            if let next = offset, next >= page.highWatermark { break }
        }

        if keepingNewest == nil, collected.count > maximumRecords {
            collected = Array(collected.prefix(maximumRecords))
            sawTruncation = true
            offset = collected.last.flatMap { KafkaOffsetMath.offset(after: $0.offset) }
        }
        empty.close()
        return KafkaFetchResult(
            records: collected, highWatermark: highWatermark, truncated: sawTruncation, nextOffset: offset,
            bytesRead: bytesRead, leaderEpoch: pinned ? leaderEpoch : nil, emptyRuns: empty.runs
        )
    }

    // `records` are in offset order, so the page reads them newest first.
    private static func keepNewest(_ records: inout [KafkaRecord], count: Int, reach: KafkaPageReach?) {
        var keep = min(records.count, max(0, count))
        if let reach, let reached = reach.reach(records.reversed().lazy.map(\.leastRowBytes)) {
            keep = min(keep, reached)
        }
        if keep < records.count { records.removeFirst(records.count - keep) }
    }

    // One request per leader for every partition's first page, the leaders read at once. It only saves round trips: a
    // partition it cannot answer is left out, and that partition's own read retries or reports what went wrong. Each
    // request reserves its reply's limit from `budget` before it is sent, and a reply past that limit is refused before
    // any of it is kept.
    static func firstPages(
        topic: String,
        targets: [KafkaFetchTarget],
        budget: KafkaFetchByteBudget,
        cluster: KafkaCluster
    ) async -> [Int32: KafkaFetchFirstPage] {
        guard !targets.isEmpty else { return [:] }
        let byPartition = Dictionary(targets.map { ($0.partition, $0) }) { first, _ in first }
        let outcomes = try? await cluster.withLeaders(
            topic: topic,
            partitions: targets.map(\.partition)
        ) { connection, partitions in
            try await readFirstPages(topic: topic, partitions: partitions, targets: byPartition, budget: budget, on: connection)
        }
        return (outcomes ?? [:]).compactMapValues { outcome in
            guard case .value(let first) = outcome else { return nil }
            return first
        }
    }

    private static func readFirstPages(
        topic: String,
        partitions: [Int32],
        targets byPartition: [Int32: KafkaFetchTarget],
        budget: KafkaFetchByteBudget,
        on connection: KafkaConnection
    ) async throws -> [Int32: KafkaPartitionOutcome<KafkaFetchFirstPage>] {
        let wanted = partitions.compactMap { byPartition[$0] }
        let replyBytes = KafkaFetchWire.replyBytes(partitionBytes: defaultPartitionBudget)
        let fitting = budget.reserve(
            partitions: wanted.count,
            bytesEach: KafkaFetchWire.reservedBytes(partitionBytes: defaultPartitionBudget)
        )
        guard fitting > 0 else { return [:] }
        let targets = Array(wanted.prefix(fitting))
        let (replies, version) = try await send(
            topic: topic,
            targets: targets,
            partitionBudget: defaultPartitionBudget,
            replyLimit: fitting * replyBytes,
            on: connection
        )
        var outcomes: [Int32: KafkaPartitionOutcome<KafkaFetchFirstPage>] = [:]
        for reply in replies {
            guard let target = targets.first(where: { $0.partition == reply.partition }) else { continue }
            guard reply.errorCode == KafkaErrorCode.none else {
                outcomes[reply.partition] = .rejected(code: reply.errorCode)
                continue
            }
            outcomes[reply.partition] = .value(KafkaFetchFirstPage(
                startOffset: target.startOffset,
                reply: reply,
                leaderEpoch: KafkaFetchWire.pinsLeaderEpoch(version: version) ? target.leaderEpoch : nil
            ))
        }
        return outcomes
    }

    // Returns the decompression budget as the reply left it, so the next page continues from it.
    private static func fetchOnce(
        topic: String,
        partition: Int32,
        startOffset: Int64,
        budget: Int32,
        leaderEpoch: Int32?,
        decompression: DecompressionBudget,
        cluster: KafkaCluster
    ) async throws -> (KafkaFetchResult, DecompressionBudget) {
        try await cluster.withLeader(of: partition, topic: topic, api: "Fetch") { connection in
            let target = KafkaFetchTarget(partition: partition, startOffset: startOffset, leaderEpoch: leaderEpoch)
            let (replies, version) = try await send(topic: topic, targets: [target], partitionBudget: budget, on: connection)
            var spent = decompression
            // One topic and one partition were requested, so there is one answer.
            guard let reply = replies.first else {
                let empty = KafkaFetchResult(records: [], highWatermark: startOffset, truncated: false, nextOffset: nil)
                return (empty, spent)
            }
            try KafkaErrorCode.check(reply.errorCode, api: "Fetch")
            var page = try decode(reply, from: startOffset, budget: &spent)
            page.leaderEpoch = KafkaFetchWire.pinsLeaderEpoch(version: version) ? leaderEpoch : nil
            return (page, spent)
        }
    }

    private static func send(
        topic: String,
        targets: [KafkaFetchTarget],
        partitionBudget: Int32,
        replyLimit: Int? = nil,
        on connection: KafkaConnection
    ) async throws -> (replies: [KafkaFetchedPartition], version: Int16) {
        let version = try await connection.negotiatedVersion(for: .fetch)
        let flexible = KafkaApiKey.fetch.isFlexible(version: version)
        let request = KafkaRequest(api: .fetch, version: version) { writer, _ in
            KafkaFetchWire.writeRequest(
                into: &writer,
                version: version,
                flexible: flexible,
                topic: topic,
                targets: targets,
                partitionBytes: partitionBudget,
                responseBytes: KafkaFetchWire.responseBytes(partitions: targets.count, partitionBytes: partitionBudget)
            )
        }
        var body = try await connection.send(request, replyLimit: replyLimit)
        return (try KafkaFetchWire.readResponse(&body, version: version, flexible: flexible), version)
    }

    private static func decode(
        _ reply: KafkaFetchedPartition,
        from startOffset: Int64,
        budget: inout DecompressionBudget
    ) throws -> KafkaFetchResult {
        guard let blob = reply.recordBatches, !blob.isEmpty else {
            return KafkaFetchResult(records: [], highWatermark: reply.highWatermark, truncated: false, nextOffset: nil)
        }
        let decoded = try KafkaRecordBatchDecoder.decode(
            blob: blob,
            partition: reply.partition,
            abortedTransactions: reply.abortedTransactions,
            skipAborted: true,
            budget: &budget
        )
        // A batch can start before the offset asked for, because the broker returns
        // whole batches. Dropping the head here is what keeps paging exact.
        let trimmed = decoded.records.filter { $0.offset >= startOffset }
        return KafkaFetchResult(
            records: trimmed,
            highWatermark: reply.highWatermark,
            truncated: decoded.truncated,
            nextOffset: decoded.nextOffset,
            bytesRead: blob.count,
            lastStableOffset: reply.lastStableOffset
        )
    }
}
