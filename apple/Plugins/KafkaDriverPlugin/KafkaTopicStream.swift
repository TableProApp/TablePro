import Foundation
import TableProKafkaCore
import TableProPluginKit

// Every message `query` covers, one broker reply per pull, so a long topic is never held in memory.
actor KafkaTopicStream {
    private let query: KafkaConsumeQuery
    private let cluster: KafkaCluster
    private var scan: KafkaTopicScan?
    private var kinds: KafkaMessageFlattener.PayloadKinds?
    private var rowsAfterHeader: [[PluginCellValue]]?

    init(query: KafkaConsumeQuery, cluster: KafkaCluster) {
        self.query = query
        self.cluster = cluster
    }

    // The header goes first and types the key and value columns, so the first messages read decide it for the whole
    // stream. A later payload that is not text is written as bytes.
    func next() async throws -> PluginStreamElement? {
        if let rows = rowsAfterHeader {
            rowsAfterHeader = nil
            return .rows(rows)
        }
        while true {
            try Task.checkCancellation()
            guard let records = try await nextRecords() else {
                return kinds == nil ? header(for: []) : nil
            }
            guard !records.isEmpty else { continue }
            if let kinds { return .rows(KafkaMessageFlattener.rows(for: records, kinds: kinds)) }
            let header = header(for: records)
            rowsAfterHeader = kinds.map { KafkaMessageFlattener.rows(for: records, kinds: $0) }
            return header
        }
    }

    private func header(for records: [KafkaRecord]) -> PluginStreamElement {
        let decided = KafkaMessageFlattener.payloadKinds(for: records)
        kinds = decided
        let columns = KafkaMessageFlattener.columns(kinds: decided)
        return .header(PluginStreamHeader(columns: columns.map(\.name), columnTypeNames: columns.map(\.dataType)))
    }

    // Nil once every partition is read. No leader epoch is pinned: a leader that moves during a long read is followed.
    private func nextRecords() async throws -> [KafkaRecord]? {
        var scan = try await openScan()
        defer { self.scan = scan }
        guard let target = scan.next else { return nil }
        do {
            let reply = try await KafkaFetchRequest.fetch(
                topic: query.topic,
                partition: target.partition,
                startOffset: target.offset,
                maximumRecords: .max,
                endOffset: target.end,
                byteBudget: 0,
                cluster: cluster
            )
            try scan.advance(to: reply.nextOffset, bytesRead: reply.bytesRead, highWatermark: reply.highWatermark)
            return reply.records
        } catch let error as KafkaError where error.reportsOffsetOutOfRange {
            let earliest = try await KafkaOffsetsRequest.listOffsets(
                topic: query.topic, partitions: [target.partition],
                timestamp: KafkaOffsetsRequest.earliestTimestamp, cluster: cluster
            )
            guard let start = earliest[target.partition], scan.skipExpired(to: start) else { throw error }
            return []
        }
    }

    private func openScan() async throws -> KafkaTopicScan {
        if let scan { return scan }
        let topic = try await cluster.metadata(topics: [query.topic]).requireTopic(named: query.topic)
        let partitions = try KafkaBrowseEngine.resolvePartitions(
            query.partitions, available: topic.partitions.map(\.index).sorted(), topic: query.topic
        )
        let latest = try await KafkaOffsetsRequest.listOffsets(
            topic: query.topic, partitions: partitions,
            timestamp: KafkaOffsetsRequest.latestTimestamp, cluster: cluster
        )
        let window = try await KafkaBrowseEngine.resolveWindow(
            query, partitions: partitions, leaderEpochs: [:], cluster: cluster
        )
        return try KafkaTopicScan(
            topic: query.topic,
            starts: window.readsBackward ? window.floor : window.start,
            ends: window.readsBackward ? window.tail : latest
        )
    }
}
