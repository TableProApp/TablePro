import Foundation
@testable import TableProNeo4jCore
import Testing

struct Neo4jRecordWindowTests {
    private struct CountingBudget: Neo4jReadBudget {
        let limit: Int
        var page = 16
        var bytes = 0

        var isSpent: Bool { bytes > limit }

        mutating func keep(rowOfBytes size: Int) {
            bytes += size
        }

        func nextPageSize(maximum: Int) -> Int {
            min(page, maximum)
        }
    }

    private func makeWindow(rowCap: Int? = nil, limit: Int, ceiling: Int = 1_000) -> Neo4jRecordWindow<CountingBudget> {
        Neo4jRecordWindow(rowCap: rowCap, pageCeiling: ceiling, browseKind: nil, budget: CountingBudget(limit: limit))
    }

    private func names(_ values: [String]) -> [[PackStreamValue]] {
        values.map { [.string($0)] }
    }

    @Test("The record whose cells pass the byte limit is the last one kept")
    func byteLimitKeepsTheCrossingRecord() {
        var window = makeWindow(limit: 5)

        window.append(names(["abc", "def", "ghi"]), keys: ["name"])
        #expect(window.records == names(["abc", "def"]))
        #expect(window.isFull)

        window.append(names(["jkl"]), keys: ["name"])
        #expect(window.records.count == 2)
    }

    @Test("A record past the row cap fills the window without being kept, and an exact fit does not")
    func rowCapHolds() {
        var cut = makeWindow(rowCap: 2, limit: 1_000)
        cut.append(names(["a", "b", "c"]), keys: ["name"])
        #expect(cut.records == names(["a", "b"]))
        #expect(cut.isFull)

        var exact = makeWindow(rowCap: 2, limit: 1_000)
        exact.append(names(["a", "b"]), keys: ["name"])
        #expect(!exact.isFull)
        #expect(exact.nextPull == 1)
    }

    @Test("A PULL asks for no more than the page ceiling and one record past the cap")
    func pullSizes() {
        #expect(makeWindow(limit: 1_000).nextPull == 16)
        #expect(makeWindow(limit: 1_000, ceiling: 10).nextPull == 10)
        #expect(makeWindow(rowCap: 3, limit: 1_000).nextPull == 4)
        #expect(makeWindow(rowCap: 0, limit: 1_000).nextPull == 16)
    }

    @Test("A record weighs the UTF-8 text of its cells, and a browse weighs the entity it spreads")
    func cellBytes() {
        #expect(Neo4jResultTable.cellBytes(of: [.string("héllo"), .int(42), .null], keys: ["a", "b", "c"], spreading: nil) == 8)

        let labels = PackStreamValue.list([.string("Person")])
        let node = PackStreamValue.structure(
            tag: Neo4jStructureTag.node,
            fields: [.int(7), labels, .map(["name": .string("Ann")]), .string("e7")]
        )
        let labelBytes = Neo4jValueText.text(labels)?.utf8.count ?? 0
        #expect(Neo4jResultTable.cellBytes(of: [node], keys: ["n"], spreading: .node) == 2 + labelBytes + 3)
        #expect(Neo4jResultTable.cellBytes(of: [.int(1)], keys: ["n"], spreading: .node) == 0)

        var browse = Neo4jRecordWindow(
            rowCap: nil, pageCeiling: 1_000, browseKind: .node, budget: CountingBudget(limit: 2 + labelBytes + 3)
        )
        browse.append([[node]], keys: ["n"])
        #expect(!browse.isFull)
        browse.append([[node]], keys: ["n"])
        #expect(browse.isFull)
    }
}
