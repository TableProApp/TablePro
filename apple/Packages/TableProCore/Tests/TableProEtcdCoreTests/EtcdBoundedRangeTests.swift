import Foundation
import Testing

@testable import TableProEtcdCore

// Answers range requests the way etcd does: ascending keys with no sort order, descending keys with one, the limit
// applied to that order, and `more` set when the limit cut the range short.
private final class SortedKeyspace {
    struct Request: Equatable {
        let range: EtcdKeyRange
        let limit: Int64
        let revision: Int64?
    }

    static let revision: Int64 = 7
    static let everyKey = EtcdKeyRange(key: Data([0]), rangeEnd: Data([0]))

    let keys: [Data]
    private(set) var requests: [Request] = []

    init(count: Int) {
        keys = (0..<count).map { Self.key($0) }
    }

    static func key(_ index: Int) -> Data {
        Data(String(format: "/k/%04d", index).utf8)
    }

    func fetch(_ range: EtcdKeyRange, _ limit: Int64, _ revision: Int64?, descending: Bool) -> EtcdRangeBatch<Data> {
        requests.append(Request(range: range, limit: limit, revision: revision))
        let inRange = keys.filter { key in
            guard !key.lexicographicallyPrecedes(range.key) else { return false }
            guard let end = range.rangeEnd else { return key == range.key }
            return end == Data([0]) || key.lexicographicallyPrecedes(end)
        }
        let ordered = descending ? inRange.reversed() : inRange
        let taken = Array(ordered.prefix(Int(limit)))
        return EtcdRangeBatch(items: taken, more: ordered.count > taken.count, revision: Self.revision)
    }
}

// Asks for a fixed page and counts the bytes kept, so a test can tell each request apart.
private struct FixedPageBudget: EtcdReadBudget {
    let byteLimit: Int
    let page: Int
    private(set) var bytes = 0

    init(byteLimit: Int = .max, page: Int = 4) {
        self.byteLimit = byteLimit
        self.page = page
    }

    var isSpent: Bool { bytes > byteLimit }

    mutating func keep(rowOfBytes size: Int) {
        bytes += size
    }

    func nextPageSize(maximum: Int) -> Int {
        min(page, maximum)
    }
}

struct EtcdBoundedRangeTests {
    private func read(
        _ keyspace: SortedKeyspace,
        range: EtcdKeyRange = SortedKeyspace.everyKey,
        descending: Bool = false,
        limit: Int = .max,
        revision: Int64? = nil,
        budget: inout FixedPageBudget
    ) async throws -> [Data] {
        try await EtcdRangeScan.bounded(
            range,
            descending: descending,
            limit: limit,
            maximumPage: 1_000,
            revision: revision,
            budget: &budget,
            key: { (key: Data) in key },
            size: { _ in 10 },
            fetch: { keyspace.fetch($0, $1, $2, descending: descending) }
        )
    }

    @Test("A read keeps the key whose bytes pass the limit and asks for nothing after it")
    func stopsAtTheKeyThatSpendsTheBudget() async throws {
        let keyspace = SortedKeyspace(count: 100)
        var budget = FixedPageBudget(byteLimit: 55)

        let keys = try await read(keyspace, budget: &budget)

        let limits = keyspace.requests.map(\.limit)
        let expected = (0..<6).map(SortedKeyspace.key)
        #expect(keys == expected)
        #expect(budget.isSpent)
        #expect(limits == [4, 4])
        #expect(keyspace.requests.last?.range == EtcdRangeScan.range(
            after: SortedKeyspace.key(3), in: SortedKeyspace.everyKey
        ))
    }

    @Test("A read never asks for more keys than its limit leaves")
    func stopsAtTheRowLimit() async throws {
        let keyspace = SortedKeyspace(count: 100)
        var budget = FixedPageBudget()

        let keys = try await read(keyspace, limit: 5, budget: &budget)

        let limits = keyspace.requests.map(\.limit)
        let expected = (0..<5).map(SortedKeyspace.key)
        #expect(keys == expected)
        #expect(limits == [4, 1])
    }

    @Test("A read ends with the range when neither limit is reached")
    func endsWithTheRange() async throws {
        let keyspace = SortedKeyspace(count: 5)
        var budget = FixedPageBudget()

        let keys = try await read(keyspace, budget: &budget)

        #expect(keys == keyspace.keys)
        #expect(keyspace.requests.count == 2)
        #expect(!budget.isSpent)
    }

    @Test("A descending read goes on below the last key it returned, at the first reply's revision")
    func descendingPagesGoOnBelowTheLastKey() async throws {
        let keyspace = SortedKeyspace(count: 10)
        var budget = FixedPageBudget()

        let keys = try await read(keyspace, descending: true, limit: 6, budget: &budget)

        let revisions = keyspace.requests.map(\.revision)
        let expected = (4..<10).reversed().map(SortedKeyspace.key)
        #expect(keys == expected)
        #expect(revisions == [nil, SortedKeyspace.revision])
        #expect(keyspace.requests.last?.range == EtcdRangeScan.range(
            before: SortedKeyspace.key(6), in: SortedKeyspace.everyKey
        ))
    }

    @Test("A read that starts past a skip reads every page at the skip's revision")
    func givenRevisionHoldsForEveryPage() async throws {
        let keyspace = SortedKeyspace(count: 20)
        var budget = FixedPageBudget()

        _ = try await read(keyspace, limit: 10, revision: 3, budget: &budget)

        let revisions = keyspace.requests.map(\.revision)
        #expect(revisions == [3, 3, 3])
    }

    @Test("A page is never larger than the page the budget asks for")
    func pageFollowsTheBudget() async throws {
        let keyspace = SortedKeyspace(count: 100)
        var budget = FixedPageBudget(page: 16)

        _ = try await read(keyspace, limit: 40, budget: &budget)

        let limits = keyspace.requests.map(\.limit)
        #expect(limits == [16, 16, 8])
    }
}
