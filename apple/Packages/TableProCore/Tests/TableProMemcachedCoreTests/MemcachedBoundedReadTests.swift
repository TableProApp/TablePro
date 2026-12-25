import TableProMemcachedCore
import Testing

// Asks for a fixed batch and counts the bytes kept, so a test can tell each request apart.
private struct FixedPageBudget: MemcachedReadBudget {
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

// Records the keys of each request and answers every key that `present` holds, in the order asked.
private final class RecordingCache {
    let present: (Int) -> Bool
    private(set) var batches: [[Int]] = []

    init(present: @escaping (Int) -> Bool = { _ in true }) {
        self.present = present
    }

    func read(_ keys: ArraySlice<Int>) -> [Int] {
        batches.append(Array(keys))
        return keys.filter(present)
    }
}

struct MemcachedBoundedReadTests {
    private func read(
        _ cache: RecordingCache,
        count: Int = 100,
        limit: Int = .max,
        budget: inout FixedPageBudget
    ) async throws -> [Int] {
        try await MemcachedBoundedRead.rows(
            of: Array(0 ..< count),
            limit: limit,
            budget: &budget,
            size: { (_: Int) in 10 },
            read: { cache.read($0) }
        )
    }

    @Test("A read keeps the value whose bytes pass the limit and asks for no key after its batch")
    func stopsAtTheRowThatSpendsTheBudget() async throws {
        let cache = RecordingCache()
        var budget = FixedPageBudget(byteLimit: 55)

        let rows = try await read(cache, budget: &budget)

        let sizes = cache.batches.map(\.count)
        #expect(rows == Array(0 ..< 6))
        #expect(budget.isSpent)
        #expect(sizes == [4, 4])
    }

    @Test("A read never asks for more keys than its row limit leaves")
    func stopsAtTheRowLimit() async throws {
        let cache = RecordingCache()
        var budget = FixedPageBudget()

        let rows = try await read(cache, limit: 5, budget: &budget)

        let sizes = cache.batches.map(\.count)
        #expect(rows == Array(0 ..< 5))
        #expect(sizes == [4, 1])
    }

    @Test("A key that is gone takes no part of the row limit")
    func goneKeysAreSkipped() async throws {
        let cache = RecordingCache(present: { $0.isMultiple(of: 2) })
        var budget = FixedPageBudget()

        let rows = try await read(cache, count: 10, limit: 3, budget: &budget)

        let asked = cache.batches
        #expect(rows == [0, 2, 4])
        #expect(asked == [[0, 1, 2], [3], [4]])
    }

    @Test("A read ends with its keys when neither limit is reached")
    func endsWithTheKeys() async throws {
        let cache = RecordingCache()
        var budget = FixedPageBudget()

        let rows = try await read(cache, count: 6, budget: &budget)

        let sizes = cache.batches.map(\.count)
        #expect(rows == Array(0 ..< 6))
        #expect(sizes == [4, 2])
    }

    @Test("A batch never holds more keys than one gets takes")
    func batchStaysWithinOneRequest() async throws {
        let cache = RecordingCache()
        var budget = FixedPageBudget(page: 5_000)

        _ = try await read(cache, count: 2_500, budget: &budget)

        let sizes = cache.batches.map(\.count)
        #expect(sizes == [1_000, 1_000, 500])
    }
}
