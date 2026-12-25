public enum KafkaRecordOrdering {
    // Each partition keeps its offset order, so producer-set times out of order cannot move a record onto another page.
    // A page read back from the end shows its oldest record first, or with `inReadOrder` its newest, so a page cut at a
    // byte limit keeps the records nearest the end it reads from.
    public static func page(
        _ records: [KafkaRecord],
        skip: Int,
        limit: Int,
        readsBackward: Bool,
        isIncomplete: Bool = false,
        inReadOrder: Bool = false
    ) -> [KafkaRecord] {
        // A full page offers the next one, which would pass over what this one is missing.
        let room = isIncomplete ? limit - 1 : limit
        guard room > 0 else { return [] }
        let dropped = max(0, skip)
        let (wanted, overflows) = dropped.addingReportingOverflow(room)
        let merged = merge(records, taking: overflows ? .max : wanted, fromNewest: readsBackward)
        let page = merged.dropFirst(dropped)
        return readsBackward && !inReadOrder ? page.reversed() : Array(page)
    }

    // The first `count` records of the merge, newest first when reading back.
    private static func merge(_ records: [KafkaRecord], taking count: Int, fromNewest: Bool) -> [KafkaRecord] {
        let partitions = Dictionary(grouping: records, by: \.partition).values.map { held in
            held.sorted { $0.offset < $1.offset }
        }
        var heap = HeadHeap(fromNewest: fromNewest)
        for partition in partitions {
            guard let first = fromNewest ? partition.indices.last : partition.indices.first else { continue }
            heap.push(Head(records: partition, index: first))
        }
        var merged: [KafkaRecord] = []
        merged.reserveCapacity(min(count, records.count))
        while merged.count < count, var head = heap.pop() {
            merged.append(head.record)
            head.index += fromNewest ? -1 : 1
            if head.records.indices.contains(head.index) { heap.push(head) }
        }
        return merged
    }

    private struct Head {
        let records: [KafkaRecord]
        var index: Int

        var record: KafkaRecord { records[index] }
    }

    // The partition whose next record comes first: the oldest head reading forward, the newest tail reading back.
    private struct HeadHeap {
        let fromNewest: Bool
        private var heads: [Head] = []

        init(fromNewest: Bool) {
            self.fromNewest = fromNewest
        }

        mutating func push(_ head: Head) {
            heads.append(head)
            var child = heads.count - 1
            while child > 0 {
                let parent = (child - 1) / 2
                guard comesFirst(heads[child], heads[parent]) else { break }
                heads.swapAt(child, parent)
                child = parent
            }
        }

        mutating func pop() -> Head? {
            guard !heads.isEmpty else { return nil }
            heads.swapAt(0, heads.count - 1)
            let top = heads.removeLast()
            var parent = 0
            while true {
                let left = 2 * parent + 1
                let right = left + 1
                var first = parent
                if left < heads.count, comesFirst(heads[left], heads[first]) { first = left }
                if right < heads.count, comesFirst(heads[right], heads[first]) { first = right }
                guard first != parent else { break }
                heads.swapAt(parent, first)
                parent = first
            }
            return top
        }

        private func comesFirst(_ lhs: Head, _ rhs: Head) -> Bool {
            let left = lhs.record
            let right = rhs.record
            let ascending: Bool
            if left.timestamp != right.timestamp {
                ascending = left.timestamp < right.timestamp
            } else if left.partition != right.partition {
                ascending = left.partition < right.partition
            } else {
                ascending = left.offset < right.offset
            }
            return fromNewest ? !ascending : ascending
        }
    }
}
