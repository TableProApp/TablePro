import TableProWireIO
import Testing

struct LeadingRowsTests {
    private struct Row: Equatable {
        let key: Int
        let size: Int
        var order = 0
    }

    private static func leading(
        _ rows: [Row],
        maximumRows: Int = .max,
        maximumBytes: Int = .max
    ) -> (rows: [Row], isCut: Bool) {
        var leading = LeadingRows<Row>(
            maximumRows: maximumRows, maximumBytes: maximumBytes, precedes: { $0.key < $1.key }, rowBytes: \.size
        )
        rows.forEach { leading.add($0) }
        return leading.finish()
    }

    // What a sort of everything followed by the cut keeps.
    private static func sortedThenCut(_ rows: [Row], maximumBytes: Int) -> [Row] {
        var kept: [Row] = []
        var bytes = 0
        for row in rows.enumerated().sorted(by: { ($0.element.key, $0.offset) < ($1.element.key, $1.offset) }) {
            if bytes > maximumBytes { break }
            kept.append(row.element)
            bytes += row.element.size
        }
        return kept
    }

    @Test("Any order in gives the rows a full sort and cut would keep", arguments: [0, 1, 25, 60, 10_000])
    func matchesSortThenCut(maximumBytes: Int) {
        var seed: UInt64 = 42
        let rows = (0 ..< 2_000).map { index in
            seed = seed &* 6_364_136_223_846_793_005 &+ 1
            return Row(key: Int(seed >> 33) % 400, size: Int(seed >> 45) % 9, order: index)
        }
        let leading = Self.leading(rows, maximumBytes: maximumBytes)
        let expected = Self.sortedThenCut(rows, maximumBytes: maximumBytes)
        #expect(leading.rows == expected)
        #expect(leading.isCut == (expected.count < rows.count))
    }

    @Test("Rows that arrive in the opposite order are not sorted again for each one", .timeLimit(.minutes(1)))
    func reversedInput() {
        let rows = (0 ..< 200_000).reversed().map { Row(key: $0, size: 1) }
        let leading = Self.leading(rows, maximumBytes: 150_000)
        #expect(leading.rows.map(\.key) == Array(0 ... 150_000))
        #expect(leading.isCut)
    }

    @Test("Ties keep the order they came in, and the row cap drops the last")
    func tiesAndCap() {
        let rows = [Row(key: 2, size: 1), Row(key: 1, size: 1, order: 1), Row(key: 1, size: 1, order: 2)]
        #expect(Self.leading(rows).rows.map(\.order) == [1, 2, 0])
        let capped = Self.leading(rows, maximumRows: 2)
        #expect(capped.rows.map(\.order) == [1, 2])
        #expect(capped.isCut)
        #expect(!Self.leading(rows, maximumRows: 3).isCut)
    }
}
