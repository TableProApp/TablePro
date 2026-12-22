import Foundation
import Testing

@testable import TableProRedisCore

struct RedisRangePiecesTests {
    @Test("A range to the end covers every element")
    func wholeRange() {
        #expect(RedisRangePieces.positions(start: 0, stop: -1, length: 10) == 0 ... 9)
    }

    @Test("Negative indices count from the end")
    func negativeIndices() {
        #expect(RedisRangePieces.positions(start: -3, stop: -1, length: 10) == 7 ... 9)
        #expect(RedisRangePieces.positions(start: 2, stop: -2, length: 10) == 2 ... 8)
    }

    @Test("A start before the first element is read from the first, and a stop past the last at the last")
    func outOfRangeIndicesAreClamped() {
        #expect(RedisRangePieces.positions(start: -100, stop: -1, length: 10) == 0 ... 9)
        #expect(RedisRangePieces.positions(start: 3, stop: 100, length: 10) == 3 ... 9)
    }

    @Test("A range that covers no element is nil")
    func emptyRanges() {
        #expect(RedisRangePieces.positions(start: 0, stop: -1, length: 0) == nil)
        #expect(RedisRangePieces.positions(start: 10, stop: -1, length: 10) == nil)
        #expect(RedisRangePieces.positions(start: 5, stop: 2, length: 10) == nil)
        #expect(RedisRangePieces.positions(start: 0, stop: -11, length: 10) == nil)
        #expect(RedisRangePieces.positions(start: Int.min, stop: Int.min, length: 10) == nil)
    }

    @Test("The ID after an entry's raises its sequence")
    func nextSequence() {
        #expect(RedisRangePieces.streamID(after: "1526985054069-0") == "1526985054069-1")
    }

    @Test("The ID after the last sequence of a millisecond starts the next millisecond")
    func nextMillisecond() {
        #expect(RedisRangePieces.streamID(after: "7-\(UInt64.max)") == "8-0")
    }

    @Test("Nothing follows the last ID, and text that is no whole ID has no successor")
    func noSuccessor() {
        #expect(RedisRangePieces.streamID(after: "\(UInt64.max)-\(UInt64.max)") == nil)
        #expect(RedisRangePieces.streamID(after: "1526985054069") == nil)
        #expect(RedisRangePieces.streamID(after: "-") == nil)
        #expect(RedisRangePieces.streamID(after: "1-2-3") == nil)
    }
}
